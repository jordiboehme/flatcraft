//! The Debug panel: the byte log of this session, the listing of the
//! current job, the device status and a viewer for capture fixtures.
//!
//! The byte log holds up to 100 000 rows, so only its tail is copied,
//! and only when it changed, in one walk under the log's lock; decoding
//! happens after the lock is released.

use crate::ui::metrics;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use egui::{RichText, Ui};
use flatcraft_device::capture::{CaptureRecord, read_jsonl};
use flatcraft_device::{Dir, TransportSpec};
use flatcraft_engine::JobResult;
use flatcraft_engine::debug_export::{self, ExportFormat, ExportOptions, ExportRow};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::log::LogRow;

use super::theme::Tokens;
use super::{Action, FlatCraftApp, lock};

/// Most byte log rows the panel shows (the newest ones).
pub const MAX_ROWS: usize = 5000;
/// Longest hex text in a row, in characters.
pub const HEX_CHARS: usize = 48;

/// The "All jobs" entry of the Job list.
pub const ALL_JOBS: &str = "All jobs";
/// The name of the Job list above the byte log.
pub const JOB_FILTER: &str = "Job";
/// The card of the Job list.
pub const JOB_FILTER_CARD: &str = "Shows only the rows of one job: its bytes and its start and end lines. Copy and Export take what this tab shows.";
/// The title of a start or end line's card.
pub const MARKER_TITLE: &str = "Job line";
/// The card of a start or end line.
pub const MARKER_CARD: &str = "A job starts or ends here. The start line names the job, its step, the machine and the plotter with its serial, the plotter's own number. The end line says how the job ended. The rows between are the bytes that job sent and read.";
/// Why the Job list is dimmed.
pub const NO_JOBS_YET: &str = "No job has sent bytes yet.";
/// The Copy button of each tab.
pub const COPY: &str = "Copy";
/// The Export menu of each tab.
pub const EXPORT: &str = "Export...";
/// The card of Copy.
pub const COPY_CARD: &str = "Copies the rows to the clipboard as plain text: one row per line, the columns split by tabs (time, direction, the full hex and what it means). Pick rows first to copy only those: click, Shift-click for a range, Cmd-click or Ctrl-click to add one. Pastes neatly into an issue or a spreadsheet. Serial numbers stay out.";
/// The card of Export...
pub const EXPORT_CARD: &str = "Saves the rows to a file: Text (the same as Copy), CSV for a spreadsheet, or JSONL in the shape File Output writes as .bytelog.jsonl, so our tools can read it. With a job picked, only that job goes in. Serial numbers stay out of the file.";
/// The card of the Text item of Export...
pub const TEXT_CARD: &str = "A plain text file, the same as Copy: one row per line, the columns split by tabs. Good for reading or pasting into an issue.";
/// The card of the CSV item of Export...
pub const CSV_CARD: &str = "A CSV file that opens in a spreadsheet, one row per line, so you can sort and filter the bytes.";
/// The card of the JSONL item of Export...
pub const JSONL_CARD: &str = "A .bytelog.jsonl file in the shape File Output writes, one row per line. FlatCraft can open it again as a capture in the Capture tab.";

/// The card of an Export... item.
pub fn format_card(f: ExportFormat) -> &'static str {
    match f {
        ExportFormat::Text => TEXT_CARD,
        ExportFormat::Csv => CSV_CARD,
        ExportFormat::Jsonl => JSONL_CARD,
    }
}

/// What an empty tab says, and why Copy and Export are dimmed there.
pub const NOTHING_YET: &str = "Nothing here yet.";
/// The Clear button of each tab.
pub const CLEAR: &str = super::jobs_window::CLEAR;
/// What Clear turns into until the window closes.
pub const UNDO_CLEAR: &str = super::jobs_window::UNDO_CLEAR;
/// The card of Clear on the Byte log.
pub const BYTE_LOG_CLEAR_CARD: &str = "Wipes this view clean, Etch A Sketch style, so the next job starts on an empty page. Nothing is deleted: Undo clear brings the rows back, and a debug report still has them. Export first if you want a copy.";
/// The card of Clear on the Listing.
pub const LISTING_CLEAR_CARD: &str = "Clears the last sent listing from this view until the next send. The files File Output wrote stay where they are.";
/// The card of Clear on the Capture tab.
pub const CAPTURE_CLEAR_CARD: &str =
    "Closes the capture in this view. The file stays on disk, and Undo clear opens it again.";
/// The card of Undo clear.
pub const UNDO_CLEAR_CARD: &str = super::jobs_window::UNDO_CLEAR_CARD;
/// Why Clear is dimmed on the preview listing.
pub const PREVIEW_NO_CLEAR: &str = "The preview follows your document, so there is nothing to clear. Pick Last sent to clear that one.";
/// What the Last sent listing says after a Clear.
pub const LISTING_CLEARED: &str = "Cleared. The next send shows up here.";

/// The button that saves a debug report.
pub const SAVE_REPORT: &str = "Save debug report...";
/// The card of Save debug report...
pub const SAVE_REPORT_CARD: &str = "Packs everything we need to chase a plotter bug into one zip: version, system, your machine and its preset, the material, the USB devices FlatCraft sees, the byte log, the last listing, the status timeline and the newest cut log entries. Serial numbers and your home folder are left out, and your own names for machines, presets and materials are swapped for placeholders. Job and document names stay in, so we can tell the jobs apart. Attach the zip to a bug report on GitHub.";
/// The box that puts the design into the report.
pub const ADD_DESIGN: &str = "Add the design file";
/// The card of Add the design file.
pub const ADD_DESIGN_CARD: &str = "Puts the open document into the report as design.flatcraft, so we can cut exactly what you cut. It shows your design, so only tick it if you are happy to share it.";
/// The second half of the card of Add the design file: what the report
/// cleans inside the design file (`debug_report::DESIGN_PICTURES_NOTE`
/// says it in the report, after the fact).
pub const ADD_DESIGN_CLEANED: &str = "Inside it, FlatCraft cleans text files it can read, like SVG, of your home folder and names. Pictures and PDFs go in as they are.";
/// Why Add the design file is dimmed.
pub const ADD_DESIGN_EMPTY: &str = "The document is empty, so there is no design to add yet.";
/// The box that keeps the serial numbers in the report.
pub const ADD_SERIALS: &str = "Add serial numbers";
/// The card of Add serial numbers.
pub const ADD_SERIALS_CARD: &str = "Keeps the serial numbers of your plotters in the report. Only needed when two plotters of the same model behave differently.";
/// Why Add serial numbers is dimmed.
pub const NO_SERIALS: &str =
    "FlatCraft knows no serial number right now: no plotter with one is saved or plugged in.";

