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
        assert!(
            now.saturating_sub(before) <= jn::DECODES_PER_FRAME,
            "{before} -> {now}"
        );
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

// ---------------------------------------------------------------- search, filters and sort (Task 9)

fn rated(e: &mut CutEntry, result: flatcraft_materials::record::CutResult) {
    e.rating = Some(cutlog::EntryRating {
        steps: vec![(0, result)],
        note: String::new(),
    });
}

/// Five jobs on two machines and two materials:
/// - fox: "Fox", Cameo A, vinyl, done, rated good, 12-05
/// - redfox: "Red fox", Cameo B, cardstock, failed, not rated, 12-06
/// - owl: "Owl", Cameo A, cardstock, failed, not rated, 11-20
/// - bee: "Bee", Cameo A, vinyl, failed, rated too deep, 12-08
/// - cal: "Offset test", Cameo A, vinyl, failed, a calibration, 12-15
fn jobs() -> Vec<CutEntry> {
    use flatcraft_materials::record::CutResult;
    let failed = || {
        Some(cutlog::JobEnd::Failed {
            reason: "The plotter went away.".into(),
        })
    };
    let on = |e: &mut CutEntry, machine: &str| e.machine = Some(machine.into());
    let card = |e: &mut CutEntry| {
        e.material_id = "cardstock".into();
        e.material = "Cardstock".into();
    };
    let mut fox = entry("fox", "Fox", "2026-12-05T10:00:00Z");
    on(&mut fox, "Cameo A");
    rated(&mut fox, CutResult::Worked);
    let mut redfox = entry("redfox", "Red fox", "2026-12-06T10:00:00Z");
    on(&mut redfox, "Cameo B");
    card(&mut redfox);
    redfox.end = failed();
    let mut owl = entry("owl", "Owl", "2026-11-20T10:00:00Z");
    on(&mut owl, "Cameo A");
    card(&mut owl);
    owl.end = failed();
    let mut bee = entry("bee", "Bee", "2026-12-08T10:00:00Z");
    on(&mut bee, "Cameo A");
    bee.end = failed();
    rated(&mut bee, CutResult::TooDeep);
    let mut cal = entry("cal", "Offset test", "2026-12-15T10:00:00Z");
    on(&mut cal, "Cameo A");
    cal.end = failed();
    cal.calibration = Some(cutlog::Calibration::OffsetSeries {
        offsets_mm: vec![0.1, 0.2],
    });
    vec![fox, redfox, owl, bee, cal]
}

/// A reader that hands out what `log` holds.
fn shared_reader(h: &mut AppHarness, log: &Arc<Mutex<CutLog>>) {
    let log = log.clone();
    with_reader(h, Arc::new(move |_| log.lock().unwrap().clone()));
}

/// A window whose journal reads `entries` (and `diagnostics`), open.
fn journal_of(
    dir: &tempfile::TempDir,
    entries: Vec<CutEntry>,
    diagnostics: Vec<String>,
) -> (SharedSession, AppHarness, Arc<Mutex<CutLog>>) {
    let (s, mut h) = window(dir);
    let log = Arc::new(Mutex::new(CutLog {
        entries,
        plain_diagnostics: diagnostics,
        ..CutLog::default()
    }));
    shared_reader(&mut h, &log);
    open(&mut h);
    (s, h, log)
}

/// The node `name` of role `role` inside the journal.
fn node<'a>(h: &'a AppHarness, role: Role, name: &'a str) -> egui_kittest::Node<'a> {
    let rect = app(h).ui.journal.rect.expect("the journal is drawn");
    h.query_all_by_role_and_label(role, name)
        .find(|n| rect.contains(n.rect().center()))
        .unwrap_or_else(|| panic!("no {role:?} {name} in the journal"))
}

/// Opens the combo `combo` and picks `choice` in its list.
fn choose(h: &mut AppHarness, combo: &str, choice: &str) {
    node(h, Role::ComboBox, combo).click();
    h.run_plan();
    // The list's items are buttons; the cells that say the same are labels.
    let at = h
        .query_all_by_role_and_label(Role::Button, choice)
        .last()
        .unwrap_or_else(|| panic!("no {choice} in {combo}"))
        .rect()
        .center();
    common::click_at(h, at);
    h.run_plan();
}

/// The labels the combo `combo` lists (it is opened and closed).
fn choices(h: &mut AppHarness, combo: &str) -> Vec<String> {
    // Buttons that were there before (Remove, say) are not in its list.
    let before: Vec<(Option<String>, egui::Rect)> = h
        .query_all_by_role(Role::Button)
        .map(|n| (n.accesskit_node().label(), n.rect()))
        .collect();
    node(h, Role::ComboBox, combo).click();
    h.run_plan();
    let rect = app(h).ui.journal.rect.unwrap();
    let combo_rect = node(h, Role::ComboBox, combo).rect();
    // The list opens under the combo.
    let listed = h
        .query_all_by_role(Role::Button)
        .filter(|n| {
            let r = n.rect();
            r.top() >= combo_rect.bottom() - 1.0
                && r.height() < metrics::ROW * 1.5
                && r.left() >= combo_rect.left() - 1.0
                && r.left() <= combo_rect.right()
                && rect.contains(r.center())
                && !before.contains(&(n.accesskit_node().label(), r))
        })
        .filter_map(|n| n.accesskit_node().label())
        .collect::<Vec<_>>();
    h.key_press(egui::Key::Escape);
    h.run_plan();
    listed
}

/// Hovers the text field `name` and returns whether `card` shows.
fn field_card(h: &mut AppHarness, name: &str, card: &str) -> bool {
    node(h, Role::TextInput, name).hover();
    h.run_plan();
    h.run_plan();
    let shows = h.query_all_by_label_contains(card).next().is_some();
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shows
}

/// Replaces what the text field `name` holds with `with`.
fn retype(h: &mut AppHarness, name: &str, with: &str) {
    node(h, Role::TextInput, name).click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.key_press(egui::Key::Backspace);
    h.run_plan();
    if !with.is_empty() {
        node(h, Role::TextInput, name).type_text(with);
    }
    h.run_plan();
}

