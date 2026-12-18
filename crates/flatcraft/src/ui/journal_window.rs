//! The Journal: one window with every job ever sent, from the cut log and
//! its yearly archives ([`cutlog::read_all`]), newest first. A table on
//! the left (thumbnail, When, Document, Machine, Material, How it ended,
//! Rating) and the detail area on the right.
//!
//! The journal is read on a thread of its own, never on the UI thread:
//! when the window opens and whenever the session's cut log changes (a
//! send, a rating, a Remove) while it is open. The table says
//! [`LOADING`] until the first read is in, or [`FAILED_READ`] when the
//! read failed; a read that ends after a newer one started is dropped.
//! Row pictures are decoded small, a few a frame, and only those of rows
//! near the visible ones stay held. What was read is kept while the window is
//! open and dropped when it closes.
//!
//! It opens from the jobs list's "Open the journal" and from Window >
//! Journal, and counts as a dialog for the document's keys and the menus.
//! Escape closes it when no other dialog, text field or menu has the
//! keys. Test machine jobs show only with the Developer switch on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, mpsc};

use egui::{Align, Layout, Rect, RichText, Sense, Ui, Vec2, pos2, vec2};
use flatcraft_engine::cutlog::{self, CutEntry, CutLog, JobEnd};
use flatcraft_engine::journal::{self, EndKind, Filter, Sort};

use super::groups::card;
use super::icons::Icon;
use super::jobs_window;
use super::metrics;
use super::outcome;
use super::theme::Tokens;
use super::{FlatCraftApp, IconLook, icon_button, lock};

// ---------------------------------------------------------------- texts

/// The window's title.
pub const TITLE: &str = "Journal";
/// The accessible name of the ×.
pub const CLOSE_NAME: &str = "Close Journal";
/// The card of the ×.
pub const CLOSE_HINT: &str = "Closes the journal. Escape closes it too. Closing removes nothing.";
/// What the table says until the journal is read.
pub const LOADING: &str = "Loading the journal...";
/// What the table says when the journal has no job.
pub const EMPTY: &str =
    "No jobs in the journal yet. Every job you send lands here, so you can make it again later.";
/// What the table says when the journal could not be read.
pub const FAILED_READ: &str = "The journal could not be read. Close it and open it again.";
/// How many row pictures the window holds at most.
pub const THUMBS_KEPT: usize = 96;
/// How many row pictures a frame decodes at most; the rest come in the
/// next frames.
pub const DECODES_PER_FRAME: usize = 8;
/// The rows above and below the visible ones whose pictures stay held.
/// The window shows at most 21 rows (720 pt), so 21 + 2 × 32 stays under
/// [`THUMBS_KEPT`].
const THUMB_MARGIN: usize = 32;
/// The column heads.
pub const COL_WHEN: &str = "When";
pub const COL_DOCUMENT: &str = "Document";
pub const COL_MACHINE: &str = "Machine";
pub const COL_MATERIAL: &str = "Material";
pub const COL_END: &str = "How it ended";
pub const COL_RATING: &str = "Rating";

// ---------------------------------------------------------------- sizes

/// The window's size on a large screen (a fixed size, see
/// docs/design/ui-rules.md).
const SIZE: Vec2 = vec2(1180.0, 720.0);
/// The detail area on the right.
const DETAIL_W: f32 = 320.0;
/// The columns (fixed sizes, see docs/design/ui-rules.md). Each holds the
/// room before its text ([`GAP`]), so together with the thumbnail they
/// fill the table of a window at [`SIZE`].
const WHEN_W: f32 = 128.0;
const DOC_W: f32 = 176.0;
const MACHINE_W: f32 = 128.0;
const MATERIAL_W: f32 = 144.0;
const END_W: f32 = 136.0;
const RATING_W: f32 = 88.0;
/// The thumbnail, a square.
const THUMB: f32 = metrics::ROW;
/// A row is as high as a row of the jobs list.
const ROW_H: f32 = jobs_window::ROW_H;
/// The room before a column's text.
const GAP: f32 = metrics::SPACE_8;
const PAD: f32 = metrics::WINDOW_PAD;
const BAR: f32 = metrics::WINDOW_BAR;
const MARGIN: f32 = metrics::SPACE_16;

