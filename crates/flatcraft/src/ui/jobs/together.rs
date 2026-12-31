//! The ticked designs as one job: they are packed onto one sheet that the
//! preview shows, and the foot of the Jobs panel cuts them together, saves
//! them as a file or opens them in Layout.
//!
//! Packing runs on a thread with a private copy of the session
//! ([`fits::apart`]). Each request has a number, and a result never replaces
//! one with a higher number. Until the sheet of the newest request is there,
//! the last one stays, dimmed, and nothing can be cut: what is cut is always
//! what is shown ([`Together::fresh`]).
//!
//! The packed sheet shows its pieces at once, and it can be cut. How its job
//! would be planned (the order, the weeding and the warnings of the planning)
//! comes later, since it takes seconds for a few hundred pieces: one planning
//! at a time, only for the newest sheet, and only after nothing changed for
//! [`PAUSE`]. One for an older sheet is stopped, and its result is dropped.
//!
//! A click makes the job and takes the ticks at once
//! ([`Ticks::sent`](flatcraft_engine::cut_list::ticks::Ticks::sent)). When the job
//! is cancelled or fails, also while it is still planned, the ticks come back
//! with a note.

mod earlier;
mod foot;
mod packing;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, PoisonError};
use std::time::{Duration, Instant};

use flatcraft_core::document::Mirror;
use flatcraft_device::Media;
use flatcraft_engine::CommandError;
use flatcraft_engine::cut_list::CutDesign;
use flatcraft_engine::cut_list::fits::{self, Basis};
use flatcraft_engine::cut_list::send::{self, NOTHING_FITS};
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::earlier::SheetKey;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{JobState, JobView, StepState};
use flatcraft_engine::mirror;
use flatcraft_engine::save_file;
use flatcraft_engine::session::{Origin, Session};

use earlier::{EarlierBox, as_packed};
pub(super) use foot::{foot_height, foot_ui};
pub use packing::Packer;
use packing::{Designs, Key, Look, Made, Packed, Want, pack, plan};

use super::again::JUST_RUN;
use super::{FlatCraftApp, JobsState};
use crate::ui::cut::{self, SEND_REST};
use crate::ui::dialog::{Answer, Dialog, Kind};
use crate::ui::earlier::{self as cuts, Drawn, Place};
use crate::ui::groups::card;
use crate::ui::save_file::SAVING_FILE;
use crate::ui::sends::Pending;
use crate::ui::toasts::{Toast, failed_notice};
use crate::ui::{Workspace, lock, person_text};

// ---------------------------------------------------------------- texts

/// The button that makes one job of the ticked designs.
pub const CUT: &str = "Cut together";
/// The chevron beside it.
pub const CUT_MENU: &str = "Cut together menu";
pub const CUT_MENU_CARD: &str = "More ways to use this sheet: as a file for a USB stick.";
pub const LAYOUT: &str = "Edit in Layout";
pub const LAYOUT_CARD: &str = "Opens this sheet as a new project in Layout, where you can move the pieces and send it yourself. It is not saved yet.\nThe cut list stays as it is.";
pub const GAP: &str = "Gap";
pub const GAP_CARD: &str = "The smallest distance between two pieces, 0 to 100 mm. With 0 they may touch.\nIt starts with \"Distance between objects\" in Settings, and a new number there counts here too. With One box per object each piece has a weed box, a cut that helps you lift the waste: FlatCraft then keeps twice the box margin plus 5.1 mm.";
pub const TURN: &str = "May turn the pieces";
pub const TURN_CARD: &str = "Turns a piece by 90 degrees when that saves room. Switch it off for material with a direction, like felt or patterned film.\nA piece that would not be cut the same after a turn stays as it is: with the mirror Each group in place when its parts are not one group, or when only some steps are mirrored.";
/// The card of the numbers at the top of the foot.
pub const SUM_CARD: &str = "What you ticked, and the size of what is cut when all of it lies on one sheet.\nA click shows the sheet again after you looked at a job.";
/// The name of that click.
pub const SHOW_SHEET: &str = "Show the packed sheet";
/// Why the buttons are dimmed while the sheet is packed.
pub const PACKING: &str = "FlatCraft is packing the ticked designs. This is ready in a moment.";
/// What the preview says until the first sheet is there.
pub const PACKING_NOTE: &str = "Packing the ticked designs...";
/// The quiet line of the foot while the cut is planned.
pub const PLANNING: &str = "Planning the cut...";
pub const PLANNING_CARD: &str = "FlatCraft works out in which order it cuts the pieces. You can cut the sheet already.\nIf the plan has something to watch out for, it shows here when it is ready.";
/// The body of the mirror question, under the question itself.
pub const ANSWER_NOTE: &str = "Your answer goes into all ticked designs.";
/// The note when the answer changed what fits.
pub const MIRROR_CHANGED: &str = "With this mirror not the same pieces fit, so nothing was sent. Look at the sheet and press Cut together again.";
/// The note when other ticks, another distance or the switch are set than for
/// the sheet shown.
pub const EARLIER_CHANGED: &str = "What is set for earlier cuts changed, so nothing was sent. Look at the sheet and press Cut together again.";
/// The same for a click that saves the sheet.
pub const EARLIER_CHANGED_FILE: &str =
    "What is set for earlier cuts changed, so nothing was saved. Look at the sheet and try again.";