/// What a table row holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    /// Bytes sent or read.
    Bytes,
    /// The start or the end of a job: one full-width line.
    Marker,
}

/// One row of the byte log or capture table.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// The session log's sequence number of the row; in a capture, the
    /// record's index.
    pub seq: u64,
    pub kind: RowKind,
    /// The job the row belongs to, if any.
    pub job: Option<JobId>,
    pub time: String,
    pub dir: &'static str,
    pub hex: String,
    /// What the bytes mean; for a marker, its whole line.
    pub meaning: String,
}

/// Which rows the Byte log tab shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum JobFilter {
    #[default]
    All,
    Job(JobId),
}

/// The Job list's entry of a job: `Job #3 "square"`, or `Job #3` when
/// no start or end line named it.
pub fn job_label((id, name): &(JobId, String)) -> String {
    let bare = format!("Job #{}", id.0);
    if *name == bare {
        bare
    } else {
        format!("{bare} \"{name}\"")
    }
}

/// Lower-case hex, shortened with "..." past [`HEX_CHARS`].
fn short_hex(bytes: &[u8]) -> String {
    let mut s = flatcraft_device::bytelog::hex(bytes);
    if s.len() > HEX_CHARS {
        s.truncate(HEX_CHARS);
        s.push_str("...");
    }
    s
}

/// A byte row (`seq` 0, no job: the caller sets them).
pub fn row(t_s: f64, dir: Dir, bytes: &[u8]) -> Row {
    Row {
        seq: 0,
        kind: RowKind::Bytes,
        job: None,
        time: format!("{t_s:.3} s"),
        dir: match dir {
            Dir::Out => "out",
            Dir::In => "in",
        },
        hex: short_hex(bytes),
        meaning: debug_export::meaning(dir, bytes),
    }
}

/// The table row of session log row `seq`. A marker shows the plotter's
/// serial: the window is the only place that does.
fn log_row(seq: u64, r: &LogRow, tz: &jiff::tz::TimeZone) -> Row {
    match r {
        LogRow::Bytes { job, entry, .. } => Row {
            seq,
            job: *job,
            ..row(entry.t_ms as f64 / 1000.0, entry.dir, &entry.bytes)
        },
        LogRow::Marker(m) => Row {
            seq,
            kind: RowKind::Marker,
            job: Some(m.job),
            time: String::new(),
            dir: "marker",
            hex: String::new(),
            meaning: debug_export::marker_text(m, tz, true),
        },
    }
}

/// The tab the panel shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DebugTab {
    #[default]
    ByteLog,
    Listing,
    Capture,
}

impl DebugTab {
    const ALL: [DebugTab; 3] = [DebugTab::ByteLog, DebugTab::Listing, DebugTab::Capture];

    fn name(self) -> &'static str {
        match self {
            DebugTab::ByteLog => "Byte log",
            DebugTab::Listing => "Listing",
            DebugTab::Capture => "Capture",
        }
    }

    /// The title of the tab's save dialog.
    pub fn export_title(self) -> &'static str {
        match self {
            DebugTab::ByteLog => "Export the byte log",
            DebugTab::Listing => "Export the listing",
            DebugTab::Capture => "Export the capture",
        }
    }

    /// The tab's word in a suggested file name.
    pub fn file_word(self) -> &'static str {
        match self {
            DebugTab::ByteLog => "byte-log",
            DebugTab::Listing => "listing",
            DebugTab::Capture => "capture",
        }
    }
}

/// Which listing the Listing tab shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ListingView {
    /// The job the Cut workspace planned for the document as it is now.
    #[default]
    Preview,
    /// The job last sent from the active document (`DocState::last_sent`).
    LastSent,
}

/// A capture fixture opened in the viewer.
#[derive(Debug, Clone, Default)]
pub struct Capture {
    pub name: String,
    pub rows: Vec<Row>,
    /// The records themselves: the rows' hex is cut short, Copy and
    /// Export take the full bytes from here.
    pub records: Vec<CaptureRecord>,
}

/// What Undo clear puts back: one per opening of the window.
#[derive(Debug, Clone)]
pub enum DebugUndo {
    /// The Byte log's `log_from` before the Clear.
    ByteLog { from: u64 },
    /// The Listing's `listing_cleared` before the Clear.
    Listing { key: Option<(u64, u64)> },
    /// The capture the Clear closed.
    Capture(Capture),
}

/// What the Debug panel remembers between frames.
#[derive(Debug, Clone, Default)]
pub struct DebugState {
    pub tab: DebugTab,
    /// `SessionLog::revision` of the log the rows were made from.
    log_key: Option<u64>,
    pub log_rows: Vec<Row>,
    /// Rows of the log since the last Clear, including those past the
    /// table's tail.
    pub log_len: usize,
    /// The jobs of the whole log, oldest first, for the Job list.
    pub jobs: Vec<(JobId, String)>,
    pub job_filter: JobFilter,
    /// Where the Debug window stood this frame; `None` while it is closed.
    /// The notices keep clear of it.
    pub window_rect: Option<egui::Rect>,
    pub capture: Option<Capture>,
    pub listing: ListingView,
    /// The active document's last sent job, shared with the engine (one `Arc`), refreshed when `last_sent_rev` changes.
    pub last_sent: Option<Arc<JobResult>>,
    /// Document id and `last_sent_rev` the copy was made from.
    last_sent_key: Option<(u64, u64)>,
    /// The picked rows of the shown tab: session log seqs on the Byte
    /// log, line or record indexes on Listing and Capture. Cleared when
    /// the tab, the job filter, the listing or the capture changes.
    pub selected: BTreeSet<u64>,
    /// The row a Shift-click range starts from.
    pub anchor: Option<u64>,
    /// What the selection was made in: (tab, job filter, listing view).
    selection_key: Option<(DebugTab, JobFilter, ListingView)>,
    /// The listed job the selection was made in. Held, so a new job can
    /// never share its address.
    selection_job: Option<Arc<JobResult>>,
    /// The Byte log's Clear: rows with a `seq` below it are hidden. Only
    /// the view moves; the session log keeps every row.
    pub log_from: u64,
    /// The `last_sent_key` the Listing's Clear hid; a new send shows again.
    pub listing_cleared: Option<(u64, u64)>,
    /// What Undo clear puts back. Dropped when the window closes.
    pub undo: Option<DebugUndo>,
    /// The report's "Add the design file" box. In memory only, off at
    /// start.
    pub report_design: bool,
    /// The report's "Add serial numbers" box. In memory only, off at start.
    pub report_serials: bool,
    /// The active document has objects, so there is a design to add.
    pub design_available: bool,
    /// A saved machine or a plotter plugged in has a serial number.
    pub serials_known: bool,
}

