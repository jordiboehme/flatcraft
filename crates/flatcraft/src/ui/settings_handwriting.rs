//! The Handwriting page of Settings: which hand FlatCraft writes with. A
//! file the person picks is checked on a thread of its own
//! ([`own::import`]), and its model waits in the draft like every other
//! setting: Apply or OK stores it, every other way out of the window
//! forgets it. One line written with the shown choice says what it looks
//! like.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use egui::{Rect, RichText, Sense, Ui, pos2, vec2};
use flatcraft_engine::handwriting::hands::{BUILT_IN_NAME, Hand, HandId};
use flatcraft_engine::handwriting::own::{
    self, Control, Hold, Imported, Measure, Model, NotImported, Pick,
};
use flatcraft_engine::handwriting::{Handwriter, MISSING, Pace, Strokes, sample};
use flatcraft_engine::prefs::{HandwritingPrefs, Preferences};

use super::settings::set_name;
use super::settings_window::{Cx, row, row_ui, section, segmented_with};
use super::theme::Tokens;
use super::{Action, FlatCraftApp, files, groups, help, lock, metrics};

pub const PURPOSE: &str = "Which hand FlatCraft writes with.";
pub const MODEL: &str = "Model";
pub const MODEL_CARD: &str = "The hand that writes for the Handwriting tool, in every project. Handwriting you already have keeps its look. Lines you change get the new hand, and Write it again gives it to all lines.";
pub const BUILT_IN: &str = BUILT_IN_NAME;
pub const OWN: &str = "My own model";
/// Why the own model is dimmed.
pub const PICK_FIRST: &str = "Pick a file below first.";
pub const FILE: &str = "Your file";
pub const FILE_CARD: &str = "A model you trained on your own writing with Ductus (a .pth file). FlatCraft keeps a copy, so you can move or delete the original. It only reads numbers from the file and never runs anything in it. This is new: if your file is refused, please report it with the message you see.";
pub const PICK: &str = "Pick file...";
/// Why Pick file is dimmed.
pub const CHECK_RUNS: &str =
    "FlatCraft is checking a file already. Wait until it is done, or press Stop.";
/// Why OK is dimmed: it would throw the check away.
pub const OK_WAITS: &str = "FlatCraft is still checking your file for handwriting. Wait until it is done, or press Stop on the Handwriting page.";
pub const HOW_TO: &str = "How to make your own";
pub const HOW_TO_CARD: &str = "Opens the page of Ductus in your browser. Ductus is a free program by Daniel Yordanov: it records your writing and trains a model on it.";
pub const DUCTUS_URL: &str = "https://github.com/milar111/Ductus";
pub const REPORT: &str = "Report this file";
pub const REPORT_CARD: &str = "Opens the form for a bug report in your browser, with the message filled in. The file itself is not sent, and nothing is sent before you press the button there.";
pub const CHECKING: &str = "Checking the file. This takes about a minute.";
pub const PROGRESS: &str = "Progress of the check";
pub const STOP: &str = "Stop";
pub const STOP_CARD: &str = "Stops the check. The model in use stays.";
pub const STOPPED: &str = "Stopped. The model in use stays.";
pub const NO_BUILT_IN: &str = "The built-in model is not here. Pick the two files from Ductus: first the one that writes (pretrained_model.pth), then the one that reads (recognizer.pth).";
pub const SAMPLE: &str = "Sample";
pub const SAMPLE_CARD: &str = "One line written with the model picked above, so you see the hand before you press Apply. It is only a picture and goes into no project.";
pub use flatcraft_engine::handwriting::hands::SAMPLE_WORDS;
pub const SAMPLE_WRITES: &str = "Writing the sample...";
pub const SAMPLE_WAITS: &str = "The sample comes when FlatCraft has finished writing.";
/// There is no model at all.
pub const NO_SAMPLE: &str = "The sample comes when there is a model.";
/// Words search finds each row of the page by.
pub const SEARCH: &str = "handwriting hand model ductus own pth letters pen train sample";

/// The thread that checks a file.
const CHECKER: &str = "flatcraft-handwriting-check";
/// The thread that writes the sample.
const SAMPLER: &str = "flatcraft-handwriting-sample";
/// How often the page looks how far they are.
const LOOK: Duration = Duration::from_millis(100);

/// The own hand of this page: the one in use, else the newest of the list.
fn own_hand(list: &HandwritingPrefs) -> Option<&Hand> {
    list.chosen().or(list.hands.last())
}