/// The window's size on a screen of `screen`.
pub fn window_size(screen: Vec2) -> Vec2 {
    SIZE.min(screen - vec2(2.0 * MARGIN, 2.0 * MARGIN))
}

/// The widths of the columns that change with the window: Document takes
/// what the others leave; Material, then Machine, give way when Document
/// would get less than [`DOC_W`].
#[derive(Debug, Clone, Copy, PartialEq)]
struct Cols {
    doc: f32,
    machine: Option<f32>,
    material: Option<f32>,
}

fn columns(width: f32) -> Cols {
    let fixed = THUMB + WHEN_W + END_W + RATING_W;
    // Half a point of slack for a window drawn at exactly its size.
    let fits = |others: f32| width - fixed - others + 0.5 >= DOC_W;
    let material = fits(MACHINE_W + MATERIAL_W);
    let machine = material || fits(MACHINE_W);
    let others = if material { MATERIAL_W } else { 0.0 } + if machine { MACHINE_W } else { 0.0 };
    Cols {
        doc: (width - fixed - others).max(0.0),
        machine: machine.then_some(MACHINE_W),
        material: material.then_some(MATERIAL_W),
    }
}

// ---------------------------------------------------------------- state

/// What reads the journal: [`cutlog::read_all`], or a test's stand-in.
pub type Reader = Arc<dyn Fn(&Path) -> CutLog + Send + Sync>;

/// The Journal's state in the window.
pub struct JournalWindow {
    pub open: bool,
    /// Where the window was drawn last frame.
    pub rect: Option<Rect>,
    /// At the end of the last frame a text field or a menu had the keys:
    /// that Escape was theirs.
    keys_taken: bool,
    reader: Reader,
    /// The session's cut log the last read was started for: when the
    /// session holds another one, the journal changed and is read again.
    read_for: Option<Arc<CutLog>>,
    /// The read under way, the latest one. A newer read replaces it, and
    /// the older one's result then has nowhere to go.
    pending: Option<mpsc::Receiver<Arc<CutLog>>>,
    /// The journal as last read.
    log: Option<Arc<CutLog>>,
    /// What the rows were built from: the read (held, so a new read is a
    /// new log) and the Developer switch.
    built: Option<(Arc<CutLog>, bool)>,
    /// The listed entries, as indexes into `log.entries`, in order.
    shown: Vec<usize>,
    /// The ids of the listed entries, in order.
    ids: Vec<String>,
    /// The config dir the last read was made in, for the thumbnails.
    config_dir: PathBuf,
    /// The decoded thumbnails, by entry id; `None` when there is none.
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    /// How many pictures this frame may still decode.
    decodes_left: usize,
    /// The last read failed (the reader panicked or no thread started):
    /// no read is tried again until the cut log changes or the window
    /// opens again.
    failed: bool,
}

impl Default for JournalWindow {
    fn default() -> Self {
        JournalWindow {
            open: false,
            rect: None,
            keys_taken: false,
            reader: Arc::new(cutlog::read_all),
            read_for: None,
            pending: None,
            log: None,
            built: None,
            shown: Vec::new(),
            ids: Vec::new(),
            config_dir: PathBuf::new(),
            thumbs: HashMap::new(),
            decodes_left: DECODES_PER_FRAME,
            failed: false,
        }
    }
}

impl std::fmt::Debug for JournalWindow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JournalWindow")
            .field("open", &self.open)
            .field("loading", &self.loading())
            .field("rows", &self.ids.len())
            .finish_non_exhaustive()
    }
}