impl DebugState {
    /// Copies the tail of the session log and its jobs when it changed,
    /// in one walk under the log's lock, and decodes the rows after the
    /// lock is released. Rows arrive while a job runs, so this also runs
    /// then.
    pub fn refresh_log(&mut self, app_session: &flatcraft_mcp::SharedSession) {
        // The rows the job runner's steps logged, read without the
        // session lock.
        let runner = std::sync::Arc::clone(&lock(app_session).jobs);
        let from = self.log_from;
        let fresh = runner.with_log(|log| {
            let key = Some(log.revision());
            if key == self.log_key {
                return None;
            }
            self.log_key = key;
            // The rows a Clear hid are left out of the view.
            let first = log.revision() - log.len() as u64;
            let start = from.max(first);
            let shown = (log.revision() - start.min(log.revision())) as usize;
            self.log_len = shown;
            let skip = shown.saturating_sub(MAX_ROWS);
            let mut tail = Vec::with_capacity(shown - skip);
            let mut with_rows = BTreeSet::new();
            // One walk: the jobs of the whole log (named from lines a
            // Clear hid too), the tail on the way.
            let jobs = debug_export::jobs_in(log.rows().map(|(seq, r)| {
                if seq >= start {
                    if let Some(id) = job_of(r) {
                        with_rows.insert(id.0);
                    }
                    if seq - start >= skip as u64 {
                        tail.push((seq, r.clone()));
                    }
                }
                r
            }));
            // The Job list names only the jobs that still show rows.
            let jobs: Vec<_> = jobs
                .into_iter()
                .filter(|(id, _)| with_rows.contains(&id.0))
                .collect();
            Some((tail, jobs))
        });
        if let Some((tail, jobs)) = fresh {
            let tz = jiff::tz::TimeZone::system();
            self.log_rows = tail.iter().map(|(seq, r)| log_row(*seq, r, &tz)).collect();
            if let JobFilter::Job(id) = self.job_filter
                && !jobs.iter().any(|(j, _)| *j == id)
            {
                // Its rows left the log.
                self.job_filter = JobFilter::All;
            }
            self.jobs = jobs;
        }
    }

    /// Whether the report's two boxes apply now: the active document has
    /// objects; a saved machine or a plotter in the last USB listing has a
    /// serial (a blank one is none). Reads no USB.
    pub fn refresh_report(&mut self, session: &flatcraft_mcp::SharedSession) {
        // Per frame while the panel is open, as `refresh_last_sent` does:
        // two cheap reads under the lock, no copy, no file, no USB.
        let s = lock(session);
        self.design_available = !s.doc().document.objects.is_empty();
        let real = |serial: Option<&str>| serial.is_some_and(|x| !x.trim().is_empty());
        self.serials_known = s.machines.list.iter().any(|m| real(m.serial.as_deref()))
            || flatcraft_engine::devices::lock(&s.devices)
                .found()
                .iter()
                .any(|f| real(f.serial.as_deref()));
        // A box that stops applying loses its tick: it must be ticked
        // again on purpose.
        self.report_design &= self.design_available;
        self.report_serials &= self.serials_known;
    }

    /// The report's switches as they apply now: a dimmed box counts as
    /// unticked, so a box ticked earlier never sneaks into a later report.
    pub fn report_switches(&self) -> (bool, bool) {
        (
            self.report_design && self.design_available,
            self.report_serials && self.serials_known,
        )
    }

    /// The rows the Byte log tab shows: the tail of the log, only the
    /// rows of the picked job when one is picked.
    pub fn shown_rows(&self) -> impl Iterator<Item = &Row> {
        filtered(&self.log_rows, self.job_filter)
    }

    /// Forgets the selection.
    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    /// Clear on `tab`: the Byte log hides the rows up to `revision` (the
    /// session log's), the Listing hides the last sent listing until the
    /// next send, the Capture tab closes its capture. Nothing is deleted;
    /// Undo clear puts it back. Forgets the selection.
    pub fn clear(&mut self, tab: DebugTab, revision: u64) {
        let undo = match tab {
            DebugTab::ByteLog => {
                let from = std::mem::replace(&mut self.log_from, revision);
                self.log_key = None;
                DebugUndo::ByteLog { from }
            }
            DebugTab::Listing => {
                if self.listing != ListingView::LastSent || self.last_sent_key.is_none() {
                    return;
                }
                let key = std::mem::replace(&mut self.listing_cleared, self.last_sent_key);
                DebugUndo::Listing { key }
            }
            DebugTab::Capture => match self.capture.take() {
                Some(c) => DebugUndo::Capture(c),
                None => return,
            },
        };
        self.undo = Some(undo);
        self.clear_selection();
    }

    /// Undo clear: puts back exactly what the last Clear hid.
    pub fn undo_clear(&mut self) {
        match self.undo.take() {
            Some(DebugUndo::ByteLog { from }) => {
                self.log_from = from;
                self.log_key = None;
            }
            Some(DebugUndo::Listing { key }) => self.listing_cleared = key,
            Some(DebugUndo::Capture(c)) => self.capture = Some(c),
            None => return,
        }
        self.clear_selection();
    }

    /// Whether Undo clear would bring back something `tab` shows: the
    /// Byte log's hidden rows, the last sent listing while the Last sent
    /// view still shows it cleared, the capture while none is open.
    fn undo_shows(&self, tab: DebugTab) -> bool {
        match (&self.undo, tab) {
            (Some(DebugUndo::ByteLog { .. }), DebugTab::ByteLog) => true,
            (Some(DebugUndo::Listing { .. }), DebugTab::Listing) => {
                self.listing == ListingView::LastSent && self.last_sent_cleared()
            }
            (Some(DebugUndo::Capture(_)), DebugTab::Capture) => self.capture.is_none(),
            _ => false,
        }
    }

