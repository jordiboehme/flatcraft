//! The Debug panel's Byte log tab: a dim full-width line where each job
//! starts and ends, and a Job list that shows the rows of one job.

use crate::common;
use common::RunPlan;

use common::held::{held_window, step_until};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use common::{AppHarness, app, app_mut, harness_with, import_square, painted, session};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::debug::{self, JobFilter, Row, RowKind};
use flatcraft_device::bytelog::{Dir, LogEntry};
use flatcraft_engine::jobs::log::LogRow;

fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
}

fn open_debug(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Debug panel").click();
    h.run_plan();
}

/// The window's clock, moved by hand.
type Clock = Arc<Mutex<Instant>>;

/// Sends the job to File Output and waits for the end line of a job.
/// Send rests a moment after a send, so the clock moves past that first.
fn send(h: &mut AppHarness, clock: &Clock, jobs_before: usize) {
    *clock.lock().unwrap() += flatcraft::ui::cut::SEND_REST * 2;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    step_until(h, "the job ends in the byte log", |h| {
        app(h)
            .ui
            .debug
            .log_rows
            .iter()
            .filter(|r| r.kind == RowKind::Marker && r.meaning.contains("ended: "))
            .count()
            > jobs_before
    });
    h.run_plan();
}

/// A window on Cut with the square and the Debug panel open.
fn window(dir: &tempfile::TempDir) -> (AppHarness, Clock) {
    let s = session(dir);
    import_square(&s);
    // Saved as "square": the job takes the project's name.
    s.lock()
        .unwrap()
        .execute(
            "project.save",
            serde_json::json!({ "path": dir.path().join("square.flatcraft") }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(dir, s, move |a| a.with_clock(move || *c.lock().unwrap()));
    to_cut(&mut h);
    open_debug(&mut h);
    (h, clock)
}

/// Whether a node's label or value holds `text`.
fn shows(h: &AppHarness, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.root().children_recursive().any(|n| {
        let a = n.accesskit_node();
        a.label().is_some_and(|l| l.contains(text)) || a.value().is_some_and(|v| v.contains(text))
    })
}

/// Whether hovering the Job list shows a card that holds `text`.
fn job_card_says(h: &mut AppHarness, text: &str) -> bool {
    h.get_by_role_and_label(Role::ComboBox, debug::JOB_FILTER)
        .hover();
    h.run_plan();
    h.run_plan();
    let found = shows(h, text);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    found
}

fn shown(h: &AppHarness) -> Vec<Row> {
    app(h).ui.debug.shown_rows().cloned().collect()
}

#[test]
fn a_send_shows_start_and_end_lines_in_the_byte_log() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, clock) = window(&dir);
    send(&mut h, &clock, 0);
    let rows = app(&h).ui.debug.log_rows.clone();
    let first = rows.first().unwrap();
    assert_eq!(first.kind, RowKind::Marker);
    assert!(first.meaning.starts_with("Job #"), "{}", first.meaning);
    for part in ["\"square\"", "started", "on File Output"] {
        assert!(first.meaning.contains(part), "{}", first.meaning);
    }
    let last = rows.last().unwrap();
    assert_eq!(last.kind, RowKind::Marker);
    assert!(last.meaning.contains("ended: done"), "{}", last.meaning);
    // Every row between them is a byte row of that job.
    assert!(
        rows.iter()
            .all(|r| r.job == first.job && first.job.is_some())
    );
    assert!(rows.windows(2).all(|w| w[0].seq < w[1].seq));
    assert!(h.query_by_label_contains("ended: done").is_some());
    // The table sticks to its newest rows; scrolled to the top, the
    // start line shows, whole.
    let start = first.meaning.clone();
    let end = h.get_by_label_contains("ended: done").rect();
    h.hover_at(end.center());
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, 100_000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Trackpad,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_plan();
    assert!(h.query_by_label(&start).is_some(), "{start}");
}

#[test]
fn the_job_filter_shows_one_job() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, clock) = window(&dir);
    // No job yet: the Job list is dimmed and says why.
    let combo = h.get_by_role_and_label(Role::ComboBox, debug::JOB_FILTER);
    assert!(combo.accesskit_node().is_disabled());
    assert!(job_card_says(&mut h, debug::NO_JOBS_YET));
    send(&mut h, &clock, 0);
    send(&mut h, &clock, 1);
    let jobs = app(&h).ui.debug.jobs.clone();
    assert_eq!(jobs.len(), 2, "{jobs:?}");
    let (first, _) = jobs[0];
    let combo = h.get_by_role_and_label(Role::ComboBox, debug::JOB_FILTER);
    assert!(!combo.accesskit_node().is_disabled());
    assert!(job_card_says(&mut h, debug::JOB_FILTER_CARD));
    let combo = h.get_by_role_and_label(Role::ComboBox, debug::JOB_FILTER);
    combo.click();
    h.run_plan();
    h.get_by_label(&debug::job_label(&jobs[0])).click();
    h.run_plan();
    assert_eq!(app(&h).ui.debug.job_filter, JobFilter::Job(first));
    let one = shown(&h);
    assert!(!one.is_empty());
    assert!(one.iter().all(|r| r.job == Some(first)));
    assert_eq!(one.iter().filter(|r| r.kind == RowKind::Marker).count(), 2);
    // The table shows the first job's end line, not the second's.
    let end = |id: flatcraft_engine::jobs::JobId| format!("Job #{} \"square\" ended", id.0);
    assert!(shows(&h, &end(first)));
    assert!(!shows(&h, &end(jobs[1].0)));
    h.get_by_role_and_label(Role::ComboBox, debug::JOB_FILTER)
        .click();
    h.run_plan();
    h.get_by_label(debug::ALL_JOBS).click();
    h.run_plan();
    assert_eq!(app(&h).ui.debug.job_filter, JobFilter::All);
    let all = shown(&h);
    for (id, _) in &jobs {
        assert!(all.iter().any(|r| r.job == Some(*id)));
    }
}