/// The notes that ask the person to look at the sheet and to click again.
const CHANGED_NOTES: [&str; 3] = [MIRROR_CHANGED, EARLIER_CHANGED, EARLIER_CHANGED_FILE];

/// Why a sheet was not cut or saved. Nothing went wrong when only what is set
/// changed.
pub(crate) fn not_done(e: &CommandError) -> Toast {
    let text = person_text(e);
    match CHANGED_NOTES.contains(&text.as_str()) {
        true => Toast::warning(text),
        false => Toast::error(text),
    }
}
/// Nothing fits, and it would without the earlier cuts.
pub const NO_ROOM_NEXT: &str = "There is no room next to the earlier cuts. Try a smaller distance, or put a new sheet on the mat and press New sheet.";
/// The same with several sheets, when it is not known which one is in the way.
pub const NO_ROOM_EACH: &str = "There is no room next to the earlier cuts. Try a smaller distance, or put in new sheets. Each sheet has its own New sheet: pick it above first.";

/// The same with several sheets, when only `sheet` has earlier cuts. Short:
/// the foot shows four lines, and the last words say what to press.
pub fn no_room_on(sheet: &str) -> String {
    format!(
        "There is no room next to the earlier cuts on {sheet}. Try a smaller distance, or put in a new sheet, pick it above and press New sheet."
    )
}

pub const IN_LAYOUT: &str = "The sheet is a new project now. The cut list stays as it is.";
const CRASHED: &str = "Something went wrong in FlatCraft while it packed these designs. Untick one of them, or put it on the cut list again.";

/// A crash while the cut of the packed sheet is planned.
pub const PLAN_CRASHED: &str = "Something went wrong in FlatCraft while it planned this cut. Untick one of the designs, or put it on the cut list again.";

/// The line of the foot when the cut cannot be planned for the preview,
/// because of `e`. The job of a click is planned on its own.
pub fn no_plan_text(e: &dyn std::fmt::Display) -> String {
    format!(
        "FlatCraft can't show the plan of this cut right now: {e}. You can cut the sheet all the same."
    )
}

/// The card of [`CUT`] for the machine it goes to.
pub fn cut_card(machine: &str) -> String {
    let machine = crate::ui::groups::kept(machine);
    format!(
        "Makes one job of the ticked designs for {machine}. The start check comes first, so nothing moves yet.\nThe ticks go away, and what does not fit stays ticked for the next sheet."
    )
}

fn many(n: usize, one: &str) -> String {
    match n {
        1 => format!("1 {one}"),
        n => format!("{n} {one}s"),
    }
}

/// "3 designs, 8 pieces".
pub fn sum_text(designs: usize, pieces: u32) -> String {
    let pieces = many(pieces as usize, "piece");
    format!("{}, {pieces}", many(designs, "design"))
}

/// "265 x 79 mm of the roll".
pub fn size_text((w, h): (f64, f64), roll: bool) -> String {
    let of = if roll { "roll" } else { "mat" };
    format!("{} x {} mm of the {of}", w.round(), h.round())
}

/// "6 of 8 pieces fit. 2 stay on the list for the next mat."
pub fn fit_text(fit: u32, of: u32, left: u32, roll: bool) -> String {
    let next = match roll {
        true => "the next piece of vinyl",
        false => "the next mat",
    };
    let fits = if fit == 1 { "fits" } else { "fit" };
    let first = format!("{fit} of {of} pieces {fits}.");
    match left {
        0 => first,
        1 => format!("{first} 1 stays on the list for {next}."),
        n => format!("{first} {n} stay on the list for {next}."),
    }
}

/// The note when the ticks of the job `name` are back: what happened to it,
/// and a warning when something of it may be cut already.
pub fn back_note(name: &str, job: Option<&JobView>) -> String {
    let what = match job.map(|j| &j.state) {
        Some(JobState::Failed(why)) => failed_text(name, job, why),
        Some(JobState::Cancelled) | None => format!("{name} was cancelled."),
        Some(_) => format!("{name} was stopped."),
    };
    let look = match job.is_some_and(went_out) {
        true => " Look at what is cut already before you cut them once more.",
        false => "",
    };
    format!("{what} Its designs are ticked again.{look}")
}

/// How long FlatCraft is still there when a job ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Until {
    Later,
    /// It quits: nobody reads a note any more, so the next start says what
    /// may be cut.
    Quits,
    /// This is the last moment: a job that is not over counts as not done.
    Gone,
}