#[test]
fn the_tool_row_texts_are_as_written() {
    assert_eq!(
        jn::NONE_MATCH,
        "No job matches. Clear the search or set a filter back to Any."
    );
    assert_eq!(jn::SEARCH_NAME, "Search the journal");
    assert_eq!(
        jn::SEARCH_CARD,
        "Finds jobs by document name, material, machine or note. Type a few letters of any of them."
    );
    assert_eq!(
        jn::WHEN_CHOICES,
        [
            "Any time",
            "Today",
            "This week",
            "This month",
            "This year",
            "Dates..."
        ]
    );
    assert_eq!(
        jn::WHEN_CARD,
        "Shows the jobs of a time. This week starts on Monday. Dates... lets you type the first and the last day."
    );
    assert_eq!([jn::FROM, jn::TO], ["From", "To"]);
    assert_eq!(jn::DATE_CARD, "A day like 2026-12-18. Both days count.");
    assert_eq!(
        jn::BAD_DATE_CARD,
        "Type the day as year-month-day, like 2026-12-18."
    );
    assert_eq!(jn::ANY_MACHINE, "Any machine");
    assert_eq!(jn::MACHINE_CARD, "Shows only the jobs of one machine.");
    assert_eq!(jn::ANY_MATERIAL, "Any material");
    assert_eq!(
        jn::MATERIAL_CARD,
        "Shows only the jobs with this material in any step."
    );
    assert_eq!(
        jn::END_CHOICES,
        [
            "Any end",
            "Done",
            "Failed",
            "Stopped",
            "Cancelled on the plotter"
        ]
    );
    assert_eq!(jn::END_CARD, "Shows only the jobs that ended this way.");
    assert_eq!(
        jn::RATING_CHOICES,
        ["Any rating", "Rated", "Not rated", "Good", "Not good"]
    );
    assert_eq!(
        jn::RATING_CARD,
        "Good: every rated step worked. Not good: a step was too shallow, too deep or went wrong in another way. A force ladder alone counts as rated, but not as good or not good."
    );
    assert_eq!(
        jn::KIND_CHOICES,
        ["Designs and calibration", "Designs", "Calibration"]
    );
    assert_eq!(
        jn::KIND_CARD,
        "Calibration jobs are test series and force ladders: they test settings and cut no design."
    );
    assert_eq!(
        jn::SORT_CARD,
        "Sorts the jobs by this column. Click again to turn the order around. Newest first is where it starts."
    );
    assert_eq!(jn::PARTLY_READ, "Some of the journal could not be read.");
    assert_eq!(jn::PARTLY_READ_LEAD, "These parts were skipped:");
    for t in [
        jn::FILTER_WHEN,
        jn::FILTER_MACHINE,
        jn::FILTER_MATERIAL,
        jn::FILTER_END,
        jn::FILTER_RATING,
        jn::FILTER_KIND,
    ] {
        assert!(!t.contains('\u{2014}'));
    }
}

#[test]
fn search_narrows_the_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    assert_eq!(rows(&h), ["cal", "bee", "redfox", "fox", "owl"]);
    retype(&mut h, jn::SEARCH_NAME, "fox");
    assert_eq!(rows(&h), ["redfox", "fox"]);
    // Material names count too.
    retype(&mut h, jn::SEARCH_NAME, "cardst");
    assert_eq!(rows(&h), ["redfox", "owl"]);
}

#[test]
fn filters_narrow_the_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    choose(&mut h, jn::FILTER_MACHINE, "Cameo A");
    assert_eq!(rows(&h), ["cal", "bee", "fox", "owl"]);
    choose(&mut h, jn::FILTER_END, jw::FAILED);
    assert_eq!(rows(&h), ["cal", "bee", "owl"]);
    choose(&mut h, jn::FILTER_RATING, "Not rated");
    assert_eq!(rows(&h), ["cal", "owl"]);
    choose(&mut h, jn::FILTER_KIND, "Calibration");
    assert_eq!(rows(&h), ["cal"]);
    choose(&mut h, jn::FILTER_KIND, "Designs");
    assert_eq!(rows(&h), ["owl"]);
    // Material: the cardstock jobs, back on any machine.
    choose(&mut h, jn::FILTER_MACHINE, jn::ANY_MACHINE);
    choose(&mut h, jn::FILTER_MATERIAL, "Cardstock");
    assert_eq!(rows(&h), ["redfox", "owl"]);
    choose(&mut h, jn::FILTER_RATING, "Good");
    assert!(rows(&h).is_empty());
}

#[test]
fn no_match_says_how_to_get_rows_back() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    assert!(!shown(&h, jn::NONE_MATCH));
    retype(&mut h, jn::SEARCH_NAME, "zebra");
    assert!(rows(&h).is_empty());
    assert!(shown(&h, jn::NONE_MATCH));
    assert!(!shown(&h, jn::EMPTY));
    retype(&mut h, jn::SEARCH_NAME, "");
    assert_eq!(rows(&h).len(), 5);
    assert!(!shown(&h, jn::NONE_MATCH));
}

#[test]
fn a_date_range_filters_and_a_bad_date_filters_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    // The day fields show only for Dates...
    assert!(h.query_by_label(jn::FROM).is_none());
    choose(&mut h, jn::FILTER_WHEN, "Dates...");
    retype(&mut h, jn::FROM, "2026-12-01");
    retype(&mut h, jn::TO, "2026-12-08");
    // Both days count: bee on 12-08 is in.
    assert_eq!(rows(&h), ["bee", "redfox", "fox"]);
    assert!(!field_card(&mut h, jn::FROM, jn::BAD_DATE_CARD));
    assert!(field_card(&mut h, jn::FROM, jn::DATE_CARD));
    retype(&mut h, jn::FROM, "12/01");
    assert_eq!(
        rows(&h).len(),
        5,
        "a day that does not read filters nothing"
    );
    assert!(field_card(&mut h, jn::FROM, jn::BAD_DATE_CARD), "marked");
    // An empty day leaves that end open.
    retype(&mut h, jn::FROM, "");
    assert_eq!(rows(&h), ["bee", "redfox", "fox", "owl"]);
    choose(&mut h, jn::FILTER_WHEN, "Any time");
    assert!(h.query_by_label(jn::FROM).is_none());
    assert_eq!(rows(&h).len(), 5);
}