#[test]
fn marker_rows_look_different() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, clock) = window(&dir);
    send(&mut h, &clock, 0);
    let t = app(&h).tokens;
    let end = app(&h).ui.debug.log_rows.last().unwrap().meaning.clone();
    let node = h.get_by_label(&end);
    let line = node.rect();
    let time = h.get_by_label("Time").rect();
    let meaning = h.get_by_label("Meaning").rect();
    let band = painted(&h).into_iter().any(|sh| match sh {
        egui::Shape::Rect(r) => {
            r.fill == t.surface
                && r.rect.top() <= line.top() + 0.5
                && r.rect.bottom() >= line.bottom() - 0.5
                && r.rect.left() <= time.left() + 0.5
                && r.rect.right() >= meaning.right()
        }
        _ => false,
    });
    assert!(band, "no surface band across the table at the end line");
    let dim = painted(&h).into_iter().any(|sh| match sh {
        egui::Shape::Text(tx) => {
            tx.galley.text() == end
                && tx
                    .galley
                    .job
                    .sections
                    .iter()
                    .all(|s| s.format.color == t.text_dim)
        }
        _ => false,
    });
    assert!(dim, "the end line is not painted in text_dim");
}

#[test]
fn rows_show_while_the_job_still_runs() {
    let mut w = held_window();
    app_mut(&mut w.h).ui.workspace = Workspace::Prepare;
    w.h.run_plan();
    open_debug(&mut w.h);
    let id = w.running_job();
    let runner = w.s.lock().unwrap().jobs.clone();
    for b in [b"FX10,1\x03".as_slice(), b"\x1b\x05".as_slice()] {
        runner.push_log_row(LogRow::Bytes {
            job: Some(id),
            ep: 0x01,
            entry: LogEntry {
                t_ms: 5,
                dir: Dir::Out,
                bytes: b.to_vec(),
            },
        });
    }
    w.h.run_plan();
    let rows = &app(&w.h).ui.debug.log_rows;
    let tagged = rows
        .iter()
        .filter(|r| r.kind == RowKind::Bytes && r.job == Some(id))
        .count();
    assert_eq!(tagged, 2, "{rows:?}");
    // The job still runs: no end line yet.
    assert!(!rows.iter().any(|r| r.meaning.contains("ended: ")));
    // The table shows the status question before the job ends.
    let asked = flatcraft_engine::debug_export::meaning(Dir::Out, b"\x1b\x05");
    assert!(w.h.query_by_label(&asked).is_some(), "{asked}");
}

#[test]
fn the_sent_toasts_leave_the_job_list_free() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, clock) = window(&dir);
    send(&mut h, &clock, 0);
    // The "Sent!" notice still shows, and the Job list can be used.
    assert!(!app(&h).ui.toasts.is_empty());
    let combo = h.get_by_role_and_label(Role::ComboBox, debug::JOB_FILTER);
    let window = app(&h).ui.debug.window_rect.unwrap();
    assert!(window.contains(combo.rect().center()));
    let stack = flatcraft::ui::toasts::stack_rect(&h.ctx).unwrap();
    assert!(!stack.intersects(window), "{stack:?} over {window:?}");
    combo.click();
    h.run_plan();
    assert!(
        h.query_by_label(debug::ALL_JOBS).is_some(),
        "the list opened"
    );
    assert!(!app(&h).ui.toasts.is_empty());
}

#[test]
fn a_job_without_a_name_is_listed_by_its_number() {
    use flatcraft_engine::jobs::JobId;
    assert_eq!(debug::job_label(&(JobId(4), "Job #4".into())), "Job #4");
    assert_eq!(
        debug::job_label(&(JobId(3), "square".into())),
        "Job #3 \"square\""
    );
}

#[test]
fn a_job_line_has_a_card() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, clock) = window(&dir);
    send(&mut h, &clock, 0);
    h.get_by_label_contains("ended: done").hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, debug::MARKER_CARD));
    assert!(!debug::MARKER_CARD.contains('\u{2014}'));
}