impl JournalWindow {
    /// Opens the window. The journal is read on the next frame.
    pub fn show(&mut self) {
        self.open = true;
        self.read_for = None;
    }

    /// Reads the journal with `reader` in place of [`cutlog::read_all`]
    /// (tests).
    #[doc(hidden)]
    pub fn with_reader(mut self, f: Reader) -> Self {
        self.reader = f;
        self
    }

    /// Closes the window and drops what was read.
    pub(crate) fn close(&mut self) {
        let reader = Arc::clone(&self.reader);
        *self = JournalWindow::default().with_reader(reader);
    }

    /// The ids of the listed entries, in order.
    pub fn rows(&self) -> &[String] {
        &self.ids
    }

    /// The window is open and the journal not read yet (nor failed).
    pub fn loading(&self) -> bool {
        self.open && self.log.is_none() && !self.failed
    }

    /// The entry `id` as read, also a removed one.
    pub fn loaded(&self, id: &str) -> Option<&CutEntry> {
        let log = self.log.as_ref()?;
        log.entries
            .iter()
            .chain(&log.removed_entries)
            .find(|e| e.id == id)
    }

    /// Starts a read of the journal in `config_dir` on a thread of its
    /// own. It replaces the read under way.
    fn start_read(&mut self, ctx: &egui::Context, config_dir: PathBuf) {
        let (tx, rx) = mpsc::channel();
        let reader = Arc::clone(&self.reader);
        let ctx = ctx.clone();
        let started = std::thread::Builder::new()
            .name("flatcraft-journal-read".into())
            .spawn(move || {
                let log = reader(&config_dir);
                // Gone when a newer read started or the window closed.
                if tx.send(Arc::new(log)).is_ok() {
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
            Ok(log) => {
                self.log = Some(log);
                self.pending = None;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            // The reader panicked: say so, and do not try again by itself.
            Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                self.failed = true;
            }
        }
    }

    /// Lists the entries of the last read again when it or the Developer
    /// switch changed. `now` and `tz` give the day for the When filter.
    fn build(&mut self, developer: bool, now: jiff::Timestamp, tz: &jiff::tz::TimeZone) {
        let Some(log) = &self.log else { return };
        if self
            .built
            .as_ref()
            .is_some_and(|(l, d)| Arc::ptr_eq(l, log) && *d == developer)
        {
            return;
        }
        let filter = Filter {
            developer,
            ..Filter::default()
        };
        self.shown = journal::select(&log.entries, &filter, Sort::default(), now, tz);
        self.ids = self
            .shown
            .iter()
            .map(|&i| log.entries[i].id.clone())
            .collect();
        self.built = Some((Arc::clone(log), developer));
        let ids: std::collections::HashSet<&String> = self.ids.iter().collect();
        self.thumbs.retain(|k, _| ids.contains(k));
    }

    /// Lets go of the pictures of rows more than [`THUMB_MARGIN`] rows
    /// away from the visible `rows` (indexes into the listed rows).
    fn keep_thumbs_near(&mut self, rows: std::ops::Range<usize>) {
        let from = rows.start.saturating_sub(THUMB_MARGIN);
        let to = (rows.end + THUMB_MARGIN).min(self.ids.len());
        let near: std::collections::HashSet<&String> = self.ids[from..to].iter().collect();
        self.thumbs.retain(|k, _| near.contains(k));
    }

    /// How many row pictures are held (tests).
    #[doc(hidden)]
    pub fn thumbs_held(&self) -> usize {
        self.thumbs.values().filter(|t| t.is_some()).count()
    }

    /// The size in pixels of the held picture of the row `id` (tests).
    #[doc(hidden)]
    pub fn thumb_size(&self, id: &str) -> Option<[usize; 2]> {
        self.thumbs
            .get(id)?
            .as_ref()
            .map(egui::TextureHandle::resolution)
    }

    /// The thumbnail of `e`, decoded once while its row is near the
    /// visible ones, at most [`DECODES_PER_FRAME`] a frame.
    fn thumb(&mut self, ctx: &egui::Context, e: &CutEntry) -> Option<egui::TextureHandle> {
        if let Some(t) = self.thumbs.get(&e.id) {
            return t.clone();
        }
        let file = cutlog::thumbnail_path(&self.config_dir, e);
        if file.is_some() {
            if self.decodes_left == 0 {
                // Its turn comes in a next frame.
                ctx.request_repaint();
                return None;
            }
            self.decodes_left -= 1;
        }
        let tex = file.and_then(|p| std::fs::read(p).ok()).and_then(|b| {
            jobs_window::decode_thumbnail(ctx, &b, format!("flatcraft-journal-entry-{}", e.id))
        });
        self.thumbs.insert(e.id.clone(), tex.clone());
        tex
    }
}

// ---------------------------------------------------------------- texts of a row

/// The local date and time of a cut log time, like "2026-12-18 14:05";
/// a text that is not a time shows as it is.
fn when_text(date: &str, tz: &jiff::tz::TimeZone) -> String {
    date.parse::<jiff::Timestamp>().map_or_else(
        |_| date.to_string(),
        |ts| tz.to_datetime(ts).strftime("%Y-%m-%d %H:%M").to_string(),
    )
}

/// How the job ended, in the jobs list's words.
fn end_word(kind: EndKind) -> &'static str {
    match kind {
        EndKind::Done => jobs_window::DONE,
        EndKind::Failed => jobs_window::FAILED,
        EndKind::Stopped => jobs_window::STOPPED,
        EndKind::CancelledAtPlotter => jobs_window::CANCELLED_AT_PLOTTER,
    }
}

// ---------------------------------------------------------------- drawing

/// What the person asked for in the window this frame.
enum Do {
    Close,
}

/// A cell of `w` points in a row; its content starts [`GAP`] in.
fn cell<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    let (rect, _) = ui.allocate_exact_size(vec2(w, ROW_H), Sense::hover());
    let inner = Rect::from_min_max(
        pos2((rect.left() + GAP).min(rect.right()), rect.top()),
        rect.max,
    );
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            ui.set_clip_rect(inner.intersect(ui.clip_rect()));
            add(ui)
        },
    )
    .inner
}

