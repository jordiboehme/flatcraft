//! The Handwriting page of Settings: the hands FlatCraft can write with.
//! The person adds, renames and removes them here. The hand of a
//! handwriting is picked in Layout.
//!
//! - Everything waits in the draft like every other setting: Apply or OK
//!   stores it, every other way out of the window forgets it.
//! - A picked file is checked on a thread of its own ([`check`]).
//! - The rows are in [`list`], their samples in [`samples`].

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use egui::{RichText, Ui};
use flatcraft_engine::handwriting::Handwriter;
use flatcraft_engine::handwriting::hands::{BUILT_IN_NAME, Hand, HandId, MAX_HANDS};
use flatcraft_engine::handwriting::own::{Imported, Measure, NotImported, Pick};
use flatcraft_engine::prefs::{HandwritingPrefs, Preferences};

use super::dialog::{Answer, Dialog, Kind};
use super::settings::set_name;
use super::settings_window::{Cx, light};
use super::theme::Tokens;
use super::{Action, FlatCraftApp, files, groups, help, metrics};
use check::{Check, End, file_name};
use list::Rename;

mod check;
mod list;
pub(super) mod samples;

pub(crate) use check::sweep;
pub use flatcraft_engine::handwriting::hands::SAMPLE_WORDS;
pub use samples::Samples;

pub const PURPOSE: &str =
    "The hands FlatCraft can write with. You pick one for each handwriting in Layout, like a font.";
/// The section of the rows, for the search.
pub const SECTION: &str = "Hands";
pub const HANDS: &str = "Your handwritings";
pub const HANDS_CARD: &str = "The list of all hands: the built-in one and those you added.\nEach has its name, the result of its check and a sample. New handwriting starts with the hand you used last. Handwriting you already have keeps its hand and its look.";

pub const BUILT_IN: &str = BUILT_IN_NAME;
pub const BUILT_IN_LINE: &str = "The hand that comes with FlatCraft";
pub const BUILT_IN_CARD: &str = "This hand is a part of FlatCraft and is always here. That is why it has no Rename and no Remove.";
pub const BUILT_IN_BROKEN: &str = "Missing or damaged";
pub const BUILT_IN_BROKEN_CARD: &str = "Nothing can be written with the built-in hand: its model is not here or cannot be read. Install FlatCraft again to get it back.\nHands you add yourself work without it.";

/// The title of the card of a name.
pub const NAME_CARD_TITLE: &str = "Name of the hand";
pub const NAME_CARD: &str = "You find {name} by this name when you pick a hand for a handwriting.\nThe name came from the file, and Rename changes it.";
pub const RESULT_TITLE: &str = "Result of the check";
pub const RESULT_CARD: &str = "FlatCraft wrote test words with this hand and tried to read them again. The built-in hand gets about 2 of 3.\nThe check learned on other people's writing, so misses are normal and say nothing against your hand.";
pub const NO_RESULT: &str = "The result of the check is not known";
pub const OWN_LOST: &str = "Its model cannot be read";
pub const OWN_LOST_CARD: &str = "FlatCraft's copy of this model is gone or damaged. Add the same file again, or remove this hand.\nUntil then nothing can be written with it. Handwriting you already have keeps its look.";

/// The same when there is no room to add it.
pub const OWN_LOST_FULL_CARD: &str = "FlatCraft's copy of this model is gone or damaged, and the list is full. Remove a hand, then add the same file again.\nIt can be this hand or another one. Until then nothing can be written with this one. Handwriting you already have keeps its look.";

pub const RENAME: &str = "Rename";
pub const RENAME_CARD: &str = "Changes what this hand is called, for example \"Grandma\". Everybody you give a project to can read that name.\nA project holds the name of each hand it uses, never the model itself. Apply or OK stores the new name. Projects you saved before keep the old name until you save them again.";
pub const RENAME_FIELD: &str = "New name";
pub const RENAME_DONE: &str = "Done";
pub const RENAME_DONE_CARD: &str =
    "Takes the new name. Enter does the same, and Escape brings the old name back.";
/// A name with nothing to see in it.
pub const RENAME_EMPTY: &str = "A hand needs a name";