/// A window like [`window`] that answers its file dialogs from `picker`.
fn window_picking(dir: &tempfile::TempDir, picker: common::FakePicker) -> (AppHarness, Clock) {
    let s = session(dir);
    import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "project.save",
            serde_json::json!({ "path": dir.path().join("square.flatcraft") }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(dir, s, move |a| {
        a.with_clock(move || *c.lock().unwrap())
            .with_file_picker(picker)
    });
    to_cut(&mut h);
    open_debug(&mut h);
    (h, clock)
}

/// Clicks Copy and returns what went to the clipboard.
fn copy(h: &mut AppHarness) -> String {
    common::capture(h, |h| {
        h.get_by_role_and_label(Role::Button, debug::COPY).click();
        h.run_plan();
    })
    .copied()
    .expect("Copy put text on the clipboard")
}

/// Opens Export... and picks the item `label`.
fn export_as(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, debug::EXPORT).click();
    h.run_plan();
    h.get_by_label(label).click();
    h.run_plan();
}

fn item(f: flatcraft_engine::debug_export::ExportFormat) -> String {
    format!("{} (.{})", f.label(), f.file_suffix())
}

/// Pushes one byte row per byte of `bytes`, so each row has its own hex.
fn push_rows(h: &AppHarness, bytes: &[u8]) {
    let runner = common::app(h).session.lock().unwrap().jobs.clone();
    for &b in bytes {
        runner.push_byte_log_entry(LogEntry {
            t_ms: 10,
            dir: Dir::Out,
            bytes: vec![b],
        });
    }
}

fn tab(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::Tab, name).click();
    h.run_plan();
}

#[test]
fn copy_takes_the_selected_rows_or_all() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, clock) = window(&dir);
    send(&mut h, &clock, 0);
    let text = copy(&mut h);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], "time_s\tdir\thex\tmeaning");
    assert_eq!(lines.len(), 1 + shown(&h).len(), "{text}");
    assert!(lines[1].contains("started"), "{}", lines[1]);
    assert_eq!(
        app(&h).ui.toasts.last().unwrap().text,
        format!("Copied {} rows.", shown(&h).len())
    );
    // Rows with their own hex: click the 2nd, Shift-click the 4th.
    push_rows(&h, b"ABCDE");
    h.run_plan();
    h.get_by_label("42").click();
    h.run_plan();
    h.get_by_label("44").click_modifiers(egui::Modifiers::SHIFT);
    h.run_plan();
    let text = copy(&mut h);
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines.len(), 4, "{text}");
    assert!(lines[1].contains("\t42\t") && lines[3].contains("\t44\t"));
    // A selected row has the selection colour behind it.
    let fill = h.ctx.global_style().visuals.selection.bg_fill;
    let row = h.get_by_label("43").rect();
    assert!(painted(&h).into_iter().any(|sh| match sh {
        egui::Shape::Rect(r) => r.fill == fill && r.rect.contains(row.center()),
        _ => false,
    }));
    // Cmd-click (Ctrl-click) takes the 3rd out again.
    h.get_by_label("43")
        .click_modifiers(egui::Modifiers::COMMAND);
    h.run_plan();
    let text = copy(&mut h);
    assert_eq!(text.lines().count(), 3, "{text}");
    assert!(!text.contains("\t43\t"));
    // One row.
    h.get_by_label("45").click();
    h.run_plan();
    let text = copy(&mut h);
    assert_eq!(text.lines().count(), 2, "{text}");
    assert_eq!(app(&h).ui.toasts.last().unwrap().text, "Copied 1 row.");
    // Another tab forgets the picked rows.
    tab(&mut h, "Listing");
    tab(&mut h, "Byte log");
    assert!(app(&h).ui.debug.selected.is_empty());
    assert_eq!(copy(&mut h).lines().count(), 1 + shown(&h).len());
}

#[test]
fn copy_leaves_the_serial_out() {
    use flatcraft_engine::jobs::JobId;
    use flatcraft_engine::jobs::log::{JobMarker, MarkerEdge};
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = window(&dir);
    let runner = app(&h).session.lock().unwrap().jobs.clone();
    runner.push_log_row(LogRow::Marker(JobMarker {
        edge: MarkerEdge::Start,
        at: "2026-12-18T10:00:00Z".into(),
        job: JobId(7),
        name: "rocket".into(),
        step: None,
        machine: "Cameo".into(),
        machine_id: flatcraft_engine::machines::MachineId("m-secret".into()),
        plotter: "Silhouette Cameo 2".into(),
        serial: Some("SER123".into()),
    }));
    h.run_plan();
    assert!(shows(&h, "SER123"), "the window shows the serial");
    let text = copy(&mut h);
    assert!(text.contains("started"), "{text}");
    assert!(!text.contains("SER123"), "{text}");
    assert!(!text.contains("m-secret"), "{text}");
}

