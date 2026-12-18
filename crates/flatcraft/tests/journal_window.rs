//! The Journal window: every job ever sent, from the cut log and its
//! archives, read on a thread of its own and listed newest first.

mod common;
use common::RunPlan;

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{AppHarness, app, app_mut, session};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Action;
use flatcraft::ui::jobs_window as jw;
use flatcraft::ui::journal_window as jn;
use flatcraft::ui::menu_model::Cmd;
use flatcraft_engine::cutlog::{self, CutEntry, CutLog, Target};
use flatcraft_mcp::SharedSession;

// ---------------------------------------------------------------- helpers

/// A done File Output cut as 0.1.0 wrote it.
const BASE: &str = r#"{"kind":"cut","id":"c-0001","date":"2026-12-10T10:00:00Z","document":"Fox","plotter_id":"file-output-gpgl-cameo2","plotter":"File Output (GPGL, Cameo 2)","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":1200,"toolpaths":3,"cut_mm":400.0,"travel_mm":120.0},"target":{"kind":"file","files":["/tmp/out/Fox.gpgl"]},"machine_id":"m-0123456789abcdef","machine":"File Output","end":{"state":"done"}}"#;

/// A cut named `document` with id `id`, sent at `date`.
fn entry(id: &str, document: &str, date: &str) -> CutEntry {
    let mut e: CutEntry = serde_json::from_str(BASE).unwrap();
    e.id = id.into();
    e.document = document.into();
    e.date = date.into();
    e
}

fn log(dir: &tempfile::TempDir, e: &CutEntry) {
    cutlog::append(dir.path(), e).unwrap();
}

/// Writes `entries` into the archive of `year`, as compaction does.
fn archive(dir: &tempfile::TempDir, year: i32, entries: &[CutEntry]) {
    let mut text = String::new();
    for e in entries {
        let mut v = serde_json::to_value(e).unwrap();
        v["kind"] = "cut".into();
        text.push_str(&serde_json::to_string(&v).unwrap());
        text.push('\n');
    }
    std::fs::create_dir_all(dir.path().join(cutlog::ARCHIVE_DIR)).unwrap();
    std::fs::write(cutlog::archive_path(dir.path(), year), text).unwrap();
}

/// A window of `size` on a session without jobs, with a fixed clock.
fn window_sized(dir: &tempfile::TempDir, size: [f32; 2]) -> (SharedSession, AppHarness) {
    let s = session(dir);
    let start = Instant::now();
    let mut h = common::harness_sized(dir, s.clone(), size, 4, move |a| {
        a.with_clock(move || start)
    });
    h.run_plan();
    (s, h)
}

fn window(dir: &tempfile::TempDir) -> (SharedSession, AppHarness) {
    window_sized(dir, [1400.0, 900.0])
}