/// The arrow next to the head `head`, if it shows one.
fn arrow(h: &AppHarness, head: &str) -> Option<String> {
    let at = node(h, Role::Button, head).rect();
    ["^", "v"]
        .into_iter()
        .find(|a| {
            h.query_all_by_label(a).any(|n| {
                let r = n.rect();
                r.left() >= at.right() - 1.0
                    && r.left() <= at.right() + metrics::SPACE_16
                    && r.center().y > at.top()
                    && r.center().y < at.bottom()
            })
        })
        .map(str::to_string)
}

use flatcraft::ui::metrics;

#[test]
fn a_column_head_sorts_and_turns_around() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    // Newest first is where it starts.
    assert_eq!(arrow(&h, jn::COL_WHEN).as_deref(), Some("v"));
    assert_eq!(arrow(&h, jn::COL_DOCUMENT), None);
    node(&h, Role::Button, jn::COL_DOCUMENT).click();
    h.run_plan();
    assert_eq!(rows(&h), ["bee", "fox", "cal", "owl", "redfox"]);
    assert_eq!(arrow(&h, jn::COL_DOCUMENT).as_deref(), Some("^"));
    assert_eq!(arrow(&h, jn::COL_WHEN), None);
    node(&h, Role::Button, jn::COL_DOCUMENT).click();
    h.run_plan();
    assert_eq!(rows(&h), ["redfox", "owl", "cal", "fox", "bee"]);
    assert_eq!(arrow(&h, jn::COL_DOCUMENT).as_deref(), Some("v"));
    // When starts newest first again, then turns around.
    node(&h, Role::Button, jn::COL_WHEN).click();
    h.run_plan();
    assert_eq!(rows(&h), ["cal", "bee", "redfox", "fox", "owl"]);
    assert_eq!(arrow(&h, jn::COL_WHEN).as_deref(), Some("v"));
    node(&h, Role::Button, jn::COL_WHEN).click();
    h.run_plan();
    assert_eq!(rows(&h), ["owl", "fox", "redfox", "bee", "cal"]);
    assert_eq!(arrow(&h, jn::COL_WHEN).as_deref(), Some("^"));
}

#[test]
fn the_machine_and_material_combos_list_the_loaded_values() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    assert_eq!(
        choices(&mut h, jn::FILTER_MACHINE),
        [jn::ANY_MACHINE, "Cameo A", "Cameo B"]
    );
    assert_eq!(
        choices(&mut h, jn::FILTER_MATERIAL),
        [jn::ANY_MATERIAL, "Adhesive vinyl", "Cardstock"]
    );
}

#[test]
fn filters_stay_over_a_new_read_and_reset_on_close() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, log_) = journal_of(&dir, jobs(), vec![]);
    choose(&mut h, jn::FILTER_MACHINE, "Cameo B");
    assert_eq!(rows(&h), ["redfox"]);
    // A new send: read again, the filter stays.
    let mut wolf = entry("wolf", "Wolf", "2026-12-16T10:00:00Z");
    wolf.machine = Some("Cameo B".into());
    log_.lock().unwrap().entries.push(wolf.clone());
    log(&dir, &wolf);
    step_until(&mut h, "the new job is read", |h| {
        rows(h) == ["wolf", "redfox"]
    });
    // The last jobs of Cameo B are gone: back to any machine.
    log_.lock()
        .unwrap()
        .entries
        .retain(|e| e.machine.as_deref() != Some("Cameo B"));
    log(&dir, &entry("ant", "Ant", "2026-12-17T10:00:00Z"));
    step_until(&mut h, "every job shows", |h| rows(h).len() == 4);
    assert_eq!(rows(&h), ["cal", "bee", "fox", "owl"]);
    // Closing resets the filters.
    choose(&mut h, jn::FILTER_MACHINE, "Cameo A");
    retype(&mut h, jn::SEARCH_NAME, "owl");
    assert_eq!(rows(&h), ["owl"]);
    h.get_by_role_and_label(Role::Button, jn::CLOSE_NAME)
        .click();
    h.run_plan();
    open(&mut h);
    assert_eq!(rows(&h), ["cal", "bee", "fox", "owl"]);
}

#[test]
fn every_filter_and_head_has_a_card_and_takes_tab() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    choose(&mut h, jn::FILTER_WHEN, "Dates...");
    let controls = [
        (Role::TextInput, jn::SEARCH_NAME, jn::SEARCH_CARD),
        (Role::ComboBox, jn::FILTER_WHEN, jn::WHEN_CARD),
        (Role::TextInput, jn::FROM, jn::DATE_CARD),
        (Role::TextInput, jn::TO, jn::DATE_CARD),
        (Role::ComboBox, jn::FILTER_MACHINE, jn::MACHINE_CARD),
        (Role::ComboBox, jn::FILTER_MATERIAL, jn::MATERIAL_CARD),
        (Role::ComboBox, jn::FILTER_END, jn::END_CARD),
        (Role::ComboBox, jn::FILTER_RATING, jn::RATING_CARD),
        (Role::ComboBox, jn::FILTER_KIND, jn::KIND_CARD),
        (Role::Button, jn::COL_WHEN, jn::SORT_CARD),
        (Role::Button, jn::COL_DOCUMENT, jn::SORT_CARD),
        (Role::Button, jn::COL_MACHINE, jn::SORT_CARD),
        (Role::Button, jn::COL_MATERIAL, jn::SORT_CARD),
        (Role::Button, jn::COL_END, jn::SORT_CARD),
        (Role::Button, jn::COL_RATING, jn::SORT_CARD),
    ];
    for (role, name, card) in controls {
        node(&h, role, name).hover();
        h.run_plan();
        h.run_plan();
        assert!(
            h.query_all_by_label_contains(card).next().is_some(),
            "{name}: its card"
        );
    }
    // Tab from the search field reaches each of them.
    h.hover_at(egui::pos2(1.0, 1.0));
    node(&h, Role::TextInput, jn::SEARCH_NAME).click();
    h.run_plan();
    let mut reached = std::collections::HashSet::new();
    for _ in 0..40 {
        for (role, name, _) in controls {
            if node(&h, role, name).accesskit_node().is_focused() {
                reached.insert(name);
            }
        }
        h.key_press(egui::Key::Tab);
        h.run_plan();
    }
    for (_, name, _) in controls {
        assert!(reached.contains(name), "Tab never reaches {name}");
    }
}