#[test]
fn export_writes_the_picked_format() {
    use flatcraft_engine::debug_export::ExportFormat;
    let dir = tempfile::tempdir().unwrap();
    let csv = dir.path().join("log.csv");
    let jsonl = dir.path().join("log.bytelog.jsonl");
    let picker = common::FakePicker::answering([csv.clone(), jsonl.clone()]);
    let requests = picker.requests.clone();
    let kinds = picker.kinds.clone();
    let (mut h, clock) = window_picking(&dir, picker);
    send(&mut h, &clock, 0);
    export_as(&mut h, &item(ExportFormat::Csv));
    let text = std::fs::read_to_string(&csv).unwrap();
    assert!(text.starts_with("time_s,dir,hex,meaning\r\n"), "{text}");
    let req = requests.lock().unwrap()[0].clone();
    assert_eq!(kinds.lock().unwrap()[0], "save_file");
    assert_eq!(req.title, "Export the byte log");
    assert_eq!(req.filters, vec![("CSV".into(), vec!["csv".into()])]);
    let name = req.file_name.unwrap();
    assert!(name.starts_with("flatcraft-byte-log-"), "{name}");
    assert!(name.ends_with(".csv"), "{name}");
    let toast = app(&h).ui.toasts.last().unwrap().clone();
    assert_eq!(toast.reveal.as_deref(), Some(csv.as_path()));
    export_as(&mut h, &item(ExportFormat::Jsonl));
    let req = requests.lock().unwrap()[1].clone();
    assert_eq!(req.filters, vec![("JSONL".into(), vec!["jsonl".into()])]);
    assert!(req.file_name.unwrap().ends_with(".bytelog.jsonl"));
    let lines = std::fs::read_to_string(&jsonl).unwrap();
    assert_eq!(lines.lines().count(), shown(&h).len());
}

#[test]
fn a_failed_export_says_why() {
    use flatcraft_engine::debug_export::ExportFormat;
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("no-such-folder").join("log.txt");
    let (mut h, _clock) = window_picking(&dir, common::FakePicker::answering([missing]));
    push_rows(&h, b"A");
    h.run_plan();
    export_as(&mut h, &item(ExportFormat::Text));
    let toast = app(&h).ui.toasts.last().unwrap().clone();
    assert!(toast.text.contains("log.txt"), "{}", toast.text);
    assert!(!dir.path().join("no-such-folder").exists());
}

#[test]
fn a_capture_exports_its_full_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = dir.path().join("long.jsonl");
    let long = vec![0x41u8; debug::HEX_CHARS / 2 + 6];
    let record = flatcraft_device::capture::CaptureRecord {
        t: 0.5,
        dir: Dir::Out,
        ep: 0x01,
        device: None,
        bytes: long.clone(),
    };
    std::fs::write(&fixture, flatcraft_device::capture::to_jsonl(&[record])).unwrap();
    let (mut h, _clock) = window_picking(&dir, common::FakePicker::answering([fixture]));
    tab(&mut h, "Capture");
    h.get_by_role_and_label(Role::Button, "Open capture...")
        .click();
    h.run_plan();
    let full = flatcraft_device::bytelog::hex(&long);
    assert!(shows(&h, "..."), "the table shortens the hex");
    let text = copy(&mut h);
    assert!(text.contains(&full), "{text}");
    assert!(!text.contains("..."), "{text}");
}

#[test]
fn export_covers_rows_the_table_does_not_show() {
    use flatcraft_engine::debug_export::ExportFormat;
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("all.bytelog.jsonl");
    let (mut h, _clock) = window_picking(&dir, common::FakePicker::answering([out.clone()]));
    {
        let runner = app(&h).session.lock().unwrap().jobs.clone();
        for _ in 0..debug::MAX_ROWS + 10 {
            runner.push_byte_log_entry(LogEntry {
                t_ms: 1,
                dir: Dir::Out,
                bytes: b"H\x03".to_vec(),
            });
        }
    }
    h.run_plan();
    assert_eq!(app(&h).ui.debug.log_rows.len(), debug::MAX_ROWS);
    export_as(&mut h, &item(ExportFormat::Jsonl));
    let text = std::fs::read_to_string(&out).unwrap();
    assert_eq!(text.lines().count(), debug::MAX_ROWS + 10);
}

#[test]
fn the_listing_offers_no_jsonl() {
    use flatcraft_engine::debug_export::{ExportFormat, LISTING_NO_JSONL};
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = window(&dir);
    tab(&mut h, "Listing");
    h.get_by_role_and_label(Role::Button, debug::EXPORT).click();
    h.run_plan();
    let jsonl_item = item(ExportFormat::Jsonl);
    let jsonl = h.get_by_label(&jsonl_item);
    assert!(jsonl.accesskit_node().is_disabled());
    jsonl.hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, LISTING_NO_JSONL));
    let text_item = item(ExportFormat::Text);
    let text = h.get_by_label(&text_item);
    assert!(!text.accesskit_node().is_disabled());
    // Copy gives the listing lines, as the .gpgl.txt has them.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    let copied = copy(&mut h);
    assert!(copied.contains("\t# "), "{copied}");
}

#[test]
fn copy_and_export_are_dimmed_on_an_empty_tab() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = window(&dir);
    for name in ["Byte log", "Capture"] {
        tab(&mut h, name);
        for button in [debug::COPY, debug::EXPORT] {
            let b = h.get_by_role_and_label(Role::Button, button);
            assert!(b.accesskit_node().is_disabled(), "{name} {button}");
        }
        h.get_by_role_and_label(Role::Button, debug::COPY).hover();
        h.run_plan();
        h.run_plan();
        assert!(shows(&h, debug::COPY_CARD), "{name}");
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }
    // With rows, they wake up.
    tab(&mut h, "Byte log");
    push_rows(&h, b"A");
    h.run_plan();
    for button in [debug::COPY, debug::EXPORT] {
        let b = h.get_by_role_and_label(Role::Button, button);
        assert!(!b.accesskit_node().is_disabled(), "{button}");
    }
    for card in [debug::COPY_CARD, debug::EXPORT_CARD] {
        assert!(!card.contains('\u{2014}'));
    }
}