/// Steps frames until `done` holds; fails after 10 s.
fn step_until(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Opens the journal and waits until its read is in.
fn open(h: &mut AppHarness) {
    app_mut(h).ui.journal.show();
    step_until(h, "the journal is read", |h| !app(h).ui.journal.loading());
    h.run_plan();
}

fn rows(h: &AppHarness) -> Vec<String> {
    app(h).ui.journal.rows().to_vec()
}

fn shown(h: &AppHarness, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// Whether a node labelled `label` shows inside the journal.
fn in_journal(h: &AppHarness, label: &str) -> bool {
    let Some(rect) = app(h).ui.journal.rect else {
        return false;
    };
    h.query_all_by_label(label)
        .any(|n| n.accesskit_node().role() != Role::TextRun && rect.contains(n.rect().center()))
}

/// Puts `reader` in place of `cutlog::read_all`.
fn with_reader(h: &mut AppHarness, reader: Arc<dyn Fn(&std::path::Path) -> CutLog + Send + Sync>) {
    let w = std::mem::take(&mut app_mut(h).ui.journal);
    app_mut(h).ui.journal = w.with_reader(reader);
}

/// Hovers the node labelled `label` and returns whether `card` shows.
fn card_shows(h: &mut AppHarness, label: &str, card: &str) -> bool {
    h.get_by_label(label).hover();
    h.run_plan();
    h.run_plan();
    h.query_all_by_label_contains(card).next().is_some()
}

// ---------------------------------------------------------------- tests

#[test]
fn the_texts_are_as_written() {
    assert_eq!(jn::TITLE, "Journal");
    assert_eq!(jn::CLOSE_NAME, "Close Journal");
    assert_eq!(
        jn::CLOSE_HINT,
        "Closes the journal. Escape closes it too. Closing removes nothing."
    );
    assert_eq!(jn::LOADING, "Loading the journal...");
    assert_eq!(
        jn::EMPTY,
        "No jobs in the journal yet. Every job you send lands here, so you can make it again later."
    );
    assert_eq!(jw::OPEN_JOURNAL, "Open the journal");
    assert_eq!(
        jw::OPEN_JOURNAL_CARD,
        "Opens the journal: every job you ever sent, with its file and settings, so you can find it and make it again. This list shows only the latest ones."
    );
    assert_eq!(
        [
            jn::COL_WHEN,
            jn::COL_DOCUMENT,
            jn::COL_MACHINE,
            jn::COL_MATERIAL,
            jn::COL_END,
            jn::COL_RATING
        ],
        [
            "When",
            "Document",
            "Machine",
            "Material",
            "How it ended",
            "Rating"
        ]
    );
}

#[test]
fn open_the_journal_from_the_jobs_list() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    app_mut(&mut h).ui.jobs.show();
    h.run_plan();
    assert!(!shown(&h, jn::TITLE));
    h.get_by_role_and_label(Role::Button, jw::OPEN_JOURNAL)
        .click();
    h.run_plan();
    assert!(app(&h).ui.journal.open, "the journal opens");
    assert!(!app(&h).ui.jobs.open, "the jobs list closes");
    assert!(shown(&h, jn::TITLE));
}

#[test]
fn open_the_journal_from_the_window_menu() {
    assert_eq!(Cmd::Journal.action(0, &[]), Some(Action::OpenJournal));
    assert_eq!(Cmd::parse(&Cmd::Journal.id()), Some(Cmd::Journal));
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    // The menu works while only the jobs list is open, and closes it.
    app_mut(&mut h).ui.jobs.show();
    h.run_plan();
    let asked = app(&h).menu_gate(vec![Action::OpenJournal]);
    assert_eq!(asked, vec![Action::OpenJournal]);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, asked);
    h.run_plan();
    assert!(app(&h).ui.journal.open);
    assert!(!app(&h).ui.jobs.open, "the jobs list closed first");
    assert!(shown(&h, jn::TITLE));
    // Another dialog keeps the menu away.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(!app(&h).ui.journal.open);
    app_mut(&mut h).ui.show_settings = true;
    h.run_plan();
    assert!(app(&h).menu_gate(vec![Action::OpenJournal]).is_empty());
}

/// Whether the menu bar's item `cmd` is enabled now.
fn menu_enabled(h: &AppHarness, cmd: &Cmd) -> bool {
    let m = app(h).menu_model(&h.ctx, None);
    m.leaves()
        .into_iter()
        .find(|l| &l.cmd == cmd)
        .unwrap_or_else(|| panic!("{cmd:?}"))
        .enabled
}

#[test]
fn window_journal_stays_enabled_over_the_jobs_list_only() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    assert!(menu_enabled(&h, &Cmd::Journal));
    app_mut(&mut h).ui.jobs.show();
    h.run_plan();
    assert!(menu_enabled(&h, &Cmd::Journal), "over the jobs list");
    assert!(!menu_enabled(&h, &Cmd::Materials), "the rest stays dimmed");
    h.key_press(egui::Key::Escape);
    h.run_plan();
    app_mut(&mut h).ui.show_settings = true;
    h.run_plan();
    assert!(!menu_enabled(&h, &Cmd::Journal), "over another dialog");
}

#[test]
fn a_job_logged_without_its_end_shows_done() {
    let dir = tempfile::tempdir().unwrap();
    // 0.1.0 wrote no end, and only a send that finished.
    let mut e = entry("a", "Old fox", "2026-12-01T10:00:00Z");
    e.end = None;
    log(&dir, &e);
    let (_s, mut h) = window(&dir);
    open(&mut h);
    assert_eq!(rows(&h), ["a"]);
    assert!(in_journal(&h, jw::DONE));
    assert!(!in_journal(&h, jw::FAILED));
    // "Not rated" carries no card that says it did not finish.
    assert!(!card_shows(
        &mut h,
        jw::NOT_RATED,
        flatcraft_engine::cutlog::NOT_DONE_NOT_RATED
    ));
}