#[test]
fn a_partly_read_journal_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) =
        journal_of(&dir, jobs(), vec!["cut-log.jsonl line 3 is damaged".into()]);
    assert!(in_journal(&h, jn::PARTLY_READ));
    assert!(card_shows(&mut h, jn::PARTLY_READ, jn::PARTLY_READ_LEAD));
    assert!(
        h.query_all_by_label_contains("cut-log.jsonl line 3 is damaged")
            .next()
            .is_some()
    );
    let dir = tempfile::tempdir().unwrap();
    let (_s, h, _log) = journal_of(&dir, jobs(), vec![]);
    assert!(!shown(&h, jn::PARTLY_READ));
}

// ---------------------------------------------------------------- fix round 1 (Task 9)

/// A wall clock the test can move.
fn movable_clock(h: &mut AppHarness, at: &str) -> Arc<Mutex<std::time::SystemTime>> {
    let to = |s: &str| {
        let ts: jiff::Timestamp = s.parse().unwrap();
        std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(ts.as_second()).unwrap())
    };
    let now = Arc::new(Mutex::new(to(at)));
    let read = now.clone();
    app_mut(h).wall_clock = Arc::new(move || *read.lock().unwrap());
    now
}

#[test]
fn the_relative_times_follow_the_clock() {
    let dir = tempfile::tempdir().unwrap();
    // Wednesday 2026-12-16: the week runs from Monday 12-14 to Sunday 12-20.
    let es = vec![
        entry("today", "Today", "2026-12-16T12:00:00Z"),
        entry("monday", "Monday", "2026-12-14T12:00:00Z"),
        entry("sunday", "Last Sunday", "2026-12-13T12:00:00Z"),
        entry("march", "March", "2026-03-01T12:00:00Z"),
        entry("old", "Last year", "2025-12-16T12:00:00Z"),
    ];
    let (_s, mut h) = window(&dir);
    let clock = movable_clock(&mut h, "2026-12-16T12:00:00Z");
    let log_ = Arc::new(Mutex::new(CutLog {
        entries: es,
        ..CutLog::default()
    }));
    shared_reader(&mut h, &log_);
    open(&mut h);
    choose(&mut h, jn::FILTER_WHEN, "Today");
    assert_eq!(rows(&h), ["today"]);
    choose(&mut h, jn::FILTER_WHEN, "This week");
    assert_eq!(rows(&h), ["today", "monday"]);
    choose(&mut h, jn::FILTER_WHEN, "This month");
    assert_eq!(rows(&h), ["today", "monday", "sunday"]);
    choose(&mut h, jn::FILTER_WHEN, "This year");
    assert_eq!(rows(&h), ["today", "monday", "sunday", "march"]);
    // A new day lists again.
    choose(&mut h, jn::FILTER_WHEN, "Today");
    assert_eq!(rows(&h), ["today"]);
    *clock.lock().unwrap() += Duration::from_secs(24 * 3600);
    h.run_plan();
    assert!(rows(&h).is_empty(), "yesterday's job is not today's");
    assert!(shown(&h, jn::NONE_MATCH));
}

#[test]
fn a_job_without_a_material_id_adds_no_empty_material() {
    let dir = tempfile::tempdir().unwrap();
    let mut es = jobs();
    let mut bare = entry("bare", "Bare", "2026-12-01T12:00:00Z");
    bare.material_id = String::new();
    bare.material = String::new();
    es.push(bare);
    let (_s, mut h, _log) = journal_of(&dir, es, vec![]);
    assert_eq!(
        choices(&mut h, jn::FILTER_MATERIAL),
        [jn::ANY_MATERIAL, "Adhesive vinyl", "Cardstock"]
    );
}

// ---------------------------------------------------------------- pick, remove, put back (Task 10)

/// Clicks the row whose Document is `doc`, with `mods` held.
fn pick_row(h: &mut AppHarness, doc: &str, mods: egui::Modifiers) {
    let rect = app(h).ui.journal.rect.expect("the journal is drawn");
    h.query_all_by_label(doc)
        .find(|n| n.accesskit_node().role() == Role::Label && rect.contains(n.rect().center()))
        .unwrap_or_else(|| panic!("no row {doc}"))
        .click_modifiers(mods);
    h.run_plan();
}

fn picked(h: &AppHarness) -> Vec<String> {
    app(h).ui.journal.picked()
}

/// Clicks the button `name` in the journal.
fn press(h: &mut AppHarness, name: &str) {
    node(h, Role::Button, name).click();
    h.run_plan();
}

/// The toasts that offer to bring removed jobs back.
fn restore_toasts(h: &AppHarness) -> Vec<Vec<String>> {
    app(h)
        .ui
        .toasts
        .iter()
        .filter_map(|t| match &t.action {
            Some(flatcraft::ui::toasts::ToastAction::RestoreEntries { ids }) => Some(ids.clone()),
            _ => None,
        })
        .collect()
}