/// Whether hovering the node labelled `label` shows a card holding `text`.
fn card_of(h: &mut AppHarness, label: &str, text: &str) -> bool {
    h.get_by_label(label).hover();
    h.run_plan();
    h.run_plan();
    shows(h, text)
}

#[test]
fn each_export_format_has_a_card() {
    use flatcraft_engine::debug_export::ExportFormat;
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = window(&dir);
    push_rows(&h, b"A");
    h.run_plan();
    for f in ExportFormat::ALL {
        h.get_by_role_and_label(Role::Button, debug::EXPORT).click();
        h.run_plan();
        let card = debug::format_card(f);
        assert!(!card.contains('\u{2014}'));
        assert!(card_of(&mut h, &item(f), card), "{f:?}");
        h.key_press(egui::Key::Escape);
        h.run_plan();
    }
    assert!(debug::format_card(ExportFormat::Jsonl).contains("capture"));
}

#[test]
fn tab_skips_the_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = window(&dir);
    push_rows(&h, b"ABC");
    h.run_plan();
    // Rows are picked by pointer only: Tab goes from Copy to Export...
    // and never stops on a row that shows no focus.
    let rows: Vec<bool> = h
        .root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Row)
        .map(|n| {
            n.accesskit_node()
                .data()
                .supports_action(egui::accesskit::Action::Focus)
        })
        .collect();
    assert!(rows.len() >= 3, "{rows:?}");
    assert!(rows.iter().all(|f| !f), "a row takes keyboard focus");
}

#[test]
fn picks_that_match_nothing_copy_all_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = window(&dir);
    push_rows(&h, b"ABC");
    h.run_plan();
    // A pick whose row left the log.
    app_mut(&mut h).ui.debug.selected.insert(999_999);
    let text = copy(&mut h);
    assert_eq!(text.lines().count(), 4, "{text}");
}

#[test]
fn a_new_listing_forgets_the_picked_lines() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = window(&dir);
    tab(&mut h, "Listing");
    let first = app(&h).ui.cut.job().unwrap().job.listing[0].clone();
    h.get_by_label(&format!("{}\t# {}", first.command, first.note))
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.debug.selected.len(), 1);
    let s = app(&h).session.clone();
    s.lock()
        .unwrap()
        .execute(
            "job.set_overrides",
            serde_json::json!({ "speed": 2 }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    step_until(&mut h, "the preview job is built again", |h| {
        app(h)
            .ui
            .cut
            .job()
            .is_some_and(|j| j.job.listing.iter().any(|l| l.note == "speed 2"))
    });
    h.run_plan();
    assert!(app(&h).ui.debug.selected.is_empty());
}

#[test]
fn an_export_leaves_the_serial_out() {
    use flatcraft_engine::debug_export::ExportFormat;
    use flatcraft_engine::jobs::JobId;
    use flatcraft_engine::jobs::log::{JobMarker, MarkerEdge};
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("log.txt");
    let (mut h, _clock) = window_picking(&dir, common::FakePicker::answering([out.clone()]));
    let runner = app(&h).session.lock().unwrap().jobs.clone();
    runner.push_log_row(LogRow::Marker(JobMarker {
        edge: MarkerEdge::Start,
        at: "2026-12-18T10:00:00Z".into(),
        job: JobId(7),
        name: "rocket".into(),
        step: None,
        machine: "Cameo".into(),
        machine_id: flatcraft_engine::machines::MachineId("m-secret".into()),
        plotter: "Silhouette Cameo 2".into(),
        serial: Some("SER123".into()),
    }));
    h.run_plan();
    export_as(&mut h, &item(ExportFormat::Text));
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("started"), "{text}");
    assert!(
        !text.contains("SER123") && !text.contains("m-secret"),
        "{text}"
    );
}