/// What the check said.
pub fn result(m: &Hand) -> String {
    format!(
        "{} of {} test words could be read. The built-in hand gets about 2 of 3. The check learned on other people's writing, so misses are normal.",
        m.passed, m.tries
    )
}

/// The first file of a pair is there, the second one is missing.
pub fn now_the_reader(writer: &Path) -> String {
    let name = writer.file_name().unwrap_or_default().to_string_lossy();
    format!("First file: {name}. Now pick the one that reads (recognizer.pth).")
}

/// A file being checked. Dropping it stops the check, which leaves nothing
/// then, also when it had just ended.
struct Check {
    control: Arc<Control>,
    config_dir: PathBuf,
    /// `None` once the end is taken.
    rx: Option<Receiver<Result<Imported, NotImported>>>,
    pick: Pick,
}

impl Drop for Check {
    fn drop(&mut self) {
        self.control.cancel();
        let Some(rx) = self.rx.take() else {
            return;
        };
        let config_dir = std::mem::take(&mut self.config_dir);
        beside(move || {
            if let Ok(Ok(end)) = rx.recv() {
                drop(end);
                own::sweep(&config_dir);
            }
        });
    }
}

/// The line that shows a hand.
struct Sample {
    /// The own hand, `None` for the built-in one.
    of: Option<HandId>,
    state: Line,
}

enum Line {
    /// Somebody else writes.
    Waits,
    Writes(Arc<Pace>, Receiver<Result<Strokes, String>>),
    Done(Result<Strokes, String>),
}

impl Drop for Sample {
    fn drop(&mut self) {
        if let Line::Writes(pace, _) = &self.state {
            pace.stop();
        }
    }
}

/// What the page knows between frames, while the window is open.
#[derive(Default)]
pub struct HandwritingPage {
    /// Tests measure in their own way.
    measure: Option<Arc<Measure>>,
    /// The built-in model turned out to be damaged.
    pair: bool,
    /// The first file of a pair.
    writer: Option<PathBuf>,
    check: Option<Check>,
    /// Why the last check gave no model.
    refused: Option<NotImported>,
    /// Keeps the models of the stored preferences and the one in the draft
    /// that is not stored yet, whatever another window does.
    stored: Vec<Hold>,
    picked: Option<Imported>,
    sample: Option<Sample>,
    /// The page showed its sample in this frame.
    seen: bool,
}