pub const REMOVE: &str = "Remove";
pub const REMOVE_CARD: &str = "Takes this hand out of the list, after a question. Handwriting you already have keeps its look, and your original file stays where it is.";
pub const REMOVE_BODY: [&str; 2] = [
    "FlatCraft deletes its copy of the model when you press Apply or OK. Your original file is not touched.",
    "Handwriting you already have keeps its look. To write new words with this hand, add the file again.",
];
/// The same for a hand that was added and is not stored yet.
pub const REMOVE_NEW_BODY: [&str; 2] = [
    "This hand is not stored yet, so FlatCraft deletes its copy of the model at once. Cancel does not bring it back.",
    "Your original file is not touched. To write with this hand, add the file again.",
];
pub const REMOVE_LAST: &str =
    "You used this hand last. New handwriting starts with the built-in one then.";
pub const REMOVE_HINT: &str =
    "Takes the hand out of the list. Nothing is deleted before you press Apply or OK.";
pub const REMOVE_NEW_HINT: &str = "Takes the hand out of the list. Its copy is deleted at once.";
pub const KEEP: &str = "Keep it";
pub const KEEP_HINT: &str = "Closes this question. The hand stays in the list.";

/// The question before the window closes with hands that could not be saved.
pub const LEAVE_TITLE: &str = "Cancel without saving?";
pub const LEAVE: &str = "Cancel anyway";
pub const LEAVE_HINT: &str =
    "Closes Settings and drops your changes. The copies of the hands you added are deleted.";
pub const STAY: &str = "Keep open";
pub const STAY_HINT: &str = "Goes back to Settings, so you can press Apply once more.";

pub const ADD: &str = "Add handwriting...";
pub const ADD_CARD: &str = "Takes a model of a handwriting: a .fchw file from Notedown or Gargot, or a .pth file you trained with Ductus.\nYou can pick several files at once. FlatCraft keeps a copy, so you can delete the original. It only reads numbers from the file and never runs anything in it. This is new: please report refused files.";
pub const ADD_NOTE: &str = "A file from Notedown or Gargot (.fchw), or from Ductus (.pth). FlatCraft keeps a copy on this computer.";
/// Why Add is dimmed.
pub const CHECK_RUNS: &str =
    "FlatCraft is checking a file already. Wait until it is done, or press Stop.";
pub const FULL: &str = "The list is full: FlatCraft keeps at most 20 handwritings. Remove one you do not need any more, then add the new one.";
/// Files were picked that found no place any more.
pub const NO_ROOM: &str = "The list is full now, so the other files were not added. Remove a hand you do not need any more, then add them again.";
/// Why OK is dimmed: it would throw the check away.
pub const OK_WAITS: &str = "FlatCraft is still checking your file for handwriting. Wait until it is done, or press Stop on the Handwriting page.";
pub const HOW_TO: &str = "How to make your own";
pub const HOW_TO_CARD: &str = "Opens the page of Gargot in your browser: a free program for the command line that learns your handwriting.\nFrom lines of a digital pen it makes a .fchw file. With a Supernote and a Mac, Notedown does it for you. A .pth file from Ductus works, too. FlatCraft does not make a model from a photo or a scan.";
pub const HOW_TO_URL: &str = "https://github.com/jordiboehme/gargot#teach-it-your-hand";
pub const REPORT: &str = "Report this file";
pub const REPORT_CARD: &str = "Opens the form for a bug report in your browser, with the message filled in. The file and its name are not sent.\nNothing is sent before you press the button there.";
pub const PROGRESS: &str = "Progress of the check";
pub const STOP: &str = "Stop";
pub const STOP_CARD: &str =
    "Stops the check, also of the files that wait. Hands that are in the list already stay there.";
pub const STOPPED: &str = "Stopped. The list stays as it is.";
pub const NO_BUILT_IN: &str = "The built-in hand is not here. A .fchw file from Notedown or Gargot works without it. From Ductus, FlatCraft needs two files then: first the one that writes (pretrained_model.pth), then the one that reads (recognizer.pth).";
pub const SAMPLE: &str = "Sample";
pub const SAMPLE_CARD: &str = "One line written with this hand, so you see what it looks like. It is only a picture and goes into no project.";
pub const SAMPLE_WRITES: &str = "Writing the sample...";
pub const SAMPLE_WAITS: &str = "The sample comes in a moment.";
/// Words search finds each row of the page by.
pub const SEARCH: &str = "handwriting hand model notedown gargot ductus own fchw pth letters pen font train sample rename remove add";