    /// Whether the Listing's Clear hides the last sent job now.
    fn last_sent_cleared(&self) -> bool {
        self.listing_cleared.is_some() && self.listing_cleared == self.last_sent_key
    }

    /// Clears the selection when the tab, the job filter, the listing
    /// view or the listed job (`listed`, a new preview or another
    /// document) changed since it was made.
    fn keep_selection_in_view(&mut self, listed: Option<&Arc<JobResult>>) {
        let key = Some((self.tab, self.job_filter, self.listing));
        let listed = listed.filter(|_| self.tab == DebugTab::Listing);
        let same_job = match (listed, &self.selection_job) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if key != self.selection_key || !same_job {
            self.selection_key = key;
            self.selection_job = listed.cloned();
            self.clear_selection();
        }
    }
}

/// The rows of `rows` that `filter` lets through.
fn filtered(rows: &[Row], filter: JobFilter) -> impl Iterator<Item = &Row> {
    rows.iter().filter(move |r| match filter {
        JobFilter::All => true,
        JobFilter::Job(id) => r.job == Some(id),
    })
}

/// The job a session log row belongs to.
fn job_of(r: &LogRow) -> Option<JobId> {
    match r {
        LogRow::Bytes { job, .. } => *job,
        LogRow::Marker(m) => Some(m.job),
    }
}

/// The job the Listing tab shows: the last sent one or the preview.
fn listing_job(app: &FlatCraftApp) -> Option<Arc<JobResult>> {
    match app.ui.debug.listing {
        ListingView::LastSent => app
            .ui
            .debug
            .last_sent
            .clone()
            .filter(|_| !app.ui.debug.last_sent_cleared()),
        ListingView::Preview => app.ui.cut.job(),
    }
}

/// The text of the shown tab in `format` and how many rows it holds:
/// the selected rows when `selection` is set and rows are picked, else
/// every row the tab shows. The Byte log takes them from the session log
/// itself (all of it, not only the table's tail), the Capture tab from
/// its records. No serial goes in. `None` while the tab shows no rows;
/// `Err` when the tab has no such format (a listing as JSONL).
pub fn tab_text(
    app: &FlatCraftApp,
    format: ExportFormat,
    selection: bool,
) -> Option<Result<(String, usize), &'static str>> {
    let st = &app.ui.debug;
    let none = BTreeSet::new();
    let selected = if selection { &st.selected } else { &none };
    let tz = jiff::tz::TimeZone::system();
    let opts = ExportOptions::default();
    match st.tab {
        DebugTab::ByteLog => {
            let runner = Arc::clone(&lock(&app.session).jobs);
            let filter = st.job_filter;
            let from = st.log_from;
            // Copied under the log's lock, written after it is released:
            // a running job keeps logging meanwhile.
            let rows: Vec<(u64, LogRow)> = runner.with_log(|log| {
                log.rows()
                    .filter(|(seq, _)| *seq >= from)
                    .filter(|(_, r)| match filter {
                        JobFilter::All => true,
                        JobFilter::Job(id) => job_of(r) == Some(id),
                    })
                    .map(|(seq, r)| (seq, r.clone()))
                    .collect()
            });
            let rows: Vec<LogRow> = picked_or_all(rows, selected);
            let n = rows.len();
            (n > 0).then(|| {
                let rows = rows.iter().map(ExportRow::from);
                Ok((debug_export::export(rows, format, &tz, opts), n))
            })
        }
        DebugTab::Listing => {
            let job = listing_job(app)?;
            let lines: Vec<_> = picked_or_all(
                (0..).zip(job.job.listing.iter().cloned()).collect(),
                selected,
            );
            let n = lines.len();
            (n > 0).then(|| debug_export::listing(&lines, format).map(|t| (t, n)))
        }
        DebugTab::Capture => {
            let records: Vec<&CaptureRecord> =
                picked_or_all((0..).zip(&st.capture.as_ref()?.records).collect(), selected);
            let n = records.len();
            (n > 0).then(|| {
                let rows = records.into_iter().map(ExportRow::from);
                Ok((debug_export::export(rows, format, &tz, opts), n))
            })
        }
    }
}

/// The rows of `rows` (index, row) that `selected` picks, else all of
/// them: also when no pick matches a row any more (the log dropped it, a
/// shorter listing).
fn picked_or_all<T>(rows: Vec<(u64, T)>, selected: &BTreeSet<u64>) -> Vec<T> {
    let any = rows.iter().any(|(i, _)| selected.contains(i));
    rows.into_iter()
        .filter(|(i, _)| !any || selected.contains(i))
        .map(|(_, r)| r)
        .collect()
}

/// What Copy puts on the clipboard: the shown tab's selected rows, else
/// all its shown rows, as Text. Never the serial.
pub fn copy_text(app: &FlatCraftApp) -> Option<String> {
    tab_text(app, ExportFormat::Text, true)
        .and_then(Result::ok)
        .map(|(t, _)| t)
}

/// "12 rows", "1 row".
pub fn rows_word(n: usize) -> String {
    if n == 1 {
        "1 row".into()
    } else {
        format!("{n} rows")
    }
}

impl DebugState {
    /// Takes the active document's last sent job when its `last_sent_rev`
    /// or the active document changed. It is shared, not copied.
    pub fn refresh_last_sent(&mut self, session: &flatcraft_mcp::SharedSession) {
        let s = lock(session);
        let doc = s.doc();
        let key = Some((doc.id(), doc.last_sent_rev()));
        if key != self.last_sent_key {
            self.last_sent_key = key;
            self.last_sent = doc.last_sent().cloned();
        }
    }
}

/// The written listing (`.txt`) among the files of a send.
pub fn listing_file(files: &[std::path::PathBuf]) -> Option<&std::path::PathBuf> {
    files
        .iter()
        .find(|f| f.extension().is_some_and(|e| e == "txt"))
}