/// Something of the job may be cut.
fn went_out(job: &JobView) -> bool {
    // One that runs has a step that does, or is just about to.
    let runs = matches!(
        job.state,
        JobState::Running { .. } | JobState::Paused { .. }
    );
    runs || matches!(job.state, JobState::Stopped | JobState::CancelledAtPlotter)
        || job
            .steps
            .iter()
            .any(|(_, step)| *step != StepState::Pending)
}

/// That the job `name` failed, and `why`, as a sentence.
fn failed_text(name: &str, job: Option<&JobView>, why: &str) -> String {
    let machine = job.map_or("your machine", |j| j.machine_name.as_str());
    let text = failed_notice(name, machine, why);
    match text.ends_with(['.', '!', '?']) {
        true => text,
        false => format!("{text}."),
    }
}

// ---------------------------------------------------------------- state

/// What the preview shows instead of a job.
pub(super) struct SheetView<'a> {
    /// The sheet, or what stands there without one.
    pub shown: Result<&'a Made, &'a str>,
    /// Its cut, once it is planned.
    pub look: Option<&'a Look>,
    /// The earlier cuts it goes around.
    pub earlier: Option<&'a Drawn>,
    /// The mat with only those cuts, when nothing fits next to them.
    pub mat: Option<&'a (Place, Media)>,
    /// A newer one is on its way.
    pub old: bool,
}

/// What a click does with the sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Go {
    Cut,
    Save,
}

/// What the person asked for in the foot, done after drawing.
#[derive(Debug, Clone, PartialEq)]
enum Ask {
    Go(Go),
    Layout,
    Gap(f64),
    Turn(bool),
    Earlier(cuts::Ask),
}

/// Pieces by row.
type Counts = Vec<(Row, u32)>;

/// A click that waits for the sheet with the answer to the mirror question.
struct After {
    go: Go,
    /// The ticked rows and what was on the sheet at the click.
    wanted: Counts,
    placed: Counts,
}

/// The sheet that is being saved as a file.
struct Saving {
    /// [`FileSave::saved`](crate::ui::save_file::FileSave::saved) at the click.
    before: u64,
    wanted: Counts,
    placed: Counts,
    left: Counts,
}

/// The planning that runs.
struct Looking {
    /// The sheet it is for.
    number: u64,
    stop: Arc<AtomicBool>,
    rx: Receiver<Option<Look>>,
}

impl Looking {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// The ticked designs as one sheet.
#[derive(Default)]
pub struct Together {
    pub packer: Packer,
    /// Gives the plannings their threads.
    pub planner: Packer,
    /// The gap and the turning as the preferences have them now, once read.
    settings: Option<(f64, bool)>,
    /// What the person set here and FlatCraft could not write: it counts
    /// until it is written.
    unsaved: (Option<f64>, Option<bool>),
    /// The number of the newest request.
    asked: u64,
    /// What it is for, while something is ticked.
    key: Option<Key>,
    basis: Option<Basis>,
    packing: Vec<(u64, Receiver<Packed>)>,
    shown: Option<Arc<Packed>>,
    looking: Option<Looking>,
    /// The planned cut of the sheet with this number.
    look: Option<(u64, Look)>,
    /// When the newest request was made.
    changed: Option<Instant>,
    /// Older answers than this are for ticks that are gone.
    floor: u64,
    /// Why the ticked rows cannot be packed at all.
    blocked: Option<String>,
    /// The preview shows the sheet and not the picked job.
    pub(super) view: bool,
    designs: Designs,
    question: Option<Go>,
    after: Option<After>,
    /// The jobs made here that are not over.
    pub(super) jobs: Vec<(JobId, String)>,
    saving: Option<Saving>,
    asks: Vec<Ask>,
    /// "Place next to earlier cuts" for the ticked designs.
    earlier: Option<EarlierBox>,
    /// Which of several sheets it is about.
    about: Option<SheetKey>,
    /// How high the foot was drawn last.
    height: f32,
}

/// Packings that run at once: the newest and one that is out of date.
const AT_ONCE: usize = 2;

/// How long nothing changes before the cut of the sheet is planned.
pub const PAUSE: Duration = Duration::from_millis(500);

impl Together {
    /// A sheet is being packed, or its cut is being planned.
    pub fn busy(&self) -> bool {
        !self.packing.is_empty() || self.looking.as_ref().is_some_and(|l| !l.stopped())
    }

    /// How many sheets were asked for.
    pub fn requests(&self) -> u64 {
        self.asked
    }

    /// The job `id` was made here and is not over: its end is told here, with
    /// the ticks.
    pub fn made_here(&self, id: JobId) -> bool {
        self.jobs.iter().any(|(job, _)| *job == id)
    }

    /// Reads the gap and the turning. Another window may have changed them.
    fn read_settings(&mut self, s: &Session) {
        let gap_mm = self.unsaved.0.unwrap_or_else(|| s.prefs.cut_list_gap());
        let turn = self.unsaved.1.unwrap_or(s.prefs.cut_list_turn);
        self.settings = Some((gap_mm, turn));
    }

    /// The person changed the distance between objects in Settings: it counts
    /// here in place of a gap that could not be stored.
    pub fn follow_distance(&mut self) {
        self.unsaved.0 = None;
    }