#[test]
fn listing_and_capture_exports_name_their_tab() {
    use flatcraft_engine::debug_export::ExportFormat;
    let dir = tempfile::tempdir().unwrap();
    let fixture = dir.path().join("c.jsonl");
    let record = flatcraft_device::capture::CaptureRecord {
        t: 0.0,
        dir: Dir::Out,
        ep: 0x01,
        device: None,
        bytes: b"H\x03".to_vec(),
    };
    std::fs::write(&fixture, flatcraft_device::capture::to_jsonl(&[record])).unwrap();
    let listing = dir.path().join("listing.txt");
    let capture = dir.path().join("capture.csv");
    let picker = common::FakePicker::answering([listing.clone(), fixture, capture.clone()]);
    let requests = picker.requests.clone();
    let (mut h, _clock) = window_picking(&dir, picker);
    tab(&mut h, "Listing");
    export_as(&mut h, &item(ExportFormat::Text));
    tab(&mut h, "Capture");
    h.get_by_role_and_label(Role::Button, "Open capture...")
        .click();
    h.run_plan();
    export_as(&mut h, &item(ExportFormat::Csv));
    let reqs = requests.lock().unwrap().clone();
    assert_eq!(reqs[0].title, "Export the listing");
    let name = reqs[0].file_name.clone().unwrap();
    assert!(
        name.starts_with("flatcraft-listing-") && name.ends_with(".txt"),
        "{name}"
    );
    assert_eq!(reqs[2].title, "Export the capture");
    let name = reqs[2].file_name.clone().unwrap();
    assert!(
        name.starts_with("flatcraft-capture-") && name.ends_with(".csv"),
        "{name}"
    );
    assert!(std::fs::read_to_string(&listing).unwrap().contains("\t# "));
    assert!(std::fs::read_to_string(&capture).unwrap().contains("4803"));
}

// ---------------------------------------------------------------- Clear

fn click(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_plan();
}

fn has_button(h: &AppHarness, label: &str) -> bool {
    h.query_by_role_and_label(Role::Button, label).is_some()
}

/// A byte row of `job` with the one byte `b`.
fn job_bytes(job: flatcraft_engine::jobs::JobId, b: u8) -> LogRow {
    LogRow::Bytes {
        job: Some(job),
        ep: 0x01,
        entry: LogEntry {
            t_ms: 10,
            dir: Dir::Out,
            bytes: vec![b],
        },
    }
}

/// A start or end line of job `job` named `name`.
fn marker(
    job: flatcraft_engine::jobs::JobId,
    name: &str,
    edge: flatcraft_engine::jobs::log::MarkerEdge,
) -> LogRow {
    LogRow::Marker(flatcraft_engine::jobs::log::JobMarker {
        edge,
        at: "2026-12-18T10:00:00Z".into(),
        job,
        name: name.into(),
        step: None,
        machine: "Cameo".into(),
        machine_id: flatcraft_engine::machines::MachineId("m1".into()),
        plotter: "Silhouette Cameo 2".into(),
        serial: None,
    })
}

#[test]
fn clear_hides_the_rows_and_undo_brings_them_back() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, clock) = window(&dir);
    assert!(!has_button(&h, debug::UNDO_CLEAR));
    send(&mut h, &clock, 0);
    let before = shown(&h);
    assert!(!before.is_empty());
    let first_job = before[0].job;
    // A picked row and a picked job are forgotten by the Clear.
    h.get_by_label_contains("ended: done").click();
    h.run_plan();
    assert!(!app(&h).ui.debug.selected.is_empty());
    click(&mut h, debug::CLEAR);
    assert!(shown(&h).is_empty(), "{:?}", shown(&h));
    assert!(app(&h).ui.debug.selected.is_empty());
    assert!(has_button(&h, debug::UNDO_CLEAR));
    assert!(!has_button(&h, debug::CLEAR));
    // Copy has nothing left to take.
    let copy_button = h.get_by_role_and_label(Role::Button, debug::COPY);
    assert!(copy_button.accesskit_node().is_disabled());
    assert!(h.query_by_label_contains("ended: done").is_none());
    // Undo puts back exactly what was cleared.
    click(&mut h, debug::UNDO_CLEAR);
    assert_eq!(shown(&h), before);
    assert!(has_button(&h, debug::CLEAR));
    // Clear again, send again: only the new job's rows, its start first.
    click(&mut h, debug::CLEAR);
    send(&mut h, &clock, 0);
    let after = shown(&h);
    assert!(!after.is_empty());
    assert_eq!(after[0].kind, RowKind::Marker);
    assert!(after[0].meaning.contains("started"), "{}", after[0].meaning);
    assert_ne!(after[0].job, first_job);
    assert!(after.iter().all(|r| r.job == after[0].job));
    // Copy takes what the tab shows: the new job only.
    let text = copy(&mut h);
    assert_eq!(text.lines().count(), 1 + after.len(), "{text}");
    // The Job list names only jobs with rows left to show.
    let jobs = app(&h).ui.debug.jobs.clone();
    assert_eq!(jobs.len(), 1, "{jobs:?}");
    for card in [debug::BYTE_LOG_CLEAR_CARD, debug::UNDO_CLEAR_CARD] {
        assert!(!card.contains('\u{2014}'));
    }
}