/// The listing lines of a job, as the `.gpgl.txt` file has them. A
/// line is picked like a table row, by its index.
fn listing(ui: &mut Ui, id: &str, job: &JobResult, picks: &mut Picks<'_>) {
    let lines = &job.job.listing;
    let order = || (0..lines.len() as u64).collect();
    egui::ScrollArea::both()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(ui, LISTING_ROW_H, lines.len(), |ui, range| {
            for (i, l) in range.clone().zip(&lines[range]) {
                pickable_row(ui, LISTING_ROW_H, i as u64, picks, &order, None, |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!("{}\t# {}", l.command, l.note))
                                .font(egui::FontId::monospace(metrics::TEXT_SMALL)),
                        )
                        .selectable(false)
                        .extend(),
                    );
                });
            }
        });
}

/// The picked rows of the shown tab, borrowed from [`DebugState`].
struct Picks<'a> {
    selected: &'a mut BTreeSet<u64>,
    anchor: &'a mut Option<u64>,
}

impl Picks<'_> {
    /// A click on row `seq`: picks it alone; with Cmd or Ctrl adds it or
    /// takes it out; with Shift picks the rows from the anchor to it, in
    /// the order the tab shows them (`order`).
    fn click(&mut self, seq: u64, m: egui::Modifiers, order: &dyn Fn() -> Vec<u64>) {
        if m.shift
            && let Some(anchor) = *self.anchor
        {
            let order = order();
            let at = |s: u64| order.iter().position(|o| *o == s);
            if let (Some(a), Some(b)) = (at(anchor), at(seq)) {
                self.selected.clear();
                self.selected.extend(&order[a.min(b)..=a.max(b)]);
                return;
            }
        }
        if m.command || m.ctrl || m.mac_cmd {
            if !self.selected.remove(&seq) {
                self.selected.insert(seq);
            }
        } else {
            self.selected.clear();
            self.selected.insert(seq);
        }
        *self.anchor = Some(seq);
    }
}

/// One row across the whole width that a click picks: the selection
/// colour behind it when picked, else `band` when given.
fn pickable_row(
    ui: &mut Ui,
    height: f32,
    seq: u64,
    picks: &mut Picks<'_>,
    order: &dyn Fn() -> Vec<u64>,
    band: Option<egui::Color32>,
    contents: impl FnOnce(&mut Ui),
) {
    let (rect, r) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        // Pointer only: a row draws no focus mark, so Tab skips it.
        egui::Sense::CLICK,
    );
    if r.clicked() {
        picks.click(seq, ui.input(|i| i.modifiers), order);
    }
    let on = picks.selected.contains(&seq);
    r.widget_info(|| egui::WidgetInfo::selected(egui::accesskit::Role::Row, true, on, ""));
    let fill = if on {
        Some(ui.visuals().selection.bg_fill)
    } else {
        band
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, 0.0, fill);
    }
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        contents,
    );
}

/// Reads a capture fixture (`.jsonl`, the format of
/// `flatcraft_device::capture`) into rows.
pub fn read_capture(path: &Path) -> Result<Capture, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    let records: Vec<CaptureRecord> = read_jsonl(&text)?;
    Ok(Capture {
        name: super::display_name(path),
        rows: records
            .iter()
            .zip(0..)
            .map(|(r, seq)| Row {
                seq,
                ..row(r.t, r.dir, &r.bytes)
            })
            .collect(),
        records,
    })
}

/// The device line: what the job's plotter preset sends to.
pub fn device_status(transport: Option<&TransportSpec>) -> &'static str {
    match transport {
        Some(TransportSpec::Usb { .. }) => {
            "A plotter on USB: the byte log shows what goes down the cable"
        }
        Some(TransportSpec::Simulator) => "No device (Simulator)",
        _ => "No device (File Output)",
    }
}

/// The debug table's columns (fixed sizes, see docs/design/ui-rules.md).
const TIME_W: f32 = 70.0;
const DIR_W: f32 = 30.0;
const HEX_W: f32 = 330.0;
/// A listing line's height (fixed size, see docs/design/ui-rules.md).
const LISTING_ROW_H: f32 = 15.0;

fn table(ui: &mut Ui, id: &str, rows: &[&Row], t: &Tokens, picks: &mut Picks<'_>) {
    if rows.is_empty() {
        ui.label(RichText::new(NOTHING_YET).color(t.text_dim));
        return;
    }
    let order = || rows.iter().map(|r| r.seq).collect();
    let mono = egui::FontId::monospace(metrics::TEXT_SMALL);
    let height = ui.text_style_height(&egui::TextStyle::Body).max(14.0) + 4.0;
    ui.horizontal(|ui| {
        for (w, h) in [
            (TIME_W, "Time"),
            (DIR_W, "Dir"),
            (HEX_W, "Hex"),
            (0.0, "Meaning"),
        ] {
            let l = egui::Label::new(RichText::new(h).font(metrics::subsection_title()));
            if w > 0.0 {
                ui.add_sized([w, height], l);
            } else {
                ui.add(l);
            }
        }
    });
    egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .stick_to_bottom(true)
        .show_rows(ui, height, rows.len(), |ui, range| {
            for r in &rows[range] {
                if r.kind == RowKind::Marker {
                    marker_line(ui, r, height, t, picks, &order);
                    continue;
                }
                pickable_row(ui, height, r.seq, picks, &order, None, |ui| {
                    let cell = |text: RichText| egui::Label::new(text).selectable(false);
                    ui.add_sized([TIME_W, height], cell(RichText::new(&r.time)));
                    ui.add_sized([DIR_W, height], cell(RichText::new(r.dir)));
                    ui.add_sized(
                        [HEX_W, height],
                        cell(RichText::new(&r.hex).font(mono.clone())),
                    );
                    ui.add(cell(RichText::new(&r.meaning)));
                });
            }
        });
}

/// A marker: one dim line on a `surface` band across the whole table.
fn marker_line(
    ui: &mut Ui,
    r: &Row,
    height: f32,
    t: &Tokens,
    picks: &mut Picks<'_>,
    order: &dyn Fn() -> Vec<u64>,
) {
    pickable_row(ui, height, r.seq, picks, order, Some(t.surface), |ui| {
        let l = ui.add(
            egui::Label::new(RichText::new(&r.meaning).color(t.text_dim))
                .selectable(false)
                .truncate(),
        );
        super::groups::card(&l, MARKER_TITLE, MARKER_CARD, None, false);
    });
}

/// What a tab's Clear button asked for this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClearDo {
    Clear,
    Undo,
}

/// The tool row's buttons on the right of a tab, and what they asked for.
struct Tools<'a> {
    copy: &'a mut bool,
    clear: &'a mut Option<ClearDo>,
    actions: &'a mut Vec<Action>,
}