    /// The question how to mirror is open.
    pub fn asking(&self) -> bool {
        self.question.is_some()
    }

    /// The sheet shown is the one of what is ticked now.
    fn fresh(&self) -> bool {
        self.key.is_some() && self.shown.as_ref().is_some_and(|p| p.number == self.asked)
    }

    fn made(&self) -> Option<&Made> {
        self.shown.as_ref()?.made.as_ref().ok()
    }

    /// The planned cut of the sheet that is shown.
    fn look(&self) -> Option<&Look> {
        let number = self.shown.as_ref()?.number;
        let look = self.look.as_ref();
        look.filter(|(n, _)| *n == number).map(|(_, look)| look)
    }

    /// The sheet of what is ticked now is there, and the plan of its cut is
    /// still to come.
    fn planning(&self) -> bool {
        let sheet = self.made().is_some_and(|m| m.draft.is_ok());
        self.fresh() && self.blocked.is_none() && sheet && self.look().is_none()
    }

    /// Nobody waits for the planning that runs any more.
    fn stop_looking(&self) {
        if let Some(looking) = &self.looking {
            looking.stop.store(true, Ordering::Relaxed);
        }
    }

    /// Why the ticked designs make no sheet.
    fn error(&self) -> Option<&str> {
        let wrong = || self.shown.as_ref()?.made.as_ref().err();
        self.blocked.as_deref().or_else(|| Some(wrong()?.as_str()))
    }

    /// What the preview shows instead of a job; `None` while it shows a job.
    pub(super) fn preview(&self) -> Option<SheetView<'_>> {
        if !self.view || (self.key.is_none() && self.blocked.is_none()) {
            return None;
        }
        let shown = match (self.error(), self.made()) {
            (Some(why), _) => Err(why),
            (None, Some(made)) => Ok(made),
            (None, None) => Err(PACKING_NOTE),
        };
        Some(SheetView {
            shown,
            look: self.look(),
            earlier: (self.shown.as_ref()).and_then(|p| p.earlier.as_ref()?.drawn.as_ref()),
            mat: self.no_room_next().then(|| self.first_mat()).flatten(),
            old: !self.fresh(),
        })
    }

    /// The person ticked something or looks at a job: the preview shows the
    /// sheet, or that job.
    pub(super) fn look_at_sheet(&mut self, sheet: bool) {
        self.view = sheet;
    }

    /// Takes what the threads made.
    fn take(&mut self) {
        let mut got = Vec::new();
        self.packing.retain(|(number, rx)| match rx.try_recv() {
            Err(TryRecvError::Empty) => true,
            Ok(packed) => {
                got.push(packed);
                false
            }
            Err(TryRecvError::Disconnected) => {
                got.push(Packed {
                    number: *number,
                    wants: Vec::new(),
                    earlier: None,
                    made: Err(CRASHED.into()),
                });
                false
            }
        });
        for packed in got {
            let last = self.shown.as_ref().map_or(self.floor, |p| p.number);
            if packed.number > last {
                self.shown = Some(Arc::new(packed));
            }
        }
        self.take_look();
    }

    fn take_look(&mut self) {
        let Some(looking) = &self.looking else {
            return;
        };
        let look = match looking.rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(look) => look,
            Err(TryRecvError::Disconnected) => Some(Look::refused(PLAN_CRASHED.into())),
        };
        if let Some(look) = look.filter(|_| !looking.stopped()) {
            self.look = Some((looking.number, look));
        }
        self.looking = None;
    }

    /// Nothing is ticked.
    fn clear(&mut self) {
        self.stop_looking();
        self.look = None;
        self.key = None;
        self.basis = None;
        self.shown = None;
        self.blocked = None;
        self.after = None;
        self.view = false;
        self.floor = self.asked;
        let mut designs = self.designs.lock().unwrap_or_else(PoisonError::into_inner);
        designs.clear();
    }

    /// Lets go of the designs that are not ticked any more.
    fn keep_designs(&self, wants: &[Want]) {
        let mut designs = self.designs.lock().unwrap_or_else(PoisonError::into_inner);
        designs.retain(|row, _| wants.iter().any(|w| w.row == *row));
    }

    /// How many designs are held in memory; for tests.
    #[doc(hidden)]
    pub fn designs_held(&self) -> usize {
        let designs = self.designs.lock();
        designs.unwrap_or_else(PoisonError::into_inner).len()
    }

    /// Asks for the sheet of `self.key` again.
    fn ask(&mut self, now: Instant) {
        self.stop_looking();
        self.changed = Some(now);
        self.asked += 1;
        self.basis = None;
    }

    /// Starts the newest request, if it does not run yet.
    fn start(&mut self, s: &Session, ctx: &egui::Context) -> Option<Box<dyn FnOnce() + Send>> {
        let key = self.key.clone()?;
        let mine = self.packing.iter().any(|(n, _)| *n == self.asked);
        if self.fresh() || mine || self.packing.len() >= AT_ONCE {
            return None;
        }
        let (number, apart, dir) = (self.asked, fits::apart(s), s.config_dir.clone());
        let (known, ctx) = (Arc::clone(&self.designs), ctx.clone());
        let (tx, rx) = mpsc::channel();
        self.packing.push((number, rx));
        Some(Box::new(move || {
            let mut earlier = None;
            let made = catch_unwind(AssertUnwindSafe(|| {
                pack(&apart, &dir, &key, &known, &mut earlier)
            }));
            let _ = tx.send(Packed {
                number,
                wants: key.wants,
                earlier,
                made: made.unwrap_or_else(|_| Err(CRASHED.into())),
            });
            ctx.request_repaint();
        }))
    }
}

