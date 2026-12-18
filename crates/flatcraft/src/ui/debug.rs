//! The Debug panel: the byte log of this session, the listing of the
//! current job, the device status and a viewer for capture fixtures.
//!
//! The byte log holds up to 100 000 rows, so only its tail is copied,
//! and only when it changed, in one walk under the log's lock; decoding
//! happens after the lock is released.

use crate::ui::metrics;
use std::path::Path;
use std::sync::Arc;

use egui::{RichText, Ui};
use flatcraft_device::capture::{CaptureRecord, read_jsonl};
use flatcraft_device::{Dir, TransportSpec};
use flatcraft_engine::JobResult;
use flatcraft_engine::debug_export;
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::log::LogRow;

use super::theme::Tokens;
use super::{Action, FlatCraftApp, lock};

/// Most byte log rows the panel shows (the newest ones).
pub const MAX_ROWS: usize = 5000;
/// Longest hex text in a row, in characters.
const HEX_CHARS: usize = 48;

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
}

/// What the Debug panel remembers between frames.
#[derive(Debug, Clone, Default)]
pub struct DebugState {
    pub tab: DebugTab,
    /// `SessionLog::revision` of the log the rows were made from.
    log_key: Option<u64>,
    pub log_rows: Vec<Row>,
    /// Rows of the log, including those not shown.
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
        let fresh = runner.with_log(|log| {
            let key = Some(log.revision());
            if key == self.log_key {
                return None;
            }
            self.log_key = key;
            self.log_len = log.len();
            let skip = log.len().saturating_sub(MAX_ROWS);
            let mut tail = Vec::with_capacity(log.len() - skip);
            // One walk: the jobs of the whole log, the tail on the way.
            let jobs = debug_export::jobs_in(log.rows().enumerate().map(|(i, (seq, r))| {
                if i >= skip {
                    tail.push((seq, r.clone()));
                }
                r
            }));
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

    /// The rows the Byte log tab shows: the tail of the log, only the
    /// rows of the picked job when one is picked.
    pub fn shown_rows(&self) -> impl Iterator<Item = &Row> {
        let filter = self.job_filter;
        self.log_rows.iter().filter(move |r| match filter {
            JobFilter::All => true,
            JobFilter::Job(id) => r.job == Some(id),
        })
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

/// The listing lines of a job, as the `.gpgl.txt` file has them.
fn listing(ui: &mut Ui, id: &str, job: &JobResult) {
    let lines = &job.job.listing;
    egui::ScrollArea::both()
        .id_salt(id)
        .auto_shrink([false, false])
        .show_rows(ui, 15.0, lines.len(), |ui, range| {
            for l in &lines[range] {
                ui.label(
                    RichText::new(format!("{}\t# {}", l.command, l.note))
                        .font(egui::FontId::monospace(metrics::TEXT_SMALL)),
                );
            }
        });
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

fn table(ui: &mut Ui, id: &str, rows: &[&Row], t: &Tokens) {
    if rows.is_empty() {
        ui.label(RichText::new("Nothing here yet.").color(t.text_dim));
        return;
    }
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
                    marker_line(ui, r, height, t);
                    continue;
                }
                ui.horizontal(|ui| {
                    ui.add_sized([TIME_W, height], egui::Label::new(&r.time));
                    ui.add_sized([DIR_W, height], egui::Label::new(r.dir));
                    ui.add_sized(
                        [HEX_W, height],
                        egui::Label::new(RichText::new(&r.hex).font(mono.clone())),
                    );
                    ui.label(&r.meaning);
                });
            }
        });
}

/// A marker: one dim line on a `surface` band across the whole table.
fn marker_line(ui: &mut Ui, r: &Row, height: f32, t: &Tokens) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        egui::Sense::hover(),
    );
    ui.painter().rect_filled(rect, 0.0, t.surface);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            let l =
                ui.add(egui::Label::new(RichText::new(&r.meaning).color(t.text_dim)).truncate());
            super::groups::card(&l, MARKER_TITLE, MARKER_CARD, None, false);
        },
    );
}

/// The tool row above the byte log: the Job list.
fn byte_log_tools(ui: &mut Ui, st: &mut DebugState) {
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
    let st = &mut app.ui.debug;
    let shown = egui::Window::new("Debug")
        .id(egui::Id::unique("flatcraft-debug"))
        .open(&mut open)
        .pivot(egui::Align2::LEFT_BOTTOM)
        .default_pos(corner)
        .default_size([720.0, 320.0])
        .resizable(true)
        .collapsible(true)
        .show(ctx, |ui| {
            ui.label(RichText::new(device_status(transport.as_ref())).color(t.text_dim));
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
            match st.tab {
                DebugTab::ByteLog => {
                    byte_log_tools(ui, st);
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
                    let rows: Vec<&Row> = st.shown_rows().collect();
                    table(ui, "flatcraft-debug-log", &rows, &t);
                }
                DebugTab::Listing => {
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut st.listing, ListingView::Preview, "Preview");
                        ui.radio_value(&mut st.listing, ListingView::LastSent, "Last sent");
                    });
                    match (st.listing, &job, &st.last_sent) {
                        (ListingView::LastSent, _, Some(sent)) => {
                            let name = sent
                                .sent
                                .as_ref()
                                .and_then(|r| listing_file(&r.files))
                                .map_or_else(|| "the last job".into(), |f| super::display_name(f));
                            ui.label(RichText::new(format!("Last sent: {name}")).color(t.text_dim));
                            listing(ui, "flatcraft-debug-last-sent", sent);
                        }
                        (ListingView::LastSent, _, None) => {
                            ui.label(RichText::new("Nothing sent yet.").color(t.text_dim));
                        }
                        (_, Some(job), _) => {
                            ui.label(
                                RichText::new("Preview of the current job (.gpgl.txt)")
                                    .color(t.text_dim),
                            );
                            listing(ui, "flatcraft-debug-preview", job);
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
                    ui.horizontal(|ui| {
                        if ui
                            .button("Open capture...")
                            .on_hover_text("Load a .jsonl capture fixture and decode it.")
                            .clicked()
                        {
                            actions.push(Action::OpenCapture);
                        }
                        if let Some(c) = &st.capture {
                            ui.label(RichText::new(&c.name).color(t.text_dim));
                        }
                    });
                    match &st.capture {
                        Some(c) => {
                            let rows: Vec<&Row> = c.rows.iter().collect();
                            table(ui, "flatcraft-debug-capture", &rows, &t);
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