/// The Clear button of a tab, as it stands: "Undo clear" while it would
/// bring something back to this tab, with Clear beside it once there is
/// something new to clear; else Clear with its card, dimmed with `why`.
struct ClearAsk {
    undo: bool,
    card: &'static str,
    why: Option<&'static str>,
}

impl ClearAsk {
    fn of(st: &DebugState, tab: DebugTab, card: &'static str, why: Option<&'static str>) -> Self {
        Self {
            undo: st.undo_shows(tab),
            card,
            why,
        }
    }
}

/// Clear (or Undo clear), Copy and Export..., on the right of a tab's
/// tool row. Copy and Export... are dimmed while the tab shows no rows; on
/// the Listing tab the JSONL item is dimmed.
fn copy_and_export(
    ui: &mut Ui,
    tab: DebugTab,
    has_rows: bool,
    ask: &ClearAsk,
    out: &mut Tools<'_>,
) {
    let Tools {
        copy,
        clear,
        actions,
    } = out;
    let why = (!has_rows).then_some(NOTHING_YET);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        // Right to left: Export... first, so Copy stands left of it.
        let r = ui
            .add_enabled_ui(has_rows, |ui| {
                let button = egui::Button::new(EXPORT).min_size(egui::vec2(0.0, metrics::CONTROL));
                egui::containers::menu::MenuButton::from_button(button)
                    .ui(ui, |ui| {
                        for f in ExportFormat::ALL {
                            let no = (tab == DebugTab::Listing && f == ExportFormat::Jsonl)
                                .then_some(debug_export::LISTING_NO_JSONL);
                            let label = format!("{} (.{})", f.label(), f.file_suffix());
                            let item = ui.add_enabled(no.is_none(), egui::Button::new(&label));
                            super::groups::card(&item, &label, format_card(f), no, false);
                            if item.clicked() {
                                actions.push(Action::ExportDebug(f));
                                ui.close();
                            }
                        }
                    })
                    .0
            })
            .inner;
        super::groups::card(&r, EXPORT, EXPORT_CARD, why, false);
        let r = ui.add_enabled(
            has_rows,
            egui::Button::new(COPY).min_size(egui::vec2(0.0, metrics::CONTROL)),
        );
        super::groups::card(&r, COPY, COPY_CARD, why, false);
        if r.clicked() {
            **copy = true;
        }
        let size = egui::vec2(0.0, metrics::CONTROL);
        if ask.undo {
            let r = ui.add(egui::Button::new(UNDO_CLEAR).min_size(size));
            super::groups::card(&r, UNDO_CLEAR, UNDO_CLEAR_CARD, None, false);
            if r.clicked() {
                **clear = Some(ClearDo::Undo);
            }
        }
        // Beside Undo clear only once there is something new to clear: a
        // new Clear takes the undo's place.
        if !ask.undo || ask.why.is_none() {
            let r = ui.add_enabled(ask.why.is_none(), egui::Button::new(CLEAR).min_size(size));
            super::groups::card(&r, CLEAR, ask.card, ask.why, false);
            if r.clicked() {
                **clear = Some(ClearDo::Clear);
            }
        }
    });
}

/// The tool row above the byte log: the Job list, Copy and Export...
fn byte_log_tools(ui: &mut Ui, st: &mut DebugState, out: &mut Tools<'_>) {
    let has_rows = st.shown_rows().next().is_some();
    let ask = ClearAsk::of(
        st,
        DebugTab::ByteLog,
        BYTE_LOG_CLEAR_CARD,
        st.log_rows.is_empty().then_some(NOTHING_YET),
    );
    ui.horizontal(|ui| {
        let shown = match st.job_filter {
            JobFilter::All => ALL_JOBS.to_string(),
            JobFilter::Job(id) => st
                .jobs
                .iter()
                .find(|(j, _)| *j == id)
                .map_or_else(|| ALL_JOBS.to_string(), job_label),
        };
        let why = st.jobs.is_empty().then_some(NO_JOBS_YET);
        let jobs = &st.jobs;
        let filter = &mut st.job_filter;
        let r = ui
            .add_enabled_ui(why.is_none(), |ui| {
                egui::ComboBox::from_id_salt("flatcraft-debug-job")
                    .selected_text(shown)
                    .width(metrics::SETTINGS_COMBO_WIDTH)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(filter, JobFilter::All, ALL_JOBS);
                        for job in jobs.iter().rev() {
                            ui.selectable_value(filter, JobFilter::Job(job.0), job_label(job));
                        }
                    })
                    .response
            })
            .inner;
        super::settings::set_name(ui, &r, JOB_FILTER);
        super::groups::card(&r, JOB_FILTER, JOB_FILTER_CARD, why, false);
        copy_and_export(ui, DebugTab::ByteLog, has_rows, &ask, out);
    });
}

/// The report row under the device line: Save debug report... and its
/// two boxes. A dimmed box shows unticked.
fn report_row(ui: &mut Ui, st: &mut DebugState, busy: bool, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let r = ui.add_enabled(
            !busy,
            egui::Button::new(SAVE_REPORT).min_size(egui::vec2(0.0, metrics::CONTROL)),
        );
        let why = busy.then_some(super::long::BUSY_CARD);
        super::groups::card(&r, SAVE_REPORT, SAVE_REPORT_CARD, why, false);
        let (include_design, include_serials) = st.report_switches();
        if r.clicked() {
            actions.push(Action::SaveDebugReport {
                include_design,
                include_serials,
            });
        }
        let design_card = format!("{ADD_DESIGN_CARD} {ADD_DESIGN_CLEANED}");
        for (on, applies, label, card, why) in [
            (
                &mut st.report_design,
                st.design_available,
                ADD_DESIGN,
                design_card.as_str(),
                ADD_DESIGN_EMPTY,
            ),
            (
                &mut st.report_serials,
                st.serials_known,
                ADD_SERIALS,
                ADD_SERIALS_CARD,
                NO_SERIALS,
            ),
        ] {
            let mut off = false;
            let value = if applies { on } else { &mut off };
            let r = ui.add_enabled(applies, egui::Checkbox::new(value, label));
            super::groups::card(&r, label, card, (!applies).then_some(why), false);
        }
    });
}