impl std::fmt::Debug for HandwritingPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HandwritingPage")
            .field("checking", &self.checking())
            .field("refused", &self.refused)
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
        self.check.is_some()
    }

    /// A thread of the page runs.
    pub fn busy(&self) -> bool {
        let writes = |s: &Sample| matches!(s.state, Line::Writes(..));
        self.checking() || self.sample.as_ref().is_some_and(writes)
    }

    /// The strokes of the sample, once they are there.
    pub fn sample(&self) -> Option<&Strokes> {
        match &self.sample.as_ref()?.state {
            Line::Done(Ok(strokes)) => Some(strokes),
            _ => None,
        }
    }

    /// The preferences `p` are the stored ones now.
    pub(super) fn follow(&mut self, config_dir: &Path, p: &Preferences) {
        let hands = p.handwriting.hands.iter();
        self.stored = hands.filter_map(|h| own::hold(config_dir, &h.id)).collect();
        self.picked = None;
    }

    /// The window closes: whatever was not stored is forgotten.
    pub(super) fn close(&mut self, config_dir: &Path) {
        let measure = self.measure.take();
        let picked = self.picked.take();
        *self = Self {
            measure,
            ..Self::default()
        };
        if picked.is_some() {
            drop(picked);
            sweep(config_dir.to_path_buf());
        }
    }

    fn start(
        &mut self,
        ctx: &egui::Context,
        config_dir: PathBuf,
        built_in: Option<PathBuf>,
        pick: Pick,
        known: HandwritingPrefs,
    ) {
        self.refused = None;
        self.writer = None;
        let control = Arc::new(Control::new());
        let (tx, rx) = mpsc::channel();
        let measure: Arc<Measure> =
            (self.measure.clone()).unwrap_or_else(|| Arc::new(Model::measured));
        let (ctx, stop, work) = (ctx.clone(), Arc::clone(&control), pick.clone());
        let folder = config_dir.clone();
        let spawned = std::thread::Builder::new()
            .name(CHECKER.into())
            .spawn(move || {
                let r = own::import_measured(
                    &folder,
                    built_in.as_deref(),
                    &work,
                    &known,
                    &stop,
                    &*measure,
                );
                let _ = tx.send(r);
                ctx.request_repaint();
            });
        match spawned {
            Ok(_) => {
                self.check = Some(Check {
                    control,
                    config_dir,
                    rx: Some(rx),
                    pick,
                });
            }
            Err(e) => {
                self.refused = Some(NotImported::Refused(format!(
                    "FlatCraft could not start to check the file: {e}. The model in use stays."
                )));
            }
        }
    }

    fn stop(&mut self) {
        self.check = None;
        self.refused = Some(NotImported::Stopped);
    }

    /// The frame is drawn. A sample nobody looks at any more stops: another
    /// page shows, or the search. One that is done stays.
    pub(super) fn drawn(&mut self) {
        let done = |s: &Sample| matches!(s.state, Line::Done(_));
        if !std::mem::take(&mut self.seen) && !self.sample.as_ref().is_some_and(done) {
            self.sample = None;
        }
    }

    /// Takes the end of the check into the `draft`. Every frame of the
    /// window calls it, whatever page shows. `true` when there is a model:
    /// it may be the lost one the session waits for.
    pub(super) fn poll(
        &mut self,
        ctx: &egui::Context,
        config_dir: &Path,
        draft: &mut Preferences,
    ) -> bool {
        let Some(rx) = self.check.as_ref().and_then(|c| c.rx.as_ref()) else {
            return false;
        };
        let end = match rx.try_recv() {
            Ok(end) => end,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(LOOK);
                return false;
            }
            Err(TryRecvError::Disconnected) => Err(NotImported::Refused(
                "FlatCraft hit an internal error. The model in use stays.".into(),
            )),
        };
        let mut check = self.check.take();
        if let Some(check) = &mut check {
            check.rx = None;
        }
        match end {
            Ok(new) => {
                // This page shows one own hand: the new one takes its place.
                let list = &mut draft.handwriting;
                let mut hand = new.hand.clone();
                if let Some(old) = own_hand(list).map(|h| h.id.clone())
                    && old != hand.id
                {
                    list.remove(&old);
                    if list.find(&hand.id).is_none() {
                        hand.name = list.unique_name(&hand.letters_from);
                    }
                }
                list.last = Some(hand.id.clone());
                list.add(hand);
                if self.picked.replace(new).is_some() {
                    // The one before was never stored, or is the same.
                    sweep(config_dir.to_path_buf());
                }
                // Also when the same one was picked again.
                self.sample = None;
                true
            }
            Err(why) => {
                if why == NotImported::BuiltIn {
                    self.pair = true;
                    // The file they have is the first one of the two.
                    if let Some(Pick::Writer(file)) = check.as_ref().map(|c| &c.pick) {
                        self.writer = Some(file.clone());
                    }
                }
                self.refused = Some(why);
                false
            }
        }
    }

    /// Writes the sample for `choice` when the page shows another one.
    fn look(
        &mut self,
        ctx: &egui::Context,
        config_dir: &Path,
        handwriter: &Arc<Handwriter>,
        choice: Option<&Hand>,
    ) {
        self.seen = true;
        let of = choice.map(|h| h.id.clone());
        if self.sample.as_ref().is_none_or(|s| s.of != of) {
            // The old one stops here, and its turn is free in a moment.
            self.sample = Some(Sample {
                of,
                state: Line::Waits,
            });
        }
        let Some(s) = &mut self.sample else {
            return;
        };
        match &s.state {
            Line::Waits => {
                if let Ok(turn) = handwriter.take_for_sample() {
                    let pace = turn.pace();
                    let (tx, rx) = mpsc::channel();
                    let own = choice.map(|h| own::path(config_dir, &h.id));
                    let frame = ctx.clone();
                    let spawned =
                        std::thread::Builder::new()
                            .name(SAMPLER.into())
                            .spawn(move || {
                                let line = sample(&turn, own.as_deref(), SAMPLE_WORDS);
                                // The turn is free before the window hears of it.
                                drop(turn);
                                let _ = tx.send(line.map_err(|e| super::handwriting::reason(&e)));
                                frame.request_repaint();
                            });
                    s.state = match spawned {
                        Ok(_) => Line::Writes(pace, rx),
                        Err(e) => Line::Done(Err(format!("FlatCraft could not start: {e}"))),
                    };
                }
            }
            Line::Writes(pace, rx) => match rx.try_recv() {
                // Somebody else took the turn: it comes later.
                Ok(_) if pace.is_stopped() => s.state = Line::Waits,
                Ok(line) => s.state = Line::Done(line),
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    s.state = Line::Done(Err("FlatCraft hit an internal error.".into()));
                }
            },
            Line::Done(_) => return,
        }
        ctx.request_repaint_after(LOOK);
    }
}