#[test]
fn loading_shows_until_the_read_is_done() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, &entry("a", "Fox", "2026-12-01T10:00:00Z"));
    let (_s, mut h) = window(&dir);
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    with_reader(
        &mut h,
        Arc::new(move |p| {
            wait.lock().unwrap().recv().ok();
            cutlog::read_all(p)
        }),
    );
    app_mut(&mut h).ui.journal.show();
    for _ in 0..4 {
        h.step();
    }
    assert!(app(&h).ui.journal.loading());
    assert!(shown(&h, jn::LOADING), "the table says it loads");
    assert!(rows(&h).is_empty());
    go.send(()).unwrap();
    step_until(&mut h, "the rows come in", |h| !app(h).ui.journal.loading());
    h.run_plan();
    assert_eq!(rows(&h), ["a"]);
    assert!(!shown(&h, jn::LOADING));
    assert!(shown(&h, "Fox"));
}

#[test]
fn the_window_never_reads_on_the_ui_thread() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, &entry("a", "Fox", "2026-12-01T10:00:00Z"));
    let (_s, mut h) = window(&dir);
    let threads = Arc::new(Mutex::new(Vec::new()));
    let seen = threads.clone();
    with_reader(
        &mut h,
        Arc::new(move |p| {
            seen.lock().unwrap().push(std::thread::current().id());
            cutlog::read_all(p)
        }),
    );
    open(&mut h);
    log(&dir, &entry("b", "Owl", "2026-12-02T10:00:00Z"));
    step_until(&mut h, "the new entry is read", |h| rows(h).len() == 2);
    let threads = threads.lock().unwrap();
    assert!(threads.len() >= 2, "{threads:?}");
    let ui = std::thread::current().id();
    assert!(threads.iter().all(|t| *t != ui), "{threads:?}");
}

#[test]
fn the_journal_lists_archived_and_logged_jobs_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    archive(&dir, 2025, &[entry("a", "Ant", "2025-06-01T10:00:00Z")]);
    // Read order is a, c, b: the order shown comes from the dates.
    log(&dir, &entry("c", "Cat", "2026-12-01T10:00:00Z"));
    log(&dir, &entry("b", "Bee", "2026-06-01T10:00:00Z"));
    let (_s, mut h) = window(&dir);
    open(&mut h);
    assert_eq!(rows(&h), ["c", "b", "a"]);
    let top = |label: &str| h.get_by_label(label).rect().top();
    assert!(top("Cat") < top("Bee") && top("Bee") < top("Ant"));
    assert_eq!(app(&h).ui.journal.loaded("a").unwrap().document, "Ant");
    assert!(app(&h).ui.journal.loaded("x").is_none());
}

#[test]
fn a_removed_entry_is_loaded_but_not_listed() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, &entry("a", "Ant", "2026-12-01T10:00:00Z"));
    log(&dir, &entry("b", "Bee", "2026-12-02T10:00:00Z"));
    let (s, mut h) = window(&dir);
    s.lock()
        .unwrap()
        .remove_cut_entries(&["a".to_string()])
        .unwrap();
    open(&mut h);
    assert_eq!(rows(&h), ["b"]);
    assert_eq!(app(&h).ui.journal.loaded("a").unwrap().document, "Ant");
}

#[test]
fn an_empty_journal_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    open(&mut h);
    assert!(rows(&h).is_empty());
    assert!(shown(&h, jn::EMPTY));
    assert!(!shown(&h, jn::LOADING));
}

#[test]
fn test_machine_jobs_show_only_with_developer() {
    let dir = tempfile::tempdir().unwrap();
    let mut t = entry("t", "Test run", "2026-12-02T10:00:00Z");
    t.target = Target::Test;
    log(&dir, &t);
    log(&dir, &entry("u", "Real cut", "2026-12-01T10:00:00Z"));
    let (s, mut h) = window(&dir);
    assert!(!s.lock().unwrap().prefs.developer);
    open(&mut h);
    assert_eq!(rows(&h), ["u"]);
    assert!(!shown(&h, "Test run"));
    s.lock().unwrap().prefs.developer = true;
    h.run_plan();
    assert_eq!(rows(&h), ["t", "u"]);
    assert!(shown(&h, "Test run"));
}