/// The Debug panel at the bottom-right of the window.
pub fn show(ctx: &egui::Context, app: &mut FlatCraftApp, actions: &mut Vec<Action>) {
    let t = app.tokens;
    let transport = app.ui.cut.transport.clone();
    let job = app.ui.cut.job();
    let mut open = app.ui.show_debug;
    // The bottom left corner: the Send button sits at the bottom right.
    let corner = ctx.content_rect().left_bottom() + egui::vec2(16.0, -16.0);
    // The listing shown, and whether it has lines, for its tool row.
    let listed = listing_job(app);
    let mut copy = false;
    let mut clear = None;
    let busy = app.long.busy();
    let st = &mut app.ui.debug;
    st.keep_selection_in_view(listed.as_ref());
    let shown = egui::Window::new("Debug")
        .id(egui::Id::unique("flatcraft-debug"))
        .open(&mut open)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .default_pos(corner)
        .default_size([720.0, 320.0])
        .resizable(true)
        .collapsible(true)
        .show(ctx, |ui| {
            let mut out = Tools {
                copy: &mut copy,
                clear: &mut clear,
                actions,
            };
            ui.label(RichText::new(device_status(transport.as_ref())).color(t.text_dim));
            report_row(ui, st, busy, out.actions);
            ui.horizontal(|ui| {
                for tab in DebugTab::ALL {
                    let on = st.tab == tab;
                    let r = ui.add(egui::Button::selectable(on, tab.name()));
                    r.widget_info(|| {
                        egui::WidgetInfo::selected(egui::accesskit::Role::Tab, true, on, tab.name())
                    });
                    if r.clicked() {
                        st.tab = tab;
                    }
                }
            });
            ui.separator();
            let tab = st.tab;
            match tab {
                DebugTab::ByteLog => {
                    byte_log_tools(ui, st, &mut out);
                    // Counts the whole log: left out while one job is picked.
                    if st.job_filter == JobFilter::All && st.log_len > st.log_rows.len() {
                        ui.label(
                            RichText::new(format!(
                                "The newest {} of {} rows.",
                                st.log_rows.len(),
                                st.log_len
                            ))
                            .color(t.text_dim),
                        );
                    }
                    let rows: Vec<&Row> = filtered(&st.log_rows, st.job_filter).collect();
                    let mut picks = Picks {
                        selected: &mut st.selected,
                        anchor: &mut st.anchor,
                    };
                    table(ui, "flatcraft-debug-log", &rows, &t, &mut picks);
                }
                DebugTab::Listing => {
                    let has_rows = listed.as_ref().is_some_and(|j| !j.job.listing.is_empty());
                    let why = if st.listing == ListingView::Preview {
                        Some(PREVIEW_NO_CLEAR)
                    } else {
                        (!has_rows).then_some(NOTHING_YET)
                    };
                    let ask = ClearAsk::of(st, tab, LISTING_CLEAR_CARD, why);
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut st.listing, ListingView::Preview, "Preview");
                        ui.radio_value(&mut st.listing, ListingView::LastSent, "Last sent");
                        copy_and_export(ui, tab, has_rows, &ask, &mut out);
                    });
                    let cleared = st.last_sent_cleared();
                    let mut picks = Picks {
                        selected: &mut st.selected,
                        anchor: &mut st.anchor,
                    };
                    match (st.listing, &job, &st.last_sent) {
                        (ListingView::LastSent, _, Some(_)) if cleared => {
                            ui.label(RichText::new(LISTING_CLEARED).color(t.text_dim));
                        }
                        (ListingView::LastSent, _, Some(sent)) => {
                            let name = sent
                                .sent
                                .as_ref()
                                .and_then(|r| listing_file(&r.files))
                                .map_or_else(|| "the last job".into(), |f| super::display_name(f));
                            ui.label(RichText::new(format!("Last sent: {name}")).color(t.text_dim));
                            listing(ui, "flatcraft-debug-last-sent", sent, &mut picks);
                        }
                        (ListingView::LastSent, _, None) => {
                            ui.label(RichText::new("Nothing sent yet.").color(t.text_dim));
                        }
                        (_, Some(job), _) => {
                            ui.label(
                                RichText::new("Preview of the current job (.gpgl.txt)")
                                    .color(t.text_dim),
                            );
                            listing(ui, "flatcraft-debug-preview", job, &mut picks);
                        }
                        _ => {
                            ui.label(
                                RichText::new("No job yet. Open Path in the Cut workspace.")
                                    .color(t.text_dim),
                            );
                        }
                    }
                }
                DebugTab::Capture => {
                    let has_rows = st.capture.as_ref().is_some_and(|c| !c.rows.is_empty());
                    let why = st.capture.is_none().then_some(NOTHING_YET);
                    let ask = ClearAsk::of(st, tab, CAPTURE_CLEAR_CARD, why);
                    ui.horizontal(|ui| {
                        if ui
                            .button("Open capture...")
                            .on_hover_text("Load a .jsonl capture fixture and decode it.")
                            .clicked()
                        {
                            out.actions.push(Action::OpenCapture);
                        }
                        if let Some(c) = &st.capture {
                            ui.label(RichText::new(&c.name).color(t.text_dim));
                        }
                        copy_and_export(ui, tab, has_rows, &ask, &mut out);
                    });
                    match &st.capture {
                        Some(c) => {
                            let rows: Vec<&Row> = c.rows.iter().collect();
                            let mut picks = Picks {
                                selected: &mut st.selected,
                                anchor: &mut st.anchor,
                            };
                            table(ui, "flatcraft-debug-capture", &rows, &t, &mut picks);
                        }
                        None => {
                            ui.label(
                                RichText::new(
                                    "Load a capture to see what the plotter really heard.",
                                )
                                .color(t.text_dim),
                            );
                        }
                    }
                }
            }
        });
    app.ui.debug.window_rect = shown.filter(|_| open).map(|r| r.response.rect);
    app.ui.show_debug = open;
    match clear {
        Some(ClearDo::Clear) => {
            let tab = app.ui.debug.tab;
            // Up to the rows the person saw: a row that came in since the
            // table was made (a running job logs on) still shows.
            let revision = match app.ui.debug.log_key {
                Some(seen) => seen,
                None => {
                    let runner = Arc::clone(&lock(&app.session).jobs);
                    runner.with_log(|log| log.revision())
                }
            };
            app.ui.debug.clear(tab, revision);
        }
        Some(ClearDo::Undo) => app.ui.debug.undo_clear(),
        None => {}
    }
    if copy && let Some(Ok((text, n))) = tab_text(app, ExportFormat::Text, true) {
        ctx.copy_text(text);
        actions.push(Action::Info(format!("Copied {}.", rows_word(n))));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_decode_out_and_show_replies() {
        let r = row(1.5, Dir::Out, b"H\x03");
        assert_eq!(r.time, "1.500 s");
        assert_eq!(r.dir, "out");
        assert_eq!(r.hex, "4803");
        assert_eq!(r.meaning, "home");
        assert_eq!(row(0.0, Dir::In, b"0\x03").meaning, "reply 0");
        let long = row(0.0, Dir::Out, &[0x41; 40]);
        assert!(long.hex.ends_with("..."));
        assert_eq!(long.hex.len(), HEX_CHARS + 3);
    }

    #[test]
    fn the_listing_file_is_found_by_its_extension() {
        use std::path::PathBuf;
        let files = [
            PathBuf::from("/out/job.gpgl.txt"),
            PathBuf::from("/out/job.gpgl"),
            PathBuf::from("/out/job.bytelog.jsonl"),
        ];
        assert_eq!(listing_file(&files), Some(&files[0]));
        assert_eq!(listing_file(&files[1..]), None);
    }

    /// A session on a tempdir with a fake bus.
    fn test_session(dir: &tempfile::TempDir) -> flatcraft_mcp::SharedSession {
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        flatcraft_engine::machines::Machines::seeded(Some(dir.path().join("output")))
            .save(dir.path())
            .unwrap();
        let prefs = flatcraft_engine::prefs::Preferences::default();
        std::sync::Arc::new(std::sync::Mutex::new(
            flatcraft_engine::session::Session::with_finder(
                profiles,
                prefs,
                true,
                dir.path().into(),
                std::sync::Arc::new(flatcraft_device::link::fake::FakeFinder::new(Vec::new())),
            ),
        ))
    }

    #[test]
    fn the_tail_keeps_seq_and_job_and_a_gone_job_unpicks_itself() {
        use flatcraft_device::bytelog::{CAPACITY, LogEntry};
        use flatcraft_engine::jobs::log::{JobMarker, MarkerEdge};
        let dir = tempfile::tempdir().unwrap();
        let session = test_session(&dir);
        let runner = session.lock().unwrap().jobs.clone();
        let bytes = |job| LogRow::Bytes {
            job,
            ep: 0x01,
            entry: LogEntry {
                t_ms: 1500,
                dir: Dir::Out,
                bytes: b"H\x03".to_vec(),
            },
        };
        runner.push_log_row(LogRow::Marker(JobMarker {
            edge: MarkerEdge::Start,
            at: "2026-12-18T10:00:00Z".into(),
            job: JobId(4),
            name: "square".into(),
            step: None,
            machine: "Cameo 2".into(),
            machine_id: flatcraft_engine::machines::MachineId("m1".into()),
            plotter: "Silhouette Cameo 2".into(),
            serial: Some("SER9".into()),
        }));
        runner.push_log_row(bytes(Some(JobId(4))));
        let mut d = DebugState::default();
        d.refresh_log(&session);
        assert_eq!(d.jobs, vec![(JobId(4), "square".to_string())]);
        assert_eq!(d.log_rows.len(), 2);
        let m = &d.log_rows[0];
        assert_eq!((m.seq, m.kind, m.job), (0, RowKind::Marker, Some(JobId(4))));
        // The window is the one place that shows the serial.
        assert!(m.meaning.contains("serial SER9"), "{}", m.meaning);
        let b = &d.log_rows[1];
        assert_eq!((b.seq, b.kind, b.job), (1, RowKind::Bytes, Some(JobId(4))));
        assert_eq!((b.time.as_str(), b.meaning.as_str()), ("1.500 s", "home"));
        d.job_filter = JobFilter::Job(JobId(4));
        assert_eq!(d.shown_rows().count(), 2);
        // The job's rows leave the full log: the filter goes back to All.
        for _ in 0..CAPACITY {
            runner.push_log_row(bytes(None));
        }
        d.refresh_log(&session);
        assert_eq!(d.job_filter, JobFilter::All);
        assert!(d.jobs.is_empty());
        assert_eq!(d.log_len, CAPACITY);
        assert_eq!(d.log_rows.len(), MAX_ROWS);
        assert_eq!(d.log_rows.last().unwrap().seq, CAPACITY as u64 + 1);
        assert_eq!(d.shown_rows().count(), MAX_ROWS);
    }

    #[test]
    fn capture_rows_count_from_zero() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.jsonl");
        let records = [
            CaptureRecord {
                t: 0.0,
                dir: Dir::Out,
                ep: 0x01,
                device: None,
                bytes: b"H\x03".to_vec(),
            },
            CaptureRecord {
                t: 0.5,
                dir: Dir::In,
                ep: 0x82,
                device: None,
                bytes: b"0\x03".to_vec(),
            },
        ];
        let text = flatcraft_device::capture::to_jsonl(&records);
        std::fs::write(&path, text).unwrap();
        let c = read_capture(&path).unwrap();
        let seqs: Vec<u64> = c.rows.iter().map(|r| r.seq).collect();
        assert_eq!(seqs, [0, 1]);
        assert!(
            c.rows
                .iter()
                .all(|r| r.job.is_none() && r.kind == RowKind::Bytes)
        );
    }

    #[test]
    fn a_full_log_with_a_same_sized_entry_refreshes_the_rows() {
        use flatcraft_device::bytelog::{CAPACITY, LogEntry};
        let dir = tempfile::tempdir().unwrap();
        let session = test_session(&dir);
        let entry = |b: u8| LogEntry {
            t_ms: 7,
            dir: Dir::Out,
            bytes: vec![b],
        };
        {
            let s = session.lock().unwrap();
            for _ in 0..CAPACITY {
                s.jobs.push_byte_log_entry(entry(b'A'));
            }
        }
        let mut d = DebugState::default();
        d.refresh_log(&session);
        assert_eq!(d.log_rows.last().unwrap().hex, "41");
        // Same length, same time, same size: only the bytes differ.
        session
            .lock()
            .unwrap()
            .jobs
            .push_byte_log_entry(entry(b'B'));
        d.refresh_log(&session);
        assert_eq!(d.log_rows.last().unwrap().hex, "42");
    }
}