/// What the check said, under the name.
pub fn result(m: &Hand) -> String {
    // Preferences somebody changed by hand may not know it.
    match m.tries {
        0 => NO_RESULT.into(),
        tries => format!("{} of {tries} test words could be read", m.passed),
    }
}

/// The title of the question of Remove.
pub fn remove_title(name: &str) -> String {
    format!("Remove \"{name}\"?")
}

/// What closing the window costs, for the hands `names` that could not be
/// saved.
pub fn not_saved(names: &[&str]) -> String {
    match names {
        [one] => format!("{one} was not saved. Cancel removes FlatCraft's copy."),
        [all @ .., last] => format!(
            "{} and {last} were not saved. Cancel removes FlatCraft's copies.",
            all.join(", ")
        ),
        [] => String::new(),
    }
}

/// The line over the progress, for the file `file`, the `n`th of `of`.
pub fn checking(file: &str, n: usize, of: usize) -> String {
    match of {
        1 => format!("Checking {file}. This can take a minute."),
        _ => format!("Checking {file}, file {n} of {of}. Each one can take a minute."),
    }
}

/// The picked file `file` is the hand `name` of the list.
pub fn listed(file: &str, name: &str) -> String {
    format!("{file} is in the list already: it is \"{name}\".")
}

/// The first file of a pair is there, the second one is missing.
pub fn now_the_reader(writer: &Path) -> String {
    let name = file_name(writer);
    format!("First file: {name}. Now pick the one that reads (recognizer.pth).")
}

/// What the page says about files that were picked.
#[derive(PartialEq)]
enum Message {
    /// The file with this name gave no hand, for this reason.
    Refused {
        file: String,
        why: String,
    },
    /// It is a hand of the list.
    Listed(String),
    Stopped,
    NoRoom,
}

/// What the page knows between frames, while the window is open.
#[derive(Default)]
pub struct HandwritingPage {
    /// Tests measure in their own way.
    measure: Option<Arc<Measure>>,
    /// The first file of a pair.
    writer: Option<PathBuf>,
    check: Option<Check>,
    /// The picked files that are not checked yet.
    waiting: VecDeque<PathBuf>,
    /// How many were picked with them.
    files: usize,
    /// About the files picked last.
    messages: Vec<Message>,
    /// The ones in the draft that are not stored yet. They keep their
    /// models, whatever another window does. The stored ones need no hold.
    picked: Vec<Imported>,
    /// The row a picked file was found in.
    marked: Option<HandId>,
    /// The row to bring into view.
    scroll_to: Option<HandId>,
    /// The row whose Rename takes the keyboard.
    focus: Option<HandId>,
    rename: Option<Rename>,
    /// The hand the question of Remove is about.
    remove: Option<HandId>,
    /// The window asks before it closes.
    leaves: bool,
    /// How high all that stands under the list was in the last frame.
    below: f32,
}

/// Without names of files and hands: they are nobody's business in a log.
impl std::fmt::Debug for HandwritingPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HandwritingPage")
            .field("checking", &self.checking())
            .finish_non_exhaustive()
    }
}

impl HandwritingPage {
    /// Another way to measure a model, for tests: nobody can read what
    /// their tiny ones write.
    #[doc(hidden)]
    pub fn set_measure(&mut self, measure: Arc<Measure>) {
        self.measure = Some(measure);
    }

    /// A file is being checked.
    pub fn checking(&self) -> bool {
        self.check.is_some() || !self.waiting.is_empty()
    }

    /// What is checked, for the question before quitting; `None` when no
    /// file is.
    pub fn checks(&self) -> Option<String> {
        let n = self.files.saturating_sub(self.waiting.len());
        let file = match &self.check {
            Some(check) => check.file(),
            None => file_name(self.waiting.front()?),
        };
        Some(checking(&file, n.max(1), self.files))
    }

    /// Files were picked, and the person has not pressed OK or read what is
    /// wrong with them.
    pub fn has_news(&self) -> bool {
        !self.picked.is_empty() || !self.messages.is_empty()
    }

    /// A name is being typed: Escape is for its field.
    pub(super) fn typing(&self) -> bool {
        self.rename.as_ref().is_some_and(|r| r.typing)
    }