#[test]
fn a_new_send_is_read_again_while_open() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, &entry("a", "Ant", "2026-12-01T10:00:00Z"));
    let (_s, mut h) = window(&dir);
    open(&mut h);
    assert_eq!(rows(&h), ["a"]);
    log(&dir, &entry("b", "Bee", "2026-12-02T10:00:00Z"));
    step_until(&mut h, "the new entry shows", |h| rows(h) == ["b", "a"]);
    h.run_plan();
    assert!(shown(&h, "Bee"));
    // No "Loading" flash while it is read again.
    assert!(!shown(&h, jn::LOADING));
}

#[test]
fn a_read_that_ends_after_a_newer_one_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, &entry("a", "Ant", "2026-12-01T10:00:00Z"));
    let (_s, mut h) = window(&dir);
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let calls = Arc::new(Mutex::new(0));
    let n = calls.clone();
    with_reader(
        &mut h,
        Arc::new(move |p| {
            let first = {
                let mut n = n.lock().unwrap();
                *n += 1;
                *n == 1
            };
            let log = cutlog::read_all(p);
            if first {
                // The first read is slow and ends last.
                wait.lock().unwrap().recv().ok();
            }
            log
        }),
    );
    app_mut(&mut h).ui.journal.show();
    for _ in 0..3 {
        h.step();
    }
    log(&dir, &entry("b", "Bee", "2026-12-02T10:00:00Z"));
    step_until(&mut h, "the second read is in", |h| rows(h) == ["b", "a"]);
    go.send(()).unwrap();
    for _ in 0..10 {
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(*calls.lock().unwrap(), 2);
    assert_eq!(rows(&h), ["b", "a"], "the older read did not win");
}

#[test]
fn closing_drops_what_was_read() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, &entry("a", "Ant", "2026-12-01T10:00:00Z"));
    let (_s, mut h) = window(&dir);
    open(&mut h);
    assert!(app(&h).ui.journal.loaded("a").is_some());
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(!app(&h).ui.journal.open);
    assert!(app(&h).ui.journal.loaded("a").is_none());
    assert!(rows(&h).is_empty());
}

#[test]
fn escape_closes_the_journal() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    open(&mut h);
    assert!(shown(&h, jn::TITLE));
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(!app(&h).ui.journal.open);
    assert!(!shown(&h, jn::TITLE));
    // The × closes it too.
    open(&mut h);
    h.get_by_role_and_label(Role::Button, jn::CLOSE_NAME)
        .click();
    h.run_plan();
    assert!(!app(&h).ui.journal.open);
}

#[test]
fn the_window_controls_have_cards() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    open(&mut h);
    assert!(card_shows(&mut h, jn::CLOSE_NAME, jn::CLOSE_HINT));
    h.key_press(egui::Key::Escape);
    h.run_plan();
    app_mut(&mut h).ui.jobs.show();
    h.run_plan();
    assert!(card_shows(&mut h, jw::OPEN_JOURNAL, jw::OPEN_JOURNAL_CARD));
}

#[test]
fn a_narrow_window_drops_material_then_machine() {
    let heads = |h: &AppHarness| {
        [
            jn::COL_WHEN,
            jn::COL_DOCUMENT,
            jn::COL_MACHINE,
            jn::COL_MATERIAL,
            jn::COL_END,
            jn::COL_RATING,
        ]
        .into_iter()
        .filter(|l| in_journal(h, l))
        .collect::<Vec<_>>()
    };
    for (width, want) in [
        (
            1400.0,
            vec![
                "When",
                "Document",
                "Machine",
                "Material",
                "How it ended",
                "Rating",
            ],
        ),
        (
            1150.0,
            vec!["When", "Document", "Machine", "How it ended", "Rating"],
        ),
        (1000.0, vec!["When", "Document", "How it ended", "Rating"]),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let (_s, mut h) = window_sized(&dir, [width, 900.0]);
        open(&mut h);
        assert_eq!(heads(&h), want, "a window {width} wide");
    }
}