impl Together {
    /// Starts to plan the cut of the sheet that is shown, once nothing changed
    /// for [`PAUSE`] and no other planning runs.
    fn start_look(
        &mut self,
        s: &Session,
        ctx: &egui::Context,
        now: Instant,
    ) -> Option<Box<dyn FnOnce() + Send>> {
        if !self.planning() || self.looking.is_some() {
            return None;
        }
        let packed = Arc::clone(self.shown.as_ref()?);
        let wait = (self.changed? + PAUSE).saturating_duration_since(now);
        if !wait.is_zero() {
            ctx.request_repaint_after(wait);
            return None;
        }
        let (apart, ctx) = (fits::apart(s), ctx.clone());
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        self.looking = Some(Looking {
            number: packed.number,
            stop: Arc::clone(&stop),
            rx,
        });
        Some(Box::new(move || {
            let look = catch_unwind(AssertUnwindSafe(|| {
                plan(&apart, &packed.made.as_ref().ok()?.sheet, &stop)
            }));
            let _ = tx.send(look.unwrap_or_else(|_| Some(Look::refused(PLAN_CRASHED.into()))));
            ctx.request_repaint();
        }))
    }
}

/// What is ticked, as it is to be packed.
enum Ticked {
    Nothing,
    /// The disk is still asked about one of them.
    Looking,
    /// One of them cannot be cut with the others.
    Unfit(String),
    All(Vec<Want>),
}

fn ticked(st: &JobsState) -> Ticked {
    let cut = &st.cut;
    let mut wants = Vec::new();
    for row in cut.ticks.ticked() {
        let (name, entry) = match row {
            Row::Entry(id) => match cut.entries().iter().find(|e| e.id == *id) {
                Some(e) => (cut.name_of(e), e),
                None => return Ticked::Looking,
            },
            Row::Recent(id) => match st.kept.designs.get(id) {
                Some(Ok(e)) => (e.name.as_str(), &**e),
                Some(Err(why)) => return Ticked::Unfit(why.text().to_string()),
                None => return Ticked::Looking,
            },
        };
        if let Some(why) = cut.why_not(row) {
            return Ticked::Unfit(format!("{name}: {}", why.text()));
        }
        wants.push(Want {
            row: row.clone(),
            name: name.to_string(),
            count: cut.ticks.wanted(row),
            entry: entry.clone(),
        });
    }
    match wants.is_empty() {
        true => Ticked::Nothing,
        false => Ticked::All(wants),
    }
}