/// Rates the one step of `entry`: all the way through, a clean backing.
fn rate_worked(s: &SharedSession, entry: &str) {
    let block = flatcraft_engine::materials::StepAnswer {
        step: 0,
        through: flatcraft_engine::materials::Through::Yes,
        backing: Some(flatcraft_engine::materials::Backing::No),
        something_else: false,
        blade_depth: None,
    };
    s.lock()
        .unwrap()
        .record_rating(entry, &[block], "clean", false)
        .unwrap();
}

/// Whether a rating of `entry` counts for the setting tips.
fn counts(s: &SharedSession, entry: &str) -> bool {
    s.lock()
        .unwrap()
        .cut_log()
        .records()
        .iter()
        .any(|r| r.local.entry.as_deref() == Some(entry))
}

/// `e` with one blade step, so it can be rated.
fn bladed(mut e: CutEntry) -> CutEntry {
    e.steps = vec![cutlog::LoggedStep {
        name: "Step 1".into(),
        tool: flatcraft_core::document::Tool::Blade,
        material_id: e.material_id.clone(),
        material: e.material.clone(),
        speed: 5,
        force: 10,
        passes: 1,
        state: flatcraft_engine::jobs::StepState::Done,
        blade: None,
        blade_depth: None,
        cut_intent: None,
        ladder: None,
        step_id: Some(1),
        material_type: e.material_id.clone(),
    }];
    e
}

/// Three jobs in the real cut log, "a" and "b" rated: a (Ant, oldest),
/// b (Bat), c (Cat, newest). The journal is open on them.
fn three_logged(dir: &tempfile::TempDir) -> (SharedSession, AppHarness) {
    log(dir, &bladed(entry("a", "Ant", "2026-12-01T10:00:00Z")));
    log(dir, &bladed(entry("b", "Bat", "2026-12-02T10:00:00Z")));
    log(dir, &bladed(entry("c", "Cat", "2026-12-03T10:00:00Z")));
    let (s, mut h) = window(dir);
    rate_worked(&s, "a");
    rate_worked(&s, "b");
    open(&mut h);
    step_until(&mut h, "the rated read is in", |h| {
        rows(h) == ["c", "b", "a"]
    });
    (s, h)
}

/// Removes Ant and Bat with the Remove button.
fn remove_ant_and_bat(h: &mut AppHarness) {
    pick_row(h, "Ant", egui::Modifiers::NONE);
    pick_row(h, "Bat", egui::Modifiers::COMMAND);
    press(h, jn::REMOVE);
    step_until(h, "both are gone", |h| rows(h) == ["c"]);
}

#[test]
fn the_remove_texts_are_as_written() {
    use flatcraft::ui::toasts;
    assert_eq!(jn::REMOVE, "Remove");
    assert_eq!(
        jn::REMOVE_CARD,
        "Takes the picked jobs out of the journal and the jobs list. Their ratings stop counting for your settings. The notice that follows has Undo while the journal is open."
    );
    assert_eq!(
        jn::NOTHING_PICKED,
        "Pick one or more jobs first: click a row, Shift-click for a range, Cmd-click or Ctrl-click to add one."
    );
    assert_eq!(jn::removed(1), "Removed 1 job from the journal.");
    assert_eq!(jn::removed(3), "Removed 3 jobs from the journal.");
    assert_eq!(jn::REMOVED, "Removed");
    assert_eq!(
        jn::REMOVED_CARD,
        "Shows the jobs you removed from the journal, so you can put one back. Their ratings do not count for your settings while they are removed."
    );
    assert_eq!(jn::PUT_BACK, "Put back");
    assert_eq!(
        jn::PUT_BACK_CARD,
        "Brings the picked jobs back into the journal and the jobs list, with their ratings."
    );
    assert_eq!(jn::put_back(1), "Put 1 job back into the journal.");
    assert_eq!(jn::put_back(2), "Put 2 jobs back into the journal.");
    assert_eq!(jn::REMOVED_WHY, "This job is removed. Put it back first.");
    assert_eq!(
        toasts::RESTORE_CARD,
        "Puts the removed jobs back into the journal and the jobs list, with their ratings."
    );
    let undo = toasts::ToastAction::RestoreEntries {
        ids: vec!["a".into()],
    };
    assert_eq!(undo.label(), toasts::UNDO);
    assert_eq!(undo.card(), toasts::RESTORE_CARD);
}

#[test]
fn click_shift_and_cmd_pick_rows() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    // Newest first: cal, bee, redfox, fox, owl.
    assert_eq!(rows(&h), ["cal", "bee", "redfox", "fox", "owl"]);
    pick_row(&mut h, "Bee", egui::Modifiers::NONE);
    assert_eq!(picked(&h), ["bee"]);
    pick_row(&mut h, "Fox", egui::Modifiers::SHIFT);
    assert_eq!(picked(&h), ["bee", "redfox", "fox"]);
    pick_row(&mut h, "Owl", egui::Modifiers::COMMAND);
    assert_eq!(picked(&h), ["bee", "redfox", "fox", "owl"]);
    pick_row(&mut h, "Red fox", egui::Modifiers::COMMAND);
    assert_eq!(picked(&h), ["bee", "fox", "owl"]);
    // A plain click picks one row alone.
    pick_row(&mut h, "Offset test", egui::Modifiers::NONE);
    assert_eq!(picked(&h), ["cal"]);
    // A picked row has the selection colour behind it.
    let fill = h.ctx.global_style().visuals.selection.bg_fill;
    let rect = app(&h).ui.journal.rect.unwrap();
    let at = h
        .query_all_by_label("Offset test")
        .find(|n| rect.contains(n.rect().center()))
        .unwrap()
        .rect()
        .center();
    assert!(common::painted(&h).into_iter().any(|sh| match sh {
        egui::Shape::Rect(r) => r.fill == fill && r.rect.contains(at),
        _ => false,
    }));
}