// ---------------------------------------------------------------- fix round 1

/// A `px` square PNG, as freeze writes job pictures.
fn png(px: u32) -> Vec<u8> {
    let mut p = tiny_skia::Pixmap::new(px, px).unwrap();
    p.fill(tiny_skia::Color::from_rgba8(200, 60, 40, 255));
    p.encode_png().unwrap()
}

/// `n` logged jobs that share one 320 px picture, one a minute.
fn log_pictured(dir: &tempfile::TempDir, n: usize) {
    let name = cutlog::write_thumbnail(dir.path(), "shared", &png(320)).unwrap();
    for i in 0..n {
        let date = jiff::Timestamp::from_second(1_765_000_000 + 60 * i as i64)
            .unwrap()
            .to_string();
        let mut e = entry(&format!("e{i:04}"), &format!("Job {i}"), &date);
        e.thumbnail = Some(name.clone());
        log(dir, &e);
    }
}

/// Wheels the table down by `points`.
fn scroll_down(h: &mut AppHarness, points: f32) {
    let rect = app(h).ui.journal.rect.unwrap();
    h.hover_at(rect.center());
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -points),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Trackpad,
        modifiers: egui::Modifiers::NONE,
    });
    for _ in 0..3 {
        h.step();
    }
}

#[test]
fn thumbnails_are_small_and_the_cache_stays_bounded() {
    let dir = tempfile::tempdir().unwrap();
    log_pictured(&dir, 400);
    let (_s, mut h) = window(&dir);
    open(&mut h);
    for _ in 0..6 {
        h.step();
    }
    let top = rows(&h)[0].clone();
    let size = app(&h)
        .ui
        .journal
        .thumb_size(&top)
        .expect("the top row's picture");
    assert!(
        size[0] <= jw::THUMB_TEXTURE_PX && size[1] <= jw::THUMB_TEXTURE_PX,
        "{size:?}: no larger than twice its drawn size"
    );
    for _ in 0..80 {
        scroll_down(&mut h, 200.0);
        let held = app(&h).ui.journal.thumbs_held();
        assert!(held <= jn::THUMBS_KEPT, "{held} pictures held");
    }
    let last = rows(&h).last().unwrap().clone();
    step_until(&mut h, "the bottom row's picture", |h| {
        app(h).ui.journal.thumb_size(&last).is_some()
    });
    assert!(
        app(&h).ui.journal.thumb_size(&top).is_none(),
        "the top row's picture was let go"
    );
}

#[test]
fn a_frame_decodes_only_a_few_pictures() {
    let dir = tempfile::tempdir().unwrap();
    log_pictured(&dir, 60);
    let (_s, mut h) = window(&dir);
    app_mut(&mut h).ui.journal.show();
    let mut before = 0;
    let start = Instant::now();
    // From the first frame with rows on: no frame decodes more than a few.
    let mut after_load = 0;
    while after_load < 6 {
        assert!(start.elapsed() < Duration::from_secs(10));
        h.step();
        let now = app(&h).ui.journal.thumbs_held();
        assert!(now - before <= jn::DECODES_PER_FRAME, "{before} -> {now}");
        before = now;
        if !app(&h).ui.journal.loading() {
            after_load += 1;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(before > jn::DECODES_PER_FRAME, "the pictures still come");
}

#[test]
fn a_reader_that_fails_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    let calls = Arc::new(Mutex::new(0));
    let n = calls.clone();
    with_reader(
        &mut h,
        Arc::new(move |_| {
            *n.lock().unwrap() += 1;
            panic!("a broken disk")
        }),
    );
    app_mut(&mut h).ui.journal.show();
    step_until(&mut h, "the read fails", |h| shown(h, jn::FAILED_READ));
    assert_eq!(
        jn::FAILED_READ,
        "The journal could not be read. Close it and open it again."
    );
    assert!(!app(&h).ui.journal.loading());
    assert!(!shown(&h, jn::LOADING));
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(*calls.lock().unwrap(), 1, "no retry by itself");
    // Opening again tries again.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    app_mut(&mut h).ui.journal.show();
    step_until(&mut h, "the second read fails", |_| {
        *calls.lock().unwrap() == 2
    });
}