/// A text in a cell, cut short with "..." when it is too long.
fn text(ui: &mut Ui, text: RichText) -> egui::Response {
    ui.add(egui::Label::new(text).truncate())
}

/// The column heads.
fn heads(ui: &mut Ui, t: &Tokens, cols: Cols) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (_, _) = ui.allocate_exact_size(vec2(THUMB, ROW_H), Sense::hover());
        let add = |ui: &mut Ui, head: &str, w: f32| {
            cell(ui, w, |ui| {
                text(
                    ui,
                    RichText::new(head)
                        .font(metrics::caption())
                        .color(t.text_dim),
                );
            });
        };
        add(ui, COL_WHEN, WHEN_W);
        add(ui, COL_DOCUMENT, cols.doc);
        if let Some(w) = cols.machine {
            add(ui, COL_MACHINE, w);
        }
        if let Some(w) = cols.material {
            add(ui, COL_MATERIAL, w);
        }
        add(ui, COL_END, END_W);
        add(ui, COL_RATING, RATING_W);
    });
}

fn row_ui(
    ui: &mut Ui,
    t: &Tokens,
    tex: Option<egui::TextureHandle>,
    e: &CutEntry,
    cols: Cols,
    tz: &jiff::tz::TimeZone,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.set_height(ROW_H);
        ui.allocate_ui_with_layout(
            vec2(THUMB, ROW_H),
            Layout::left_to_right(Align::Center),
            |ui| jobs_window::picture(ui, t, tex),
        );
        cell(ui, WHEN_W, |ui| {
            text(ui, RichText::new(when_text(&e.date, tz)).color(t.text_dim));
        });
        cell(ui, cols.doc, |ui| {
            text(ui, RichText::new(&e.document).color(t.text).strong());
        });
        if let Some(w) = cols.machine {
            cell(ui, w, |ui| {
                text(
                    ui,
                    RichText::new(journal::machine_name(e)).color(t.text_dim),
                );
            });
        }
        if let Some(w) = cols.material {
            cell(ui, w, |ui| {
                text(ui, RichText::new(&e.material).color(t.text_dim));
            });
        }
        cell(ui, END_W, |ui| {
            let kind = journal::end_kind(e);
            let word = end_word(kind);
            match (&e.end, kind) {
                (Some(JobEnd::Failed { reason }), _) => {
                    let r = text(ui, RichText::new(word).color(t.warn_text));
                    card(&r, word, reason, None, false);
                }
                (_, EndKind::CancelledAtPlotter) => {
                    let not_sent = jobs_window::not_sent_of(e);
                    let r = text(ui, RichText::new(word).color(t.text_dim));
                    card(
                        &r,
                        word,
                        &jobs_window::cancelled_card(not_sent),
                        None,
                        false,
                    );
                }
                (_, EndKind::Stopped) => {
                    text(ui, RichText::new(word).color(t.text_dim));
                }
                _ => {
                    text(ui, RichText::new(word).color(t.text));
                }
            }
        });
        cell(ui, RATING_W, |ui| match outcome::rating_word(e) {
            Some(word) => {
                let r = text(ui, RichText::new(word).color(t.text));
                card(&r, word, &outcome::rating_card(e), None, false);
            }
            None => {
                let r = text(ui, RichText::new(jobs_window::NOT_RATED).color(t.text_dim));
                // An entry without its end (0.1.0) shows Done: the card
                // that says it did not finish would contradict that.
                if let Some(why) = outcome::why_not_rated(e).filter(|_| e.end.is_some()) {
                    card(&r, jobs_window::NOT_RATED, why, None, false);
                }
            }
        });
    });
}