/// Deletes the models nobody needs any more, on a thread of its own.
/// See [`own::sweep`].
pub(crate) fn sweep(config_dir: PathBuf) {
    beside(move || own::sweep(&config_dir));
}

fn beside(work: impl FnOnce() + Send + 'static) {
    let spawned = std::thread::Builder::new()
        .name("handwriting models".into())
        .spawn(work);
    if let Err(e) = spawned {
        eprintln!("warning: cannot clean up the handwriting models: {e}");
    }
}

/// Asks for a file and checks it: the one that writes, or without a
/// built-in model the two of a pair, one after the other.
pub(crate) fn pick(app: &mut FlatCraftApp, ctx: &egui::Context) {
    if !app.ui.show_settings || app.ui.settings.handwriting.checking() {
        return;
    }
    let built_in = {
        let s = lock(&app.session);
        s.handwriter.built_in().map(Path::to_path_buf)
    };
    let built_in = built_in.filter(|_| !app.ui.settings.handwriting.pair);
    let first = app.ui.settings.handwriting.writer.clone();
    let title = match (&built_in, &first) {
        (Some(_), _) => "Pick your model file",
        (None, None) => "Pick the file that writes (pretrained_model.pth)",
        (None, Some(_)) => "Pick the file that reads (recognizer.pth)",
    };
    let request = files::FileRequest {
        title: title.into(),
        filters: vec![files::filter("Ductus model", &["pth"])],
        ..Default::default()
    };
    let Some(file) = app.files.pick_file(&request) else {
        return;
    };
    let config_dir = app.config_dir.clone();
    let draft = app.ui.settings.draft.as_ref();
    let known = draft.map(|d| d.handwriting.clone()).unwrap_or_default();
    let page = &mut app.ui.settings.handwriting;
    let pick = match (&built_in, first) {
        (Some(_), _) => Pick::Writer(file),
        (None, None) => {
            page.refused = None;
            page.writer = Some(file);
            return;
        }
        (None, Some(writer)) => Pick::Pair {
            writer,
            reader: file,
        },
    };
    page.start(ctx, config_dir, built_in, pick, known);
}

/// What the page needs of the app.
pub(super) struct Env<'a> {
    pub config_dir: &'a Path,
    pub handwriter: Arc<Handwriter>,
}

pub(super) fn page(
    ui: &mut Ui,
    cx: &mut Cx<'_>,
    page: &mut HandwritingPage,
    d: &mut Preferences,
    env: &Env<'_>,
    actions: &mut Vec<Action>,
) {
    section(ui, cx, MODEL, |ui, cx| {
        let t = *cx.t;
        row_ui(ui, cx, "handwriting", |ui| {
            let mine = own_hand(&d.handwriting).map(|h| h.id.clone());
            let was = d.handwriting.last.is_some();
            let mut own = was;
            segmented_with(
                ui,
                &t,
                row("handwriting"),
                &mut own,
                &[(false, BUILT_IN, ""), (true, OWN, "")],
                false,
                mine.is_none().then_some((true, PICK_FIRST)),
            );
            if own != was {
                d.handwriting.last = mine.filter(|_| own);
            }
            None
        });
        row_ui(ui, cx, "handwriting_file", |ui| {
            file_row(ui, page, own_hand(&d.handwriting), env, &t, actions);
            None
        });
        row_ui(ui, cx, "handwriting_sample", |ui| {
            let choice = d.handwriting.chosen();
            page.look(ui.ctx(), env.config_dir, &env.handwriter, choice);
            Some(sample_box(ui, page, &t))
        });
    });
}

fn note(ui: &mut Ui, text: &str, ink: egui::Color32) {
    ui.add(egui::Label::new(RichText::new(text).color(ink)).wrap());
}