#[test]
fn a_clear_in_the_middle_of_a_job_keeps_its_later_rows() {
    use flatcraft_engine::jobs::JobId;
    use flatcraft_engine::jobs::log::{MarkerEdge, MarkerEnd};
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = window(&dir);
    let runner = app(&h).session.lock().unwrap().jobs.clone();
    let id = JobId(9);
    runner.push_log_row(marker(id, "rocket", MarkerEdge::Start));
    runner.push_log_row(job_bytes(id, b'A'));
    runner.push_log_row(job_bytes(id, b'B'));
    h.run_plan();
    // The Clear's card says what it does.
    h.get_by_role_and_label(Role::Button, debug::CLEAR).hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, debug::BYTE_LOG_CLEAR_CARD));
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    click(&mut h, debug::CLEAR);
    runner.push_log_row(job_bytes(id, b'C'));
    runner.push_log_row(job_bytes(id, b'D'));
    runner.push_log_row(marker(id, "rocket", MarkerEdge::End(MarkerEnd::Done)));
    h.run_plan();
    // The Job list still has job 9, named from its start line.
    let jobs = app(&h).ui.debug.jobs.clone();
    assert_eq!(jobs, vec![(id, "rocket".to_string())]);
    h.get_by_role_and_label(Role::ComboBox, debug::JOB_FILTER)
        .click();
    h.run_plan();
    h.get_by_label(&debug::job_label(&jobs[0])).click();
    h.run_plan();
    assert_eq!(app(&h).ui.debug.job_filter, JobFilter::Job(id));
    let rows = shown(&h);
    let what: Vec<(RowKind, String)> = rows.iter().map(|r| (r.kind, r.hex.clone())).collect();
    assert_eq!(
        what,
        vec![
            (RowKind::Bytes, "43".to_string()),
            (RowKind::Bytes, "44".to_string()),
            (RowKind::Marker, String::new()),
        ]
    );
    assert!(
        rows[2].meaning.contains("ended: done"),
        "{}",
        rows[2].meaning
    );
}

#[test]
fn clear_on_the_preview_listing_is_dimmed_with_why() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, clock) = window(&dir);
    tab(&mut h, "Listing");
    let clear = h.get_by_role_and_label(Role::Button, debug::CLEAR);
    assert!(clear.accesskit_node().is_disabled());
    clear.hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, debug::PREVIEW_NO_CLEAR));
    assert!(shows(&h, debug::LISTING_CLEAR_CARD));
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    // Last sent can be cleared, until the next send.
    tab(&mut h, "Byte log");
    send(&mut h, &clock, 0);
    tab(&mut h, "Listing");
    h.get_by_role_and_label(Role::RadioButton, "Last sent")
        .click();
    h.run_plan();
    assert!(shows(&h, "Last sent: "));
    click(&mut h, debug::CLEAR);
    assert!(shows(&h, debug::LISTING_CLEARED));
    assert!(!shows(&h, "Last sent: "));
    let copy_button = h.get_by_role_and_label(Role::Button, debug::COPY);
    assert!(copy_button.accesskit_node().is_disabled());
    click(&mut h, debug::UNDO_CLEAR);
    assert!(shows(&h, "Last sent: "));
    click(&mut h, debug::CLEAR);
    assert!(shows(&h, debug::LISTING_CLEARED));
    // A new send shows again.
    tab(&mut h, "Byte log");
    let ended = app(&h)
        .ui
        .debug
        .log_rows
        .iter()
        .filter(|r| r.meaning.contains("ended: "))
        .count();
    send(&mut h, &clock, ended);
    tab(&mut h, "Listing");
    assert!(shows(&h, "Last sent: "));
    assert!(!shows(&h, debug::LISTING_CLEARED));
    for text in [
        debug::PREVIEW_NO_CLEAR,
        debug::LISTING_CLEAR_CARD,
        debug::LISTING_CLEARED,
    ] {
        assert!(!text.contains('\u{2014}'));
    }
}

#[test]
fn clear_closes_the_capture_and_undo_reopens_it() {
    let dir = tempfile::tempdir().unwrap();
    let fixture = dir.path().join("c.jsonl");
    let record = flatcraft_device::capture::CaptureRecord {
        t: 0.0,
        dir: Dir::Out,
        ep: 0x01,
        device: None,
        bytes: b"H\x03".to_vec(),
    };
    std::fs::write(&fixture, flatcraft_device::capture::to_jsonl(&[record])).unwrap();
    let (mut h, _clock) = window_picking(&dir, common::FakePicker::answering([fixture.clone()]));
    tab(&mut h, "Capture");
    let clear = h.get_by_role_and_label(Role::Button, debug::CLEAR);
    assert!(clear.accesskit_node().is_disabled(), "no capture yet");
    h.get_by_role_and_label(Role::Button, "Open capture...")
        .click();
    h.run_plan();
    assert!(shows(&h, "c.jsonl"));
    h.get_by_role_and_label(Role::Button, debug::CLEAR).hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, debug::CAPTURE_CLEAR_CARD));
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    click(&mut h, debug::CLEAR);
    assert!(app(&h).ui.debug.capture.is_none());
    assert!(shows(
        &h,
        "Load a capture to see what the plotter really heard."
    ));
    assert!(fixture.exists(), "the file stays on disk");
    h.get_by_role_and_label(Role::Button, debug::UNDO_CLEAR)
        .hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, debug::UNDO_CLEAR_CARD));
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    click(&mut h, debug::UNDO_CLEAR);
    assert_eq!(app(&h).ui.debug.capture.as_ref().unwrap().name, "c.jsonl");
    assert_eq!(app(&h).ui.debug.capture.as_ref().unwrap().rows.len(), 1);
    assert!(has_button(&h, debug::CLEAR));
    assert!(!debug::CAPTURE_CLEAR_CARD.contains('\u{2014}'));
}