    /// The draft is what is stored now.
    pub(super) fn applied(&mut self) {
        self.rename = None;
        self.remove = None;
        self.picked.clear();
    }

    /// The window is to close after a store that failed. `true` when it
    /// asks first, for a hand of `draft` would be lost.
    pub(super) fn asks_to_leave(&mut self, draft: &HandwritingPrefs) -> bool {
        self.leaves = !self.not_stored(draft).is_empty();
        self.leaves
    }

    /// The names of the hands that were picked and are not stored yet.
    fn not_stored<'a>(&self, draft: &'a HandwritingPrefs) -> Vec<&'a str> {
        let new = self.picked.iter().filter_map(|p| draft.find(&p.hand.id));
        new.map(|h| &*h.name).collect()
    }

    /// The window closes: whatever was not stored is forgotten.
    pub(super) fn close(&mut self, config_dir: &Path) {
        let measure = self.measure.take();
        let picked = std::mem::take(&mut self.picked);
        *self = Self {
            measure,
            ..Self::default()
        };
        if !picked.is_empty() {
            drop(picked);
            sweep(config_dir.to_path_buf());
        }
    }

    /// The end of the check, once.
    pub(super) fn end(&mut self, ctx: &egui::Context) -> Option<(Pick, End)> {
        let check = self.check.as_mut()?;
        let end = check.end(ctx)?;
        let pick = check.pick.clone();
        self.check = None;
        Some((pick, end))
    }

    /// Another window stored the list `now`: `draft` and `base` follow, and
    /// keep what the person changed here.
    pub(super) fn follow(
        &mut self,
        now: &HandwritingPrefs,
        draft: &mut HandwritingPrefs,
        base: &mut HandwritingPrefs,
    ) {
        let mut next = now.clone();
        next.merge(draft, base);
        self.keep_picked(draft, &mut next);
        *draft = next;
        base.clone_from(now);
    }

    /// Puts those of the picked hands of `draft` into `list` that it does not
    /// have. Another window may have had one of them and removed it: here
    /// the person added it.
    pub(super) fn keep_picked(&self, draft: &HandwritingPrefs, list: &mut HandwritingPrefs) {
        for new in &self.picked {
            if list.find(&new.hand.id).is_none()
                && let Some(hand) = draft.find(&new.hand.id)
            {
                let name = list.unique_name(&hand.name);
                list.add(Hand {
                    name,
                    ..hand.clone()
                });
            }
        }
    }

    /// Takes the end of a check into the `draft`. `true` when a model is
    /// there: it may be a lost one the session waits for.
    pub(super) fn take(
        &mut self,
        (pick, end): (Pick, End),
        draft: &mut HandwritingPrefs,
        samples: &mut Samples,
    ) -> bool {
        let (Pick::Writer(file) | Pick::Pair { writer: file, .. }) = &pick;
        match end {
            Ok(mut new) => {
                let id = new.hand.id.clone();
                match new.hand.sample.take() {
                    Some(strokes) => samples.put(&id, strokes),
                    None => samples.again(&id),
                }
                match draft.find(&id) {
                    Some(hand) => {
                        let line = listed(&file_name(file), &hand.name);
                        self.messages.push(Message::Listed(line));
                        self.marked = Some(id.clone());
                    }
                    None => {
                        new.hand.name = draft.unique_name(&new.name);
                        draft.add(new.hand.clone());
                        self.picked.push(new);
                    }
                }
                self.scroll_to = Some(id);
                true
            }
            Err(NotImported::BuiltIn) => {
                // The file they have is the first one of the two.
                self.writer = Some(file.clone());
                false
            }
            Err(NotImported::Stopped) => {
                self.messages.push(Message::Stopped);
                false
            }
            Err(NotImported::Refused(why)) => {
                self.messages.push(Message::Refused {
                    file: file_name(file),
                    why,
                });
                false
            }
        }
    }

    /// Starts to check the next file that waits, for the list `known`.
    pub(super) fn next(&mut self, ctx: &egui::Context, env: &Env<'_>, known: &HandwritingPrefs) {
        while self.check.is_none() && !self.waiting.is_empty() {
            if known.hands.len() >= MAX_HANDS {
                self.waiting.clear();
                self.messages.push(Message::NoRoom);
                return;
            }
            let Some(file) = self.waiting.pop_front() else {
                return;
            };
            let name = file_name(&file);
            // One of Notedown is whole and needs no other file.
            let whole = file
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("fchw"));
            let pick = match self.writer.take().filter(|_| !whole) {
                Some(writer) => Pick::Pair {
                    writer,
                    reader: file,
                },
                None => Pick::Writer(file),
            };
            let built_in = env.handwriter.built_in();
            let built_in = built_in.map(Path::to_path_buf);
            let measure = self.measure.clone();
            let known = known.clone();
            match Check::start(ctx, env.config_dir, built_in, pick, known, measure) {
                Ok(check) => self.check = Some(check),
                Err(why) => self.messages.push(Message::Refused { file: name, why }),
            }
        }
    }

    fn stop(&mut self) {
        self.check = None;
        self.waiting.clear();
        self.messages.push(Message::Stopped);
    }

    /// The question of Remove, while it is asked.
    pub(super) fn question(
        &mut self,
        ctx: &egui::Context,
        config_dir: &Path,
        draft: &mut Preferences,
        base: &Preferences,
        t: &Tokens,
    ) {
        let Some(gone) = list::question(ctx, self, draft, &base.handwriting, t) else {
            return;
        };
        self.rename.take_if(|r| r.id == gone);
        // What they said may not be true any more.
        self.messages.clear();
        self.marked = None;
        // One that is in no stored list goes at once.
        let before = self.picked.len();
        self.picked.retain(|p| p.hand.id != gone);
        if self.picked.len() < before {
            sweep(config_dir.to_path_buf());
        }
    }
}

