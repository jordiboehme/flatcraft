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
//! A click makes the job and takes the ticks at once
//! ([`Ticks::sent`](flatcraft_engine::cut_list::ticks::Ticks::sent)). When the job
//! is cancelled or fails, also while it is still planned, the ticks come back
//! with a note.

use std::collections::HashMap;
use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex, PoisonError};

use egui::{RichText, Ui, vec2};
use flatcraft_core::document::{Document, Mirror};
use flatcraft_core::numexpr::Field;
use flatcraft_engine::CommandError;
use flatcraft_engine::cut_list::fits::{self, Basis};
use flatcraft_engine::cut_list::send::{self, NOTHING_FITS};
use flatcraft_engine::cut_list::sheet::{self, GAP_MM, Options, Pick as Piece, Sheet};
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::cut_list::{CutDesign, Entry, store};
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::jobs::{FrozenJob, JobId, stored};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::mirror;
use flatcraft_engine::save_file;
use flatcraft_engine::session::{Origin, Session};

use super::again::JUST_RUN;
use super::cut_list::Job;
use super::panel::child;
use super::{FlatCraftApp, JobsState, preview};
use crate::ui::canvas::MaterialFill;
use crate::ui::cut::{self, SEND_REST};
use crate::ui::dialog::{Answer, Dialog, Kind};
use crate::ui::groups::{self, card};
use crate::ui::save_file::{CARD as SAVE_CARD, ITEM as SAVE_ITEM, SAVING_FILE, card_of};
use crate::ui::sends::Pending;
use crate::ui::settings::set_name;
use crate::ui::theme::{self, Tokens};
use crate::ui::toasts::Toast;
use crate::ui::{Workspace, calc, fonts, lock, metrics, person_text};

// ---------------------------------------------------------------- texts

/// The button that makes one job of the ticked designs.
pub const CUT: &str = "Cut together";
/// The chevron beside it.
pub const CUT_MENU: &str = "Cut together menu";
pub const CUT_MENU_CARD: &str = "More ways to use this sheet: as a file for a USB stick.";
pub const LAYOUT: &str = "Edit in Layout";
pub const LAYOUT_CARD: &str = "Opens this sheet as a new project in Layout, where you can move the pieces and send it yourself. It is not saved yet. The cut list stays as it is.";
pub const GAP: &str = "Gap";
pub const GAP_CARD: &str = "The smallest distance between two pieces, 0 to 100 mm. With One box per object FlatCraft keeps more: each piece has its own weed box, a cut around it that helps you lift the waste, and two boxes need twice the box margin plus 5.1 mm.";
pub const TURN: &str = "May turn the pieces";
pub const TURN_CARD: &str = "Turns a piece by 90 degrees when that saves room. Switch it off for material with a direction, like felt or a film with a pattern. A piece that would not be cut the same after a turn stays as it is: with the mirror Each group in place when its parts are not one group, and when only some of its steps are mirrored.";
/// The card of the numbers at the top of the foot.
pub const SUM_CARD: &str = "What you ticked, and the size of what is cut when all of it lies on one sheet. Click here to see the sheet again after you looked at a job.";
/// The name of that click.
pub const SHOW_SHEET: &str = "Show the packed sheet";
/// Why the buttons are dimmed while the sheet is packed.
pub const PACKING: &str = "FlatCraft is packing the ticked designs. This is ready in a moment.";
/// What the preview says until the first sheet is there.
pub const PACKING_NOTE: &str = "Packing the ticked designs...";
/// The body of the mirror question, under the question itself.
pub const ANSWER_NOTE: &str = "Your answer goes into all ticked designs.";
/// The note when the answer changed what fits.
pub const MIRROR_CHANGED: &str = "With this mirror not the same pieces fit, so nothing was sent. Look at the sheet and press Cut together again.";
pub const IN_LAYOUT: &str = "The sheet is a new project now. The cut list stays as it is.";
const CRASHED: &str = "Something went wrong in FlatCraft while it packed these designs. Untick one of them, or put it on the cut list again.";