fn counts(wants: &[Want]) -> Counts {
    wants.iter().map(|w| (w.row.clone(), w.count)).collect()
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Follows the ticks, takes the packed sheets and gives the threads the
    /// newest request, and gives the ticks of a job back that is not done.
    /// Every frame after [`FlatCraftApp::pump_cut_list`], never while holding
    /// the session lock.
    pub(crate) fn pump_together(&mut self, ctx: &egui::Context) {
        // "Quit anyway" stops the jobs, and the window goes right after that.
        let quits = self.ui.closing || self.ui.quit_after_stop.is_some();
        self.end_joined_jobs(if quits { Until::Quits } else { Until::Later });
        // The quit was called off: the note about those jobs was seen.
        if !quits && self.ui.jobs.cut.ticks.told() {
            self.ui.jobs.cut.numbers_changed();
        }
        self.end_saved_sheet();
        self.earlier_again(ctx);
        self.follow_ticks(ctx);
        self.follow_earlier(ctx);
        self.go_on_after_answer(ctx);
    }

    /// Brings the request up to what is ticked at this moment.
    fn follow_ticks(&mut self, ctx: &egui::Context) {
        let shown = self.ui.workspace == Workspace::Jobs;
        let clock = (self.clock)();
        self.ui.jobs.together.take();
        let now = ticked(&self.ui.jobs);
        let tg = &mut self.ui.jobs.together;
        if shown {
            tg.read_settings(&lock(&self.session));
        }
        let wants = match now {
            Ticked::Nothing => return tg.clear(),
            Ticked::Looking => {
                tg.stop_looking();
                tg.key = None;
                tg.blocked = None;
                return;
            }
            Ticked::Unfit(why) => {
                tg.stop_looking();
                tg.key = None;
                tg.after = None;
                tg.blocked = Some(why);
                return;
            }
            Ticked::All(wants) => wants,
        };
        tg.keep_designs(&wants);
        tg.blocked = None;
        if !shown {
            // Nobody waits for the plan. It is made again in Jobs.
            tg.stop_looking();
            return;
        }
        let Some((gap_mm, turn)) = tg.settings else {
            return;
        };
        let s = lock(&self.session);
        let key = Key {
            wants,
            gap_mm,
            turn,
        };
        let same = tg.key.as_ref() == Some(&key) && tg.basis.as_ref().is_some_and(|b| b.holds(&s));
        if !same {
            tg.ask(clock);
            tg.key = Some(key);
            tg.basis = Some(Basis::of(&s));
        }
        let work = tg.start(&s, ctx);
        let look = tg.start_look(&s, ctx, clock);
        drop(s);
        if let Some(work) = work
            && let Err(e) = (tg.packer.0)(work)
        {
            tg.packing.pop();
            tg.shown = Some(Arc::new(Packed {
                number: tg.asked,
                wants: Vec::new(),
                earlier: None,
                made: Err(format!(
                    "FlatCraft can't pack these designs right now: {e}."
                )),
            }));
        }
        if let Some(look) = look
            && let Err(e) = (tg.planner.0)(look)
        {
            tg.looking = None;
            tg.look = Some((tg.asked, Look::skipped(no_plan_text(&e))));
        }
    }

    /// The jobs made here that are over: what was not cut is ticked again.
    pub(super) fn end_joined_jobs(&mut self, until: Until) {
        let (closing, gone) = (until != Until::Later, until == Until::Gone);
        if self.ui.jobs.together.jobs.is_empty() {
            return;
        }
        let runner = Arc::clone(&lock(&self.session).jobs);
        let mut notes = Vec::new();
        let st = &mut self.ui.jobs;
        // A job that needs the person keeps the preview.
        let free = st.picked_row().is_none_or(|r| r.live.is_none());
        let (cut, tg) = (&mut st.cut, &mut st.together);
        tg.jobs.retain(|(id, name)| {
            let job = runner.get(*id);
            let state = job.as_ref().map(|j| &j.state);
            if state.is_some_and(JobState::is_active) && !gone {
                return true;
            }
            let failed = match state {
                Some(JobState::Failed(why)) => Some(failed_text(name, job.as_ref(), why)),
                _ => None,
            };
            let done = state == Some(&JobState::Done);
            let back = match closing && !done && job.as_ref().is_some_and(went_out) {
                true => cut.ticks.ended_untold(*id),
                false => cut.ticks.ended(*id, done),
            };
            if back {
                let note = back_note(name, job.as_ref());
                notes.push(match failed {
                    Some(_) => Toast::error(note),
                    None => Toast::warning(note),
                });
                tg.view |= free;
            } else if let Some(text) = failed {
                notes.push(Toast::error(text));
            }
            if state != Some(&JobState::Done) {
                // The note says it.
                self.sends.forget(*id);
            }
            cut.numbers_changed();
            false
        });
        for note in notes {
            self.toast(note);
        }
    }

    /// The sheet is saved as a file: it counts like a cut. A row that was
    /// changed meanwhile stays as the person has it.
    pub(super) fn end_saved_sheet(&mut self) {
        if self.file_save.busy() {
            return;
        }
        let Some(saving) = self.ui.jobs.together.saving.take() else {
            return;
        };
        if self.file_save.saved == saving.before {
            return;
        }
        let cut = &mut self.ui.jobs.cut;
        let same = |row: &Row| {
            let was = saving.wanted.iter().find(|(r, _)| r == row);
            was.is_some_and(|(_, n)| *n == cut.ticks.wanted(row))
        };
        let kept = |all: &Counts| all.iter().filter(|(r, _)| same(r)).cloned().collect();
        let (placed, left): (Counts, Counts) = (kept(&saving.placed), kept(&saving.left));
        cut.ticks.saved(&placed, &left);
        cut.numbers_changed();
    }

    /// Does what the person asked for in the foot, after the frame's
    /// drawing.
    pub(super) fn together_asks(&mut self, ctx: &egui::Context) {
        for ask in std::mem::take(&mut self.ui.jobs.together.asks) {
            let tg = &mut self.ui.jobs.together;
            match ask {
                Ask::Gap(gap_mm) => {
                    tg.view = true;
                    let kept = self.keep_setting(|p| p.cut_list_gap_mm = Some(gap_mm));
                    self.ui.jobs.together.unsaved.0 = (!kept).then_some(gap_mm);
                }
                Ask::Turn(on) => {
                    tg.view = true;
                    let kept = self.keep_setting(|p| p.cut_list_turn = on);
                    self.ui.jobs.together.unsaved.1 = (!kept).then_some(on);
                }
                Ask::Earlier(ask) => {
                    // The box tells that itself: the person did nothing.
                    tg.view |= !matches!(ask, crate::ui::earlier::Ask::Told(_));
                    self.ask_earlier(ctx, ask);
                }
                Ask::Go(go) => self.together_click(ctx, go),
                Ask::Layout => self.sheet_in_layout(ctx),
            }
            ctx.request_repaint();
        }
        // Drawn right after this.
        if self.ui.jobs.together.settings.is_some() {
            let s = lock(&self.session);
            self.ui.jobs.together.read_settings(&s);
        }
    }

    /// Writes a setting of the foot; false when that failed.
    fn keep_setting(
        &mut self,
        change: impl FnOnce(&mut flatcraft_engine::prefs::Preferences),
    ) -> bool {
        let kept = lock(&self.session).update_prefs(change);
        if let Err(e) = &kept {
            self.toast(Toast::warning(format!(
                "FlatCraft could not remember this setting: {e}"
            )));
        }
        kept.is_ok()
    }

    /// Why nothing can be done with the sheet now.
    fn together_why(st: &JobsState) -> Option<String> {
        let tg = &st.together;
        if let Some(why) = tg.error() {
            return Some(why.to_string());
        }
        if !tg.fresh() || tg.after.is_some() {
            return Some(PACKING.into());
        }
        let made = tg.made()?;
        if made.sheet.placed.is_empty() {
            return Some(NOTHING_FITS.into());
        }
        None
    }

    /// Why the sheet cannot be cut, or saved, now.
    fn go_why(st: &JobsState, go: Go) -> Option<String> {
        if let Some(why) = Self::together_why(st) {
            return Some(why);
        }
        let profile = match &st.together.made()?.draft {
            Err(why) => return Some(why.clone()),
            Ok(draft) => &draft.profile,
        };
        // What only the planning finds, once it did.
        if let Some(look) = st.together.look().filter(|look| !look.skipped)
            && let Err(why) = &look.job
        {
            return Some(why.clone());
        }
        if st.file_busy {
            return Some(SAVING_FILE.into());
        }
        match go {
            Go::Cut => st.rest_until.map(|_| JUST_RUN.into()),
            Go::Save => save_file::can_save(profile).err().map(Into::into),
        }
    }

    /// A click on "Cut together" or its "Save as file...".
    fn together_click(&mut self, ctx: &egui::Context, go: Go) {
        // What was typed or ticked in this very frame counts.
        self.follow_ticks(ctx);
        if Self::go_why(&self.ui.jobs, go).is_some() || self.file_save.busy() {
            return;
        }
        let tg = &mut self.ui.jobs.together;
        if tg.made().is_some_and(|m| !m.asks.is_empty()) {
            tg.question = Some(go);
            return;
        }
        // They ask for this click.
        self.ui
            .toasts
            .retain(|t| !CHANGED_NOTES.contains(&&*t.text));
        match go {
            Go::Cut => self.cut_sheet(ctx),
            Go::Save => self.save_sheet(ctx),
        }
    }

    /// The designs on the sheet `made` with their names.
    fn on_sheet(packed: &Packed, made: &Made) -> Vec<CutDesign> {
        let name = |row: &Row| {
            let want = packed.wants.iter().find(|w| w.row == *row);
            want.map(|w| w.name.clone()).unwrap_or_default()
        };
        let designs = made.sheet.placed.iter().map(|(row, count)| CutDesign {
            entry: match row {
                Row::Entry(id) => Some(id.0.clone()),
                Row::Recent(_) => None,
            },
            name: name(row),
            count: *count,
        });
        designs.collect()
    }

    /// Queues the sheet that is shown and takes its ticks.
    fn cut_sheet(&mut self, ctx: &egui::Context) {
        let Some(packed) = self.ui.jobs.together.shown.clone() else {
            return;
        };
        let Ok(made) = &packed.made else {
            return;
        };
        let designs = Self::on_sheet(&packed, made);
        let name = send::job_name(&designs);
        let id = send::queue(
            &self.session,
            &made.sheet,
            designs,
            &made.machine,
            Origin::User,
            as_packed(&packed, EARLIER_CHANGED),
        );
        let id = match id {
            Ok(id) => id,
            Err(e) => {
                // Something changed that the sheet was packed with.
                let now = (self.clock)();
                self.ui.jobs.together.ask(now);
                self.toast(not_done(&e));
                return;
            }
        };
        let st = &mut self.ui.jobs;
        st.cut.ticks.sent(id, &made.sheet.placed, &made.sheet.left);
        st.cut.numbers_changed();
        st.together.jobs.push((id, name));
        self.sends.watch(Pending {
            id,
            doc_id: None,
            material: None,
            only: false,
        });
        self.ui.jobs.rest_until = Some((self.clock)() + SEND_REST);
        ctx.request_repaint_after(SEND_REST);
        self.pick_job(id);
        self.ui.jobs.built = None;
    }

    /// Plans the sheet that is shown as a file, for the dialog.
    fn save_sheet(&mut self, ctx: &egui::Context) {
        let Some(packed) = self.ui.jobs.together.shown.clone() else {
            return;
        };
        let Ok(made) = &packed.made else {
            return;
        };
        self.ui.jobs.together.saving = Some(Saving {
            before: self.file_save.saved,
            wanted: counts(&packed.wants),
            placed: made.sheet.placed.clone(),
            left: made.sheet.left.clone(),
        });
        let (session, of) = (Arc::clone(&self.session), Arc::clone(&packed));
        let still = as_packed(&packed, EARLIER_CHANGED_FILE);
        self.plan_file(ctx, Some(Box::new(still)), move || {
            let internal = || CommandError::Failed(CRASHED.into());
            let made = of.made.as_ref().map_err(|_| internal())?;
            let designs = Self::on_sheet(&of, made);
            let machine = &made.machine;
            let job = send::freeze_for_file(&session, &made.sheet, designs, machine, Origin::User)?;
            let last: Option<PathBuf> = lock(&session)
                .machines
                .get(machine)
                .and_then(|m| m.job_files.clone());
            Ok((job, last))
        });
    }

    /// "Edit in Layout": the sheet that is shown as a new project.
    fn sheet_in_layout(&mut self, ctx: &egui::Context) {
        self.follow_ticks(ctx);
        if Self::together_why(&self.ui.jobs).is_some() {
            return;
        }
        let Some(made) = self.ui.jobs.together.made() else {
            return;
        };
        let (layout, machine) = (made.layout.clone(), made.machine.clone());
        {
            let mut s = lock(&self.session);
            let id = send::open_in_layout(&mut s, layout);
            s.pick_machine(id, Some(machine));
        }
        self.ui.cut.pending_selected = None;
        self.ui.workspace = Workspace::Layout;
        self.toast(Toast::info(IN_LAYOUT));
    }

    /// The question how to mirror the ticked designs, with the answers of
    /// Prepare's card. The answer goes into all of them.
    pub(crate) fn mirror_question(&mut self, ctx: &egui::Context) {
        let Some(go) = self.ui.jobs.together.question else {
            return;
        };
        // An agent took the design off the list, or somebody answered.
        let (asks, exports) = match self.ui.jobs.together.made() {
            Some(made) => {
                let draft = made.draft.as_ref();
                (
                    !made.asks.is_empty(),
                    draft.is_ok_and(|d| cut::exports(&d.profile)),
                )
            }
            None => (false, false),
        };
        if !asks {
            self.ui.jobs.together.question = None;
            return;
        }
        let t = self.tokens;
        let mut dialog = Dialog::new("cut-together-mirror", Kind::Info, cut::MIRROR_TITLE)
            .body(mirror::QUESTION)
            .body(ANSWER_NOTE);
        if exports {
            dialog = dialog.body(cut::MIRROR_EXPORT_NOTE);
        }
        let mut picked = None;
        let answer = dialog.show(ctx, &t, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (mirror, label, what) in cut::mirror_choices() {
                    let r = ui.button(label);
                    card(&r, label, what, None, false);
                    if r.clicked() {
                        picked = Some(mirror);
                    }
                }
            });
        });
        if let Some(mirror) = picked {
            self.answer_mirror(ctx, go, mirror);
        } else if answer == Some(Answer::Cancel) {
            self.ui.jobs.together.question = None;
        }
    }

    /// Puts `mirror` into every ticked design without an answer, and goes on
    /// with the click once the sheet is packed with it.
    fn answer_mirror(&mut self, ctx: &egui::Context, go: Go, mirror: Mirror) {
        let st = &mut self.ui.jobs;
        st.together.question = None;
        let Some(packed) = st.together.shown.clone() else {
            return;
        };
        let Ok(made) = &packed.made else {
            return;
        };
        let (mut listed, mut recent) = (Vec::new(), Vec::new());
        for row in &made.asks {
            match row {
                Row::Entry(id) => listed.push(id.clone()),
                Row::Recent(id) => recent.push(id.clone()),
            }
        }
        st.cut.answer_mirror(listed, mirror);
        st.kept.answer_mirror(recent, mirror);
        st.together.after = Some(After {
            go,
            wanted: counts(&packed.wants),
            placed: made.sheet.placed.clone(),
        });
        ctx.request_repaint();
    }

    /// The sheet with the answer is there: the click goes on, when it is
    /// still for the same pieces.
    fn go_on_after_answer(&mut self, ctx: &egui::Context) {
        let tg = &mut self.ui.jobs.together;
        let Some(after) = &tg.after else {
            return;
        };
        let now = tg.key.as_ref().map(|k| counts(&k.wants));
        if now.is_some_and(|now| now != after.wanted) {
            tg.after = None;
            return;
        }
        if !tg.fresh() {
            return;
        }
        let same = (tg.made()).is_some_and(|m| m.sheet.placed == after.placed && m.asks.is_empty());
        let Some(After { go, .. }) = tg.after.take() else {
            return;
        };
        if same {
            self.together_click(ctx, go);
        } else if self.ui.jobs.together.error().is_none() {
            self.toast(Toast::warning(MIRROR_CHANGED));
        }
    }
}