#[test]
fn arrow_keys_move_the_pick() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    // Nothing picked: Down picks the first row.
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(picked(&h), ["cal"]);
    pick_row(&mut h, "Bee", egui::Modifiers::NONE);
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(picked(&h), ["redfox"]);
    for _ in 0..3 {
        h.key_press(egui::Key::ArrowUp);
        h.run_plan();
    }
    assert_eq!(picked(&h), ["cal"], "the top row stays picked");
    // Several picked: Down moves on from the lowest, and one is picked.
    pick_row(&mut h, "Fox", egui::Modifiers::SHIFT);
    assert_eq!(picked(&h), ["cal", "bee", "redfox", "fox"]);
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(picked(&h), ["owl"]);
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(picked(&h), ["owl"], "the bottom row stays picked");
    // Up moves on from the highest.
    pick_row(&mut h, "Red fox", egui::Modifiers::SHIFT);
    assert_eq!(picked(&h), ["redfox", "fox", "owl"]);
    h.key_press(egui::Key::ArrowUp);
    h.run_plan();
    assert_eq!(picked(&h), ["bee"]);
    // A text field with the keys keeps its arrows.
    node(&h, Role::TextInput, jn::SEARCH_NAME).click();
    h.run_plan();
    h.key_press(egui::Key::ArrowUp);
    h.run_plan();
    assert_eq!(picked(&h), ["bee"]);
}

#[test]
fn arrow_keys_scroll_the_pick_into_view() {
    let dir = tempfile::tempdir().unwrap();
    let es: Vec<CutEntry> = (0..60)
        .map(|i| {
            let date = jiff::Timestamp::from_second(1_765_000_000 - 60 * i as i64)
                .unwrap()
                .to_string();
            entry(&format!("e{i:02}"), &format!("Job {i}"), &date)
        })
        .collect();
    let (_s, mut h, _log) = journal_of(&dir, es, vec![]);
    pick_row(&mut h, "Job 0", egui::Modifiers::NONE);
    let rect = app(&h).ui.journal.rect.unwrap();
    let visible = |h: &AppHarness, doc: &str| {
        h.query_all_by_label(doc)
            .any(|n| n.accesskit_node().role() == Role::Label && rect.contains(n.rect().center()))
    };
    for _ in 0..45 {
        h.key_press(egui::Key::ArrowDown);
        h.run_plan();
    }
    assert_eq!(picked(&h), ["e45"]);
    assert!(visible(&h, "Job 45"), "scrolled down to it");
    assert!(!visible(&h, "Job 0"));
    for _ in 0..45 {
        h.key_press(egui::Key::ArrowUp);
        h.run_plan();
    }
    assert_eq!(picked(&h), ["e00"]);
    assert!(visible(&h, "Job 0"), "scrolled back up to it");
}

#[test]
fn remove_takes_the_picked_jobs_out_and_says_how_many() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = three_logged(&dir);
    assert!(counts(&s, "a") && counts(&s, "b"));
    remove_ant_and_bat(&mut h);
    assert_eq!(
        app(&h).ui.toasts.last().unwrap().text,
        "Removed 2 jobs from the journal."
    );
    // In the order the rows showed them.
    assert_eq!(restore_toasts(&h), [vec!["b".to_string(), "a".to_string()]]);
    let read = cutlog::read(dir.path());
    assert!(read.get("a").is_none() && read.get("b").is_none());
    assert!(read.get("c").is_some());
    assert!(
        !counts(&s, "a") && !counts(&s, "b"),
        "their ratings stop counting"
    );
    assert!(picked(&h).is_empty());
}

#[test]
fn undo_in_the_notice_brings_the_jobs_back_while_the_journal_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = three_logged(&dir);
    // A notice already up before the journal opened: the stack must still
    // stand above the journal.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(!app(&h).ui.journal.open);
    app_mut(&mut h).toast(flatcraft::ui::toasts::Toast::error("Something else."));
    h.run_plan();
    open(&mut h);
    remove_ant_and_bat(&mut h);
    // The notice's Undo: the one outside the journal, not the app bar's.
    let journal = app(&h).ui.journal.rect.unwrap();
    let toast = app(&h).ui.toasts.last().unwrap().text.clone();
    assert_eq!(toast, "Removed 2 jobs from the journal.");
    let at = h
        .query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
        .map(|n| n.rect().center())
        .filter(|c| !journal.contains(*c))
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .expect("the notice's Undo");
    common::click_at(&mut h, at);
    h.run_plan();
    assert!(app(&h).ui.journal.open, "the journal stays open");
    step_until(&mut h, "both are back", |h| rows(h) == ["c", "b", "a"]);
    let read = cutlog::read(dir.path());
    assert!(read.get("a").unwrap().rating.is_some());
    assert!(read.get("b").unwrap().rating.is_some());
    assert!(
        counts(&s, "a") && counts(&s, "b"),
        "their ratings count again"
    );
    assert!(restore_toasts(&h).is_empty(), "the Undo is used up");
}

#[test]
fn closing_the_journal_drops_the_undo() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = three_logged(&dir);
    remove_ant_and_bat(&mut h);
    assert_eq!(restore_toasts(&h).len(), 1);
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(!app(&h).ui.journal.open);
    assert!(restore_toasts(&h).is_empty());
    // The × does the same.
    open(&mut h);
    pick_row(&mut h, "Cat", egui::Modifiers::NONE);
    press(&mut h, jn::REMOVE);
    assert_eq!(restore_toasts(&h).len(), 1);
    press(&mut h, jn::CLOSE_NAME);
    assert!(!app(&h).ui.journal.open);
    assert!(restore_toasts(&h).is_empty());
}

#[test]
fn remove_takes_only_picked_rows_that_are_shown() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = three_logged(&dir);
    pick_row(&mut h, "Ant", egui::Modifiers::NONE);
    pick_row(&mut h, "Bat", egui::Modifiers::COMMAND);
    retype(&mut h, jn::SEARCH_NAME, "Bat");
    assert_eq!(rows(&h), ["b"]);
    assert_eq!(picked(&h), ["b"], "a pick no row shows counts as none");
    press(&mut h, jn::REMOVE);
    step_until(&mut h, "Bat is gone", |h| rows(h).is_empty());
    assert_eq!(
        app(&h).ui.toasts.last().unwrap().text,
        "Removed 1 job from the journal."
    );
    let read = cutlog::read(dir.path());
    assert!(read.get("b").is_none());
    assert!(read.get("a").is_some(), "the hidden pick stays");
}