fn file_row(
    ui: &mut Ui,
    page: &mut HandwritingPage,
    model: Option<&Hand>,
    env: &Env<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let checking = page.checking();
    ui.horizontal(|ui| {
        let r = ui.add_enabled(!checking, egui::Button::new(PICK));
        let why = checking.then_some(CHECK_RUNS);
        groups::card(&r, FILE, FILE_CARD, why, false);
        if r.clicked() {
            actions.push(Action::PickHandwritingModel);
        }
        if let Some(m) = model {
            ui.add(egui::Label::new(&m.name).truncate());
        }
    });
    // Who has a model that works needs no other files.
    let settled = model.is_some() && page.writer.is_none() && page.refused.is_none();
    if !checking && !settled && (page.pair || env.handwriter.built_in().is_none()) {
        match &page.writer {
            Some(writer) => note(ui, &now_the_reader(writer), t.text),
            None => note(ui, NO_BUILT_IN, t.text_dim),
        }
    }
    if let Some(check) = &page.check {
        note(ui, CHECKING, t.text_dim);
        ui.add_space(metrics::SPACE_4);
        let bar = egui::ProgressBar::new(check.control.progress() as f32)
            .desired_height(metrics::SPACE_4)
            .fill(t.accent_layout);
        let r = ui.add(bar);
        set_name(ui, &r, PROGRESS);
        ui.add_space(metrics::SPACE_4);
        let r = ui.button(STOP);
        groups::card(&r, STOP, STOP_CARD, None, false);
        if r.clicked() {
            page.stop();
        }
    } else {
        match (&page.refused, model) {
            (Some(NotImported::Refused(why)), _) => {
                note(ui, why, t.warn_text);
                let r = ui.link(REPORT);
                groups::card(&r, REPORT, REPORT_CARD, None, false);
                if r.clicked() {
                    actions.push(Action::OpenUrl(help::model_url(why)));
                }
            }
            (Some(NotImported::Stopped), _) => note(ui, STOPPED, t.text_dim),
            // Preferences somebody changed by hand may not know it.
            (_, Some(m)) if m.passed > 0 && m.tries > 0 => note(ui, &result(m), t.text_dim),
            _ => {}
        }
    }
    let r = ui.link(HOW_TO);
    groups::card(&r, HOW_TO, HOW_TO_CARD, None, false);
    if r.clicked() {
        actions.push(Action::OpenUrl(DUCTUS_URL.into()));
    }
}

/// The height of the sample's box: it stays the same whatever it shows.
const SAMPLE_H: f32 = metrics::WINDOW_BAR + metrics::SPACE_24;

fn sample_box(ui: &mut Ui, page: &HandwritingPage, t: &Tokens) -> egui::Response {
    let size = vec2(ui.available_width(), SAMPLE_H);
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, t.ribbon_radius, t.surface);
    let inner = rect.shrink(metrics::SPACE_8);
    let state = page.sample.as_ref().map(|s| &s.state);
    let (text, ink) = match state {
        Some(Line::Done(Ok(strokes))) => {
            paint_strokes(ui, inner, strokes, t);
            let name = format!("{SAMPLE}: {SAMPLE_WORDS}");
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &name));
            return r;
        }
        // The row above says what to do about it.
        Some(Line::Done(Err(why))) if why == MISSING => (NO_SAMPLE, t.text_dim),
        Some(Line::Done(Err(why))) => (why.as_str(), t.warn_text),
        Some(Line::Writes(..)) => (SAMPLE_WRITES, t.text_dim),
        Some(Line::Waits) | None => (SAMPLE_WAITS, t.text_dim),
    };
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        note(ui, text, ink);
    });
    r
}

/// The strokes as large as fits into `rect`, at its left and in the middle
/// of its height. A capital letter gets no higher than `SPACE_24`.
fn paint_strokes(ui: &Ui, rect: Rect, strokes: &Strokes, t: &Tokens) {
    let points = || strokes.paths.iter().flatten();
    let finite = |p: &&[f64; 2]| p[0].is_finite() && p[1].is_finite();
    let mut ink = Rect::NOTHING;
    for p in points().filter(finite) {
        ink.extend_with(pos2(p[0] as f32, p[1] as f32));
    }
    if !ink.is_finite() {
        return;
    }
    let fit = |room: f32, needs: f32| room / needs.max(f32::EPSILON);
    let scale = fit(rect.width(), ink.width())
        .min(fit(rect.height(), ink.height()))
        .min(metrics::SPACE_24);
    let top = rect.center().y - ink.height() * scale / 2.0;
    let pen = egui::Stroke::new(1.5, t.text);
    for stroke in strokes.paths.iter() {
        let mut line: Vec<egui::Pos2> = (stroke.iter().filter(finite))
            .map(|p| {
                pos2(
                    rect.left() + (p[0] as f32 - ink.left()) * scale,
                    top + (p[1] as f32 - ink.top()) * scale,
                )
            })
            .collect();
        line.dedup();
        match line[..] {
            [] => {}
            [dot] => {
                ui.painter().circle_filled(dot, pen.width / 2.0, pen.color);
            }
            _ => {
                ui.painter().add(super::lines::line(line, false, pen));
            }
        }
    }
}