#[test]
fn the_clear_stays_after_the_window_closes_but_the_undo_goes() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = window(&dir);
    push_rows(&h, b"AB");
    h.run_plan();
    click(&mut h, debug::CLEAR);
    assert!(shown(&h).is_empty());
    assert!(app(&h).ui.debug.undo.is_some());
    // Closed from the ribbon, opened again.
    open_debug(&mut h);
    assert!(!app(&h).ui.show_debug);
    assert!(app(&h).ui.debug.undo.is_none());
    open_debug(&mut h);
    assert!(app(&h).ui.show_debug);
    assert!(shown(&h).is_empty(), "the clear stays");
    assert!(!has_button(&h, debug::UNDO_CLEAR));
    assert!(has_button(&h, debug::CLEAR));
    // New rows show at once.
    push_rows(&h, b"C");
    h.run_plan();
    assert_eq!(shown(&h).len(), 1);
}

#[test]
fn a_second_clear_takes_the_new_rows_and_replaces_the_undo() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, _clock) = window(&dir);
    push_rows(&h, b"AB");
    h.run_plan();
    click(&mut h, debug::CLEAR);
    // Nothing new yet: only Undo clear.
    assert!(has_button(&h, debug::UNDO_CLEAR));
    assert!(!has_button(&h, debug::CLEAR));
    push_rows(&h, b"C");
    h.run_plan();
    // New rows: Clear is back beside Undo clear, with its card.
    assert!(has_button(&h, debug::UNDO_CLEAR));
    let clear = h.get_by_role_and_label(Role::Button, debug::CLEAR);
    assert!(!clear.accesskit_node().is_disabled());
    clear.hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, debug::BYTE_LOG_CLEAR_CARD));
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    click(&mut h, debug::CLEAR);
    assert!(shown(&h).is_empty());
    assert!(!has_button(&h, debug::CLEAR));
    // Undo brings back only what the second Clear hid.
    click(&mut h, debug::UNDO_CLEAR);
    let hex: Vec<String> = shown(&h).into_iter().map(|r| r.hex).collect();
    assert_eq!(hex, ["43"]);
    assert!(!has_button(&h, debug::UNDO_CLEAR));
}

#[test]
fn undo_clear_shows_only_where_it_brings_something_back() {
    let dir = tempfile::tempdir().unwrap();
    let (mut h, clock) = window(&dir);
    send(&mut h, &clock, 0);
    tab(&mut h, "Listing");
    h.get_by_role_and_label(Role::RadioButton, "Last sent")
        .click();
    h.run_plan();
    click(&mut h, debug::CLEAR);
    assert!(has_button(&h, debug::UNDO_CLEAR));
    // On Preview there is nothing it would bring back.
    h.get_by_role_and_label(Role::RadioButton, "Preview")
        .click();
    h.run_plan();
    assert!(!has_button(&h, debug::UNDO_CLEAR));
    let clear = h.get_by_role_and_label(Role::Button, debug::CLEAR);
    assert!(clear.accesskit_node().is_disabled());
    h.get_by_role_and_label(Role::RadioButton, "Last sent")
        .click();
    h.run_plan();
    assert!(has_button(&h, debug::UNDO_CLEAR));
    // A new send shows its listing: Undo clear goes, Clear is there.
    tab(&mut h, "Byte log");
    let ended = app(&h)
        .ui
        .debug
        .log_rows
        .iter()
        .filter(|r| r.meaning.contains("ended: "))
        .count();
    send(&mut h, &clock, ended);
    tab(&mut h, "Listing");
    assert!(shows(&h, "Last sent: "));
    assert!(!has_button(&h, debug::UNDO_CLEAR));
    let clear = h.get_by_role_and_label(Role::Button, debug::CLEAR);
    assert!(!clear.accesskit_node().is_disabled());
}

#[test]
fn layout_has_no_debug_toggle() {
    use flatcraft::ui::prepare::RibbonTab;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = common::harness_sized(&dir, s, [1700.0, 1000.0], 8, |a| a);
    common::to_layout(&mut h);
    for tab in RibbonTab::ALL {
        h.get_by_role_and_label(Role::Tab, tab.name()).click();
        h.run_plan();
        assert!(h.query_by_label("Debug panel").is_none(), "{tab:?}");
    }
    assert!(flatcraft::ui::tools::by_id("panel.debug").is_none());
}

#[test]
fn debug_hides_in_layout_and_comes_back_in_prepare() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s, |a| a);
    to_cut(&mut h);
    h.get_by_label("Debug panel").click();
    h.run_plan();
    assert!(app(&h).ui.debug.window_rect.is_some());
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    assert!(app(&h).ui.debug.window_rect.is_none());
    assert!(app(&h).ui.show_debug, "the choice stays");
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(app(&h).ui.debug.window_rect.is_some());
}

#[test]
fn the_prepare_bar_debug_toggle_has_a_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s, |a| a);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Debug panel").hover();
    h.run_plan();
    h.run_plan();
    assert!(
        shows(
            &h,
            "For the curious: what the app planned and what goes to the plotter."
        ),
        "the toggle's card says what it is for"
    );
}