impl HandwritingPage {
    /// The question before the window closes, while it is asked. `true` when
    /// the window goes.
    pub(super) fn leaving(
        &mut self,
        ctx: &egui::Context,
        draft: &HandwritingPrefs,
        t: &Tokens,
    ) -> bool {
        let names = self.not_stored(draft);
        if !self.leaves || names.is_empty() {
            self.leaves = false;
            return false;
        }
        let answer = Dialog::new("flatcraft-hands-not-saved", Kind::Warning, LEAVE_TITLE)
            .body(not_saved(&names))
            .safe_default()
            .primary(LEAVE)
            .primary_hint(LEAVE_HINT)
            .cancel(STAY)
            .cancel_hint(STAY_HINT)
            .show(ctx, t, |_| {});
        if answer.is_some() {
            self.leaves = false;
            ctx.request_repaint();
        }
        answer == Some(Answer::Primary)
    }
}

/// Asks for files. They are checked one after the other.
pub(crate) fn pick(app: &mut FlatCraftApp, ctx: &egui::Context) {
    let st = &app.ui.settings;
    let full = (st.draft.as_ref()).is_some_and(|d| d.handwriting.hands.len() >= MAX_HANDS);
    if !app.ui.show_settings || st.handwriting.checking() || full {
        return;
    }
    let title = match st.handwriting.writer {
        None => "Add handwriting",
        Some(_) => "Pick the file that reads (recognizer.pth)",
    };
    let request = files::FileRequest {
        title: title.into(),
        filters: vec![files::filter("Handwriting", &["fchw", "pth"])],
        ..Default::default()
    };
    let files = app.files.pick_files(&request);
    if files.is_empty() {
        return;
    }
    let page = &mut app.ui.settings.handwriting;
    page.messages.clear();
    page.marked = None;
    page.files = files.len();
    // The next frame of the window starts the first one.
    page.waiting = files.into();
    ctx.request_repaint();
}

/// What the page needs of the app.
pub(super) struct Env<'a> {
    pub config_dir: &'a Path,
    pub handwriter: Arc<Handwriter>,
    pub samples: &'a mut Samples,
}