/// The card of [`CUT`] for the machine it goes to.
pub fn cut_card(machine: &str) -> String {
    format!(
        "Makes one job of the ticked designs for {machine}. The start check comes first, so nothing moves yet. The ticks go away, and what does not fit stays ticked for the next sheet."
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

/// The note when the ticks of the job `name` are back.
pub fn back_note(name: &str, state: Option<&JobState>) -> String {
    let what = match state {
        Some(JobState::Failed(_)) => "failed",
        Some(JobState::Cancelled) | None => "was cancelled",
        Some(_) => {
            return format!(
                "{name} was stopped. Its designs are ticked again. Look at what is cut already before you cut them once more."
            );
        }
    };
    format!("{name} {what}. Its designs are ticked again.")
}

// ---------------------------------------------------------------- packing

/// Gives each packing its thread. Tests put their own in.
pub struct Packer(pub Arc<dyn Fn(Job) -> io::Result<()> + Send + Sync>);

impl Default for Packer {
    fn default() -> Self {
        Self(Arc::new(|job| {
            let name = "flatcraft-cut-together".to_string();
            std::thread::Builder::new().name(name).spawn(job).map(drop)
        }))
    }
}

/// One ticked row as it is to be packed.
#[derive(Debug, Clone)]
struct Want {
    row: Row,
    name: String,
    count: u32,
    entry: Entry,
}

/// What a sheet is packed from.
#[derive(Debug, Clone)]
struct Key {
    wants: Vec<Want>,
    gap_mm: f64,
    turn: bool,
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        let same = |a: &Want, b: &Want| {
            (&a.row, &a.name, a.count) == (&b.row, &b.name, b.count)
                && fits::same_facts(&a.entry, &b.entry)
        };
        (self.gap_mm, self.turn) == (other.gap_mm, other.turn)
            && self.wants.len() == other.wants.len()
            && self.wants.iter().zip(&other.wants).all(|(a, b)| same(a, b))
    }
}

/// What the preview shows instead of a job.
pub(super) struct SheetView<'a> {
    /// The sheet, or what stands there without one.
    pub shown: Result<&'a Made, &'a str>,
    /// A newer one is on its way.
    pub old: bool,
    /// Another one for every sheet.
    pub number: u64,
}

/// A sheet that was packed.
pub(super) struct Made {
    sheet: Sheet,
    /// For Edit in Layout.
    layout: Document,
    /// The job as it would be planned now, for the preview, with its fills,
    /// or why there is none.
    pub job: Result<Arc<FrozenJob>, String>,
    pub fills: Vec<Vec<MaterialFill>>,
    roll: bool,
    /// The rows nobody said yet of how to mirror them.
    asks: Vec<Row>,
    machine: MachineId,
    pub machine_name: String,
}

/// The answer to one request.
struct Packed {
    number: u64,
    wants: Vec<Want>,
    made: Result<Made, String>,
}

/// The designs of the ticked rows once they are read. They never change.
type Designs = Arc<Mutex<HashMap<Row, Arc<Document>>>>;

/// Packs `key` with the private session `s`.
fn pack(s: &Session, config_dir: &Path, key: &Key, known: &Designs) -> Result<Made, String> {
    let held = |row: &Row| {
        let known = known.lock().unwrap_or_else(PoisonError::into_inner);
        known.get(row).cloned()
    };
    let mut picks = Vec::new();
    for want in &key.wants {
        let design = match held(&want.row) {
            Some(design) => design,
            None => {
                let read = match &want.row {
                    Row::Entry(id) => store::design(config_dir, id).map_err(|e| e.to_string()),
                    Row::Recent(id) => {
                        stored::design(config_dir, id).map_err(|e| e.text().to_string())
                    }
                };
                let design = Arc::new(read.map_err(|why| format!("{}: {why}", want.name))?);
                let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
                known.insert(want.row.clone(), Arc::clone(&design));
                design
            }
        };
        let name = want.name.clone();
        picks.push(Piece {
            entry: Entry {
                name,
                ..want.entry.clone()
            },
            design,
            count: want.count,
            recent: matches!(want.row, Row::Recent(_)),
        });
    }
    let options = Options {
        gap_mm: key.gap_mm,
        may_turn: key.turn,
    };
    let sheet = sheet::join(s, &picks, options).map_err(|e| person_text(&e))?;
    let first = &key.wants[0].entry;
    let machine = first.machine.clone().unwrap_or(MachineId(String::new()));
    let machine_name = s.machines.get(&machine).map(|m| m.name.clone());
    let settings = &sheet.document.job;
    let roll = s.profiles.plotter(&settings.plotter_id).is_ok_and(|p| {
        let media = p.media.iter().find(|m| m.id == settings.media_id);
        media.is_some_and(|m| m.is_roll())
    });
    let job = send::look(s, &sheet).map(Arc::new);
    let job = job.map_err(|e| person_text(&e));
    Ok(Made {
        layout: sheet.clone().for_layout(),
        fills: job
            .as_ref()
            .map_or_else(|_| Vec::new(), |job| preview::fills_by_step(job)),
        job,
        roll,
        asks: (key.wants.iter())
            .filter(|w| fits::asks_mirror(s, &w.entry))
            .map(|w| w.row.clone())
            .collect(),
        machine_name: machine_name.unwrap_or_else(|| first.machine_name.clone()),
        machine,
        sheet,
    })
}