#[test]
fn remove_is_dimmed_with_nothing_picked() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    assert!(
        node(&h, Role::Button, jn::REMOVE)
            .accesskit_node()
            .is_disabled()
    );
    assert!(card_shows(&mut h, jn::REMOVE, jn::NOTHING_PICKED));
    pick_row(&mut h, "Owl", egui::Modifiers::NONE);
    assert!(
        !node(&h, Role::Button, jn::REMOVE)
            .accesskit_node()
            .is_disabled()
    );
    assert!(card_shows(&mut h, jn::REMOVE, jn::REMOVE_CARD));
    // A pick a filter hides counts as none.
    retype(&mut h, jn::SEARCH_NAME, "Bee");
    assert!(
        node(&h, Role::Button, jn::REMOVE)
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn remove_leaves_the_thumbnails() {
    let dir = tempfile::tempdir().unwrap();
    let name = cutlog::write_thumbnail(dir.path(), "fox", &png(64)).unwrap();
    let mut e = entry("a", "Ant", "2026-12-01T10:00:00Z");
    e.thumbnail = Some(name.clone());
    log(&dir, &e);
    let (_s, mut h) = window(&dir);
    open(&mut h);
    pick_row(&mut h, "Ant", egui::Modifiers::NONE);
    press(&mut h, jn::REMOVE);
    step_until(&mut h, "Ant is gone", |h| rows(h).is_empty());
    let file = dir.path().join(cutlog::THUMBNAIL_DIR).join(&name);
    assert!(file.is_file(), "{} is still there", file.display());
}

#[cfg(unix)]
#[test]
fn a_remove_that_cannot_write_says_so_and_changes_nothing() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = three_logged(&dir);
    let file = cutlog::path(dir.path());
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o444)).unwrap();
    pick_row(&mut h, "Ant", egui::Modifiers::NONE);
    press(&mut h, jn::REMOVE);
    for _ in 0..5 {
        h.step();
    }
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
    let last = last_toast(&h);
    assert!(says(&last, "Could not remove the jobs: "), "{last}");
    assert!(restore_toasts(&h).is_empty(), "no Undo for nothing");
    assert_eq!(rows(&h), ["c", "b", "a"]);
    assert!(cutlog::read(dir.path()).get("a").is_some());
}

#[test]
fn the_removed_filter_lists_removed_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = three_logged(&dir);
    remove_ant_and_bat(&mut h);
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(restore_toasts(&h).is_empty(), "the Undo is gone");
    open(&mut h);
    assert_eq!(rows(&h), ["c"]);
    pick_row(&mut h, "Cat", egui::Modifiers::NONE);
    press(&mut h, jn::REMOVED);
    assert_eq!(rows(&h), ["b", "a"]);
    assert!(picked(&h).is_empty(), "the toggle clears the picks");
    assert!(node_missing(&h, jn::REMOVE));
    assert!(in_journal(&h, jn::PUT_BACK));
    // The search still applies.
    retype(&mut h, jn::SEARCH_NAME, "Ant");
    assert_eq!(rows(&h), ["a"]);
    retype(&mut h, jn::SEARCH_NAME, "");
    // Off again: the journal as before.
    press(&mut h, jn::REMOVED);
    assert_eq!(rows(&h), ["c"]);
}

/// No button `name` in the journal.
fn node_missing(h: &AppHarness, name: &str) -> bool {
    let rect = app(h).ui.journal.rect.unwrap();
    !h.query_all_by_role_and_label(Role::Button, name)
        .any(|n| rect.contains(n.rect().center()))
}

#[test]
fn put_back_brings_a_removed_job_back() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = three_logged(&dir);
    remove_ant_and_bat(&mut h);
    press(&mut h, jn::REMOVED);
    assert_eq!(rows(&h), ["b", "a"]);
    pick_row(&mut h, "Ant", egui::Modifiers::NONE);
    press(&mut h, jn::PUT_BACK);
    step_until(&mut h, "Ant leaves the removed jobs", |h| rows(h) == ["b"]);
    assert_eq!(
        app(&h).ui.toasts.last().unwrap().text,
        "Put 1 job back into the journal."
    );
    assert!(
        app(&h).ui.toasts.last().unwrap().action.is_none(),
        "no Undo"
    );
    press(&mut h, jn::REMOVED);
    assert_eq!(rows(&h), ["c", "a"]);
    let read = cutlog::read(dir.path());
    assert!(read.get("a").unwrap().rating.is_some());
    assert!(counts(&s, "a"), "its rating counts again");
    assert!(!counts(&s, "b"), "the other stays out");
}

#[test]
fn put_back_is_dimmed_with_nothing_picked() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = three_logged(&dir);
    remove_ant_and_bat(&mut h);
    press(&mut h, jn::REMOVED);
    assert!(
        node(&h, Role::Button, jn::PUT_BACK)
            .accesskit_node()
            .is_disabled()
    );
    assert!(card_shows(&mut h, jn::PUT_BACK, jn::NOTHING_PICKED));
    pick_row(&mut h, "Bat", egui::Modifiers::NONE);
    assert!(
        !node(&h, Role::Button, jn::PUT_BACK)
            .accesskit_node()
            .is_disabled()
    );
    assert!(card_shows(&mut h, jn::PUT_BACK, jn::PUT_BACK_CARD));
}