/// The page, in a window that has room for `room` under the title.
pub(super) fn page(
    ui: &mut Ui,
    cx: &mut Cx<'_>,
    page: &mut HandwritingPage,
    d: &mut Preferences,
    env: &mut Env<'_>,
    room: f32,
    actions: &mut Vec<Action>,
) {
    let t = *cx.t;
    let bg = ui.painter().add(egui::Shape::Noop);
    let rows = list::show(ui, page, d, env, &t, room - page.below);
    light(ui, cx, "handwriting", rows.rect, bg);
    let below = ui.scope(|ui| {
        ui.add_space(metrics::SPACE_12);
        let bg = ui.painter().add(egui::Shape::Noop);
        let add = add_row(ui, page, d, &t, actions);
        light(ui, cx, "handwriting_add", add, bg);
        ui.add_space(metrics::SPACE_8);
        about_files(ui, page, d, env, &t, actions);
        let r = link(ui, "flatcraft-hands-how-to", HOW_TO);
        groups::card(&r, HOW_TO, HOW_TO_CARD, None, false);
        if r.clicked() {
            actions.push(Action::OpenUrl(HOW_TO_URL.into()));
        }
    });
    // Room for the frame of the list, and a bit under the link.
    let below = below.response.rect.height() + metrics::SPACE_8;
    if (page.below - below).abs() > 0.5 {
        page.below = below;
        ui.ctx().request_discard("the list of hands fits itself");
    }
}

fn note(ui: &mut Ui, text: &str, ink: egui::Color32) {
    ui.add(egui::Label::new(RichText::new(text).color(ink)).wrap());
}

/// A link of its own id: it keeps the keyboard when lines above it come and
/// go.
fn link(ui: &mut Ui, id: impl egui::AsIdSalt, text: &str) -> egui::Response {
    let place = egui::UiBuilder::new().scope_id(egui::Id::unique(id));
    ui.scope_builder(place, |ui| ui.link(text)).inner
}

fn add_row(
    ui: &mut Ui,
    page: &HandwritingPage,
    d: &Preferences,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> egui::Rect {
    let why = match () {
        () if page.checking() => Some(CHECK_RUNS),
        () if d.handwriting.hands.len() >= MAX_HANDS => Some(FULL),
        () => None,
    };
    let row = ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = metrics::SPACE_12;
        let r = ui.add_enabled(why.is_none(), egui::Button::new(ADD));
        groups::card(&r, ADD, ADD_CARD, why, false);
        if r.clicked() {
            actions.push(Action::PickHandwritingModel);
        }
        let text = RichText::new(ADD_NOTE)
            .font(metrics::secondary())
            .color(t.text_dim);
        ui.add(egui::Label::new(text).wrap());
    });
    row.response.rect
}

/// The check that runs, and what came out for the files picked last.
fn about_files(
    ui: &mut Ui,
    page: &mut HandwritingPage,
    d: &Preferences,
    env: &Env<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let mut said = true;
    if let Some(check) = &page.check {
        let n = page.files.saturating_sub(page.waiting.len());
        note(ui, &checking(&check.file(), n, page.files), t.text_dim);
        ui.add_space(metrics::SPACE_4);
        let bar = egui::ProgressBar::new(check.progress())
            .desired_height(metrics::SPACE_4)
            .fill(t.accent_layout);
        let r = ui.add(bar);
        set_name(ui, &r, PROGRESS);
        ui.add_space(metrics::SPACE_8);
        let r = ui.button(STOP);
        groups::card(&r, STOP, STOP_CARD, None, false);
        if r.clicked() {
            page.stop();
        }
    } else if let Some(writer) = &page.writer {
        note(ui, &now_the_reader(writer), t.text);
    } else if d.handwriting.hands.is_empty() && env.handwriter.built_in().is_none() {
        // Who has a hand that works needs no other files.
        note(ui, NO_BUILT_IN, t.text_dim);
    } else {
        said = false;
    }
    for (i, message) in page.messages.iter().enumerate() {
        if std::mem::replace(&mut said, true) {
            ui.add_space(metrics::SPACE_8);
        }
        match message {
            Message::Refused { file, why } => {
                note(ui, &format!("{file}: {why}"), t.warn_text);
                let r = link(ui, ("flatcraft-hands-report", i), REPORT);
                groups::card(&r, REPORT, REPORT_CARD, None, false);
                if r.clicked() {
                    actions.push(Action::OpenUrl(help::model_url(why)));
                }
            }
            Message::Listed(line) => note(ui, line, t.text),
            Message::Stopped => note(ui, STOPPED, t.text_dim),
            Message::NoRoom => note(ui, NO_ROOM, t.warn_text),
        }
    }
    if said {
        ui.add_space(metrics::SPACE_8);
    }
}