// ---------------------------------------------------------------- state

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

/// The ticked designs as one sheet.
#[derive(Default)]
pub struct Together {
    pub packer: Packer,
    /// The settings as the person has them, once read.
    settings: Option<(f64, bool)>,
    /// The number of the newest request.
    asked: u64,
    /// What it is for, while something is ticked.
    key: Option<Key>,
    basis: Option<Basis>,
    packing: Vec<(u64, Receiver<Packed>)>,
    shown: Option<Arc<Packed>>,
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
    jobs: Vec<(JobId, String)>,
    saving: Option<Saving>,
    asks: Vec<Ask>,
    /// How high the foot was drawn last.
    height: f32,
}

/// Packings that run at once: the newest and one that is out of date.
const AT_ONCE: usize = 2;

impl Together {
    /// A sheet is being packed.
    pub fn busy(&self) -> bool {
        !self.packing.is_empty()
    }

    /// How many sheets were asked for.
    pub fn requests(&self) -> u64 {
        self.asked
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
            old: !self.fresh(),
            number: self.shown.as_ref().map_or(0, |p| p.number),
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
    }

    /// Nothing is ticked.
    fn clear(&mut self) {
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

    /// Asks for the sheet of `self.key` again.
    fn ask(&mut self) {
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
            let made = catch_unwind(AssertUnwindSafe(|| pack(&apart, &dir, &key, &known)));
            let _ = tx.send(Packed {
                number,
                wants: key.wants,
                made: made.unwrap_or_else(|_| Err(CRASHED.into())),
            });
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
        self.end_joined_jobs();
        self.end_saved_sheet();
        self.follow_ticks(ctx);
        self.go_on_after_answer(ctx);
    }

    /// Brings the request up to what is ticked at this moment.
    fn follow_ticks(&mut self, ctx: &egui::Context) {
        let shown = self.ui.workspace == Workspace::Jobs;
        self.ui.jobs.together.take();
        let now = ticked(&self.ui.jobs);
        let tg = &mut self.ui.jobs.together;
        let wants = match now {
            Ticked::Nothing => return tg.clear(),
            Ticked::Looking => {
                tg.key = None;
                tg.blocked = None;
                return;
            }
            Ticked::Unfit(why) => {
                tg.key = None;
                tg.after = None;
                tg.blocked = Some(why);
                return;
            }
            Ticked::All(wants) => wants,
        };
        tg.blocked = None;
        if !shown {
            return;
        }
        let s = lock(&self.session);
        let (gap_mm, turn) =
            *(tg.settings).get_or_insert((s.prefs.cut_list_gap(), s.prefs.cut_list_turn));
        let key = Key {
            wants,
            gap_mm,
            turn,
        };
        let same = tg.key.as_ref() == Some(&key) && tg.basis.as_ref().is_some_and(|b| b.holds(&s));
        if !same {
            tg.ask();
            tg.key = Some(key);
            tg.basis = Some(Basis::of(&s));
        }
        let work = tg.start(&s, ctx);
        drop(s);
        if let Some(work) = work
            && let Err(e) = (tg.packer.0)(work)
        {
            tg.packing.pop();
            tg.shown = Some(Arc::new(Packed {
                number: tg.asked,
                wants: Vec::new(),
                made: Err(format!(
                    "FlatCraft can't pack these designs right now: {e}."
                )),
            }));
        }
    }

    /// The jobs made here that are over: what was not cut is ticked again.
    fn end_joined_jobs(&mut self) {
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
            let state = runner.get(*id).map(|j| j.state);
            if state.as_ref().is_some_and(JobState::is_active) {
                return true;
            }
            if cut.ticks.ended(*id, state == Some(JobState::Done)) {
                notes.push(back_note(name, state.as_ref()));
                tg.view |= free;
            }
            cut.numbers_changed();
            false
        });
        for note in notes {
            self.toast(Toast::warning(note));
        }
    }

    /// The sheet is saved as a file: it counts like a cut. A row that was
    /// changed meanwhile stays as the person has it.
    fn end_saved_sheet(&mut self) {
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
                    if let Some(s) = &mut tg.settings {
                        s.0 = gap_mm;
                    }
                    tg.view = true;
                    self.keep_setting(|p| p.cut_list_gap_mm = gap_mm);
                }
                Ask::Turn(on) => {
                    if let Some(s) = &mut tg.settings {
                        s.1 = on;
                    }
                    tg.view = true;
                    self.keep_setting(|p| p.cut_list_turn = on);
                }
                Ask::Go(go) => self.together_click(ctx, go),
                Ask::Layout => self.sheet_in_layout(ctx),
            }
            ctx.request_repaint();
        }
    }

    fn keep_setting(&mut self, change: impl FnOnce(&mut flatcraft_engine::prefs::Preferences)) {
        let kept = lock(&self.session).update_prefs(change);
        if let Err(e) = kept {
            self.toast(Toast::warning(format!(
                "FlatCraft could not remember this setting: {e}"
            )));
        }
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
        let job = match &st.together.made()?.job {
            Err(why) => return Some(why.clone()),
            Ok(job) => job,
        };
        if st.file_busy {
            return Some(SAVING_FILE.into());
        }
        match go {
            Go::Cut => st.rest_until.map(|_| JUST_RUN.into()),
            Go::Save => save_file::can_save(&job.profile).err().map(Into::into),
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
        );
        let id = match id {
            Ok(id) => id,
            Err(e) => {
                // Something changed that the sheet was packed with.
                self.ui.jobs.together.ask();
                self.toast(Toast::error(person_text(&e)));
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
        self.plan_file(ctx, move || {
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
                let job = made.job.as_ref();
                (
                    !made.asks.is_empty(),
                    job.is_ok_and(|j| cut::exports(&j.profile)),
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

// ---------------------------------------------------------------- drawing

/// The most lines of messages the foot shows at once; the rest scrolls.
const MESSAGE_LINES: f32 = 4.0;

/// How high the foot is, with the room above it; 0 without a tick.
pub(super) fn foot_height(st: &JobsState) -> f32 {
    match st.cut.ticks.ticked().is_empty() {
        true => 0.0,
        false => st.together.height.max(metrics::CONTROL) + metrics::SPACE_8,
    }
}

/// Draws the foot into `rect`, [`foot_height`] high.
pub(super) fn foot_ui(ui: &mut Ui, t: &Tokens, st: &mut JobsState, rect: egui::Rect) {
    let mut ui = child(ui, rect, egui::Layout::top_down(egui::Align::Min));
    let line = egui::Stroke::new(metrics::HAIRLINE, t.border);
    ui.painter().hline(rect.x_range(), rect.top(), line);
    ui.add_space(metrics::SPACE_8);
    ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
    let top = ui.cursor().top();
    sum(&mut ui, t, st);
    messages(&mut ui, t, st);
    settings(&mut ui, st);
    buttons(&mut ui, t, st);
    let height = ui.min_rect().bottom() - top;
    if (height - st.together.height).abs() > 0.5 {
        st.together.height = height;
        ui.ctx().request_repaint();
    }
}

/// How much is ticked and how much room it takes.
fn sum(ui: &mut Ui, t: &Tokens, st: &mut JobsState) {
    let ticks = &st.cut.ticks;
    let pieces = ticks.ticked().iter().map(|row| ticks.wanted(row)).sum();
    let sum = sum_text(ticks.ticked().len(), pieces);
    let tg = &st.together;
    let size = (tg
        .made()
        .filter(|m| tg.error().is_none() && !m.sheet.placed.is_empty()))
    .map(|m| size_text(m.sheet.used_mm, m.roll));
    let fresh = tg.fresh();
    let r = ui
        .horizontal_wrapped(|ui| {
            let label = egui::Label::new(
                RichText::new(sum)
                    .font(fonts::semibold(metrics::TEXT_BODY))
                    .color(t.text),
            );
            ui.add(label.selectable(false).extend());
            let Some(size) = size else {
                return;
            };
            let font = metrics::small();
            let w = ui
                .painter()
                .layout_no_wrap(size.clone(), font.clone(), t.text_dim)
                .size()
                .x;
            let rest = ui.available_size_before_wrap().x - w - metrics::SPACE_8;
            if rest > 0.0 {
                ui.add_space(rest);
            }
            if !fresh {
                ui.multiply_opacity(ui.visuals().disabled_alpha());
            }
            let size = RichText::new(size).font(font).color(t.text_dim);
            ui.add(egui::Label::new(size).selectable(false).extend());
        })
        .response;
    let id = ui.scope_id().with("flatcraft-together-sum");
    let r = ui.interact(r.rect, id, egui::Sense::click());
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, SHOW_SHEET));
    card(&r, "The packed sheet", SUM_CARD, None, false);
    if r.clicked() {
        st.together.view = true;
        ui.ctx().request_repaint();
    }
}

/// What does not fit, what is wrong and what to watch out for.
fn lines(tg: &Together) -> Vec<String> {
    if let Some(why) = tg.error() {
        return vec![why.to_string()];
    }
    let (Some(packed), Some(made)) = (&tg.shown, tg.made()) else {
        return Vec::new();
    };
    let sheet = &made.sheet;
    let sum = |all: &Counts| all.iter().map(|(_, n)| n).sum::<u32>();
    let wanted = packed.wants.iter().map(|w| w.count).sum();
    let mut lines = Vec::new();
    let some = !sheet.placed.is_empty() && !sheet.too_large.is_empty();
    if !sheet.left.is_empty() || some {
        lines.push(fit_text(
            sum(&sheet.placed),
            wanted,
            sum(&sheet.left),
            made.roll,
        ));
    }
    for large in &sheet.too_large {
        let want = packed.wants.iter().find(|w| w.row == large.row);
        lines.push(large.text(want.map_or("One design", |w| &w.name)));
    }
    match &made.job {
        Ok(job) => {
            for warning in job.warnings() {
                if !lines.contains(&warning) {
                    lines.push(warning);
                }
            }
        }
        // The sentences above say it already.
        Err(_) if sheet.placed.is_empty() => {}
        Err(why) => lines.push(why.clone()),
    }
    lines
}

fn messages(ui: &mut Ui, t: &Tokens, st: &JobsState) {
    let lines = lines(&st.together);
    if lines.is_empty() {
        return;
    }
    let font = metrics::small();
    let most = MESSAGE_LINES * metrics::line_height(ui, &font);
    egui::ScrollArea::vertical()
        .id_salt("flatcraft-together-lines")
        .auto_shrink([false, true])
        .max_height(most)
        .show(ui, |ui| {
            // They speak of the sheet before.
            if !st.together.fresh() && st.together.blocked.is_none() {
                ui.multiply_opacity(ui.visuals().disabled_alpha());
            }
            for line in lines {
                let line = RichText::new(line).font(font.clone()).color(t.warn_text);
                ui.add(egui::Label::new(line).wrap());
            }
        });
}

fn settings(ui: &mut Ui, st: &mut JobsState) {
    let Some((mut gap_mm, mut turn)) = st.together.settings else {
        return;
    };
    let asks = &mut st.together.asks;
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::Label::new(GAP).selectable(false).extend());
        let field = Field::length().range(*GAP_MM.start(), *GAP_MM.end());
        let spec = calc::Number::new(field).unit("mm");
        let (r, changed) = calc::number(ui, "flatcraft-cut-gap", true, &mut gap_mm, &spec);
        set_name(ui, &r, GAP);
        card(&r, GAP, GAP_CARD, None, false);
        if changed {
            asks.push(Ask::Gap(gap_mm));
        }
        let r = ui.checkbox(&mut turn, TURN);
        card(&r, TURN, TURN_CARD, None, false);
        if r.changed() {
            asks.push(Ask::Turn(turn));
        }
    });
}

/// "Edit in Layout" and the split button "Cut together", beside each other
/// where both have room.
fn buttons(ui: &mut Ui, t: &Tokens, st: &mut JobsState) {
    let why = FlatCraftApp::together_why(st);
    let cut_why = FlatCraftApp::go_why(st, Go::Cut);
    let save_why = FlatCraftApp::go_why(st, Go::Save);
    let gap = ui.spacing().item_spacing.x;
    let width = |ui: &Ui, text: &str| {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let ink = egui::Color32::PLACEHOLDER;
        let galley = ui.painter().layout_no_wrap(text.into(), font, ink);
        galley.size().x + 2.0 * ui.spacing().button_padding.x
    };
    let all = ui.available_width() - metrics::SPACE_8;
    let edit = width(ui, LAYOUT);
    let beside = all - edit - gap;
    let fits = beside >= width(ui, CUT) + metrics::SPLIT_CHEVRON;
    let mut asks = Vec::new();
    let layout = |ui: &mut Ui, w: f32| {
        let button = egui::Button::new(LAYOUT).min_size(vec2(w, metrics::CONTROL));
        let r = ui.add_enabled(why.is_none(), button);
        card(&r, LAYOUT, LAYOUT_CARD, why.as_deref(), false);
        r.clicked()
    };
    let made = st.together.made();
    if fits {
        ui.horizontal_top(|ui| {
            if layout(ui, edit) {
                asks.push(Ask::Layout);
            }
            split(ui, t, beside, made, (&cut_why, &save_why), &mut asks);
        });
    } else {
        split(ui, t, all, made, (&cut_why, &save_why), &mut asks);
        if layout(ui, all) {
            asks.push(Ask::Layout);
        }
    }
    st.together.asks.extend(asks);
}

/// "Cut together" with the chevron of its menu, `w` wide.
fn split(
    ui: &mut Ui,
    t: &Tokens,
    w: f32,
    made: Option<&Made>,
    (why, save_why): (&Option<String>, &Option<String>),
    asks: &mut Vec<Ask>,
) {
    let machine = made.map_or("your machine", |m| m.machine_name.as_str());
    let ready = why.is_none();
    let (fill, ink) = t.prepare_button();
    let plain = ui.visuals().widgets.inactive;
    ui.horizontal_top(|ui| {
        // The two parts touch: one button to the eye.
        ui.spacing_mut().item_spacing.x = 0.0;
        let size = vec2(w - metrics::SPLIT_CHEVRON, metrics::CONTROL);
        let mut text = RichText::new(CUT);
        if ready {
            text = text.color(ink).strong();
        }
        let mut button = egui::Button::new(text)
            .min_size(size)
            .corner_radius(groups::main_part_corners(ui));
        if ready {
            button = button.fill(fill).stroke(egui::Stroke::NONE);
        }
        let r = ui.add_enabled(ready, button);
        card(&r, CUT, &cut_card(machine), why.as_deref(), false);
        if r.clicked() {
            asks.push(Ask::Go(Go::Cut));
        }
        let frame = match ready {
            true => groups::ChevronFrame {
                fill,
                stroke: egui::Stroke::NONE,
                ink: Some(ink),
                faded: false,
            },
            false => groups::ChevronFrame {
                fill: plain.weak_bg_fill,
                stroke: plain.bg_stroke,
                ink: None,
                faded: true,
            },
        };
        let more = groups::joined_chevron(ui, CUT_MENU, r.rect.height(), frame);
        let line = more.rect.shrink2(vec2(0.0, metrics::SPACE_4));
        let colour = if ready { ink } else { t.border };
        let at = egui::Stroke::new(metrics::HAIRLINE, colour.gamma_multiply(0.5));
        ui.painter().vline(line.left(), line.y_range(), at);
        card(&more, CUT_MENU, CUT_MENU_CARD, None, false);
        egui::Popup::menu(&more)
            .style(theme::tight_menu)
            .show(|ui| {
                let r = ui.add_enabled(save_why.is_none(), egui::Button::new(SAVE_ITEM));
                let plotter = made.and_then(|m| Some(&m.job.as_ref().ok()?.profile));
                let what = card_of(SAVE_CARD, plotter);
                card(&r, SAVE_ITEM, &what, save_why.as_deref(), true);
                if r.clicked() {
                    asks.push(Ask::Go(Go::Save));
                }
            });
    });
}