#[test]
fn removed_remove_and_put_back_have_cards_and_take_tab() {
    let dir = tempfile::tempdir().unwrap();
    let mut es = jobs();
    let redfox = es.remove(1);
    let (_s, mut h) = window(&dir);
    let log_ = Arc::new(Mutex::new(CutLog {
        entries: es,
        removed_entries: vec![redfox],
        ..CutLog::default()
    }));
    shared_reader(&mut h, &log_);
    open(&mut h);
    assert!(card_shows(&mut h, jn::REMOVED, jn::REMOVED_CARD));
    pick_row(&mut h, "Owl", egui::Modifiers::NONE);
    let reached = |h: &mut AppHarness, names: &[&str]| {
        h.hover_at(egui::pos2(1.0, 1.0));
        node(h, Role::TextInput, jn::SEARCH_NAME).click();
        h.run_plan();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..30 {
            for n in names {
                let rect = app(h).ui.journal.rect.unwrap();
                if h.query_all_by_role_and_label(Role::Button, n)
                    .any(|x| rect.contains(x.rect().center()) && x.accesskit_node().is_focused())
                {
                    seen.insert(n.to_string());
                }
            }
            h.key_press(egui::Key::Tab);
            h.run_plan();
        }
        seen
    };
    let seen = reached(&mut h, &[jn::REMOVED, jn::REMOVE]);
    assert!(
        seen.contains(jn::REMOVED) && seen.contains(jn::REMOVE),
        "{seen:?}"
    );
    // Put back, once a removed job is picked.
    press(&mut h, jn::REMOVED);
    pick_row(&mut h, "Red fox", egui::Modifiers::NONE);
    let seen = reached(&mut h, &[jn::PUT_BACK]);
    assert!(seen.contains(jn::PUT_BACK), "{seen:?}");
}

/// Makes the cut log read-only (`true`) or writable again.
#[cfg(unix)]
fn read_only(dir: &tempfile::TempDir, on: bool) {
    use std::os::unix::fs::PermissionsExt;
    let mode = if on { 0o444 } else { 0o644 };
    std::fs::set_permissions(
        cutlog::path(dir.path()),
        std::fs::Permissions::from_mode(mode),
    )
    .unwrap();
}

/// The text of the newest toast.
fn last_toast(h: &AppHarness) -> String {
    app(h).ui.toasts.last().unwrap().text.clone()
}

/// Whether `text` is `lead` followed by the reason.
fn says(text: &str, lead: &str) -> bool {
    text.strip_prefix(lead)
        .is_some_and(|why| !why.trim().is_empty())
}

#[cfg(unix)]
#[test]
fn a_put_back_that_cannot_write_says_so_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = three_logged(&dir);
    remove_ant_and_bat(&mut h);
    press(&mut h, jn::REMOVED);
    assert_eq!(rows(&h), ["b", "a"]);
    pick_row(&mut h, "Ant", egui::Modifiers::NONE);
    read_only(&dir, true);
    press(&mut h, jn::PUT_BACK);
    for _ in 0..5 {
        h.step();
    }
    read_only(&dir, false);
    let last = last_toast(&h);
    assert!(says(&last, "Could not put the jobs back: "), "{last}");
    assert_eq!(jn::PUT_BACK_FAILED, "Could not put the jobs back: ");
    assert_eq!(
        app(&h).ui.toasts.last().unwrap().kind,
        flatcraft::ui::toasts::ToastKind::Error
    );
    assert_eq!(rows(&h), ["b", "a"]);
    assert!(cutlog::read(dir.path()).get("a").is_none(), "still removed");
}

#[cfg(unix)]
#[test]
fn an_undo_that_cannot_write_says_so_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = three_logged(&dir);
    remove_ant_and_bat(&mut h);
    read_only(&dir, true);
    let journal = app(&h).ui.journal.rect.unwrap();
    let at = h
        .query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
        .map(|n| n.rect().center())
        .filter(|c| !journal.contains(*c))
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .expect("the notice's Undo");
    common::click_at(&mut h, at);
    for _ in 0..5 {
        h.step();
    }
    read_only(&dir, false);
    let last = last_toast(&h);
    assert!(says(&last, "Could not put the jobs back: "), "{last}");
    assert_eq!(rows(&h), ["c"]);
    let read = cutlog::read(dir.path());
    assert!(read.get("a").is_none() && read.get("b").is_none());
}

#[test]
fn rows_stand_one_row_height_apart() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, h, _log) = journal_of(&dir, jobs(), vec![]);
    let tops: Vec<f32> = h
        .query_all_by_role(Role::Row)
        .map(|n| n.rect().top())
        .collect();
    assert!(tops.len() >= 3, "{tops:?}");
    for w in tops.windows(2) {
        assert!((w[1] - w[0] - jw::ROW_H).abs() < 0.01, "{tops:?}");
    }
}

#[test]
fn the_removed_toggle_keeps_the_other_filters() {
    let dir = tempfile::tempdir().unwrap();
    let mut es = jobs();
    // Cameo B's one job is removed; the Removed list has no Cameo A job.
    let redfox = es.remove(1);
    let (_s, mut h) = window(&dir);
    let log_ = Arc::new(Mutex::new(CutLog {
        entries: es,
        removed_entries: vec![redfox],
        ..CutLog::default()
    }));
    shared_reader(&mut h, &log_);
    open(&mut h);
    choose(&mut h, jn::FILTER_MACHINE, "Cameo A");
    assert_eq!(rows(&h), ["cal", "bee", "fox", "owl"]);
    press(&mut h, jn::REMOVED);
    assert!(rows(&h).is_empty(), "no removed Cameo A job");
    assert!(shown(&h, jn::NONE_MATCH));
    press(&mut h, jn::REMOVED);
    assert_eq!(
        rows(&h),
        ["cal", "bee", "fox", "owl"],
        "Cameo A stays picked"
    );
    // Any machine: the removed list has the Cameo B job.
    choose(&mut h, jn::FILTER_MACHINE, jn::ANY_MACHINE);
    press(&mut h, jn::REMOVED);
    assert_eq!(rows(&h), ["redfox"]);
}

#[test]
fn the_removed_list_says_when_it_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    press(&mut h, jn::REMOVED);
    assert!(rows(&h).is_empty());
    assert!(shown(&h, jn::NO_REMOVED));
}