/// Draws the window and returns what the person asked for.
fn draw(ctx: &egui::Context, app: &mut FlatCraftApp, tz: &jiff::tz::TimeZone) -> Vec<Do> {
    let mut out = Vec::new();
    let t = app.tokens;
    // Escape closes the window, unless a text field, a menu or a dialog
    // over it has it.
    let others = super::other_modal_open(&app.ui) || app.ui.start_check.open.is_some();
    let st = &mut app.ui.journal;
    let idle = !st.keys_taken && !ctx.egui_wants_keyboard_input() && !egui::Popup::is_any_open(ctx);
    let size = window_size(ctx.content_rect().size());
    let frame = egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
        .corner_radius(t.ribbon_radius * 3)
        .inner_margin(0);
    let modal = egui::Modal::new(egui::Id::unique("flatcraft-journal-window"))
        .frame(frame)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            st.rect = Some(rect);
            let header = Rect::from_min_size(rect.min, vec2(size.x, BAR));
            let body = Rect::from_min_max(pos2(rect.left(), header.bottom()), rect.max);
            let stroke = egui::Stroke::new(metrics::HAIRLINE, t.border);
            ui.painter().hline(rect.x_range(), header.bottom(), stroke);
            ui.painter().text(
                pos2(header.left() + PAD, header.center().y),
                egui::Align2::LEFT_CENTER,
                TITLE,
                metrics::title(),
                t.text,
            );
            let title = ui.interact(
                header,
                egui::Id::unique("flatcraft-journal-title"),
                Sense::hover(),
            );
            title.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, TITLE));
            let x_rect = Rect::from_center_size(
                pos2(
                    header.right() - metrics::CLOSE_INSET - metrics::CLOSE_BUTTON / 2.0,
                    header.center().y,
                ),
                Vec2::splat(metrics::CLOSE_BUTTON),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(x_rect), |ui| {
                let x = icon_button(
                    ui,
                    Icon::Close,
                    IconLook::Flat,
                    CLOSE_NAME,
                    CLOSE_HINT,
                    None,
                );
                if x.clicked() {
                    out.push(Do::Close);
                }
            });
            let inner = body.shrink2(vec2(PAD, metrics::SPACE_12));
            // The table on the left, the detail area on the right.
            let split = (inner.right() - DETAIL_W).max(inner.left());
            let table = Rect::from_min_max(inner.min, pos2(split, inner.bottom()));
            ui.painter().vline(split, body.y_range(), stroke);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(table)
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_clip_rect(table.intersect(ui.clip_rect()));
                    let cols = columns(table.width());
                    heads(ui, &t, cols);
                    let line = ui.cursor().top();
                    ui.painter().hline(table.x_range(), line, stroke);
                    let Some(log) = st.log.clone() else {
                        let say = if st.failed { FAILED_READ } else { LOADING };
                        ui.add_space(metrics::SPACE_8);
                        ui.label(RichText::new(say).color(t.text_dim));
                        return;
                    };
                    if st.shown.is_empty() {
                        ui.add_space(metrics::SPACE_8);
                        ui.label(RichText::new(EMPTY).color(t.text_dim));
                        return;
                    }
                    // No room between rows, set before `show_rows`: it
                    // counts a row as ROW_H plus this spacing.
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let shown = st.shown.clone();
                    egui::ScrollArea::vertical()
                        .id_salt("flatcraft-journal-rows")
                        .auto_shrink([false, false])
                        .show_rows(ui, ROW_H, shown.len(), |ui, range| {
                            for &i in &shown[range.clone()] {
                                let e = &log.entries[i];
                                let tex = st.thumb(ui.ctx(), e);
                                ui.push_id(&e.id, |ui| row_ui(ui, &t, tex, e, cols, tz));
                            }
                            st.keep_thumbs_near(range);
                        });
                },
            );
        });
    if idle
        && !others
        && modal.is_top_modal
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
    {
        out.push(Do::Close);
    }
    st.keys_taken = ctx.egui_wants_keyboard_input() || egui::Popup::is_any_open(ctx);
    out
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Opens the journal (the jobs list's "Open the journal", Window >
    /// Journal). The jobs list closes: one window at a time.
    pub(crate) fn open_journal(&mut self) {
        self.ui.jobs.close();
        self.ui.journal.show();
    }

    /// Reads the journal again when the session's cut log changed, takes
    /// a read that came in and lists its entries, while the window is
    /// open. Never call it while holding the session lock.
    fn pump_journal(&mut self, ctx: &egui::Context, tz: &jiff::tz::TimeZone) {
        let (log, config_dir, developer) = {
            let s = lock(&self.session);
            (s.cut_log(), s.config_dir.clone(), s.prefs.developer)
        };
        let now = (self.wall_clock)()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|d| jiff::Timestamp::from_second(i64::try_from(d.as_secs()).ok()?).ok())
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH);
        let w = &mut self.ui.journal;
        if !w.read_for.as_ref().is_some_and(|l| Arc::ptr_eq(l, &log)) {
            w.read_for = Some(log);
            w.config_dir = config_dir.clone();
            w.start_read(ctx, config_dir);
        }
        w.take_read();
        w.decodes_left = DECODES_PER_FRAME;
        w.build(developer, now, tz);
    }

    /// Draws the journal while it is open and does what the person asked
    /// for.
    pub(crate) fn journal_window(&mut self, ctx: &egui::Context) {
        if !self.ui.journal.open {
            return;
        }
        let tz = jiff::tz::TimeZone::system();
        self.pump_journal(ctx, &tz);
        let asked = draw(ctx, self, &tz);
        if asked.iter().any(|a| matches!(a, Do::Close)) {
            self.ui.journal.close();
            ctx.request_repaint();
        }
    }
}
