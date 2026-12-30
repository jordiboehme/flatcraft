//! The Journal workspace: every job ever sent, from the cut log and its
//! archives, read on a thread of its own and listed newest first.

use crate::common;
use common::RunPlan;

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{AppHarness, app, app_mut, session};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::jobs as jb;
use flatcraft::ui::journal as jn;
use flatcraft::ui::menu_model::Cmd;
use flatcraft::ui::panel::{self, FrameCx};
use flatcraft::ui::rails::SidePanel;
use flatcraft::ui::{Action, Workspace};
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

/// Goes to the Journal and draws its first frame.
fn enter(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Journal;
    h.step();
}

/// Goes to another workspace.
fn leave(h: &mut AppHarness, to: Workspace) {
    app_mut(h).ui.workspace = to;
    h.run_plan();
}

/// Goes to the Journal and waits until its read is in.
fn open(h: &mut AppHarness) {
    enter(h);
    step_until(h, "the journal is read", |h| !app(h).ui.journal.loading());
    h.run_plan();
}

fn rows(h: &AppHarness) -> Vec<String> {
    app(h).ui.journal.rows().to_vec()
}

fn shown(h: &AppHarness, label: &str) -> bool {
    h.query_all_by_label(label).next().is_some()
}

/// The bar: what stands right of the workspace tile.
fn bar(h: &AppHarness) -> egui::Rect {
    let tile = h.get_by_role_and_label(Role::Button, "Workspace").rect();
    let right = h.ctx.content_rect().right();
    egui::Rect::from_min_max(tile.right_top(), egui::pos2(right, tile.bottom()))
}

/// Whether `at` is in the Journal: its bar, its table or its details.
fn inside(h: &AppHarness, at: egui::Pos2) -> bool {
    let j = &app(h).ui.journal;
    [Some(bar(h)), j.rect, j.detail]
        .into_iter()
        .flatten()
        .any(|r| r.contains(at))
}

/// Whether a node labelled `label` shows inside the journal.
fn in_journal(h: &AppHarness, label: &str) -> bool {
    h.query_all_by_label(label)
        .any(|n| n.accesskit_node().role() != Role::TextRun && inside(h, n.rect().center()))
}

/// Puts `reader` in place of `cutlog::read_all`.
fn with_reader(h: &mut AppHarness, reader: Arc<dyn Fn(&std::path::Path) -> CutLog + Send + Sync>) {
    let w = std::mem::take(&mut app_mut(h).ui.journal);
    app_mut(h).ui.journal = w.with_reader(reader);
}

/// Hovers the node labelled `label` and returns whether `card` shows.
fn card_shows(h: &mut AppHarness, label: &str, card: &str) -> bool {
    let card = &flatcraft::ui::groups::full(card);
    h.get_by_label(label).hover();
    h.run_plan();
    h.run_plan();
    h.query_all_by_label_contains(card).next().is_some()
}

// ---------------------------------------------------------------- tests

#[test]
fn the_texts_are_as_written() {
    assert_eq!(
        jn::FAILED_READ,
        "The journal could not be read. Go to another workspace and come back to try again."
    );
    assert_eq!(jn::LOADING, "Loading the journal...");
    assert_eq!(
        jn::EMPTY,
        "No jobs in the journal yet. Every job you send lands here, so you can make it again later."
    );
    assert_eq!(jb::OPEN_JOURNAL, "Open the journal");
    assert_eq!(
        jb::OPEN_JOURNAL_CARD,
        "Goes to the Journal: every job you ever sent, with its settings and where its project file is.\nUse it to find an older job and get its settings back. This list shows only the latest jobs, but only here can you run a job again."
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

/// The menus, the key, the switcher and the Jobs bar go to the Journal;
/// Home's "All recipes" is in `all_recipes_shows_all_of_them`.
#[test]
fn every_way_leads_to_the_journal() {
    use flatcraft::ui::help;
    let go = Action::SetWorkspace(Workspace::Journal);
    // Window > Journal keeps its id, View > Journal has its own.
    let window_item = Cmd::parse("flatcraft.journal").expect("Window > Journal");
    assert_eq!(window_item, Cmd::Journal);
    let view_item = Cmd::parse("flatcraft.workspace.Journal").expect("View > Journal");
    assert_eq!(view_item, Cmd::Workspace(Workspace::Journal));
    let row = help::SHORTCUTS
        .iter()
        .find(|r| r.key() == Some(egui::Key::Num5) && r.modifiers == egui::Modifiers::COMMAND)
        .expect("a row for Cmd+5");
    assert_eq!(
        (row.what, help::SHOW_JOURNAL),
        ("Show Journal", "Show Journal")
    );
    let key = (row.run.expect("a global key"))(0);
    for action in [
        window_item.action(0, &[]).unwrap(),
        view_item.action(0, &[]).unwrap(),
        key,
    ] {
        assert_eq!(action, go);
        let dir = tempfile::tempdir().unwrap();
        let (_s, mut h) = window(&dir);
        let asked = app(&h).menu_gate(vec![action.clone()]);
        assert_eq!(asked, [action]);
        let ctx = h.ctx.clone();
        app_mut(&mut h).apply(&ctx, asked);
        h.run_plan();
        assert_eq!(app(&h).ui.workspace, Workspace::Journal);
    }
    // The switcher.
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    h.get_by_role_and_label(Role::Button, "Workspace").click();
    h.run_plan();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Journal").click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Journal);
    // The Jobs bar.
    leave(&mut h, Workspace::Jobs);
    h.get_by_role_and_label(Role::Button, jb::OPEN_JOURNAL)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Journal);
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
fn window_journal_is_enabled_in_jobs_and_dimmed_over_a_dialog() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    assert!(menu_enabled(&h, &Cmd::Journal));
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    assert!(menu_enabled(&h, &Cmd::Journal), "in Jobs");
    assert!(menu_enabled(&h, &Cmd::Materials), "Jobs is no dialog");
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
    assert!(in_journal(&h, jb::DONE));
    assert!(!in_journal(&h, jb::FAILED));
    // "Not rated" carries no card that says it did not finish, but the
    // one that says why 0.1.0 jobs are not rated.
    assert!(!card_shows(
        &mut h,
        jb::NOT_RATED,
        flatcraft_engine::cutlog::NOT_DONE_NOT_RATED
    ));
    assert!(
        h.query_all_by_label_contains(jn::OLD_NOT_RATED)
            .next()
            .is_some()
    );
}

#[test]
fn a_failed_job_says_why_in_the_detail() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = filed("f", "Torn fox", None);
    e.end = Some(cutlog::JobEnd::Failed {
        reason: "The plotter went away.".into(),
    });
    let (_s, mut h, _log) = journal_of(&dir, vec![e], vec![]);
    pick_only(&mut h, "Torn fox");
    assert!(in_detail(&h, jb::FAILED));
    assert!(in_detail(&h, "The plotter went away."), "the reason shows");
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
    app_mut(&mut h).ui.workspace = Workspace::Journal;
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
    app_mut(&mut h).ui.workspace = Workspace::Journal;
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
        assert!(app(&h).ui.journal.detail.is_some(), "the panel is open");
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
        size[0] <= jb::THUMB_TEXTURE_PX && size[1] <= jb::THUMB_TEXTURE_PX,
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
fn a_frame_takes_only_a_few_pictures() {
    use flatcraft::ui::job_picture::ROWS_AT_ONCE;
    let dir = tempfile::tempdir().unwrap();
    log_pictured(&dir, 60);
    let (_s, mut h) = window(&dir);
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    let before = std::cell::Cell::new(0);
    // From the first frame on: no frame uploads more than a few.
    step_until(&mut h, "the pictures come", |h| {
        let now = app(h).ui.journal.thumbs_held();
        let was = before.replace(now);
        assert!(now.saturating_sub(was) <= ROWS_AT_ONCE, "{was} -> {now}");
        now > ROWS_AT_ONCE
    });
}

/// A read that failed says so and is not tried again by itself, only on
/// the next visit.
#[test]
fn a_failed_read_is_tried_again_on_the_next_visit() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, &entry("a", "Ant", "2026-12-01T10:00:00Z"));
    let (_s, mut h) = window(&dir);
    let calls = Arc::new(Mutex::new(0));
    let n = calls.clone();
    with_reader(
        &mut h,
        Arc::new(move |p| {
            let call = {
                let mut n = n.lock().unwrap();
                *n += 1;
                *n
            };
            assert!(call > 1, "a broken disk");
            cutlog::read_all(p)
        }),
    );
    enter(&mut h);
    step_until(&mut h, "the read fails", |h| shown(h, jn::FAILED_READ));
    assert!(!app(&h).ui.journal.loading());
    assert!(!shown(&h, jn::LOADING));
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(*calls.lock().unwrap(), 1, "no retry by itself");
    leave(&mut h, Workspace::Home);
    assert_eq!(*calls.lock().unwrap(), 1, "no read elsewhere");
    open(&mut h);
    assert_eq!(rows(&h), ["a"]);
    assert!(!shown(&h, jn::FAILED_READ));
    assert_eq!(*calls.lock().unwrap(), 2);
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
    h.query_all_by_role_and_label(role, name)
        .find(|n| inside(h, n.rect().center()))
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
    let card = &flatcraft::ui::groups::full(card);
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
    reveal(h, Role::TextInput, name);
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
fn the_bar_texts_are_as_written() {
    assert_eq!(
        jn::NONE_MATCH,
        "No job matches. Press Clear filters to see every job again."
    );
    assert_eq!(jn::CLEAR_FILTERS, "Clear filters");
    assert_eq!(
        jn::CLEAR_FILTERS_CARD,
        "Shows every job again: empties the search, sets every filter back and turns Recipes and Show removed off. The order stays."
    );
    assert_eq!(
        jn::NOTHING_FILTERED,
        "Nothing is filtered. You see every job."
    );
    assert_eq!(
        jn::bar::GROUPS.map(|g| (g.title(), g.card())),
        [
            (
                "Find",
                "Find jobs by their name, material, machine or your notes, and choose which list you see."
            ),
            (
                "Filter",
                "Show only some jobs: of a time, a machine, a material, or by how it went."
            ),
            ("Picked", "What to do with the jobs you picked in the list."),
        ]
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
        "Good: every rated step worked. Not good: a step was too shallow, too deep or went wrong in another way.\nA force ladder alone counts as rated, but not as good or not good."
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
    choose(&mut h, jn::FILTER_END, jb::FAILED);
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

/// The sort mark next to the head `head`, if it shows one: "^" for
/// the chevron up (ascending), "v" for the chevron down.
fn arrow(h: &AppHarness, head: &str) -> Option<String> {
    sort_mark(h, head).map(|(a, _)| a.to_string())
}

/// The sort mark next to the head `head` and its rect.
fn sort_mark(h: &AppHarness, head: &str) -> Option<(&'static str, egui::Rect)> {
    let at = node(h, Role::Button, head).rect();
    [(jn::SORTED_UP, "^"), (jn::SORTED_DOWN, "v")]
        .into_iter()
        .find_map(|(name, a)| {
            h.query_all_by_label(name)
                .map(|n| n.rect())
                .find(|r| {
                    r.left() >= at.right() - 1.0
                        && r.left() <= at.right() + metrics::SPACE_16
                        && r.center().y > at.top()
                        && r.center().y < at.bottom()
                })
                .map(|r| (a, r))
        })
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
fn filters_stay_over_a_new_read() {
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
}

#[test]
fn a_partly_read_journal_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) =
        journal_of(&dir, jobs(), vec!["cut-log.jsonl line 3 is damaged".into()]);
    // Above the heads of the table.
    let line = h.get_by_label(jn::PARTLY_READ).rect();
    let table = app(&h).ui.journal.rect.unwrap();
    assert!(table.contains(line.center()), "{line:?} in {table:?}");
    let head = node(&h, Role::Button, jn::COL_WHEN).rect();
    assert!(line.bottom() <= head.top(), "{line:?} above {head:?}");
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

// ---------------------------------------------------------------- the bar

use flatcraft::ui::collapse::{self, Level};
use flatcraft::ui::jobs::bar as jobs_bar;
use jn::bar::JournalGroup;

/// The six combos of Filter, row by row.
const COMBOS: [&str; 6] = [
    jn::FILTER_WHEN,
    jn::FILTER_MACHINE,
    jn::FILTER_MATERIAL,
    jn::FILTER_END,
    jn::FILTER_RATING,
    jn::FILTER_KIND,
];

/// Makes the window `width` wide.
fn widen(h: &mut AppHarness, width: f32) {
    h.set_size(egui::vec2(width, 900.0));
    h.run_plan();
}

/// The panel the bar is painted on, right of the workspace tile.
fn bar_panel(h: &AppHarness) -> egui::Rect {
    let area = bar(h);
    common::painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(r) => Some(r.rect),
            _ => None,
        })
        .filter(|r| {
            (r.height() - metrics::TILE_HEIGHT).abs() < 0.5
                && r.left() >= area.left() - 0.5
                && r.width() > 100.0
        })
        .max_by(|a, b| a.width().total_cmp(&b.width()))
        .expect("the bar's panel")
}

/// The controls on the bar itself: name, role and rect.
fn on_bar(h: &AppHarness) -> Vec<(String, Role, egui::Rect)> {
    let area = bar(h);
    let mut out = Vec::new();
    for role in [Role::Button, Role::ComboBox, Role::TextInput] {
        for n in h.query_all_by_role(role) {
            let r = n.rect();
            if area.contains(r.center()) {
                out.push((n.accesskit_node().label().unwrap_or_default(), role, r));
            }
        }
    }
    out
}

/// The control `name` on the bar itself.
fn bar_rect(h: &AppHarness, name: &str) -> Option<egui::Rect> {
    on_bar(h)
        .into_iter()
        .find(|(n, ..)| n == name)
        .map(|(_, _, r)| r)
}

/// A footer of the bar, not a tile: as tall as a footer.
fn is_footer(h: &AppHarness, name: &str) -> bool {
    bar_rect(h, name).is_some_and(|r| r.height() <= metrics::GROUP_FOOTER + 0.5)
}

/// Every control stands inside the bar and over no other one.
fn nothing_cut_off(h: &AppHarness, what: &str) {
    let panel = bar_panel(h);
    let all = on_bar(h);
    for (i, (name, _, r)) in all.iter().enumerate() {
        assert!(
            panel.expand(0.5).contains_rect(*r),
            "{what}: {name} {r:?} is not in {panel:?}"
        );
        for (other, _, o) in &all[i + 1..] {
            assert!(
                !r.shrink(0.5).intersects(o.shrink(0.5)),
                "{what}: {name} {r:?} over {other} {o:?}"
            );
        }
    }
}

#[test]
fn the_journal_bar_fits_at_every_width() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    for dates in [false, true] {
        if dates {
            widen(&mut h, 1400.0);
            choose(&mut h, jn::FILTER_WHEN, "Dates...");
            h.hover_at(egui::pos2(1.0, 1.0));
        }
        for width in (900..=1700).step_by(50) {
            widen(&mut h, width as f32);
            let what = format!("{width}, dates {dates}");
            nothing_cut_off(&h, &what);
            assert!(is_footer(&h, "Find"), "{what}");
            assert!(is_footer(&h, "Picked"), "{what}");
            for name in [jn::SEARCH_NAME, jn::RECIPES, jn::REMOVED, jn::REMOVE] {
                assert!(bar_rect(&h, name).is_some(), "{what}: {name}");
            }
            let filter = if dates { "Filter (1)" } else { "Filter" };
            if !is_footer(&h, filter) {
                assert!(bar_rect(&h, filter).is_some(), "{what}: no tile");
                assert!(dates, "{what}: without days every filter shows");
                continue;
            }
            for name in COMBOS {
                assert!(bar_rect(&h, name).is_some(), "{what}: {name}");
            }
            // With its label, so one click clears them.
            let clear = bar_rect(&h, jn::CLEAR_FILTERS).expect("the button");
            assert!(clear.width() > metrics::BIG_MIN_WIDTH, "{what}: {clear:?}");
            assert_eq!(bar_rect(&h, jn::FROM).is_some(), dates, "{what}");
            assert_eq!(bar_rect(&h, jn::TO).is_some(), dates, "{what}");
        }
    }
}

#[test]
fn the_journal_bar_folds_filter_first() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    let widths = |h: &AppHarness| COMBOS.map(|c| bar_rect(h, c).expect(c).width().round());
    let level = |h: &AppHarness| collapse::level(&h.ctx, jn::bar::bar_id()).expect("drawn");
    assert_eq!(level(&h), Level::Full);
    assert_eq!(widths(&h), [176.0, 128.0, 176.0, 176.0, 128.0, 176.0]);
    // Time, machine and material over end, rating and kind.
    let at = |h: &AppHarness, c: &str| bar_rect(h, c).unwrap();
    for i in 0..3 {
        let (top, under) = (at(&h, COMBOS[i]), at(&h, COMBOS[i + 3]));
        assert!((top.left() - under.left()).abs() < 0.5, "{}", COMBOS[i]);
        assert!(top.bottom() <= under.top(), "{}", COMBOS[i]);
        assert!((top.height() - metrics::COMPACT_HEIGHT).abs() < 0.5);
    }
    let search = at(&h, jn::SEARCH_NAME);
    assert!((search.width() - 200.0).abs() < 0.5, "{search:?}");
    assert!((search.height() - metrics::COMPACT_HEIGHT).abs() < 0.5);
    assert!(search.bottom() <= at(&h, jn::RECIPES).top());
    // Narrower, every combo gives way first; the field keeps its width.
    choose(&mut h, jn::FILTER_WHEN, "Dates...");
    widen(&mut h, 1050.0);
    assert_eq!(level(&h), Level::Folded(1));
    assert_eq!(widths(&h), [112.0; 6]);
    assert!((at(&h, jn::SEARCH_NAME).width() - 200.0).abs() < 0.5);
    // At the smallest window Filter is its tile, with all of it in its list.
    widen(&mut h, flatcraft::ui::MIN_WINDOW[0]);
    assert_eq!(level(&h), Level::Folded(3));
    assert!(!is_footer(&h, "Filter (1)"));
    assert!(h.query_by_label(jn::FILTER_KIND).is_none());
    press(&mut h, "Filter (1)");
    h.run_plan();
    for c in COMBOS {
        node(&h, Role::ComboBox, c);
        // With its name beside it.
        assert!(common::painted_texts(&h).iter().any(|t| t == c), "{c}");
    }
    node(&h, Role::TextInput, jn::FROM);
    node(&h, Role::TextInput, jn::TO);
    node(&h, Role::Button, jn::CLEAR_FILTERS);
    // A pick there filters, and the list stays open.
    choose(&mut h, jn::FILTER_MACHINE, "Cameo B");
    assert_eq!(rows(&h), ["redfox"]);
    // It stays open.
    node(&h, Role::ComboBox, jn::FILTER_KIND);
}

/// The arrows move the pick, but not while a list of the bar is open.
#[test]
fn an_open_list_of_the_journal_bar_keeps_the_arrows() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    pick_row(&mut h, "Bee", egui::Modifiers::NONE);
    press(&mut h, "Filter");
    h.run_plan();
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(picked(&h), ["bee"]);
}

#[test]
fn clear_filters_brings_every_job_back() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    let clear_dimmed = |h: &AppHarness| {
        node(h, Role::Button, jn::CLEAR_FILTERS)
            .accesskit_node()
            .is_disabled()
    };
    assert!(clear_dimmed(&h));
    node(&h, Role::Button, jn::COL_DOCUMENT).click();
    h.run_plan();
    assert!(clear_dimmed(&h), "an order hides nothing");
    // Each of these alone wakes it.
    retype(&mut h, jn::SEARCH_NAME, "fox");
    assert!(!clear_dimmed(&h), "a search");
    retype(&mut h, jn::SEARCH_NAME, "");
    press(&mut h, jn::REMOVED);
    assert!(!clear_dimmed(&h), "Show removed");
    press(&mut h, jn::CLEAR_FILTERS);
    assert!(clear_dimmed(&h));
    assert!(node_missing(&h, jn::PUT_BACK), "Show removed is off");
    retype(&mut h, jn::SEARCH_NAME, "fox");
    choose(&mut h, jn::FILTER_MACHINE, "Cameo B");
    press(&mut h, jn::RECIPES);
    assert!(rows(&h).is_empty());
    // What the empty table says to press.
    assert!(shown(&h, jn::NONE_MATCH));
    assert!(card_shows(
        &mut h,
        jn::CLEAR_FILTERS,
        jn::CLEAR_FILTERS_CARD
    ));
    press(&mut h, jn::CLEAR_FILTERS);
    assert_eq!(rows(&h), ["bee", "fox", "cal", "owl", "redfox"]);
    assert_eq!(arrow(&h, jn::COL_DOCUMENT).as_deref(), Some("^"));
    assert!(clear_dimmed(&h));
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    assert!(card_shows(&mut h, jn::CLEAR_FILTERS, jn::NOTHING_FILTERED));
    let field = node(&h, Role::TextInput, jn::SEARCH_NAME);
    assert_eq!(field.value().unwrap_or_default(), "");
}

/// Clear filters turns Show removed off, and the pick of the other list
/// goes, as with the toggle.
#[test]
fn clear_filters_leaves_the_removed_list_without_its_pick() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = three_logged(&dir);
    remove_ant_and_bat(&mut h);
    press(&mut h, jn::REMOVED);
    pick_row(&mut h, "Bat", egui::Modifiers::NONE);
    press(&mut h, jn::CLEAR_FILTERS);
    assert_eq!(rows(&h), ["c"]);
    assert!(picked(&h).is_empty());
}

#[test]
fn the_filter_group_says_how_many_are_set() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    assert!(is_footer(&h, "Filter"));
    retype(&mut h, jn::SEARCH_NAME, "fox");
    assert!(is_footer(&h, "Filter"), "the search does not count");
    choose(&mut h, jn::FILTER_MACHINE, "Cameo B");
    assert!(is_footer(&h, "Filter (1)"));
    choose(&mut h, jn::FILTER_KIND, "Designs");
    assert!(is_footer(&h, "Filter (2)"));
    assert!(bar_rect(&h, "Filter (1)").is_none());
    press(&mut h, jn::CLEAR_FILTERS);
    assert!(is_footer(&h, "Filter"));
}

/// The footers of Find and Picked open their controls as a list too.
#[test]
fn the_find_and_picked_footers_open_their_controls() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    let under_bar = |h: &AppHarness, role: Role, name: &str| {
        let bottom = bar(h).bottom();
        h.query_all_by_role_and_label(role, name)
            .map(|n| n.rect())
            .find(|r| r.top() >= bottom - 1.0 && inside(h, r.center()))
    };
    press(&mut h, "Find");
    h.run_plan();
    let field = under_bar(&h, Role::TextInput, jn::SEARCH_NAME).expect("the search field");
    under_bar(&h, Role::Button, jn::REMOVED).expect("Show removed");
    let recipes = under_bar(&h, Role::Button, jn::RECIPES).expect("Recipes");
    // One per line, and typing there keeps the list.
    assert!(recipes.top() >= field.bottom());
    common::click_at(&mut h, field.center());
    h.event(egui::Event::Text("owl".into()));
    h.run_plan();
    assert_eq!(rows(&h), ["owl"]);
    assert!(under_bar(&h, Role::TextInput, jn::SEARCH_NAME).is_some());
    h.key_press(egui::Key::Escape);
    h.run_plan();
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(under_bar(&h, Role::TextInput, jn::SEARCH_NAME).is_none());
    pick_row(&mut h, "Owl", egui::Modifiers::NONE);
    press(&mut h, "Picked");
    h.run_plan();
    let remove = under_bar(&h, Role::Button, jn::REMOVE).expect("Remove");
    common::click_at(&mut h, remove.center());
    h.run_plan();
    assert_eq!(restore_toasts(&h), [["owl"]]);
    assert!(under_bar(&h, Role::Button, jn::REMOVE).is_none(), "closed");
}

#[test]
fn every_control_of_the_journal_bar_has_a_card_and_takes_tab() {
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
    // Nothing picked: dimmed, with why.
    assert!(card_shows(&mut h, jn::REMOVE, jn::NOTHING_PICKED));
    press(&mut h, jn::REMOVED);
    assert!(card_shows(&mut h, jn::PUT_BACK, jn::NOTHING_PICKED));
    press(&mut h, jn::REMOVED);
    choose(&mut h, jn::FILTER_WHEN, "Dates...");
    pick_row(&mut h, "Owl", egui::Modifiers::NONE);
    let find = JournalGroup::Find.card();
    let filter = JournalGroup::Filter.card();
    let of_picked = JournalGroup::Picked.card();
    // In the order Tab takes them.
    let controls = [
        (Role::TextInput, jn::SEARCH_NAME, jn::SEARCH_CARD),
        (Role::Button, jn::RECIPES, jn::RECIPES_CARD),
        (Role::Button, jn::REMOVED, jn::REMOVED_CARD),
        (Role::Button, "Find", find),
        (Role::ComboBox, jn::FILTER_WHEN, jn::WHEN_CARD),
        (Role::ComboBox, jn::FILTER_MACHINE, jn::MACHINE_CARD),
        (Role::ComboBox, jn::FILTER_MATERIAL, jn::MATERIAL_CARD),
        (Role::ComboBox, jn::FILTER_END, jn::END_CARD),
        (Role::ComboBox, jn::FILTER_RATING, jn::RATING_CARD),
        (Role::ComboBox, jn::FILTER_KIND, jn::KIND_CARD),
        (Role::TextInput, jn::FROM, jn::DATE_CARD),
        (Role::TextInput, jn::TO, jn::DATE_CARD),
        (Role::Button, jn::CLEAR_FILTERS, jn::CLEAR_FILTERS_CARD),
        (Role::Button, "Filter (1)", filter),
        (Role::Button, jn::REMOVE, jn::REMOVE_CARD),
        (Role::Button, "Picked", of_picked),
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
        let card = &flatcraft::ui::groups::full(card);
        assert!(
            h.query_all_by_label_contains(card).next().is_some(),
            "{name}: its card"
        );
    }
    h.hover_at(egui::pos2(1.0, 1.0));
    node(&h, Role::TextInput, jn::SEARCH_NAME).click();
    h.run_plan();
    let mut reached: Vec<&str> = Vec::new();
    for _ in 0..60 {
        for (role, name, _) in controls {
            if node(&h, role, name).accesskit_node().is_focused() && !reached.contains(&name) {
                reached.push(name);
            }
        }
        h.key_press(egui::Key::Tab);
        h.run_plan();
    }
    let bar_order: Vec<&str> = reached
        .iter()
        .copied()
        .filter(|n| controls[..16].iter().any(|(_, c, _)| c == n))
        .collect();
    let want: Vec<&str> = controls[..16].iter().map(|(_, n, _)| *n).collect();
    assert_eq!(bar_order, want, "Tab walks the bar from left to right");
    for (_, name, _) in controls {
        assert!(reached.contains(&name), "Tab never reaches {name}");
    }
    // Put back, once a removed job is picked.
    press(&mut h, jn::REMOVED);
    pick_row(&mut h, "Red fox", egui::Modifiers::NONE);
    assert!(card_shows(&mut h, jn::PUT_BACK, jn::PUT_BACK_CARD));
    h.hover_at(egui::pos2(1.0, 1.0));
    node(&h, Role::TextInput, jn::SEARCH_NAME).click();
    h.run_plan();
    let on_it = (0..40).any(|_| {
        h.key_press(egui::Key::Tab);
        h.run_plan();
        node(&h, Role::Button, jn::PUT_BACK)
            .accesskit_node()
            .is_focused()
    });
    assert!(on_it, "Tab never reaches Put back");
}

/// The Journal's bar draws its groups like its sisters: footers on one
/// line at the same height as those of Jobs.
#[test]
fn the_journal_bar_looks_like_the_jobs_bar() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    let foot = |h: &AppHarness, name: &str| h.get_by_role_and_label(Role::Button, name).rect();
    let ours: Vec<_> = jn::bar::GROUPS
        .iter()
        .map(|g| foot(&h, g.title()).y_range())
        .collect();
    leave(&mut h, Workspace::Jobs);
    let theirs = foot(&h, &jobs_bar::footer_name(jobs_bar::JobsGroup::Job)).y_range();
    assert!(ours.iter().all(|y| *y == theirs), "{ours:?} {theirs:?}");
}

/// Dragged as wide as it goes, the Details panel leaves the table its
/// columns: Material goes, then Machine, and the rest shows whole.
#[test]
fn a_wide_details_panel_leaves_the_table_usable() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    let edge = h.get_by_label("Resize panel").rect().center();
    h.drag_at(edge);
    h.run_plan();
    h.hover_at(egui::pos2(100.0, edge.y));
    h.run_plan();
    h.drop_at(egui::pos2(100.0, edge.y));
    h.run_plan();
    for width in [1400.0, 1700.0, 1100.0, 900.0] {
        widen(&mut h, width);
        let table = app(&h).ui.journal.rect.expect("the table");
        for head in [jn::COL_WHEN, jn::COL_DOCUMENT, jn::COL_END, jn::COL_RATING] {
            let r = node(&h, Role::Button, head).rect();
            assert!(table.contains_rect(r), "{width}: {head} {r:?} in {table:?}");
        }
        // The column under the last head shows whole too.
        let rating = node(&h, Role::Button, jn::COL_RATING).rect();
        let not_rated = h
            .query_all_by_label(jb::NOT_RATED)
            .map(|n| n.rect())
            .find(|r| table.contains(r.center()))
            .expect("a cell of Rating");
        assert!(not_rated.right() <= table.right(), "{width}: {not_rated:?}");
        assert!(rating.left() - table.left() > 400.0, "{width}: {rating:?}");
        if width <= 1400.0 {
            assert!(node_missing(&h, jn::COL_MATERIAL), "{width}");
            assert!(node_missing(&h, jn::COL_MACHINE), "{width}");
        }
        let detail = app(&h).ui.journal.detail.expect("the details");
        assert!(detail.width() > 250.0, "{width}: {detail:?}");
    }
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
    let detail = app(h).ui.journal.detail;
    h.query_all_by_label(doc)
        .find(|n| {
            n.accesskit_node().role() == Role::Label
                && rect.contains(n.rect().center())
                && !detail.is_some_and(|d| d.contains(n.rect().center()))
        })
        .unwrap_or_else(|| panic!("no row {doc}"))
        .click_modifiers(mods);
    h.run_plan();
}

fn picked(h: &AppHarness) -> Vec<String> {
    app(h).ui.journal.picked().to_vec()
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
        bounds: None,
        material_colour: None,
        cut_mm: None,
        blade_cut_m: None,
        blade_name: None,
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

/// Remove deletes what a job needs to run again, and neither way back
/// brings that back.
#[test]
fn the_remove_card_says_the_data_goes_for_good() {
    let mut wrong = Vec::new();
    for (card, facts) in [
        (
            jn::REMOVE_CARD,
            &[
                "deletes the data to run them again",
                "for good",
                "Undo",
                jn::PUT_BACK,
                "not that data",
            ][..],
        ),
        (
            jn::PUT_BACK_CARD,
            &["data to run them again", "deleted", "stays gone"][..],
        ),
    ] {
        for fact in facts {
            if !card.contains(fact) {
                wrong.push(format!("{fact:?} is not in {card:?}"));
            }
        }
        assert!(!card.contains('\u{2014}'), "{card}");
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn the_remove_texts_are_as_written() {
    use flatcraft::ui::toasts;
    assert_eq!(jn::REMOVE, "Remove");
    assert_eq!(
        jn::REMOVE_CARD,
        "Takes the picked jobs out of the journal and out of Jobs, and deletes the data to run them again for good.\nTheir ratings stop counting for your settings. Undo in the notice (while you are in the Journal) and Put back bring the jobs back, but not that data."
    );
    assert_eq!(
        jn::NOTHING_PICKED,
        "Pick one or more jobs first: click a row, Shift-click for a range, Cmd-click or Ctrl-click to add one."
    );
    assert_eq!(jn::removed(1), "Removed 1 job from the journal.");
    assert_eq!(jn::removed(3), "Removed 3 jobs from the journal.");
    assert_eq!(jn::REMOVED, "Show removed");
    assert_eq!(
        jn::REMOVED_CARD,
        "Shows the jobs you removed from the journal, so you can put one back.\nTheir ratings do not count for your settings while they are removed."
    );
    assert_eq!(jn::PUT_BACK, "Put back");
    assert_eq!(
        jn::PUT_BACK_CARD,
        "Brings the picked jobs back into the journal and Jobs, with settings and ratings. The data to run them again stays gone.\nIt was deleted when you removed them."
    );
    assert_eq!(jn::put_back(1), "Put 1 job back into the journal.");
    assert_eq!(jn::put_back(2), "Put 2 jobs back into the journal.");
    assert_eq!(jn::REMOVED_WHY, "This job is removed. Put it back first.");
    assert_eq!(
        toasts::RESTORE_CARD,
        "Puts the removed jobs back into the journal and into Jobs, with their ratings."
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

/// The middle of the notice's Undo: the lowest one, the app bar has its
/// own.
fn notice_undo(h: &AppHarness) -> egui::Pos2 {
    let table = app(h).ui.journal.rect.unwrap();
    h.query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
        .map(|n| n.rect().center())
        .find(|c| table.contains(*c))
        .expect("the notice's Undo, over the table")
}

#[test]
fn undo_of_a_remove_lasts_while_the_journal_shows() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = three_logged(&dir);
    remove_ant_and_bat(&mut h);
    let toast = app(&h).ui.toasts.last().unwrap().text.clone();
    assert_eq!(toast, "Removed 2 jobs from the journal.");
    let at = notice_undo(&h);
    common::click_at(&mut h, at);
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Journal);
    step_until(&mut h, "both are back", |h| rows(h) == ["c", "b", "a"]);
    let read = cutlog::read(dir.path());
    assert!(read.get("a").unwrap().rating.is_some());
    assert!(read.get("b").unwrap().rating.is_some());
    assert!(
        counts(&s, "a") && counts(&s, "b"),
        "their ratings count again"
    );
    assert!(restore_toasts(&h).is_empty(), "the Undo is used up");
    // Removed again: in Jobs the notice is gone.
    pick_row(&mut h, "Ant", egui::Modifiers::NONE);
    press(&mut h, jn::REMOVE);
    step_until(&mut h, "Ant is gone", |h| rows(h) == ["c", "b"]);
    assert_eq!(restore_toasts(&h).len(), 1);
    leave(&mut h, Workspace::Jobs);
    assert!(restore_toasts(&h).is_empty(), "the notice is gone in Jobs");
    // Show removed and Put back still bring it back.
    open(&mut h);
    assert!(restore_toasts(&h).is_empty());
    press(&mut h, jn::REMOVED);
    assert_eq!(rows(&h), ["a"]);
    pick_row(&mut h, "Ant", egui::Modifiers::NONE);
    press(&mut h, jn::PUT_BACK);
    step_until(&mut h, "Ant leaves the removed jobs", |h| {
        rows(h).is_empty()
    });
    press(&mut h, jn::REMOVED);
    assert_eq!(rows(&h), ["c", "b", "a"]);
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
    leave(&mut h, Workspace::Home);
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
    !h.query_all_by_role_and_label(Role::Button, name)
        .any(|n| inside(h, n.rect().center()))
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
#[cfg(unix)]
fn last_toast(h: &AppHarness) -> String {
    app(h).ui.toasts.last().unwrap().text.clone()
}

/// Whether `text` is `lead` followed by the reason.
#[cfg(unix)]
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
    let at = notice_undo(&h);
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
        assert!((w[1] - w[0] - jb::ROW_H).abs() < 0.01, "{tops:?}");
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

// ---------------------------------------------------------------- the detail area (Task 11)

/// A window of 1400 x 900 on a session without jobs, built with `setup`
/// (a revealer, say).
fn window_with(
    dir: &tempfile::TempDir,
    setup: impl FnOnce(flatcraft::ui::FlatCraftApp) -> flatcraft::ui::FlatCraftApp,
) -> (SharedSession, AppHarness) {
    let s = session(dir);
    let start = Instant::now();
    let mut h = common::harness_sized(dir, s.clone(), [1400.0, 900.0], 4, move |a| {
        setup(a.with_clock(move || start))
    });
    h.run_plan();
    (s, h)
}

/// The nodes labelled `label` in the detail area (text runs left out).
fn detail_nodes<'a>(h: &'a AppHarness, label: &'a str) -> Vec<egui_kittest::Node<'a>> {
    let Some(rect) = app(h).ui.journal.detail else {
        return Vec::new();
    };
    h.query_all_by_label(label)
        .filter(|n| n.accesskit_node().role() != Role::TextRun && rect.contains(n.rect().center()))
        .collect()
}

/// Whether a node labelled `label` shows in the detail area.
fn in_detail(h: &AppHarness, label: &str) -> bool {
    !detail_nodes(h, label).is_empty()
}

/// Scrolls the detail area until the node `name` of `role` shows in it,
/// when it sits below what shows.
fn reveal(h: &mut AppHarness, role: Role, name: &str) {
    let Some(rect) = app(h).ui.journal.detail else {
        return;
    };
    if h.query_all_by_role_and_label(role, name)
        .any(|n| rect.contains(n.rect().center()))
    {
        return;
    }
    let Some(n) = h
        .query_all_by_role_and_label(role, name)
        .find(|n| rect.x_range().contains(n.rect().center().x))
    else {
        return;
    };
    n.scroll_to_me();
    h.run_plan();
    h.run_plan();
}

/// Scrolls the note line that holds `text` into the detail's view.
fn reveal_note(h: &mut AppHarness, text: &str) {
    let text = &flatcraft::ui::groups::full(text);
    let rect = app(h).ui.journal.detail.expect("the detail is drawn");
    if let Some(n) = h.query_all_by_label_contains(text).find(|n| {
        n.accesskit_node().role() == Role::Label && rect.x_range().contains(n.rect().center().x)
    }) {
        n.scroll_to_me();
    }
    h.run_plan();
    h.run_plan();
}

/// The button `name` in the detail area, scrolled into view.
fn detail_button<'a>(h: &'a mut AppHarness, name: &'a str) -> egui_kittest::Node<'a> {
    reveal(h, Role::Button, name);
    let h = &*h;
    let rect = app(h).ui.journal.detail.expect("the detail is drawn");
    h.query_all_by_role_and_label(Role::Button, name)
        .find(|n| rect.contains(n.rect().center()))
        .unwrap_or_else(|| panic!("no button {name} in the detail"))
}

/// Hovers the button `name` of the detail and returns whether its card
/// says `card`; the pointer goes away again.
fn detail_card(h: &mut AppHarness, name: &str, card: &str) -> bool {
    let card = &flatcraft::ui::groups::full(card);
    detail_button(h, name).hover();
    h.run_plan();
    h.run_plan();
    let shows = h.query_all_by_label_contains(card).next().is_some();
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shows
}

/// Picks the one row of the document `doc`.
fn pick_only(h: &mut AppHarness, doc: &str) {
    pick_row(h, doc, egui::Modifiers::NONE);
    h.run_plan();
}

/// Whether the button `name` of the detail is dimmed.
fn dimmed(h: &mut AppHarness, name: &str) -> bool {
    detail_button(h, name).accesskit_node().is_disabled()
}

/// A rateable job with a project file at `path`.
fn filed(id: &str, doc: &str, path: Option<&std::path::Path>) -> CutEntry {
    let mut e = bladed(entry(id, doc, "2026-12-10T10:00:00Z"));
    e.path = path.map(std::path::Path::to_path_buf);
    e
}

#[test]
fn the_detail_texts_are_as_written() {
    assert_eq!(jn::SHOW_FILE, "Show the project file");
    assert_eq!(
        jn::SHOW_FILE_CARD,
        "Opens the folder of the project file this job was sent from, with the file selected."
    );
    assert_eq!(jn::OPEN_FILE, "Open the file");
    assert_eq!(
        jn::OPEN_FILE_CARD,
        "Opens the project file this job was sent from as a document, so you can cut it again."
    );
    assert_eq!(jn::GONE, "The file is not there any more.");
    assert_eq!(
        jn::NO_FILE,
        "This job was sent from a document that was never saved, so there is no file to show."
    );
    assert_eq!(
        jn::UNSAVED_CHANGES,
        "Sent with unsaved changes: the file may differ."
    );
    assert_eq!(jn::USE, "Use these settings");
    assert_eq!(
        jn::USE_CARD,
        "Opens this job's project file and puts its settings back on it, as one change you can undo.\nThese are the material and passes, and speed and force where FlatCraft sent them. Then change what you like and send it from Prepare."
    );
    // One name, one text, also in Jobs.
    assert_eq!(
        [jb::again::USE, jb::again::USE_CARD],
        [jn::USE, jn::USE_CARD]
    );
    assert_eq!(
        jn::USE_NO_FILE,
        "This design had no project file when the job was sent. Press Use on the open design to put the settings on the design you have open."
    );
    assert_eq!(
        jn::USE_GONE,
        "The project file is not there any more. Press Use on the open design to put the settings on the design you have open."
    );
    assert_eq!(jn::USE_HERE, "Use on the open design");
    assert_eq!(
        jn::USE_HERE_OWN,
        "The open design is the one of this job. Press Use these settings."
    );
    assert_eq!(
        jn::USE_HERE_EMPTY,
        "The open design is empty. Open a design or import one first."
    );
    assert_eq!(
        jn::NONE_PICKED,
        "Pick a job to see how it was made and to make it again."
    );
    assert_eq!(
        jn::many_picked(3),
        "3 jobs picked. Pick one to see how it was made."
    );
    assert_eq!(
        jn::NOT_SENT,
        "Set on the cutter's panel. FlatCraft did not send it."
    );
    assert_eq!(
        jn::OLD_NOT_RATED,
        "FlatCraft 0.1.0 did not write down how this job ended, so it cannot be rated. You can still use its settings."
    );
    assert_eq!(
        jn::NEW_MATERIAL_VALUES,
        "Steps with a new material start from that material's own values."
    );
    for text in [
        jn::SHOW_FILE_CARD,
        jn::OPEN_FILE_CARD,
        jn::USE_CARD,
        jn::NOT_SENT,
        jn::OLD_NOT_RATED,
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

#[test]
fn the_detail_shows_how_a_job_was_made() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Fox.flatcraft");
    let e = filed("fox", "Fox", Some(&path));
    let (_s, mut h, _log) = journal_of(&dir, vec![e.clone()], vec![]);
    pick_only(&mut h, "Fox");
    assert!(in_detail(&h, "Fox"), "the document");
    assert!(in_detail(&h, &path.display().to_string()), "its path");
    let sent = jn::sent_text(&e.date, &jiff::tz::TimeZone::system());
    for (label, value) in [
        (jn::SENT, sent.as_str()),
        (jn::PLOTTER, "File Output (GPGL, Cameo 2)"),
        (jn::MACHINE, "File Output"),
        (jn::MAT, "Cameo 12 x 12 in"),
    ] {
        assert!(in_detail(&h, label), "{label}");
        assert!(in_detail(&h, value), "{label}: {value}");
    }
    for head in jn::STEP_HEADS {
        assert!(in_detail(&h, head), "{head}");
    }
    // The one step: Step 1, Blade, Adhesive vinyl, speed 5, force 10, 1 pass.
    for value in ["Step 1", "Blade", "Adhesive vinyl", "5", "10", "1"] {
        assert!(in_detail(&h, value), "{value}");
    }
    assert!(in_detail(&h, jn::HOW_IT_ENDED));
    assert!(in_detail(&h, jb::DONE));
    assert!(!in_detail(&h, jn::UNSAVED_CHANGES));
}

#[test]
fn the_sent_time_reads_like_a_date() {
    let tz = jiff::tz::TimeZone::get("Europe/Berlin").unwrap();
    assert_eq!(
        jn::sent_text("2026-12-18T12:05:00Z", &tz),
        "Fri 18 Dec 2026, 13:05"
    );
    assert_eq!(
        jn::sent_text("2026-12-01T08:00:00Z", &tz),
        "Tue 1 Dec 2026, 09:00"
    );
    assert_eq!(jn::sent_text("soon", &tz), "soon");
}

#[test]
fn a_force_ladder_shows_its_first_run() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = bladed(entry("lad", "Ladder", "2026-12-10T10:00:00Z"));
    let first = e.steps[0].clone();
    let ladder = flatcraft_core::test_pattern::Ladder {
        start_force: 6,
        step: 2,
        count: 3,
    };
    e.steps = ladder
        .forces()
        .into_iter()
        .map(|f| {
            let mut st = first.clone();
            st.force = f;
            st.ladder = Some(ladder);
            st
        })
        .collect();
    let (_s, mut h, _log) = journal_of(&dir, vec![e], vec![]);
    pick_only(&mut h, "Ladder");
    assert!(in_detail(&h, "Force ladder 6 to 10"));
    assert_eq!(
        detail_nodes(&h, "Step 1").len(),
        1,
        "one row for the ladder"
    );
}

#[test]
fn an_hpgl_entry_shows_what_it_sent() {
    let dir = tempfile::tempdir().unwrap();
    let mut file = filed("vs", "Sent VS", None);
    file.language = cutlog::CutLanguage::Hpgl;
    file.hpgl_speed = Some(20);
    file.steps[0].speed = 7;
    file.steps[0].force = 13;
    // A blade depth, so the only "-" cells are what was not sent.
    file.steps[0].blade_depth = Some(3);
    let mut usb = filed("jinka", "Jinka job", None);
    usb.target = Target::Usb;
    usb.language = cutlog::CutLanguage::Hpgl;
    usb.hpgl_speed = None;
    usb.steps[0].speed = 7;
    usb.steps[0].force = 13;
    usb.steps[0].blade_depth = Some(3);
    let (_s, mut h, _log) = journal_of(&dir, vec![file, usb], vec![]);
    pick_only(&mut h, "Sent VS");
    assert!(in_detail(&h, "20"), "the VS that was sent");
    assert_eq!(detail_nodes(&h, "-").len(), 1, "force");
    assert!(
        !in_detail(&h, "7") && !in_detail(&h, "13"),
        "no material values"
    );
    detail_nodes(&h, "-")[0].hover();
    h.run_plan();
    h.run_plan();
    assert!(h.query_all_by_label_contains(jn::NOT_SENT).next().is_some());
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    pick_only(&mut h, "Jinka job");
    assert_eq!(detail_nodes(&h, "-").len(), 2, "speed and force");
    assert!(
        !in_detail(&h, "7") && !in_detail(&h, "13"),
        "no material values"
    );
    for i in 0..2 {
        detail_nodes(&h, "-")[i].hover();
        h.run_plan();
        h.run_plan();
        assert!(
            h.query_all_by_label_contains(jn::NOT_SENT).next().is_some(),
            "cell {i}"
        );
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }
}

#[test]
fn an_hpgl_speed_has_its_own_card() {
    let dir = tempfile::tempdir().unwrap();
    let mut file = filed("vs", "Sent VS", None);
    file.language = cutlog::CutLanguage::Hpgl;
    file.hpgl_speed = Some(20);
    let (_s, mut h, _log) = journal_of(&dir, vec![file], vec![]);
    pick_only(&mut h, "Sent VS");
    detail_nodes(&h, "20")[0].hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(jn::VS_CARD).next().is_some(),
        "the VS card"
    );
}

#[test]
fn a_step_without_a_material_name_shows_the_database_name_or_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let mut known = filed("known", "Known job", None);
    known.steps[0].material.clear();
    known.steps[0].material_id = "adhesive-vinyl-permanent".into();
    let mut lost = filed("lost", "Lost job", None);
    lost.steps[0].material.clear();
    lost.steps[0].material_id = "gone-material-xyz".into();
    let (_s, mut h, _log) = journal_of(&dir, vec![known, lost], vec![]);
    pick_only(&mut h, "Known job");
    assert!(
        in_detail(&h, "Adhesive vinyl (permanent)"),
        "the database name"
    );
    assert!(!in_detail(&h, "adhesive-vinyl-permanent"), "not the raw id");
    pick_only(&mut h, "Lost job");
    assert!(!in_detail(&h, "gone-material-xyz"), "no raw id on the row");
    assert_eq!(detail_nodes(&h, jn::UNKNOWN_MATERIAL).len(), 1);
    detail_nodes(&h, jn::UNKNOWN_MATERIAL)[0].hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains("gone-material-xyz")
            .next()
            .is_some(),
        "the id in the card"
    );
}

#[test]
fn a_step_with_neither_material_name_nor_id_shows_an_empty_cell() {
    let dir = tempfile::tempdir().unwrap();
    let mut blank = filed("blank", "Blank job", None);
    blank.steps[0].material.clear();
    blank.steps[0].material_id.clear();
    let (_s, mut h, _log) = journal_of(&dir, vec![blank], vec![]);
    pick_only(&mut h, "Blank job");
    assert!(detail_nodes(&h, jn::UNKNOWN_MATERIAL).is_empty());
    assert!(
        h.query_all_by_label_contains("(id: )").next().is_none(),
        "no card with an empty id"
    );
}

#[test]
fn show_the_file_reveals_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Fox.flatcraft");
    std::fs::write(&path, b"zip").unwrap();
    log(&dir, &filed("fox", "Fox", Some(&path)));
    let revealed = common::FakeRevealer::default();
    let r = revealed.clone();
    let (_s, mut h) = window_with(&dir, move |a| a.with_revealer(r));
    open(&mut h);
    pick_only(&mut h, "Fox");
    assert!(!dimmed(&mut h, jn::SHOW_FILE));
    assert!(!dimmed(&mut h, jn::OPEN_FILE));
    detail_button(&mut h, jn::SHOW_FILE).click();
    h.run_plan();
    assert_eq!(*revealed.0.lock().unwrap(), vec![path]);
}

#[test]
fn show_and_open_are_dimmed_for_a_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Gone.flatcraft");
    let (_s, mut h, _log) = journal_of(&dir, vec![filed("g", "Gone", Some(&path))], vec![]);
    pick_only(&mut h, "Gone");
    for name in [jn::SHOW_FILE, jn::OPEN_FILE] {
        assert!(dimmed(&mut h, name), "{name}");
        assert!(detail_card(&mut h, name, jn::GONE), "{name}");
    }
}

#[test]
fn a_job_without_a_file_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, vec![filed("n", "Untitled", None)], vec![]);
    pick_only(&mut h, "Untitled");
    for name in [jn::SHOW_FILE, jn::OPEN_FILE] {
        assert!(dimmed(&mut h, name), "{name}");
        assert!(detail_card(&mut h, name, jn::NO_FILE), "{name}");
    }
}

#[test]
fn open_the_file_opens_it_as_a_document() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("Saved.flatcraft");
    let s = session(&dir);
    common::import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "project.save",
            serde_json::json!({ "path": project }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    s.lock()
        .unwrap()
        .execute(
            "document.new",
            serde_json::json!({}),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    assert_ne!(
        s.lock().unwrap().doc().path.as_deref(),
        Some(project.as_path())
    );
    log(&dir, &filed("sv", "Saved", Some(&project)));
    let start = Instant::now();
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 900.0], 4, move |a| {
        a.with_clock(move || start)
    });
    h.run_plan();
    open(&mut h);
    pick_only(&mut h, "Saved");
    detail_button(&mut h, jn::OPEN_FILE).click();
    h.run_plan();
    common::wait_for_source_check(&mut h);
    assert_eq!(
        s.lock().unwrap().doc().path.as_deref(),
        Some(project.as_path()),
        "the active document is the file"
    );
}

#[test]
fn unsaved_changes_are_named() {
    let dir = tempfile::tempdir().unwrap();
    let mut changed = filed("ch", "Changed", None);
    changed.unsaved_changes = true;
    let (_s, mut h, _log) = journal_of(&dir, vec![changed, filed("cl", "Clean", None)], vec![]);
    pick_only(&mut h, "Changed");
    assert!(in_detail(&h, jn::UNSAVED_CHANGES));
    pick_only(&mut h, "Clean");
    assert!(!in_detail(&h, jn::UNSAVED_CHANGES));
}

#[test]
fn the_unsaved_changes_line_is_info_not_warning() {
    let dir = tempfile::tempdir().unwrap();
    let mut changed = filed("ch", "Changed", None);
    changed.unsaved_changes = true;
    let (_s, mut h, _log) = journal_of(&dir, vec![changed], vec![]);
    pick_only(&mut h, "Changed");
    let t = app(&h).tokens;
    let line = detail_nodes(&h, jn::UNSAVED_CHANGES)[0].rect();
    let framed: Vec<egui::epaint::RectShape> = common::painted(&h)
        .into_iter()
        .filter_map(|sh| match sh {
            egui::Shape::Rect(r) if r.rect.contains_rect(line) && r.rect.width() < 400.0 => Some(r),
            _ => None,
        })
        .collect();
    assert!(
        framed
            .iter()
            .any(|r| r.fill == t.surface && r.stroke.color == t.border),
        "no info frame around the line: {framed:?}"
    );
    assert!(
        !framed
            .iter()
            .any(|r| r.stroke.color == t.warn.gamma_multiply(0.6)),
        "a warning frame"
    );
}

/// The real cut log: a rateable job only in the archive of 2025.
fn archived_job(dir: &tempfile::TempDir) -> CutEntry {
    let e = filed("old", "Archived fox", None);
    archive(dir, 2025, std::slice::from_ref(&e));
    e
}

#[test]
fn rate_opens_how_did_it_go_for_that_job() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, &filed("new", "Logged fox", None));
    let e = archived_job(&dir);
    let (_s, mut h) = window(&dir);
    open(&mut h);
    for (id, doc) in [("new", "Logged fox"), ("old", "Archived fox")] {
        pick_only(&mut h, doc);
        assert!(!dimmed(&mut h, jb::RATE), "{doc}");
        assert!(detail_card(&mut h, jb::RATE, jb::RATE_HINT));
        detail_button(&mut h, jb::RATE).click();
        h.run_plan();
        let d = app(&h).ui.outcome.as_ref().expect("How did it go? opens");
        assert_eq!(d.entry, id);
        assert_eq!(d.loaded.as_deref().map(|l| l.id.as_str()), Some(id));
        if id == "old" {
            assert_eq!(d.loaded.as_deref(), Some(&e));
        }
        assert!(shown(&h, flatcraft::ui::outcome::TITLE));
        assert_eq!(app(&h).ui.workspace, Workspace::Journal);
        h.key_press(egui::Key::Escape);
        h.run_plan();
        assert!(app(&h).ui.outcome.is_none());
        assert_eq!(app(&h).ui.workspace, Workspace::Journal, "Escape");
    }
}

#[test]
fn rating_an_archived_job_saves_from_the_loaded_entry() {
    use flatcraft::ui::outcome;
    let dir = tempfile::tempdir().unwrap();
    let e = archived_job(&dir);
    let (_s, mut h) = window(&dir);
    open(&mut h);
    pick_only(&mut h, "Archived fox");
    detail_button(&mut h, jb::RATE).click();
    h.run_plan();
    assert_eq!(
        app(&h)
            .ui
            .outcome
            .as_ref()
            .and_then(|d| d.loaded.as_deref()),
        Some(&e)
    );
    for label in [outcome::THROUGH_YES, outcome::BACKING_NO] {
        h.get_by_role_and_label(Role::RadioButton, label).click();
        h.run_plan();
    }
    // The question's Save (the app bar has one too).
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Dialog)
        .find(|d| d.query_by_label(outcome::TITLE).is_some())
        .expect("the question is open")
        .query_by_role_and_label(Role::Button, outcome::SAVE)
        .expect("Save in the question")
        .click();
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none());
    let read = cutlog::read_all(dir.path());
    let rating = read.get("old").and_then(|e| e.rating.clone());
    assert!(rating.is_some(), "rated: {:?}", app(&h).ui.toasts);
    assert!(
        !app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text.contains("not saved")),
        "{:?}",
        app(&h).ui.toasts
    );
}

#[test]
fn rating_an_archived_job_shows_the_rating_and_drops_rate() {
    use flatcraft::ui::outcome;
    let dir = tempfile::tempdir().unwrap();
    archived_job(&dir);
    let (_s, mut h) = window(&dir);
    open(&mut h);
    pick_only(&mut h, "Archived fox");
    assert!(!dimmed(&mut h, jb::RATE));
    detail_button(&mut h, jb::RATE).click();
    h.run_plan();
    for label in [outcome::THROUGH_YES, outcome::BACKING_NO] {
        h.get_by_role_and_label(Role::RadioButton, label).click();
        h.run_plan();
    }
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Dialog)
        .find(|d| d.query_by_label(outcome::TITLE).is_some())
        .expect("the question is open")
        .query_by_role_and_label(Role::Button, outcome::SAVE)
        .expect("Save in the question")
        .click();
    h.run_plan();
    // The Journal keeps the last read until the new one is in, so it never
    // shows as loading meanwhile: wait for the rating itself.
    step_until(&mut h, "re-read with the rating", |h| {
        app(h)
            .ui
            .journal
            .loaded("old")
            .is_some_and(|e| e.rating.is_some())
    });
    h.run_plan();
    assert!(
        h.query_all_by_label(jb::RATE).next().is_none(),
        "Rate... is gone for the rated entry"
    );
}

#[test]
fn a_notice_does_not_cover_how_did_it_go() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, &filed("f", "Fox", None));
    let (_s, mut h) = window(&dir);
    const NOTICE: &str = "Something else went wrong.";
    app_mut(&mut h).toast(flatcraft::ui::toasts::Toast::error(NOTICE));
    open(&mut h);
    pick_only(&mut h, "Fox");
    detail_button(&mut h, jb::RATE).click();
    for _ in 0..4 {
        h.step();
    }
    h.run_plan();
    assert!(app(&h).ui.outcome.is_some());
    let at = h.get_by_label(NOTICE).rect().center();
    let top = h.ctx.layer_id_at(at).expect("a layer there");
    assert_ne!(
        top.id,
        egui::Id::unique("flatcraft-toasts"),
        "the notices cover How did it go?"
    );
    let cancel = h
        .get_by_role_and_label(Role::Button, flatcraft::ui::outcome::CANCEL)
        .rect()
        .center();
    common::click_at(&mut h, cancel);
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none(), "Cancel closed it");
}

#[test]
fn a_job_from_0_1_0_cannot_be_rated_but_can_be_used() {
    let dir = tempfile::tempdir().unwrap();
    let mut e = filed("o", "Old fox", None);
    e.end = None;
    let (s, mut h, _log) = journal_of(&dir, vec![e], vec![]);
    common::import_square(&s);
    pick_only(&mut h, "Old fox");
    assert!(in_detail(&h, jb::DONE), "it shows Done");
    assert!(!in_detail(&h, jb::NO_END));
    assert!(dimmed(&mut h, jb::RATE), "Rate... stays, dimmed");
    assert!(detail_card(&mut h, jb::RATE, jn::OLD_NOT_RATED));
    assert!(!detail_card(&mut h, jb::RATE, cutlog::NOT_DONE_NOT_RATED));
    assert!(!dimmed(&mut h, jn::USE_HERE), "its settings still work");
}

#[test]
fn a_removed_job_cannot_be_rated_or_used() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    let log_ = Arc::new(Mutex::new(CutLog {
        entries: vec![filed("k", "Kept", None)],
        removed_entries: vec![filed("r", "Gone fox", None)],
        ..CutLog::default()
    }));
    shared_reader(&mut h, &log_);
    open(&mut h);
    press(&mut h, jn::REMOVED);
    pick_only(&mut h, "Gone fox");
    for name in [jb::RATE, jn::USE, jn::USE_HERE] {
        assert!(dimmed(&mut h, name), "{name}");
        assert!(detail_card(&mut h, name, jn::REMOVED_WHY), "{name}");
    }
}

#[test]
fn the_rating_and_note_show() {
    use flatcraft_materials::record::CutResult;
    let dir = tempfile::tempdir().unwrap();
    let mut e = filed("r", "Rated fox", None);
    let mut second = e.steps[0].clone();
    second.name = "Kiss cut".into();
    second.step_id = Some(2);
    e.steps.push(second);
    e.rating = Some(cutlog::EntryRating {
        steps: vec![(0, CutResult::Worked), (1, CutResult::TooDeep)],
        note: "clean edges".into(),
    });
    let mut plain = filed("p", "Plain fox", None);
    plain.calibration = Some(cutlog::Calibration::OffsetSeries {
        offsets_mm: vec![0.1],
    });
    let (_s, mut h, _log) = journal_of(&dir, vec![e, plain], vec![]);
    pick_only(&mut h, "Rated fox");
    assert!(in_detail(&h, jn::RATING));
    assert!(in_detail(&h, "Step 1: Worked"));
    assert!(in_detail(&h, "Kiss cut: Too deep"));
    assert!(in_detail(&h, "Note: clean edges"));
    assert!(
        detail_nodes(&h, jb::RATE).is_empty(),
        "no Rate... once rated"
    );
    pick_only(&mut h, "Plain fox");
    assert!(in_detail(&h, jb::NOT_RATED));
    assert!(detail_nodes(&h, jb::RATE).is_empty());
    detail_nodes(&h, jb::NOT_RATED)[0].hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(cutlog::CALIBRATION_NOT_RATED)
            .next()
            .is_some()
    );
}

#[test]
fn many_picks_show_no_detail() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    assert!(in_detail(&h, jn::NONE_PICKED));
    pick_row(&mut h, "Fox", egui::Modifiers::NONE);
    pick_row(&mut h, "Bee", egui::Modifiers::COMMAND);
    pick_row(&mut h, "Owl", egui::Modifiers::COMMAND);
    assert!(in_detail(&h, &jn::many_picked(3)));
    assert!(detail_nodes(&h, jn::USE).is_empty());
    assert!(detail_nodes(&h, jn::SHOW_FILE).is_empty());
}

// ---------------------------------------------------------------- Use these settings

const VINYL: &str = "adhesive-vinyl-permanent";
const PAPER: &str = "copy-paper";

fn exec(s: &SharedSession, id: &str, params: serde_json::Value) -> serde_json::Value {
    s.lock()
        .unwrap()
        .execute(id, params, flatcraft_engine::session::Origin::User)
        .unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// The open document's step `id` as `steps.list` gives it.
fn step_row(s: &SharedSession, id: u64) -> serde_json::Value {
    exec(s, "steps.list", serde_json::json!({}))["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .cloned()
        .unwrap()
}

/// A document with a square in step 1 and one in a second step; returns
/// the second step's id.
fn two_steps(s: &SharedSession) -> u64 {
    common::import_square(s);
    let two = exec(s, "steps.add", serde_json::json!({}))["id"]
        .as_u64()
        .unwrap();
    let sq = common::import_square(s);
    exec(
        s,
        "object.move",
        serde_json::json!({ "ids": [sq], "x_mm": 120.0, "y_mm": 120.0 }),
    );
    exec(
        s,
        "object.set_step",
        serde_json::json!({ "ids": [sq], "step": two }),
    );
    two
}

/// A two-step job: step 1 vinyl 3 / 15 / 1 pass, step 2 `second` 4 / 9 /
/// 2 passes.
fn two_step_job(two: u64, second: (&str, &str)) -> CutEntry {
    let mut e = filed("use", "Two steps", None);
    e.material_id = VINYL.into();
    e.material = "Adhesive vinyl".into();
    e.steps[0].material_id = VINYL.into();
    e.steps[0].material = "Adhesive vinyl".into();
    e.steps[0].speed = 3;
    e.steps[0].force = 15;
    let mut st = e.steps[0].clone();
    st.name = "Step 2".into();
    st.step_id = Some(two as u32);
    st.material_id = second.0.into();
    st.material = second.1.into();
    st.speed = 4;
    st.force = 9;
    st.passes = 2;
    e.steps.push(st);
    e
}

/// A window on `s` with the journal reading `entries`, in Prepare.
fn use_window(dir: &tempfile::TempDir, s: &SharedSession, entries: Vec<CutEntry>) -> AppHarness {
    let start = Instant::now();
    let mut h = common::harness_sized(dir, s.clone(), [1400.0, 900.0], 4, move |a| {
        a.with_clock(move || start)
    });
    h.run_plan();
    common::to_layout(&mut h);
    let log_ = Arc::new(Mutex::new(CutLog {
        entries,
        ..CutLog::default()
    }));
    shared_reader(&mut h, &log_);
    open(&mut h);
    h
}

#[test]
fn use_on_the_open_design_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let two = two_steps(&s);
    exec(
        &s,
        "steps.set",
        serde_json::json!({ "id": 1, "material_id": VINYL }),
    );
    exec(
        &s,
        "steps.set",
        serde_json::json!({ "id": two, "material_id": PAPER }),
    );
    let e = two_step_job(two, (PAPER, "Copy paper"));
    // The steps changed by hand after the job.
    exec(&s, "steps.set", serde_json::json!({ "id": 1, "speed": 8 }));
    exec(
        &s,
        "steps.set",
        serde_json::json!({ "id": two, "force": 20 }),
    );
    let mut h = use_window(&dir, &s, vec![e]);
    pick_only(&mut h, "Two steps");
    assert!(!dimmed(&mut h, jn::USE_HERE));
    assert!(detail_card(
        &mut h,
        jn::USE_HERE,
        &jn::use_here_card("Untitled 1")
    ));
    let undo = common::undo_len(&s);
    detail_button(&mut h, jn::USE_HERE).click();
    h.run_plan();
    assert_eq!(common::undo_len(&s), undo + 1, "one undo step");
    let one = step_row(&s, 1);
    assert_eq!((&one["speed"], &one["force"]), (&3.into(), &15.into()));
    let other = step_row(&s, two);
    assert_eq!(
        (&other["speed"], &other["force"], &other["passes"]),
        (&4.into(), &9.into(), &2.into())
    );
    let toast = app(&h).ui.toasts.last().unwrap();
    assert_eq!(toast.text, jn::used("Two steps"));
    assert_eq!(toast.detail, None, "nothing left out");
    exec(&s, "edit.undo", serde_json::json!({}));
    assert_eq!(step_row(&s, 1)["speed"], 8, "the hand values again");
    assert_eq!(step_row(&s, two)["force"], 20);
}

#[test]
fn use_on_the_open_design_names_what_it_left_out() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let two = two_steps(&s);
    exec(
        &s,
        "steps.set",
        serde_json::json!({ "id": 1, "material_id": VINYL }),
    );
    exec(
        &s,
        "steps.set",
        serde_json::json!({ "id": two, "material_id": VINYL }),
    );
    let e = two_step_job(two, ("glitter-vinyl-gone", "Glitter vinyl"));
    let mut h = use_window(&dir, &s, vec![e]);
    pick_only(&mut h, "Two steps");
    detail_button(&mut h, jn::USE_HERE).click();
    h.run_plan();
    let toast = app(&h).ui.toasts.last().unwrap();
    assert_eq!(toast.text, jn::used("Two steps"));
    assert_eq!(
        toast.detail.as_deref(),
        Some("Left out: material Glitter vinyl (not there any more).")
    );
    assert_eq!(step_row(&s, two)["force"], 9, "the rest applied");
}

#[test]
fn a_new_material_with_a_value_left_out_says_where_values_come_from() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let two = two_steps(&s);
    exec(
        &s,
        "steps.set",
        serde_json::json!({ "id": 1, "material_id": VINYL }),
    );
    exec(
        &s,
        "steps.set",
        serde_json::json!({ "id": two, "material_id": VINYL }),
    );
    // Step 2 goes to copy paper, and its force is out of range.
    let mut e = two_step_job(two, (PAPER, "Copy paper"));
    e.steps[1].force = 99;
    let mut h = use_window(&dir, &s, vec![e]);
    pick_only(&mut h, "Two steps");
    detail_button(&mut h, jn::USE_HERE).click();
    h.run_plan();
    let toast = app(&h).ui.toasts.last().unwrap();
    let detail = toast.detail.clone().unwrap();
    assert!(
        detail.starts_with("Left out: force 99 on step Step 2"),
        "{detail}"
    );
    assert!(
        detail.ends_with(&format!(". {}", jn::NEW_MATERIAL_VALUES)),
        "{detail}"
    );
    // No new material: the sentence stays away.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let two = two_steps(&s);
    exec(
        &s,
        "steps.set",
        serde_json::json!({ "id": 1, "material_id": VINYL }),
    );
    exec(
        &s,
        "steps.set",
        serde_json::json!({ "id": two, "material_id": PAPER }),
    );
    let mut e = two_step_job(two, (PAPER, "Copy paper"));
    e.steps[1].force = 99;
    let mut h = use_window(&dir, &s, vec![e]);
    pick_only(&mut h, "Two steps");
    detail_button(&mut h, jn::USE_HERE).click();
    h.run_plan();
    let detail = app(&h).ui.toasts.last().unwrap().detail.clone().unwrap();
    assert!(!detail.contains(jn::NEW_MATERIAL_VALUES), "{detail}");
}

#[test]
fn use_on_the_open_design_is_dimmed_when_the_steps_differ() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let e = two_step_job(2, (PAPER, "Copy paper"));
    let mut h = use_window(&dir, &s, vec![e]);
    pick_only(&mut h, "Two steps");
    assert!(dimmed(&mut h, jn::USE_HERE));
    assert!(detail_card(
        &mut h,
        jn::USE_HERE,
        "This job had 2 steps and the open document has 1, so FlatCraft cannot tell which settings go where."
    ));
    // A second step makes it fit, without picking again.
    let two = exec(&s, "steps.add", serde_json::json!({}))["id"]
        .as_u64()
        .unwrap();
    let sq = common::import_square(&s);
    exec(
        &s,
        "object.move",
        serde_json::json!({ "ids": [sq], "x_mm": 120.0, "y_mm": 120.0 }),
    );
    exec(
        &s,
        "object.set_step",
        serde_json::json!({ "ids": [sq], "step": two }),
    );
    h.run_plan();
    assert!(!dimmed(&mut h, jn::USE_HERE));
}

// ---------------------------------------------------------------- use these settings

/// A project "Fox" with one square at speed 5, force 18, 1 pass, saved
/// and closed; an empty project is open.
fn saved_fox(dir: &tempfile::TempDir, s: &SharedSession) -> std::path::PathBuf {
    let path = dir.path().join("Fox.flatcraft");
    common::import_square(s);
    exec(s, "job.set_material", serde_json::json!({ "id": VINYL }));
    exec(
        s,
        "steps.apply",
        serde_json::json!({ "steps": [{ "id": 1, "speed": 5, "force": 18, "passes": 1 }] }),
    );
    exec(s, "project.save", serde_json::json!({ "path": path }));
    let id = s.lock().unwrap().doc().id();
    exec(s, "document.new", serde_json::json!({}));
    exec(s, "document.close", serde_json::json!({ "doc_id": id }));
    path
}

/// The job of Fox at speed 3, force 15.
fn fox_job(path: Option<&std::path::Path>) -> CutEntry {
    let mut e = filed("f", "Fox", path);
    e.material_id = VINYL.into();
    e.steps[0].material_id = VINYL.into();
    e.steps[0].speed = 3;
    e.steps[0].force = 15;
    e
}

/// Presses `name` in the details and waits until its file is open.
fn use_it(h: &mut AppHarness, name: &str) {
    detail_button(h, name).click();
    h.run_plan();
    common::wait_for_long(h);
    h.run_plan();
}

/// Speed and force of step 1 of the active document.
fn speed_force(s: &SharedSession) -> (Option<u8>, Option<u8>) {
    let s = s.lock().unwrap();
    let step = &s.doc().document.job.steps[0];
    (step.speed, step.force)
}

fn active_file(s: &SharedSession) -> Option<std::path::PathBuf> {
    s.lock().unwrap().doc().path.clone()
}

/// The last notice: its words, and the card of its Undo if it has one.
fn notice(h: &AppHarness) -> (String, Option<&'static str>) {
    use flatcraft::ui::toasts::ToastAction;
    let t = app(h).ui.toasts.last().expect("a notice");
    let undo = match &t.action {
        Some(ToastAction::Undo { card, .. }) => Some(*card),
        None => None,
        other => panic!("{other:?}"),
    };
    (t.text.clone(), undo)
}

const UNDO_CARD: Option<&str> = Some("Puts the settings back as they were before.");

#[test]
fn use_opens_the_file_and_puts_the_settings_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&path))]);
    pick_only(&mut h, "Fox");
    assert!(!dimmed(&mut h, jn::USE));
    assert!(detail_card(&mut h, jn::USE, jn::USE_CARD));
    use_it(&mut h, jn::USE);
    assert_eq!(active_file(&s).as_deref(), Some(&*path));
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert_eq!(speed_force(&s), (Some(3), Some(15)));
    assert_eq!(common::undo_len(&s), 1);
    assert_eq!(
        notice(&h),
        ("Settings from Fox put back.".to_string(), UNDO_CARD)
    );
    assert_eq!(app(&h).ui.toasts.last().unwrap().detail, None);
    // The app bar has an Undo of its own, above.
    let undos = h.query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO);
    let at = undos
        .map(|n| n.rect().center())
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap();
    common::click_at(&mut h, at);
    h.run_plan();
    assert_eq!(speed_force(&s), (Some(5), Some(18)));
    assert_eq!(common::undo_len(&s), 0);
    assert_eq!(notice(&h).1, None, "the button is gone");
}

/// A design on a roll keeps its start at the origin and its own distance:
/// the settings of a job are the material's, never the place of the cut.
#[test]
fn use_keeps_the_start_at_the_origin() {
    for (on, gap, first) in [
        (true, Some(20.0), 20.0),
        (true, None, 5.0),
        (false, None, 140.0),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        common::held::add_machine(&s, "jinka-xl-pro-1351", "Jinka", None);
        exec(
            &s,
            "job.set_plotter",
            serde_json::json!({ "id": "jinka-xl-pro-1351" }),
        );
        exec(&s, "job.set_media", serde_json::json!({ "id": "roll" }));
        exec(
            &s,
            "job.set_roll_width",
            serde_json::json!({ "width_mm": 200 }),
        );
        exec(
            &s,
            "job.set_start_at_origin",
            serde_json::json!({ "on": on, "distance_mm": gap }),
        );
        let path = saved_fox(&dir, &s);
        exec(&s, "project.open", serde_json::json!({ "path": path }));
        let square = s.lock().unwrap().doc().document.objects[0].id.0;
        exec(
            &s,
            "object.move",
            serde_json::json!({ "ids": [square], "x_mm": 50.0, "y_mm": 140.0 }),
        );
        let mut job = fox_job(Some(&path));
        job.steps[0].passes = 3;
        let mut h = use_window(&dir, &s, vec![job]);
        let start = |s: &SharedSession| {
            let g = s.lock().unwrap();
            let j = &g.doc().document.job;
            (j.start_at_origin, j.start_gap_mm, j.media_id.clone())
        };
        let before = start(&s);
        assert_eq!((before.0, before.1), (on, gap));
        pick_only(&mut h, "Fox");
        use_it(&mut h, jn::USE);
        assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
        assert_eq!(
            s.lock().unwrap().doc().document.job.steps[0].passes,
            Some(3)
        );
        assert_eq!(start(&s), before);
        // Prepare shows it there and the plan cuts it there.
        common::wait_for_workers(&mut h);
        let ctx = h.ctx.clone();
        let sn = flatcraft::ui::prepare::snapshot_with(app_mut(&mut h), &ctx, true);
        let (line, _) = flatcraft::ui::cut::start_line(&sn).expect("a start line");
        let plan = app(&h).ui.cut.job().expect("a plan");
        let cut = plan.plan.toolpaths.iter();
        let cut = cut.filter(|t| t.kind == flatcraft_path::ToolpathKind::Cut);
        let ys: Vec<f64> = cut.flat_map(|t| t.points.iter().map(|p| p.y)).collect();
        let (top, bottom) = ys
            .iter()
            .fold((f64::MAX, f64::MIN), |(a, b), y| (a.min(*y), b.max(*y)));
        if on {
            assert_eq!(line.p0.y, sn.roll.unwrap().length_mm);
            assert!((line.p0.y - bottom - first).abs() < 0.3, "{bottom}");
        } else {
            assert!((top - first).abs() < 0.3, "{top}");
        }
    }
}

#[test]
fn use_goes_to_the_tab_of_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    exec(&s, "project.open", serde_json::json!({ "path": path }));
    let (fox, square) = {
        let g = s.lock().unwrap();
        (g.doc().id(), g.doc().document.objects[0].id.0)
    };
    let moved = serde_json::json!({ "ids": [square], "x_mm": 77.0, "y_mm": 88.0 });
    exec(&s, "object.move", moved);
    let place = |s: &SharedSession| {
        let s = s.lock().unwrap();
        let i = s.doc_index(fox).unwrap();
        format!("{:?}", s.docs[i].document.objects[0].transform)
    };
    let there = place(&s);
    let undo = common::undo_len(&s);
    exec(&s, "document.new", serde_json::json!({}));
    let docs = s.lock().unwrap().docs.len();
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&path))]);
    pick_only(&mut h, "Fox");
    use_it(&mut h, jn::USE);
    assert_eq!(s.lock().unwrap().docs.len(), docs, "no second Fox");
    assert_eq!(s.lock().unwrap().doc().id(), fox);
    assert_eq!(place(&s), there, "the move is there");
    assert_eq!(common::undo_len(&s), undo + 1);
    assert_eq!(speed_force(&s), (Some(3), Some(15)));
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert_eq!(notice(&h).1, UNDO_CARD);
}

/// The last real change is another one, so an Undo would take that back.
#[test]
fn settings_that_are_there_already_offer_no_undo() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    exec(&s, "project.open", serde_json::json!({ "path": path }));
    let new = serde_json::json!({ "steps": [{ "id": 1, "speed": 3, "force": 15 }] });
    exec(&s, "steps.apply", new);
    let (undo, revision) = (common::undo_len(&s), s.lock().unwrap().doc().revision());
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&path))]);
    pick_only(&mut h, "Fox");
    use_it(&mut h, jn::USE);
    assert_eq!(
        notice(&h),
        (
            "The settings from Fox are on the design already.".to_string(),
            None
        )
    );
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert_eq!(common::undo_len(&s), undo);
    assert_eq!(s.lock().unwrap().doc().revision(), revision);
    assert_eq!(speed_force(&s), (Some(3), Some(15)));
}

/// A pen job on a blade step that has the rest already: the notice does
/// not say the settings are there and then name the ones that are not.
#[test]
fn a_notice_with_something_left_out_does_not_say_all_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    let mut e = fox_job(Some(&path));
    e.steps[0].tool = flatcraft_core::document::Tool::Pen;
    let mut h = use_window(&dir, &s, vec![e]);
    pick_only(&mut h, "Fox");
    use_it(&mut h, jn::USE);
    assert_eq!(
        notice(&h),
        ("Nothing changed on the design.".to_string(), None)
    );
    let detail = app(&h).ui.toasts.last().unwrap().detail.clone();
    let detail = detail.expect("what was left out");
    assert!(
        detail.starts_with("Left out: speed and force on step "),
        "{detail}"
    );
    assert_eq!(speed_force(&s), (Some(5), Some(18)));
    assert_eq!(common::undo_len(&s), 0);
}

#[test]
fn the_undo_goes_when_the_design_changes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&path))]);
    pick_only(&mut h, "Fox");
    use_it(&mut h, jn::USE);
    assert_eq!(notice(&h).1, UNDO_CARD);
    exec(&s, "steps.set", serde_json::json!({ "id": 1, "passes": 2 }));
    h.run_plan();
    assert_eq!(
        notice(&h),
        ("Settings from Fox put back.".to_string(), None)
    );
}

#[test]
fn use_without_a_file_points_to_the_open_design() {
    for (what, saved, why) in [
        ("never saved", false, jn::USE_NO_FILE),
        ("moved", true, jn::USE_GONE),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        common::import_square(&s);
        let gone = dir.path().join("moved/Fox.flatcraft");
        let job = fox_job(saved.then_some(gone.as_path()));
        let mut h = use_window(&dir, &s, vec![job]);
        pick_only(&mut h, "Fox");
        assert!(dimmed(&mut h, jn::USE), "{what}");
        assert!(detail_card(&mut h, jn::USE, why), "{what}");
        assert!(why.contains(jn::USE_HERE), "{why}");
        assert!(!dimmed(&mut h, jn::USE_HERE), "{what}");
        let undo = common::undo_len(&s);
        use_it(&mut h, jn::USE_HERE);
        assert_eq!(speed_force(&s), (Some(3), Some(15)), "{what}");
        assert_eq!(app(&h).ui.workspace, Workspace::Prepare, "{what}");
        assert_eq!(common::undo_len(&s), undo + 1, "{what}");
        let said = "Settings from Fox put back.".to_string();
        assert_eq!(notice(&h), (said, UNDO_CARD), "{what}");
    }
}

#[test]
fn use_on_the_open_design_says_which_and_when_not() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    let mut two = two_step_job(2, (PAPER, "Copy paper"));
    two.id = "two".into();
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&path)), two]);
    pick_only(&mut h, "Fox");
    // A new project.
    assert!(dimmed(&mut h, jn::USE_HERE));
    assert!(detail_card(&mut h, jn::USE_HERE, jn::USE_HERE_EMPTY));
    // Another design with one step.
    common::import_square(&s);
    let owl = dir.path().join("Owl.flatcraft");
    exec(&s, "project.save", serde_json::json!({ "path": owl }));
    h.run_plan();
    assert!(!dimmed(&mut h, jn::USE_HERE));
    assert!(detail_card(
        &mut h,
        jn::USE_HERE,
        "Puts this job's material and passes on Owl, step by step, as one change you can undo.\nSpeed and force go along where FlatCraft sent them. Use it to make another design the same way."
    ));
    // Fox itself.
    exec(&s, "project.open", serde_json::json!({ "path": path }));
    h.run_plan();
    assert!(dimmed(&mut h, jn::USE_HERE));
    assert!(detail_card(&mut h, jn::USE_HERE, jn::USE_HERE_OWN));
    assert!(!dimmed(&mut h, jn::USE));
    // The steps do not fit.
    pick_only(&mut h, "Two steps");
    assert!(dimmed(&mut h, jn::USE_HERE));
    assert!(detail_card(&mut h, jn::USE_HERE, TWO_AND_ONE));
}

const TWO_AND_ONE: &str = "This job had 2 steps and the open document has 1, so FlatCraft cannot tell which settings go where.";

/// The file is gone, but its design is open in a tab: the two buttons
/// never point at each other while both are dimmed.
#[test]
fn use_works_on_an_open_design_whose_file_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    exec(&s, "project.open", serde_json::json!({ "path": path }));
    std::fs::remove_file(&path).unwrap();
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&path))]);
    pick_only(&mut h, "Fox");
    assert!(dimmed(&mut h, jn::OPEN_FILE), "the file is gone");
    assert!(detail_card(&mut h, jn::USE_HERE, jn::USE_HERE_OWN));
    assert!(!dimmed(&mut h, jn::USE));
    use_it(&mut h, jn::USE);
    assert_eq!(speed_force(&s), (Some(3), Some(15)));
    assert_eq!(notice(&h).1, UNDO_CARD);
}

#[test]
fn settings_that_do_not_fit_leave_the_design_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    let mut e = two_step_job(2, (PAPER, "Copy paper"));
    e.document = "Fox".into();
    e.path = Some(path.clone());
    let mut h = use_window(&dir, &s, vec![e]);
    pick_only(&mut h, "Fox");
    use_it(&mut h, jn::USE);
    assert_eq!(active_file(&s).as_deref(), Some(&*path));
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    let t = app(&h).ui.toasts.last().unwrap();
    assert_eq!(t.text, TWO_AND_ONE);
    assert_eq!(t.kind, flatcraft::ui::toasts::ToastKind::Warning);
    assert_eq!(common::undo_len(&s), 0);
    assert_eq!(speed_force(&s), (Some(5), Some(18)));
}

#[test]
fn a_file_that_vanishes_after_the_look_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let gone = dir.path().join("Fox.flatcraft");
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&gone))]);
    let w = std::mem::take(&mut app_mut(&mut h).ui.journal);
    app_mut(&mut h).ui.journal = w.with_file_check(Arc::new(|_| true));
    pick_only(&mut h, "Fox");
    assert!(!dimmed(&mut h, jn::USE));
    use_it(&mut h, jn::USE);
    let t = app(&h).ui.toasts.last().unwrap();
    assert_eq!(t.text, jb::again::FILE_GONE);
    assert_eq!(app(&h).ui.workspace, Workspace::Journal);
}

/// Another tab becomes active while the button is held down: nothing
/// lands on a design the card did not name when the press began.
#[test]
fn use_on_the_open_design_never_lands_on_another_one() {
    for switch in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        common::import_square(&s);
        let first = s.lock().unwrap().doc().id();
        exec(&s, "document.new", serde_json::json!({}));
        common::import_square(&s);
        let mut h = use_window(&dir, &s, vec![fox_job(None)]);
        pick_only(&mut h, "Fox");
        let at = detail_button(&mut h, jn::USE_HERE).rect().center();
        h.drag_at(at);
        h.step();
        if switch {
            exec(
                &s,
                "document.switch",
                serde_json::json!({ "doc_id": first }),
            );
            h.step();
        }
        h.drop_at(at);
        h.step();
        h.run_plan();
        // Without the switch the same press and release count.
        let undos: Vec<usize> = {
            let s = s.lock().unwrap();
            s.docs.iter().map(|d| d.undo.undo_len()).collect()
        };
        assert_eq!(undos, if switch { [1, 1] } else { [1, 2] });
        assert_eq!(app(&h).ui.workspace == Workspace::Journal, switch);
    }
}

/// The project may be on a drive that does not answer: the window draws
/// on, only what needs the file waits, and another job's file answers.
#[test]
fn a_drive_that_hangs_never_holds_the_journal() {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let near = saved_fox(&dir, &s);
    common::import_square(&s);
    let far = std::path::PathBuf::from("/Volumes/Away/Bat.flatcraft");
    let mut bat = fox_job(Some(&far));
    bat.id = "b".into();
    bat.document = "Bat".into();
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&near)), bat]);
    let (answer, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let (asked, late) = (
        Arc::new(AtomicUsize::new(0)),
        Arc::new(AtomicBool::new(false)),
    );
    let (n, ran_out) = (asked.clone(), late.clone());
    let slow = far.clone();
    let w = std::mem::take(&mut app_mut(&mut h).ui.journal);
    app_mut(&mut h).ui.journal = w.with_file_check(Arc::new(move |file| {
        if file == slow {
            n.fetch_add(1, Ordering::SeqCst);
            // On the window's own thread this runs out.
            let late = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
            ran_out.store(late.is_err(), Ordering::SeqCst);
        }
        true
    }));
    // Frames without waiting for the disk.
    let pick = |h: &mut AppHarness, doc: &str| {
        let rect = app(h).ui.journal.rect.expect("the journal is drawn");
        h.query_all_by_label(doc)
            .find(|n| rect.contains(n.rect().center()) && n.accesskit_node().role() == Role::Label)
            .expect("the row")
            .click();
        for _ in 0..4 {
            h.step();
        }
    };
    let off =
        |h: &AppHarness, name: &str| node(h, Role::Button, name).accesskit_node().is_disabled();
    pick(&mut h, "Bat");
    assert!(app(&h).ui.journal.looks_for_files());
    for name in [jn::USE, jn::SHOW_FILE, jn::OPEN_FILE] {
        assert!(off(&h, name), "{name}");
        node(&h, Role::Button, name).hover();
        for _ in 0..4 {
            h.step();
        }
        let says = h.query_all_by_label_contains(jb::again::FILE_LOOKING);
        assert!(says.count() > 0, "{name}");
    }
    assert!(!off(&h, jn::USE_HERE), "a way on");
    // Another drive answers.
    h.hover_at(egui::pos2(1.0, 1.0));
    pick(&mut h, "Fox");
    step_until(&mut h, "the near file", |h| !off(h, jn::USE));
    // Back on it, also after another workspace: not asked twice.
    pick(&mut h, "Bat");
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.step();
    enter(&mut h);
    h.step();
    assert!(off(&h, jn::USE));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    assert!(!late.load(Ordering::SeqCst), "the window waited");
    answer.send(()).unwrap();
    step_until(&mut h, "the far file", |h| !off(h, jn::USE));
}

/// The long commands run with `after` right behind each, before the
/// window takes the reply. Each waits for one word of the sender.
fn hold_opens(
    h: &mut AppHarness,
    after: impl Fn(&SharedSession) + Send + Sync + 'static,
) -> mpsc::Sender<()> {
    use flatcraft::ui::long;
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    app_mut(h).long.set_runner(move |s, work| {
        wait.lock().unwrap().recv().ok();
        let done = long::run(s, work);
        after(s);
        done
    });
    go
}

/// How many tabs show the file `path`, by any of its names.
fn tabs_of(s: &SharedSession, path: &std::path::Path) -> usize {
    let real = std::fs::canonicalize(path).unwrap();
    let s = s.lock().unwrap();
    let of = |d: &&flatcraft_engine::session::DocState| {
        let p = d
            .path
            .as_deref()
            .and_then(|p| std::fs::canonicalize(p).ok());
        p.as_ref() == Some(&real)
    };
    s.docs.iter().filter(of).count()
}

/// The place of a tab says nothing about its design once another one is
/// closed: both buttons that open a file.
#[test]
fn settings_never_land_on_a_tab_an_agent_made_meanwhile() {
    use flatcraft::ui::recipes;
    for button in [jn::USE, recipes::MAKE_AGAIN] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let path = saved_fox(&dir, &s);
        common::import_square(&s);
        let first = s.lock().unwrap().doc().id();
        let mut e = fox_job(Some(&path));
        // Make it again is the button of a recipe.
        let name = if button == jn::USE {
            "Fox"
        } else {
            "Fox stickers"
        };
        e.recipe = (button != jn::USE).then(|| name.into());
        e.again_of = Some("gone".into());
        let mut h = use_window(&dir, &s, vec![e]);
        let go = hold_opens(&mut h, move |s| {
            let close = serde_json::json!({ "doc_id": first, "discard_changes": true });
            exec(s, "document.close", close);
            exec(s, "document.new", serde_json::json!({}));
            common::import_square(s);
        });
        pick_only(&mut h, name);
        detail_button(&mut h, button).click();
        go.send(()).unwrap();
        step_until(&mut h, "it opened", |h| !app(h).long.busy());
        h.run_plan();
        let got: Vec<_> = {
            let s = s.lock().unwrap();
            let of = |d: &flatcraft_engine::session::DocState| {
                let step = &d.document.job.steps[0];
                (d.path.is_some(), step.speed, step.force)
            };
            s.docs.iter().map(of).collect()
        };
        let fox = (true, Some(5), Some(18));
        assert_eq!(got, [fox, (false, None, None)], "{button}");
        let said = "Another document became active, so nothing was changed.";
        assert_eq!(notice(&h), (said.to_string(), None), "{button}");
        // The steps are not the reason, so there is no word about them.
        assert_eq!(app(&h).ui.toasts.last().unwrap().detail, None);
    }
}

/// A slow open and an impatient person: the same button twice, then
/// another job of the same file.
#[test]
fn a_file_asked_for_twice_opens_one_tab() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    common::import_square(&s);
    let mut other = fox_job(Some(&path));
    other.id = "g".into();
    other.document = "Fox again".into();
    other.steps[0].force = 9;
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&path)), other]);
    let go = hold_opens(&mut h, |_| {});
    pick_only_now(&mut h, "Fox");
    for _ in 0..2 {
        node(&h, Role::Button, jn::USE).click();
        for _ in 0..3 {
            h.step();
        }
    }
    assert_eq!(app(&h).long.queued(), 1, "the second click changes nothing");
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    pick_only_now(&mut h, "Fox again");
    node(&h, Role::Button, jn::USE).click();
    for _ in 0..3 {
        h.step();
    }
    for _ in 0..3 {
        go.send(()).unwrap();
    }
    step_until(&mut h, "they opened", |h| !app(h).long.busy());
    h.run_plan();
    assert_eq!(tabs_of(&s, &path), 1);
    assert_eq!(
        speed_force(&s),
        (Some(3), Some(9)),
        "the last one asked for"
    );
    assert_eq!(common::undo_len(&s), 2);
}

/// Two jobs of Fox and a slow open: the settings of the last click end on
/// the design, also when that job was asked for before the other one. The
/// same click twice in a row counts once.
#[test]
fn the_last_click_counts() {
    use flatcraft::ui::recipes;
    for button in [jn::USE, recipes::MAKE_AGAIN] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let path = saved_fox(&dir, &s);
        common::import_square(&s);
        let mut a = fox_job(Some(&path));
        // Make it again is the button of a recipe.
        let recipe = |name: &str| (button != jn::USE).then(|| name.to_string());
        a.document = "Job a".into();
        a.recipe = recipe("Job a");
        let mut b = a.clone();
        b.id = "g".into();
        b.document = "Job b".into();
        b.recipe = recipe("Job b");
        b.steps[0].force = 9;
        let mut h = use_window(&dir, &s, vec![a, b]);
        let go = hold_opens(&mut h, |_| {});
        let ask = |h: &mut AppHarness, job: &str| {
            app_mut(h).ui.workspace = Workspace::Journal;
            pick_only_now(h, job);
            node(h, Role::Button, button).click();
            for _ in 0..3 {
                h.step();
            }
            app(h).long.queued()
        };
        let clicks = ["Job a", "Job b", "Job b", "Job a", "Job a"];
        let queued = clicks.map(|job| ask(&mut h, job));
        assert_eq!(queued, [1, 2, 2, 3, 3], "{button}");
        for _ in 0..3 {
            go.send(()).unwrap();
        }
        step_until(&mut h, "they opened", |h| !app(h).long.busy());
        h.run_plan();
        assert_eq!(speed_force(&s), (Some(3), Some(15)), "{button}");
        assert_eq!(tabs_of(&s, &path), 1, "{button}");
        assert_eq!(common::undo_len(&s), 3, "{button}: a, b, a");
    }
}

/// The file is open by now, but another job of it still waits: a click
/// goes behind that one, or its settings would land last.
#[test]
fn a_click_waits_behind_the_others_of_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    exec(&s, "project.open", serde_json::json!({ "path": path }));
    let mut b = fox_job(Some(&path));
    b.id = "g".into();
    b.steps[0].force = 9;
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&path)), b.clone()]);
    let go = hold_opens(&mut h, |_| {});
    // The one of job b waits as it does after a slow open.
    let waits = flatcraft::ui::long::LongJob {
        work: flatcraft::ui::long::Work::Design {
            path: path.clone(),
            landed: flatcraft::ui::long::Landing::default(),
        },
        then: flatcraft::ui::long::Then::MakeAgain {
            path: path.clone(),
            entry: Box::new(b),
            after: flatcraft::ui::recipes::PutBack::settings("Fox"),
        },
    };
    app_mut(&mut h).long.push(waits);
    h.step();
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    let ctx = h.ctx.clone();
    let a = Box::new(fox_job(Some(&path)));
    app_mut(&mut h).apply(&ctx, vec![Action::MakeAgain(a)]);
    for _ in 0..2 {
        go.send(()).unwrap();
    }
    step_until(&mut h, "both are done", |h| !app(h).long.busy());
    h.run_plan();
    assert_eq!(speed_force(&s), (Some(3), Some(15)), "the last click was a");
    assert_eq!(tabs_of(&s, &path), 1);
}

/// [`pick_only`] without waiting for the workers.
fn pick_only_now(h: &mut AppHarness, doc: &str) {
    let rect = app(h).ui.journal.rect.expect("the journal is drawn");
    h.query_all_by_label(doc)
        .find(|n| rect.contains(n.rect().center()) && n.accesskit_node().role() == Role::Label)
        .expect("the row")
        .click();
    h.step();
    step_until(h, "its file", |h| {
        [jn::USE, flatcraft::ui::recipes::MAKE_AGAIN]
            .iter()
            .flat_map(|name| h.query_all_by_role_and_label(Role::Button, name))
            .any(|n| !n.accesskit_node().is_disabled())
    });
    h.step();
}

#[test]
fn use_takes_the_front_one_of_two_tabs_of_the_file() {
    for front in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let path = saved_fox(&dir, &s);
        let open_fox = || {
            exec(&s, "project.open", serde_json::json!({ "path": path }));
            common::import_square(&s);
            s.lock().unwrap().doc().id()
        };
        let older = open_fox();
        let newer = open_fox();
        if !front {
            exec(&s, "document.new", serde_json::json!({}));
        }
        let mut h = use_window(&dir, &s, vec![fox_job(Some(&path))]);
        pick_only(&mut h, "Fox");
        if front {
            assert!(detail_card(&mut h, jn::USE_HERE, jn::USE_HERE_OWN));
        }
        use_it(&mut h, jn::USE);
        let active = s.lock().unwrap().doc().id();
        assert_eq!(active, if front { newer } else { older }, "front {front}");
        assert_eq!(speed_force(&s), (Some(3), Some(15)));
    }
}

#[cfg(unix)]
#[test]
fn a_file_open_under_another_name_is_not_opened_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    let link = dir.path().join("Link.flatcraft");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    exec(&s, "project.open", serde_json::json!({ "path": path }));
    common::import_square(&s);
    let fox = s.lock().unwrap().doc().id();
    exec(&s, "document.new", serde_json::json!({}));
    common::import_square(&s);
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&link))]);
    pick_only(&mut h, "Fox");
    use_it(&mut h, jn::USE);
    assert_eq!(tabs_of(&s, &path), 1);
    assert_eq!(s.lock().unwrap().doc().id(), fox);
    assert_eq!(speed_force(&s), (Some(3), Some(15)));
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert_eq!(notice(&h).1, UNDO_CARD);
}

/// The person puts the file back while its job stays picked.
#[test]
fn a_file_that_comes_back_is_seen() {
    for by in ["the focus", "a click on the row"] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let path = saved_fox(&dir, &s);
        let away = dir.path().join("away");
        std::fs::rename(&path, &away).unwrap();
        let mut h = use_window(&dir, &s, vec![fox_job(Some(&path))]);
        pick_only(&mut h, "Fox");
        assert!(dimmed(&mut h, jn::USE));
        std::fs::rename(&away, &path).unwrap();
        if by == "the focus" {
            h.event(egui::Event::WindowFocused(true));
            h.run_plan();
            h.run_plan();
        } else {
            pick_only(&mut h, "Fox");
            h.run_plan();
        }
        assert!(!dimmed(&mut h, jn::USE), "{by}");
    }
}

#[test]
fn make_it_again_works_on_an_open_design_whose_file_is_gone() {
    use flatcraft::ui::recipes;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    exec(&s, "project.open", serde_json::json!({ "path": path }));
    std::fs::remove_file(&path).unwrap();
    let mut e = fox_job(Some(&path));
    e.recipe = Some("Fox stickers".into());
    let mut h = use_window(&dir, &s, vec![e]);
    pick_only(&mut h, "Fox stickers");
    assert!(!dimmed(&mut h, recipes::MAKE_AGAIN));
    use_it(&mut h, recipes::MAKE_AGAIN);
    assert_eq!(speed_force(&s), (Some(3), Some(15)));
}

/// Down held over many jobs on a dead drive: a few threads wait, not one
/// for each job.
#[test]
fn a_dead_drive_holds_only_a_few_threads() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let jobs = (0..40).map(|i| {
        let mut e = fox_job(Some(std::path::Path::new(&format!(
            "/Volumes/Away/{i}.flatcraft"
        ))));
        e.id = format!("e{i:02}");
        e
    });
    let mut h = use_window(&dir, &s, jobs.collect());
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let asked = Arc::new(AtomicUsize::new(0));
    let n = asked.clone();
    let w = std::mem::take(&mut app_mut(&mut h).ui.journal);
    app_mut(&mut h).ui.journal = w.with_file_check(Arc::new(move |_| {
        n.fetch_add(1, Ordering::SeqCst);
        // Until the sender goes.
        wait.lock().unwrap().recv().is_err()
    }));
    for _ in 0..40 {
        h.key_press(egui::Key::ArrowDown);
        h.step();
    }
    assert!(app(&h).ui.journal.looks_for_files());
    drop(go);
    let live = |h: &AppHarness| {
        !node(h, Role::Button, jn::USE)
            .accesskit_node()
            .is_disabled()
    };
    step_until(&mut h, "the last one is asked for in the end", live);
    let asked = asked.load(Ordering::SeqCst);
    assert!(asked <= 10, "{asked} looks");
}

#[test]
fn make_it_again_still_lands_in_layout() {
    use flatcraft::ui::recipes;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = saved_fox(&dir, &s);
    let mut e = fox_job(Some(&path));
    e.recipe = Some("Fox stickers".into());
    let mut h = use_window(&dir, &s, vec![e]);
    pick_only(&mut h, "Fox stickers");
    use_it(&mut h, recipes::MAKE_AGAIN);
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    assert_eq!(speed_force(&s), (Some(3), Some(15)));
    assert_eq!(notice(&h), (recipes::made_again("Fox stickers"), None));
}

#[test]
fn the_detail_buttons_take_tab() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Fox.flatcraft");
    std::fs::write(&path, b"zip").unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let mut h = use_window(&dir, &s, vec![filed("f", "Fox", Some(&path))]);
    pick_only(&mut h, "Fox");
    h.hover_at(egui::pos2(1.0, 1.0));
    node(&h, Role::TextInput, jn::SEARCH_NAME).click();
    h.run_plan();
    let names = [
        jn::SHOW_FILE,
        jn::OPEN_FILE,
        jn::USE,
        jn::USE_HERE,
        jb::RATE,
    ];
    let mut seen = std::collections::HashSet::new();
    for _ in 0..40 {
        let rect = app(&h).ui.journal.detail.unwrap();
        for n in names {
            // The detail scrolls: a focused button scrolls into view.
            if h.query_all_by_role_and_label(Role::Button, n)
                .any(|x| rect.contains(x.rect().center()) && x.accesskit_node().is_focused())
            {
                seen.insert(n);
            }
        }
        h.key_press(egui::Key::Tab);
        h.run_plan();
    }
    for name in names {
        assert!(seen.contains(name), "{name}: {seen:?}");
    }
}

#[test]
fn a_new_blade_on_an_archived_ladder_marks_its_machine() {
    use flatcraft_materials::record::CutResult;
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir);
    let machine = s.lock().unwrap().machines.list[0].id.clone();
    let mut e = bladed(entry("lad", "Ladder", "2026-12-10T10:00:00Z"));
    e.machine_id = Some(machine.clone());
    let ladder = flatcraft_core::test_pattern::Ladder {
        start_force: 6,
        step: 2,
        count: 2,
    };
    let first = e.steps[0].clone();
    e.steps = ladder
        .forces()
        .into_iter()
        .map(|f| {
            let mut st = first.clone();
            st.force = f;
            st.ladder = Some(ladder);
            st
        })
        .collect();
    archive(&dir, 2025, std::slice::from_ref(&e));
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::RecordOutcome {
            entry: e.id.clone(),
            blocks: Vec::new(),
            ladders: vec![(0, vec![(6, Some(CutResult::Worked)), (8, None)])],
            note: String::new(),
            new_blade: true,
            loaded: Some(Box::new(e.clone())),
        }],
    );
    assert!(
        !app(&h).ui.toasts.iter().any(|t| t.text.contains("not")),
        "{:?}",
        app(&h).ui.toasts
    );
    let marked = flatcraft_engine::machines::Machines::load(dir.path())
        .get(&machine)
        .and_then(|m| m.new_blade_at.clone());
    assert!(marked.is_some(), "the archived job's machine got its mark");
}

// ---------------------------------------------------------------- recipes and notes (Part 10 Task 9)

#[test]
fn the_recipe_and_note_texts_are_as_written() {
    use flatcraft_engine::cutlog::{JournalNote, NoteBy};
    let texts = [
        (jn::RECIPES, "Recipes"),
        (
            jn::RECIPES_CARD,
            "Shows only your recipes: the jobs you kept to make again. Recipes always sit at the top of the list.",
        ),
        (jn::RECIPE, "Recipe"),
        (jn::RECIPE_NAME, "Recipe name"),
        (
            jn::RECIPE_NAME_CARD,
            "The name the recipe shows in the journal and on Home. It starts as the document's name.",
        ),
        (jn::KEEP, "Keep as a recipe"),
        (
            jn::KEEP_CARD,
            "Pins this job as a recipe, so it sits at the top of the journal and on Home under Make it again.\nOne click there opens the file and puts these settings back.",
        ),
        (jn::RENAME, "Rename"),
        (jn::RENAME_CARD, "Gives the recipe the name in the field."),
        (jn::SAME_NAME_WHY, "Type a new name first."),
        (jn::UNPIN, "Stop keeping it"),
        (
            jn::UNPIN_CARD,
            "Takes the pin off. The job stays in the journal, only the recipe goes.",
        ),
        (jn::NO_NAME_WHY, "Type a name first."),
        (jn::NOTES, "Notes"),
        (
            jn::NOTES_CARD,
            "Your notes on this job, and the ones an agent added when you told it something. Newest last.",
        ),
        (jn::REMOVE_NOTE, "Remove"),
        (
            jn::REMOVE_NOTE_CARD,
            "Removes this note. Agents can never remove one.",
        ),
        (jn::NEW_NOTE, "New note"),
        (
            jn::NEW_NOTE_CARD,
            "A few words to keep with this job: the roll, the room, what to change next time.",
        ),
        (jn::ADD_NOTE, "Add a note"),
        (
            jn::ADD_NOTE_CARD,
            "Keeps your words with this job in the journal. Agents can add notes too, when you tell them.",
        ),
        (jn::NO_WORDS_WHY, "Write a few words first."),
    ];
    for (text, want) in texts {
        assert_eq!(text, want);
        assert!(!text.contains('\u{2014}'), "{text}");
    }
    assert_eq!(jn::recipe_of("Fox"), "Recipe of Fox");
    assert_eq!(jn::remove_note_name(2), "Remove note 2");
    let utc = jiff::tz::TimeZone::UTC;
    let note = |by| JournalNote {
        note: "n-1".into(),
        at: "2026-12-18T13:05:00Z".into(),
        by,
        text: "the vinyl lifted".into(),
    };
    assert_eq!(
        jn::note_line_in(&note(NoteBy::You), &utc),
        "Fri 18 Dec 2026, 13:05 (you): the vinyl lifted"
    );
    assert_eq!(
        jn::note_line_in(&note(NoteBy::Agent), &utc),
        "Fri 18 Dec 2026, 13:05 (agent): the vinyl lifted"
    );
    assert_eq!(
        jn::note_line(&note(NoteBy::You)),
        jn::note_line_in(&note(NoteBy::You), &jiff::tz::TimeZone::system())
    );
}

/// Two jobs in the real cut log: Fox (older) and Owl (newer). The
/// journal is open on them.
fn fox_and_owl(dir: &tempfile::TempDir) -> (SharedSession, AppHarness) {
    log(dir, &filed("f", "Fox", None));
    let mut owl = filed("o", "Owl", None);
    owl.date = "2026-12-12T10:00:00Z".into();
    log(dir, &owl);
    let (s, mut h) = window(dir);
    open(&mut h);
    assert_eq!(rows(&h), ["o", "f"]);
    (s, h)
}

/// The detail field `name`'s text.
fn detail_field(h: &mut AppHarness, name: &str) -> String {
    reveal(h, Role::TextInput, name);
    node(h, Role::TextInput, name)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Steps frames until the journal's loaded copy of `id` passes `done`.
fn until_loaded(h: &mut AppHarness, id: &str, what: &str, done: impl Fn(&CutEntry) -> bool) {
    let id = id.to_string();
    step_until(h, what, |h| {
        app(h).ui.journal.loaded(&id).is_some_and(&done)
    });
    h.run_plan();
}

#[test]
fn keep_as_a_recipe_pins_the_job_with_its_name() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = fox_and_owl(&dir);
    pick_only(&mut h, "Fox");
    assert_eq!(detail_field(&mut h, jn::RECIPE_NAME), "Fox");
    assert!(!dimmed(&mut h, jn::KEEP));
    assert!(detail_button_missing(&h, jn::RENAME));
    assert!(detail_button_missing(&h, jn::UNPIN));
    detail_button(&mut h, jn::KEEP).click();
    h.run_plan();
    until_loaded(&mut h, "f", "the pin is read again", |e| {
        e.recipe.as_deref() == Some("Fox")
    });
    assert_eq!(
        cutlog::read_all(dir.path())
            .get("f")
            .and_then(|e| e.recipe.clone()),
        Some("Fox".into())
    );
    assert_eq!(rows(&h), ["f", "o"], "the recipe sits at the top");
    // Named like its design, it is said once.
    let row = app(&h).ui.journal.rect.unwrap();
    let says = |n: egui_kittest::Node<'_>| row.contains(n.rect().center());
    assert!(
        h.query_all_by_label(jn::RECIPE).any(says),
        "the row says so"
    );
    // Now it can be renamed or unpinned, not kept again.
    assert!(detail_button_missing(&h, jn::KEEP));
    detail_button(&mut h, jn::RENAME);
    detail_button(&mut h, jn::UNPIN);
}

#[test]
fn a_recipe_row_shows_its_name_over_the_document() {
    let dir = tempfile::tempdir().unwrap();
    let mut fox = filed("f", "Fox", None);
    fox.recipe = Some("Fox stickers".into());
    let mut jobs = jobs();
    jobs.push(fox);
    let (_s, h, _log) = journal_of(&dir, jobs, vec![]);
    assert_eq!(rows(&h)[0], "f");
    let name = node(&h, Role::Label, "Fox stickers").rect();
    let caption = node(&h, Role::Label, &jn::recipe_of("Fox")).rect();
    assert!(name.bottom() <= caption.top() + 0.5, "{name:?} {caption:?}");
    // Both lines sit inside the row, and the rows stay one height apart.
    let row = h.query_all_by_role(Role::Row).next().expect("a row").rect();
    assert!(row.contains_rect(name.union(caption)), "{row:?}");
    let tops: Vec<f32> = h
        .query_all_by_role(Role::Row)
        .map(|n| n.rect().top())
        .collect();
    for w in tops.windows(2) {
        assert!((w[1] - w[0] - jb::ROW_H).abs() < 0.01, "{tops:?}");
    }
}

/// Whether the detail has no button `name`, also out of view.
fn detail_button_missing(h: &AppHarness, name: &str) -> bool {
    let rect = app(h).ui.journal.detail.expect("the detail is drawn");
    !h.query_all_by_role_and_label(Role::Button, name)
        .any(|n| rect.x_range().contains(n.rect().center().x))
}

#[test]
fn rename_and_stop_keeping_a_recipe() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = fox_and_owl(&dir);
    pick_only(&mut h, "Fox");
    detail_button(&mut h, jn::KEEP).click();
    h.run_plan();
    until_loaded(&mut h, "f", "pinned", |e| e.recipe.is_some());
    // The same name: nothing to rename.
    assert!(dimmed(&mut h, jn::RENAME));
    assert!(detail_card(&mut h, jn::RENAME, jn::SAME_NAME_WHY));
    retype(&mut h, jn::RECIPE_NAME, "Fox again");
    assert!(!dimmed(&mut h, jn::RENAME));
    detail_button(&mut h, jn::RENAME).click();
    h.run_plan();
    until_loaded(&mut h, "f", "renamed", |e| {
        e.recipe.as_deref() == Some("Fox again")
    });
    assert!(in_journal(&h, "Fox again"), "the row shows the new name");
    assert_eq!(detail_field(&mut h, jn::RECIPE_NAME), "Fox again");
    detail_button(&mut h, jn::UNPIN).click();
    h.run_plan();
    until_loaded(&mut h, "f", "unpinned", |e| e.recipe.is_none());
    assert_eq!(
        cutlog::read_all(dir.path())
            .get("f")
            .and_then(|e| e.recipe.clone()),
        None
    );
    assert_eq!(rows(&h), ["o", "f"], "back in its place");
    detail_button(&mut h, jn::KEEP);
    assert!(app(&h).ui.toasts.iter().all(|t| !t.text.contains("not")));
}

#[test]
fn keep_is_dimmed_without_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = fox_and_owl(&dir);
    pick_only(&mut h, "Fox");
    for empty in ["", "   "] {
        retype(&mut h, jn::RECIPE_NAME, empty);
        assert!(dimmed(&mut h, jn::KEEP), "{empty:?}");
        assert!(detail_card(&mut h, jn::KEEP, jn::NO_NAME_WHY), "{empty:?}");
        detail_button(&mut h, jn::KEEP).click();
        h.run_plan();
    }
    assert!(app(&h).ui.journal.loaded("f").unwrap().recipe.is_none());
    // Pinned, an empty field dims Rename the same way.
    retype(&mut h, jn::RECIPE_NAME, "Fox");
    detail_button(&mut h, jn::KEEP).click();
    h.run_plan();
    until_loaded(&mut h, "f", "pinned", |e| e.recipe.is_some());
    retype(&mut h, jn::RECIPE_NAME, "");
    assert!(dimmed(&mut h, jn::RENAME));
    assert!(detail_card(&mut h, jn::RENAME, jn::NO_NAME_WHY));
    assert!(!dimmed(&mut h, jn::UNPIN), "unpinning needs no name");
}

#[test]
fn the_name_field_starts_from_the_pick() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = fox_and_owl(&dir);
    pick_only(&mut h, "Fox");
    retype(&mut h, jn::RECIPE_NAME, "Half typed");
    retype(&mut h, jn::NEW_NOTE, "half a note");
    pick_only(&mut h, "Owl");
    assert_eq!(detail_field(&mut h, jn::RECIPE_NAME), "Owl");
    assert_eq!(detail_field(&mut h, jn::NEW_NOTE), "");
    pick_only(&mut h, "Fox");
    assert_eq!(detail_field(&mut h, jn::RECIPE_NAME), "Fox");
}

#[test]
fn the_recipes_toggle_shows_only_recipes() {
    let dir = tempfile::tempdir().unwrap();
    let mut jobs = jobs();
    jobs[2].recipe = Some("Owl cards".into());
    jobs[0].recipe = Some("Fox stickers".into());
    let (_s, mut h, _log) = journal_of(&dir, jobs, vec![]);
    assert_eq!(rows(&h).len(), 5);
    assert_eq!(&rows(&h)[..2], ["fox", "owl"], "recipes first");
    press(&mut h, jn::RECIPES);
    assert_eq!(rows(&h), ["fox", "owl"]);
    assert_eq!(
        node(&h, Role::Button, jn::RECIPES)
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::True),
        "the toggle shows it is on"
    );
    // The search still narrows them, also by a word only the recipe
    // name holds.
    retype(&mut h, jn::SEARCH_NAME, "owl");
    assert_eq!(rows(&h), ["owl"]);
    retype(&mut h, jn::SEARCH_NAME, "stickers");
    assert_eq!(rows(&h), ["fox"]);
    retype(&mut h, jn::SEARCH_NAME, "");
    press(&mut h, jn::RECIPES);
    assert_eq!(rows(&h).len(), 5);
    assert_eq!(
        node(&h, Role::Button, jn::RECIPES)
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::False),
        "the toggle shows it is off"
    );
    // Right under the search field, before the filters.
    let search = node(&h, Role::TextInput, jn::SEARCH_NAME).rect();
    let toggle = node(&h, Role::Button, jn::RECIPES).rect();
    let when = node(&h, Role::ComboBox, jn::FILTER_WHEN).rect();
    assert!(search.bottom() <= toggle.top() && toggle.right() <= when.left());
}

/// The detail's labels that contain `text`.
fn detail_lines(h: &AppHarness, text: &str) -> Vec<String> {
    let text = &flatcraft::ui::groups::full(text);
    let Some(rect) = app(h).ui.journal.detail else {
        return Vec::new();
    };
    h.query_all_by_label_contains(text)
        .filter(|n| n.accesskit_node().role() == Role::Label && rect.contains(n.rect().center()))
        // A label keeps its text in its value.
        .filter_map(|n| n.accesskit_node().value())
        .collect()
}

#[test]
fn add_a_note_and_remove_it() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = fox_and_owl(&dir);
    pick_only(&mut h, "Fox");
    retype(&mut h, jn::NEW_NOTE, "the vinyl lifted");
    detail_button(&mut h, jn::ADD_NOTE).click();
    h.run_plan();
    until_loaded(&mut h, "f", "the note is read again", |e| {
        e.notes.len() == 1
    });
    reveal(&mut h, Role::Button, &jn::remove_note_name(1));
    let lines = detail_lines(&h, "the vinyl lifted");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].ends_with("(you): the vinyl lifted"), "{lines:?}");
    let at = &app(&h).ui.journal.loaded("f").unwrap().notes[0].at;
    assert_eq!(
        lines[0],
        jn::note_line_in(
            &app(&h).ui.journal.loaded("f").unwrap().notes[0],
            &jiff::tz::TimeZone::system()
        ),
        "{at}"
    );
    assert_eq!(detail_field(&mut h, jn::NEW_NOTE), "", "the field empties");
    assert_eq!(
        cutlog::read_all(dir.path()).get("f").unwrap().notes[0].by,
        cutlog::NoteBy::You
    );
    detail_button(&mut h, &jn::remove_note_name(1)).click();
    h.run_plan();
    until_loaded(&mut h, "f", "the note is gone", |e| e.notes.is_empty());
    assert!(detail_lines(&h, "the vinyl lifted").is_empty());
    assert!(
        cutlog::read_all(dir.path())
            .get("f")
            .unwrap()
            .notes
            .is_empty()
    );
}

#[test]
fn an_agents_note_shows_and_the_person_can_remove_it() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = fox_and_owl(&dir);
    s.lock()
        .unwrap()
        .execute(
            "journal.note",
            serde_json::json!({ "entry_id": "f", "text": "the roll was curly" }),
            flatcraft_engine::session::Origin::Agent,
        )
        .unwrap();
    pick_only(&mut h, "Fox");
    until_loaded(&mut h, "f", "the agent's note is read", |e| {
        e.notes.len() == 1
    });
    reveal(&mut h, Role::Button, &jn::remove_note_name(1));
    // The trash stands at the note's top: bring the whole note in view.
    reveal_note(&mut h, "the roll was curly");
    let lines = detail_lines(&h, "the roll was curly");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].ends_with("(agent): the roll was curly"),
        "{lines:?}"
    );
    assert!(detail_card(
        &mut h,
        &jn::remove_note_name(1),
        jn::REMOVE_NOTE_CARD
    ));
    detail_button(&mut h, &jn::remove_note_name(1)).click();
    h.run_plan();
    until_loaded(&mut h, "f", "the note is gone", |e| e.notes.is_empty());
}

#[test]
fn add_a_note_is_dimmed_while_the_field_is_empty() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = fox_and_owl(&dir);
    pick_only(&mut h, "Fox");
    assert!(dimmed(&mut h, jn::ADD_NOTE));
    assert!(detail_card(&mut h, jn::ADD_NOTE, jn::NO_WORDS_WHY));
    retype(&mut h, jn::NEW_NOTE, "   ");
    assert!(dimmed(&mut h, jn::ADD_NOTE));
    detail_button(&mut h, jn::ADD_NOTE).click();
    h.run_plan();
    for _ in 0..5 {
        h.step();
    }
    assert!(app(&h).ui.journal.loaded("f").unwrap().notes.is_empty());
    retype(&mut h, jn::NEW_NOTE, "ok");
    assert!(!dimmed(&mut h, jn::ADD_NOTE));
}

#[test]
fn an_archived_job_takes_a_recipe_and_a_note() {
    let dir = tempfile::tempdir().unwrap();
    archived_job(&dir);
    let (_s, mut h) = window(&dir);
    open(&mut h);
    pick_only(&mut h, "Archived fox");
    detail_button(&mut h, jn::KEEP).click();
    h.run_plan();
    until_loaded(&mut h, "old", "pinned", |e| {
        e.recipe.as_deref() == Some("Archived fox")
    });
    retype(&mut h, jn::NEW_NOTE, "found it again");
    detail_button(&mut h, jn::ADD_NOTE).click();
    h.run_plan();
    until_loaded(&mut h, "old", "noted", |e| e.notes.len() == 1);
    let read = cutlog::read_all(dir.path());
    let e = read.get("old").unwrap();
    assert_eq!(e.recipe.as_deref(), Some("Archived fox"));
    assert_eq!(e.notes[0].text, "found it again");
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .all(|t| !t.text.contains("not in the journal")),
        "{:?}",
        app(&h).ui.toasts
    );
}

#[test]
fn a_removed_job_dims_the_recipe_and_note_controls() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    let mut gone = filed("r", "Gone fox", None);
    gone.notes = vec![cutlog::JournalNote {
        note: "n-1".into(),
        at: "2026-12-18T13:05:00Z".into(),
        by: cutlog::NoteBy::You,
        text: "kept for later".into(),
    }];
    let log_ = Arc::new(Mutex::new(CutLog {
        entries: vec![filed("k", "Kept", None)],
        removed_entries: vec![gone],
        ..CutLog::default()
    }));
    shared_reader(&mut h, &log_);
    open(&mut h);
    press(&mut h, jn::REMOVED);
    pick_only(&mut h, "Gone fox");
    for name in [jn::KEEP, jn::ADD_NOTE, &jn::remove_note_name(1)] {
        assert!(dimmed(&mut h, name), "{name}");
        assert!(detail_card(&mut h, name, jn::REMOVED_WHY), "{name}");
    }
    for field in [jn::RECIPE_NAME, jn::NEW_NOTE] {
        assert!(
            node(&h, Role::TextInput, field)
                .accesskit_node()
                .is_disabled(),
            "{field}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_pin_or_note_that_cannot_be_written_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = fox_and_owl(&dir);
    pick_only(&mut h, "Fox");
    read_only(&dir, true);
    detail_button(&mut h, jn::KEEP).click();
    h.run_plan();
    let pin = last_toast(&h);
    retype(&mut h, jn::NEW_NOTE, "lost words");
    detail_button(&mut h, jn::ADD_NOTE).click();
    h.run_plan();
    let note = last_toast(&h);
    read_only(&dir, false);
    for text in [&pin, &note] {
        assert!(text.contains("could not be written"), "{text}");
    }
    assert_eq!(
        detail_field(&mut h, jn::NEW_NOTE),
        "lost words",
        "the words stay for another try"
    );
    let read = cutlog::read_all(dir.path());
    assert!(read.get("f").unwrap().recipe.is_none());
    assert!(read.get("f").unwrap().notes.is_empty());
}

#[test]
fn every_new_control_has_a_card_and_takes_tab() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = fox_and_owl(&dir);
    pick_only(&mut h, "Fox");
    retype(&mut h, jn::RECIPE_NAME, "Fox stickers");
    detail_button(&mut h, jn::KEEP).click();
    h.run_plan();
    until_loaded(&mut h, "f", "pinned", |e| e.recipe.is_some());
    retype(&mut h, jn::NEW_NOTE, "one");
    detail_button(&mut h, jn::ADD_NOTE).click();
    h.run_plan();
    until_loaded(&mut h, "f", "noted", |e| e.notes.len() == 1);
    retype(&mut h, jn::RECIPE_NAME, "Fox again");
    retype(&mut h, jn::NEW_NOTE, "two");
    let remove = jn::remove_note_name(1);
    let controls: [(Role, &str, &str); 7] = [
        (Role::Button, jn::RECIPES, jn::RECIPES_CARD),
        (Role::TextInput, jn::RECIPE_NAME, jn::RECIPE_NAME_CARD),
        (Role::Button, jn::RENAME, jn::RENAME_CARD),
        (Role::Button, jn::UNPIN, jn::UNPIN_CARD),
        (Role::Button, &remove, jn::REMOVE_NOTE_CARD),
        (Role::TextInput, jn::NEW_NOTE, jn::NEW_NOTE_CARD),
        (Role::Button, jn::ADD_NOTE, jn::ADD_NOTE_CARD),
    ];
    for (role, name, card) in controls {
        reveal(&mut h, role, name);
        node(&h, role, name).hover();
        h.run_plan();
        h.run_plan();
        let card = &flatcraft::ui::groups::full(card);
        assert!(
            h.query_all_by_label_contains(card).next().is_some(),
            "{name}: its card"
        );
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }
    // The Notes heading and each note line have the Notes card, the
    // Recipe title its own.
    assert!(card_shows(&mut h, jn::NOTES, jn::NOTES_CARD));
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let line = detail_lines(&h, "(you): one");
    assert_eq!(line.len(), 1, "{line:?}");
    assert!(card_shows(&mut h, &line[0], jn::NOTES_CARD));
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    reveal(&mut h, Role::Label, jn::RECIPE);
    assert!(card_shows(&mut h, jn::RECIPE, jn::RECIPE_CARD));
    h.hover_at(egui::pos2(1.0, 1.0));
    node(&h, Role::TextInput, jn::SEARCH_NAME).click();
    h.run_plan();
    let mut reached = std::collections::HashSet::new();
    for _ in 0..60 {
        for (role, name, _) in controls {
            if node(&h, role, name).accesskit_node().is_focused() {
                reached.insert(name.to_string());
            }
        }
        h.key_press(egui::Key::Tab);
        h.run_plan();
    }
    for (_, name, _) in controls {
        assert!(reached.contains(name), "Tab never reaches {name}");
    }
    // Keep, on a job that is no recipe, takes Tab too.
    pick_only(&mut h, "Owl");
    node(&h, Role::TextInput, jn::RECIPE_NAME).click();
    h.run_plan();
    let mut kept = false;
    for _ in 0..4 {
        h.key_press(egui::Key::Tab);
        h.run_plan();
        kept |= detail_button(&mut h, jn::KEEP)
            .accesskit_node()
            .is_focused();
    }
    assert!(kept, "Tab reaches Keep");
    assert!(detail_card(&mut h, jn::KEEP, jn::KEEP_CARD));
}

// ---------------------------------------------------------------- Task 9 review (Task 10 boy scout)

#[test]
fn the_recipe_title_card_is_as_written() {
    assert_eq!(
        jn::RECIPE_CARD,
        "A recipe is a job you keep to make again. Give it a name you will know.\nIt sits at the top of the journal and on Home under Make it again."
    );
    assert!(!jn::RECIPE_CARD.contains('\u{2014}'));
}

#[test]
fn add_a_note_is_dimmed_at_100_notes() {
    let dir = tempfile::tempdir().unwrap();
    let mut fox = filed("f", "Fox", None);
    fox.notes = (0..flatcraft_engine::session::MAX_NOTES_PER_JOB)
        .map(|i| cutlog::JournalNote {
            note: format!("n-{i}"),
            at: "2026-12-18T13:05:00Z".into(),
            by: cutlog::NoteBy::You,
            text: format!("note {i}"),
        })
        .collect();
    let (_s, mut h, _log) = journal_of(&dir, vec![fox], vec![]);
    pick_only(&mut h, "Fox");
    retype(&mut h, jn::NEW_NOTE, "one more");
    assert!(dimmed(&mut h, jn::ADD_NOTE));
    assert!(detail_card(
        &mut h,
        jn::ADD_NOTE,
        flatcraft_engine::session::TOO_MANY_NOTES
    ));
}

#[test]
fn the_name_field_starts_no_longer_than_a_recipe_name_may_be() {
    let dir = tempfile::tempdir().unwrap();
    let long = "Fox ".repeat(40);
    let (_s, mut h, _log) = journal_of(&dir, vec![filed("f", &long, None)], vec![]);
    pick_only(&mut h, &long);
    let field = detail_field(&mut h, jn::RECIPE_NAME);
    assert_eq!(
        field.chars().count(),
        flatcraft_engine::session::MAX_RECIPE_NAME_CHARS
    );
    assert!(long.starts_with(&field));
    assert!(!dimmed(&mut h, jn::KEEP));
}

/// Two quick clicks on Remove of a note, the second on the copy read
/// before the first went through: no error for a note already gone.
#[test]
fn a_second_quick_remove_of_a_note_says_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = fox_and_owl(&dir);
    pick_only(&mut h, "Fox");
    retype(&mut h, jn::NEW_NOTE, "twice");
    detail_button(&mut h, jn::ADD_NOTE).click();
    h.run_plan();
    until_loaded(&mut h, "f", "noted", |e| e.notes.len() == 1);
    // From now on the window reads the journal as it is now: its copy
    // keeps the note after the first Remove.
    let frozen = cutlog::read_all(dir.path());
    with_reader(&mut h, Arc::new(move |_| frozen.clone()));
    for _ in 0..2 {
        detail_button(&mut h, &jn::remove_note_name(1)).click();
        h.run_plan();
    }
    assert!(
        s.lock()
            .unwrap()
            .cut_log()
            .get("f")
            .unwrap()
            .notes
            .is_empty()
    );
    let errors: Vec<_> = app(&h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.kind == flatcraft::ui::toasts::ToastKind::Error)
        .map(|t| t.text.clone())
        .collect();
    assert!(errors.is_empty(), "{errors:?}");
}

/// Writes the recipe line of `id` named `name` (or its removal) into the
/// archive of `year`, after what it holds.
fn archive_recipe(dir: &tempfile::TempDir, year: i32, id: &str, name: Option<&str>) {
    use std::io::Write as _;
    let line = match name {
        Some(name) => serde_json::json!({ "kind": "recipe", "id": id, "name": name }),
        None => serde_json::json!({ "kind": "recipe_removed", "id": id }),
    };
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(cutlog::archive_path(dir.path(), year))
        .unwrap();
    writeln!(f, "{line}").unwrap();
}

/// Review Focus 3: a recipe whose job compaction moved into an archive
/// shows in the Journal; a rename in the log wins over the archived pin,
/// and so does an unpin.
#[test]
fn an_archived_recipe_renamed_or_unpinned_in_the_log_follows_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let e = archived_job(&dir);
    archive_recipe(&dir, 2025, &e.id, Some("Old fox"));
    let (s, mut h) = window(&dir);
    open(&mut h);
    assert_eq!(rows(&h), ["old"]);
    assert_eq!(
        app(&h).ui.journal.loaded("old").unwrap().recipe.as_deref(),
        Some("Old fox")
    );
    assert!(in_journal(&h, "Old fox"));
    pick_only(&mut h, "Old fox");
    retype(&mut h, jn::RECIPE_NAME, "New fox");
    detail_button(&mut h, jn::RENAME).click();
    h.run_plan();
    until_loaded(&mut h, "old", "renamed", |e| {
        e.recipe.as_deref() == Some("New fox")
    });
    assert!(in_journal(&h, "New fox"));
    assert!(!in_journal(&h, "Old fox"));
    detail_button(&mut h, jn::UNPIN).click();
    h.run_plan();
    until_loaded(&mut h, "old", "unpinned", |e| e.recipe.is_none());
    assert!(!in_journal(&h, &jn::recipe_of("Archived fox")));
    assert_eq!(
        cutlog::read_all(dir.path()).get("old").unwrap().recipe,
        None
    );
    drop(s);
}

/// Review Focus 2: an agent's note on a job that has not ended shows in
/// the Journal once the job ends and logs its entry.
#[test]
fn a_note_on_a_running_job_shows_in_the_journal_once_it_ends() {
    let mut w = common::held::held_window();
    let id = w.running_job();
    let v =
        w.s.lock()
            .unwrap()
            .execute(
                "journal.note",
                serde_json::json!({ "text": "The mat slipped" }),
                flatcraft_engine::session::Origin::Agent,
            )
            .unwrap();
    let entry = v["entry_id"].as_str().unwrap().to_string();
    open(&mut w.h);
    assert!(
        app(&w.h).ui.journal.loaded(&entry).is_none(),
        "not ended yet"
    );
    w.hold.release();
    let s = w.s.clone();
    step_until(&mut w.h, "the job ends", |_| {
        matches!(
            common::held::job(&s, id).state,
            flatcraft_engine::jobs::state::JobState::Done
        )
    });
    until_loaded(&mut w.h, &entry, "the entry is read with its note", |e| {
        e.notes.len() == 1
    });
    let doc = app(&w.h)
        .ui
        .journal
        .loaded(&entry)
        .unwrap()
        .document
        .clone();
    pick_only(&mut w.h, &doc);
    reveal(&mut w.h, Role::Button, &jn::remove_note_name(1));
    let lines = detail_lines(&w.h, "The mat slipped");
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(lines[0].ends_with("(agent): The mat slipped"), "{lines:?}");
}

// ---------------------------------------------------------------- make it again (Task 10)

/// Make it again in the Journal, right from Home, which has a row of its
/// own for the recipe: the button opens the file and puts the settings on.
#[test]
fn make_it_again_from_the_journal_after_home() {
    use flatcraft::ui::recipes;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    {
        let mut st = s.lock().unwrap();
        let mut run = |cmd: &str, params: serde_json::Value| {
            st.execute(cmd, params, flatcraft_engine::session::Origin::User)
                .unwrap();
        };
        run(
            "object.import_svg",
            serde_json::json!({ "svg": common::SQUARE_SVG, "name": "square" }),
        );
        run(
            "job.set_material",
            serde_json::json!({ "id": "adhesive-vinyl-permanent" }),
        );
        run(
            "steps.apply",
            serde_json::json!({ "steps": [{ "id": 1, "speed": 5, "force": 18, "passes": 1 }] }),
        );
        run("project.save", serde_json::json!({ "path": path }));
        drop(run);
        let id = st.doc().id();
        st.execute(
            "document.new",
            serde_json::json!({}),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
        st.execute(
            "document.close",
            serde_json::json!({ "doc_id": id }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    }
    let mut e = entry("f", "Fox", "2026-12-10T10:00:00Z");
    e.force = 14;
    e.path = Some(path.clone());
    log(&dir, &e);
    s.lock().unwrap().pin_recipe(&e, "Fox stickers").unwrap();
    let start = Instant::now();
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 900.0], 4, move |a| {
        a.with_clock(move || start)
    });
    step_until(&mut h, "Home lists the recipe", |h| {
        !app(h).ui.recipes.loading() && !app(h).ui.recipes.list().is_empty()
    });
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Home);
    let home_buttons = h
        .query_all_by_role_and_label(Role::Button, recipes::MAKE_AGAIN)
        .count();
    assert_eq!(home_buttons, 1, "Home's own row");
    open(&mut h);
    pick_only(&mut h, "Fox stickers");
    assert!(!dimmed(&mut h, recipes::MAKE_AGAIN));
    detail_button(&mut h, recipes::MAKE_AGAIN).click();
    h.run_plan();
    common::wait_for_long(&mut h);
    assert_eq!(
        s.lock().unwrap().doc().path.as_deref(),
        Some(path.as_path())
    );
    assert_eq!(
        s.lock().unwrap().doc().document.job.steps[0].force,
        Some(14)
    );
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    assert_eq!(
        app(&h).ui.toasts.last().unwrap().text,
        recipes::made_again("Fox stickers")
    );
}

#[test]
fn make_it_again_from_the_journal() {
    use flatcraft::ui::recipes;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    {
        let mut st = s.lock().unwrap();
        let mut run = |cmd: &str, params: serde_json::Value| {
            st.execute(cmd, params, flatcraft_engine::session::Origin::User)
                .unwrap();
        };
        run(
            "object.import_svg",
            serde_json::json!({ "svg": common::SQUARE_SVG, "name": "square" }),
        );
        run(
            "job.set_material",
            serde_json::json!({ "id": "adhesive-vinyl-permanent" }),
        );
        run(
            "steps.apply",
            serde_json::json!({ "steps": [{ "id": 1, "speed": 5, "force": 18, "passes": 1 }] }),
        );
        run("project.save", serde_json::json!({ "path": path }));
        drop(run);
        let id = st.doc().id();
        st.execute(
            "document.new",
            serde_json::json!({}),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
        st.execute(
            "document.close",
            serde_json::json!({ "doc_id": id }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    }
    let mut e = entry("f", "Fox", "2026-12-10T10:00:00Z");
    e.force = 14;
    e.path = Some(path.clone());
    log(&dir, &e);
    s.lock().unwrap().pin_recipe(&e, "Fox stickers").unwrap();
    // A job that is no recipe has no Make it again.
    log(&dir, &filed("o", "Owl", None));
    let start = Instant::now();
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 900.0], 4, move |a| {
        a.with_clock(move || start)
    });
    h.run_plan();
    open(&mut h);
    pick_only(&mut h, "Owl");
    assert!(detail_button_missing(&h, recipes::MAKE_AGAIN));
    pick_only(&mut h, "Fox stickers");
    assert!(!dimmed(&mut h, recipes::MAKE_AGAIN));
    assert!(detail_card(
        &mut h,
        recipes::MAKE_AGAIN,
        recipes::MAKE_AGAIN_CARD
    ));
    // There once, at the top, in the place of Use these settings.
    let again = detail_button(&mut h, recipes::MAKE_AGAIN).rect();
    assert!(again.bottom() < node(&h, Role::TextInput, jn::RECIPE_NAME).rect().top());
    assert!(detail_button_missing(&h, jn::USE));
    // Tab reaches it.
    let mut reached = false;
    for _ in 0..60 {
        h.key_press(egui::Key::Tab);
        h.run_plan();
        reached |= detail_button(&mut h, recipes::MAKE_AGAIN)
            .accesskit_node()
            .is_focused();
    }
    assert!(reached, "Tab reaches Make it again");
    detail_button(&mut h, recipes::MAKE_AGAIN).click();
    h.run_plan();
    common::wait_for_long(&mut h);
    assert_eq!(
        s.lock().unwrap().doc().path.as_deref(),
        Some(path.as_path())
    );
    assert_eq!(
        s.lock().unwrap().doc().document.job.steps[0].force,
        Some(14)
    );
    assert_eq!(
        app(&h).ui.toasts.last().unwrap().text,
        recipes::made_again("Fox stickers")
    );
    // It went to Layout. The file and its tab gone: dimmed with why.
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    std::fs::remove_file(&path).unwrap();
    let fox = s.lock().unwrap().doc().id();
    exec(&s, "document.new", serde_json::json!({}));
    let close = serde_json::json!({ "doc_id": fox, "discard_changes": true });
    exec(&s, "document.close", close);
    open(&mut h);
    pick_only(&mut h, "Owl");
    pick_only(&mut h, "Fox stickers");
    assert!(dimmed(&mut h, recipes::MAKE_AGAIN));
    assert!(detail_card(&mut h, recipes::MAKE_AGAIN, jn::USE_GONE));
}

#[test]
fn the_file_check_decides_whether_make_it_again_is_live() {
    use flatcraft::ui::recipes;
    let dir = tempfile::tempdir().unwrap();
    let nowhere = std::path::PathBuf::from("/Users/maker/Projects/Fox stickers.flatcraft");
    assert!(!nowhere.exists());
    let (s, mut h) = window(&dir);
    let e = filed("f", "Fox", Some(&nowhere));
    log(&dir, &e);
    log(&dir, &filed("o", "Owl", None));
    s.lock().unwrap().pin_recipe(&e, "Fox stickers").unwrap();
    common::to_layout(&mut h);
    open(&mut h);
    pick_only(&mut h, "Fox stickers");
    // The default asks the disk: nothing there, so it is dimmed.
    assert!(dimmed(&mut h, recipes::MAKE_AGAIN));
    assert!(detail_card(&mut h, recipes::MAKE_AGAIN, jn::USE_GONE));
    // A file check that says yes makes it live, whatever the disk says.
    let w = std::mem::take(&mut app_mut(&mut h).ui.journal);
    app_mut(&mut h).ui.journal = w.with_file_check(Arc::new(|_| true));
    open(&mut h);
    // The file is looked at again when a job is picked.
    pick_only(&mut h, "Owl");
    pick_only(&mut h, "Fox stickers");
    assert!(!dimmed(&mut h, recipes::MAKE_AGAIN));
}

// ------------------------------------------------- polish (0.3.0)

/// The painted meshes that show the texture `tex`, with their rects and
/// whether the picture stands upside down (the top edge takes the
/// texture's bottom).
fn meshes_of(h: &AppHarness, tex: egui::TextureId) -> Vec<(egui::Rect, bool)> {
    common::painted(h)
        .into_iter()
        .filter_map(|s| match s {
            // An image is a rect filled with its texture.
            egui::Shape::Rect(r) if r.brush.as_ref().is_some_and(|b| b.fill_texture_id == tex) => {
                let uv = r.brush.as_ref().unwrap().uv;
                Some((r.rect, uv.min.y > uv.max.y))
            }
            egui::Shape::Mesh(m) if m.texture_id == tex && !m.vertices.is_empty() => {
                let rect = m.calc_bounds();
                let top = m
                    .vertices
                    .iter()
                    .min_by(|a, b| a.pos.y.total_cmp(&b.pos.y))
                    .unwrap();
                Some((rect, top.uv.y > 0.5))
            }
            _ => None,
        })
        .collect()
}

/// The heads stand over their cells: a long material name in one row
/// pushes nothing in the next.
#[test]
fn the_heads_line_up_with_the_cells() {
    let dir = tempfile::tempdir().unwrap();
    let mut long = entry("l", "Long", "2026-12-05T10:00:00Z");
    long.material = "Glitter heat transfer vinyl, extra".into();
    long.machine = Some("The cameo by the window in the attic".into());
    let short = entry("s", "Short", "2026-12-06T10:00:00Z");
    let (_s, h, _log) = journal_of(&dir, vec![long, short], vec![]);
    let detail = app(&h).ui.journal.detail.unwrap();
    let lefts = |label: &str| -> Vec<f32> {
        h.query_all_by_label(label)
            .filter(|n| n.accesskit_node().role() == Role::Label)
            .map(|n| n.rect())
            .filter(|r| r.right() < detail.left())
            .map(|r| r.left())
            .collect()
    };
    let done = lefts("Done");
    assert_eq!(done.len(), 2, "{done:?}");
    let end = node(&h, Role::Button, jn::COL_END).rect().left();
    for x in &done {
        assert!((x - end).abs() < 0.5, "Done at {done:?}, head at {end}");
    }
    let material = node(&h, Role::Button, jn::COL_MATERIAL).rect().left();
    let cells = [
        lefts("Glitter heat transfer vinyl, extra"),
        lefts("Adhesive vinyl"),
    ]
    .concat();
    assert_eq!(cells.len(), 2, "{cells:?}");
    for x in &cells {
        assert!((x - material).abs() < 0.5, "{cells:?} under {material}");
    }
}

/// WCAG contrast of `a` on `b`.
fn contrast(a: egui::Color32, b: egui::Color32) -> f64 {
    fn lum(c: egui::Color32) -> f64 {
        let ch = |v: u8| {
            let v = f64::from(v) / 255.0;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * ch(c.r()) + 0.7152 * ch(c.g()) + 0.0722 * ch(c.b())
    }
    let (x, y) = (lum(a) + 0.05, lum(b) + 0.05);
    x.max(y) / x.min(y)
}

/// `fill` (premultiplied, maybe see-through) over the opaque `under`.
fn over(fill: egui::Color32, under: egui::Color32) -> egui::Color32 {
    let k = 1.0 - f32::from(fill.a()) / 255.0;
    let mix = |f: u8, u: u8| (f32::from(f) + f32::from(u) * k).round().min(255.0) as u8;
    egui::Color32::from_rgb(
        mix(fill.r(), under.r()),
        mix(fill.g(), under.g()),
        mix(fill.b(), under.b()),
    )
}

/// On the selection fill every text of a picked row reads at 4.5:1 or
/// more, in light and dark: the date, Machine and Material, a failure's
/// word, a recipe's second line and "Not rated".
#[test]
fn a_picked_row_keeps_its_text_readable() {
    use flatcraft_engine::prefs::Theme;
    for theme in [Theme::Light, Theme::Dark] {
        let dir = tempfile::tempdir().unwrap();
        let mut list = jobs();
        list[1].recipe = Some("Red fox cards".into());
        let mut stopped = entry("st", "Stoat", "2026-12-07T10:00:00Z");
        stopped.end = Some(cutlog::JobEnd::Stopped);
        list.push(stopped);
        let (s, mut h, _log) = journal_of(&dir, list, vec![]);
        s.lock().unwrap().update_prefs(|p| p.theme = theme).unwrap();
        h.run_plan();
        assert_eq!(app(&h).tokens.is_dark(), theme == Theme::Dark, "{theme:?}");
        for (i, doc) in ["Red fox cards", "Owl", "Bee", "Fox", "Stoat"]
            .iter()
            .enumerate()
        {
            let mods = if i == 0 {
                egui::Modifiers::NONE
            } else {
                egui::Modifiers::COMMAND
            };
            pick_row(&mut h, doc, mods);
        }
        h.run_plan();
        assert_eq!(picked(&h).len(), 5, "{theme:?}");
        let t = app(&h).tokens;
        let fill = over(h.ctx.global_style().visuals.selection.bg_fill, t.panel);
        let rows: Vec<egui::Rect> = h
            .query_all_by_role(Role::Row)
            .filter(|n| n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True))
            .map(|n| n.rect())
            .collect();
        assert_eq!(rows.len(), 5, "{theme:?}");
        let mut seen = 0;
        let window = app(&h).ui.journal.rect.unwrap();
        for shape in common::painted_in(&h, window) {
            let egui::Shape::Text(text) = shape else {
                continue;
            };
            let at = text.galley.rect.translate(text.pos.to_vec2());
            if !rows.iter().any(|r| r.contains(at.center())) {
                continue;
            }
            for section in &text.galley.job.sections {
                let ink = text.override_text_color.unwrap_or(
                    if section.format.color == egui::Color32::PLACEHOLDER {
                        text.fallback_color
                    } else {
                        section.format.color
                    },
                );
                let words =
                    &text.galley.job.text[section.byte_range.start.0..section.byte_range.end.0];
                let c = contrast(ink, fill);
                assert!(
                    c >= 4.5,
                    "{theme:?}: {words:?} in {ink:?} on {fill:?}: {c:.2}"
                );
                seen += 1;
            }
        }
        assert!(seen >= 25, "{theme:?}: {seen} texts");
    }
}

/// A step without a blade depth shows "-" in the Blade line, like the
/// other cells without a value.
#[test]
fn an_empty_blade_cell_shows_a_dash() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(
        &dir,
        vec![bladed(entry("f", "Fox", "2026-12-05T10:00:00Z"))],
        vec![],
    );
    pick_only(&mut h, "Fox");
    let detail = app(&h).ui.journal.detail.unwrap();
    // The head of the Blade line stands left of the Tool cell "Blade".
    let head = h
        .query_all_by_label("Blade")
        .map(|n| n.rect())
        .filter(|r| detail.contains(r.center()))
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("the Blade line");
    let dash = h
        .query_all_by_label("-")
        .map(|n| n.rect())
        .find(|r| detail.contains(r.center()) && (r.center().y - head.center().y).abs() < 1.0);
    assert!(dash.is_some(), "no \"-\" beside {head:?}");
}

/// A row without a picture shows the file icon in its square, dimmed
/// and small, as Home's recipe rows do.
#[test]
fn a_row_without_a_picture_shows_the_file_icon() {
    use flatcraft::ui::icons::{self, Icon};
    let dir = tempfile::tempdir().unwrap();
    let (_s, h, _log) = journal_of(
        &dir,
        vec![entry("f", "Fox", "2026-12-05T10:00:00Z")],
        vec![],
    );
    let t = app(&h).tokens;
    let tex = icons::texture_colored(&h.ctx, Icon::SvgFile, metrics::ICON_SMALL, t.text_dim).id();
    let square = node(&h, Role::Image, "Picture of Fox").rect();
    let icons = meshes_of(&h, tex);
    assert!(
        icons.iter().any(|(r, _)| {
            (r.center() - square.center()).length() < 0.5
                && (r.width() - metrics::ICON_SMALL).abs() < 0.5
        }),
        "{icons:?} in {square:?}"
    );
}

/// Recipes and Show removed are framed buttons also while they are off,
/// and say when they are on.
#[test]
fn the_toggles_are_framed_while_off() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    for name in [jn::RECIPES, jn::REMOVED] {
        let n = node(&h, Role::Button, name);
        assert_eq!(
            n.accesskit_node().toggled(),
            Some(egui::accesskit::Toggled::False),
            "{name}"
        );
        let at = n.rect();
        let framed = common::painted(&h).into_iter().any(|s| match s {
            egui::Shape::Rect(r) => {
                (r.rect.center() - at.center()).length() < 1.0
                    && (r.rect.width() - at.width()).abs() < 2.0
                    && (r.fill.a() > 0 || (r.stroke.width > 0.0 && r.stroke.color.a() > 0))
            }
            _ => false,
        });
        assert!(framed, "{name} has no frame while off");
    }
    press(&mut h, jn::REMOVED);
    assert_eq!(
        node(&h, Role::Button, jn::REMOVED)
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::True)
    );
}

/// The sorted column shows a chevron, small and dimmed: down for newest
/// (or Z) first, the same chevron upside down for the other way.
#[test]
fn the_sort_mark_is_a_chevron() {
    use flatcraft::ui::icons::{self, Icon};
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    let t = app(&h).tokens;
    let tex =
        icons::texture_colored(&h.ctx, Icon::ChevronDown, metrics::ICON_SMALL, t.text_dim).id();
    let (a, at) = sort_mark(&h, jn::COL_WHEN).expect("a mark");
    assert_eq!(a, "v");
    let found = meshes_of(&h, tex);
    assert!(
        found
            .iter()
            .any(|(r, flipped)| (r.center() - at.center()).length() < 0.5 && !flipped),
        "{found:?} at {at:?}"
    );
    node(&h, Role::Button, jn::COL_WHEN).click();
    h.run_plan();
    let (a, at) = sort_mark(&h, jn::COL_WHEN).expect("a mark");
    assert_eq!(a, "^");
    let found = meshes_of(&h, tex);
    assert!(
        found
            .iter()
            .any(|(r, flipped)| (r.center() - at.center()).length() < 0.5 && *flipped),
        "{found:?} at {at:?}"
    );
}

/// The widest list date fits its cell whole: no "..." on any month.
#[test]
fn the_widest_list_date_fits_its_column() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = Vec::new();
    for (i, m) in ["05", "03", "11", "09"].iter().enumerate() {
        list.push(entry(
            &format!("e{i}"),
            "Fox",
            &format!("2026-{m}-28T22:48:00Z"),
        ));
    }
    let (_s, h, _log) = journal_of(&dir, list, vec![]);
    let tz = jiff::tz::TimeZone::system();
    for m in ["05", "03", "11", "09"] {
        let text = jn::list_when(&format!("2026-{m}-28T22:48:00Z"), &tz);
        let n = h.get_by_label(&text);
        // A cut short label paints fewer characters than its text.
        let painted = common::painted_texts(&h);
        assert!(
            painted.contains(&text),
            "{text} is cut short: {:?}",
            n.rect()
        );
    }
}

/// The list says when like the detail does, without the weekday.
#[test]
fn the_list_dates_read_like_the_detail() {
    let utc = jiff::tz::TimeZone::UTC;
    assert_eq!(
        jn::list_when("2026-11-28T16:30:00Z", &utc),
        "28 Nov 2026, 16:30"
    );
    assert_eq!(jn::list_when("not a time", &utc), "not a time");
    let dir = tempfile::tempdir().unwrap();
    let (_s, h, _log) = journal_of(
        &dir,
        vec![entry("f", "Fox", "2026-11-28T16:30:00Z")],
        vec![],
    );
    let text = jn::list_when("2026-11-28T16:30:00Z", &jiff::tz::TimeZone::system());
    assert!(shown(&h, &text), "{text}");
}

/// A note's Remove is a small trash button at the note's right.
#[test]
fn a_note_is_removed_with_a_trash_button() {
    use flatcraft::ui::icons::{self, Icon};
    assert_eq!(
        jn::REMOVE_NOTE_CARD,
        "Removes this note. Agents can never remove one."
    );
    let dir = tempfile::tempdir().unwrap();
    let mut e = filed("f", "Fox", None);
    e.notes.push(cutlog::JournalNote {
        at: "2026-12-05T11:00:00Z".into(),
        by: cutlog::NoteBy::You,
        text: "the vinyl lifted".into(),
        note: "n1".into(),
    });
    let (_s, mut h, _log) = journal_of(&dir, vec![e], vec![]);
    pick_only(&mut h, "Fox");
    let name = jn::remove_note_name(1);
    let b = detail_button(&mut h, &name).rect();
    assert_eq!(b.size(), egui::Vec2::splat(metrics::ICON_BUTTON), "{b:?}");
    let detail = app(&h).ui.journal.detail.unwrap();
    let line = detail_lines(&h, "the vinyl lifted");
    assert_eq!(line.len(), 1);
    let text = h
        .query_all_by_label_contains("the vinyl lifted")
        .find(|n| n.accesskit_node().role() == Role::Label && detail.contains(n.rect().center()))
        .unwrap()
        .rect();
    assert!(b.left() >= text.right(), "{b:?} right of {text:?}");
    assert!(
        detail.right() - b.right() < metrics::PANEL_PAD_X + metrics::SPACE_16,
        "{b:?} at the right of {detail:?}"
    );
    let tex = icons::texture(&h.ctx, Icon::Delete, metrics::ICON_SMALL).id();
    let found = meshes_of(&h, tex);
    assert!(
        found.iter().any(|(r, _)| b.contains(r.center())),
        "{found:?} in {b:?}"
    );
    let words = common::painted(&h).into_iter().any(|s| match s {
        egui::Shape::Text(t) => b.contains(t.galley.rect.translate(t.pos.to_vec2()).center()),
        _ => false,
    });
    assert!(!words, "no word on it");
    assert!(detail_card(&mut h, &name, jn::REMOVE_NOTE_CARD));
}

/// while a job of the open document waits in its machine's line, the
/// Journal's Use these settings and Make it again are dimmed with the Plan
/// panel's reason, and a Make it again from an older frame changes
/// nothing.
#[test]
fn use_and_make_again_wait_for_a_job_of_the_document() {
    use flatcraft::ui::{recall, recipes};
    use flatcraft_engine::jobs::state::JobState;
    let mut w = common::held::held_window();
    w.h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    // The saved square's job runs; a second, saved document goes in line.
    let first = w.running_job();
    exec(&w.s, "document.new", serde_json::json!({}));
    common::import_square(&w.s);
    exec(
        &w.s,
        "job.set_plotter",
        serde_json::json!({ "id": "test-machine" }),
    );
    exec(&w.s, "job.set_material", serde_json::json!({ "id": VINYL }));
    exec(
        &w.s,
        "steps.apply",
        serde_json::json!({ "steps": [{ "id": 1, "speed": 3, "force": 18, "passes": 1 }] }),
    );
    let path = w.dir.path().join("Line.flatcraft");
    exec(&w.s, "project.save", serde_json::json!({ "path": path }));
    let mut e = bladed(entry("l", "Line", "2026-12-10T10:00:00Z"));
    e.path = Some(path);
    e.recipe = Some("Line again".into());
    let log_ = Arc::new(Mutex::new(CutLog {
        entries: vec![e.clone(), bladed(entry("o", "Owl", "2026-12-09T10:00:00Z"))],
        ..CutLog::default()
    }));
    common::to_layout(&mut w.h);
    shared_reader(&mut w.h, &log_);
    open(&mut w.h);
    pick_only(&mut w.h, "Line again");
    assert!(!dimmed(&mut w.h, recipes::MAKE_AGAIN), "nothing waits yet");
    let id = common::held::send(&w.s, &w.machine);
    let s = w.s.clone();
    step_until(&mut w.h, "the job is in line", |_| {
        matches!(common::held::job(&s, id).state, JobState::Queued)
    });
    w.h.run_plan();
    assert!(dimmed(&mut w.h, recipes::MAKE_AGAIN));
    assert!(detail_card(
        &mut w.h,
        recipes::MAKE_AGAIN,
        recall::WAITING_LINE_WHY
    ));
    // The settings of another job do not go on it either.
    pick_only(&mut w.h, "Owl");
    assert!(dimmed(&mut w.h, jn::USE_HERE));
    let why = recall::WAITING_LINE_WHY;
    assert!(detail_card(&mut w.h, jn::USE_HERE, why));
    // A click drawn before the job waited.
    let ctx = w.h.ctx.clone();
    app_mut(&mut w.h).apply(&ctx, vec![Action::MakeAgain(Box::new(e))]);
    assert_eq!(
        w.s.lock().unwrap().doc().document.job.steps[0].force,
        Some(18),
        "the values stay"
    );
    assert_eq!(
        app(&w.h).ui.toasts.last().map(|t| t.text.as_str()),
        Some(recall::WAITING_LINE_WHY)
    );
    common::held::runner(&w.s).stop(id);
    common::held::runner(&w.s).stop(first);
}

// ---------------------------------------------------------------- the Details panel

/// What the rail of the Details panel says.
fn details_rail(h: &mut AppHarness) -> flatcraft::ui::rails::Summary {
    let mut actions = Vec::new();
    let cx = FrameCx {
        app: app_mut(h),
        snap: None,
        modal: false,
        actions: &mut actions,
    };
    (panel::panel(SidePanel::Journal).summary)(&cx)
}

#[test]
fn the_details_panel_rail_names_the_pick() {
    let dir = tempfile::tempdir().unwrap();
    let mut entries = vec![
        entry("a", "Fox", "2026-12-12T10:00:00Z"),
        entry("b", "Bee", "2026-12-11T10:00:00Z"),
        entry("c", "Owl", "2026-12-10T10:00:00Z"),
    ];
    entries[1].recipe = Some("Best bee".into());
    let (_s, mut h, _log) = journal_of(&dir, entries, Vec::new());
    let says = |h: &mut AppHarness, want: &str| {
        let rail = details_rail(h);
        assert_eq!(rail.parts, [want]);
        assert_eq!((rail.dot, rail.filter), (None, None));
    };
    says(&mut h, "No job picked");
    assert_eq!(jn::NONE_PICKED_RAIL, "No job picked");
    // The recipe stands on top, then Fox and Owl.
    for want in ["Best bee", "Fox", "Owl"] {
        h.key_press(egui::Key::ArrowDown);
        h.run_plan();
        says(&mut h, want);
    }
    for _ in 0..2 {
        h.key_press(egui::Key::ArrowUp);
        h.run_plan();
    }
    pick_row(&mut h, "Owl", egui::Modifiers::SHIFT);
    says(&mut h, "3 jobs picked");
}

/// A job of a design without a file is no "flatcraft-job" on the rail.
#[test]
fn the_details_rail_names_an_unsaved_design_as_jobs_does() {
    let dir = tempfile::tempdir().unwrap();
    let own = flatcraft_engine::job::DEFAULT_NAME;
    let path = dir.path().join("flatcraft-job.flatcraft");
    let list = vec![
        filed("u", own, None),
        filed("s", &format!("{own}-selection"), None),
        filed("f", own, Some(&path)),
    ];
    let (_s, mut h, _log) = journal_of(&dir, list, vec![]);
    let mut seen = std::collections::BTreeMap::new();
    for _ in 0..3 {
        h.key_press(egui::Key::ArrowDown);
        h.run_plan();
        seen.insert(picked(&h).concat(), details_rail(&mut h).parts.concat());
    }
    let want = [
        ("f", own),
        ("s", "Unsaved design (selection)"),
        ("u", "Unsaved design"),
    ];
    let seen: Vec<(&str, &str)> = seen.iter().map(|(k, v)| (&**k, &**v)).collect();
    assert_eq!(seen, want);
}

/// What the person types in the panel stays from frame to frame, and a
/// click there is done once, not again in every later frame.
#[test]
fn the_details_keep_the_words_and_do_a_click_once() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = fox_and_owl(&dir);
    pick_only(&mut h, "Fox");
    retype(&mut h, jn::RECIPE_NAME, "Best fox");
    retype(&mut h, jn::NEW_NOTE, "the vinyl lifted");
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(detail_field(&mut h, jn::RECIPE_NAME), "Best fox");
    assert_eq!(detail_field(&mut h, jn::NEW_NOTE), "the vinyl lifted");
    detail_button(&mut h, jn::ADD_NOTE).click();
    h.run_plan();
    until_loaded(&mut h, "f", "noted", |e| !e.notes.is_empty());
    for _ in 0..10 {
        h.step();
    }
    h.run_plan();
    let read = cutlog::read_all(dir.path());
    assert_eq!(read.get("f").unwrap().notes.len(), 1, "one click, one note");
    assert_eq!(detail_field(&mut h, jn::NEW_NOTE), "", "the field empties");
    assert_eq!(detail_field(&mut h, jn::RECIPE_NAME), "Best fox");
}

#[test]
fn the_details_panel_shows_the_picked_job() {
    let dir = tempfile::tempdir().unwrap();
    let entries = vec![entry("a", "Fox", "2026-12-12T10:00:00Z")];
    let (_s, mut h, _log) = journal_of(&dir, entries, Vec::new());
    assert!(shown(&h, "Details"));
    assert!(in_detail(&h, jn::NONE_PICKED));
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    for want in ["Fox", jn::SENT, jn::HOW_IT_ENDED, jn::KEEP] {
        reveal(&mut h, Role::Button, want);
        assert!(in_detail(&h, want), "{want}");
    }
}

/// The Details panel folds to a rail that names the job, the table takes
/// the room, and the choice is kept.
#[test]
fn the_details_fold_and_open() {
    use flatcraft::ui::rails;
    use flatcraft_engine::prefs::PanelUser;
    let dir = tempfile::tempdir().unwrap();
    log(&dir, &entry("a", "Fox", "2026-12-12T10:00:00Z"));
    let (s, mut h) = window_sized(&dir, [1150.0, 900.0]);
    open(&mut h);
    pick_only(&mut h, "Fox");
    // The heads are buttons: the details name a material too.
    let head = |h: &AppHarness, name: &str| h.query_by_role_and_label(Role::Button, name).is_some();
    assert!(!head(&h, jn::COL_MATERIAL), "no room for it");
    let fold = rails::collapse_name(SidePanel::Journal);
    // The card names what gets the room: this workspace has no canvas.
    assert!(card_shows(&mut h, &fold, "to give the table more room"));
    assert!(rails::collapse_card(SidePanel::Jobs).contains("to give the canvas more room"));
    h.get_by_role_and_label(Role::Button, &fold).click();
    h.run_plan();
    h.run_plan();
    assert!(app(&h).ui.journal.detail.is_none(), "folded");
    for name in [
        jn::COL_WHEN,
        jn::COL_DOCUMENT,
        jn::COL_MACHINE,
        jn::COL_MATERIAL,
        jn::COL_END,
        jn::COL_RATING,
    ] {
        assert!(head(&h, name), "{name}");
    }
    assert_eq!(
        s.lock().unwrap().prefs.panel_journal,
        PanelUser::Collapsed,
        "the choice is kept"
    );
    // The rail names the job; a click opens the panel.
    let rail = "Open the Details panel. Fox";
    h.get_by_role_and_label(Role::Button, rail).click();
    h.run_plan();
    h.run_plan();
    assert!(app(&h).ui.journal.detail.is_some());
    // Open is what this width gives by itself: no choice to keep.
    assert_eq!(s.lock().unwrap().prefs.panel_journal, PanelUser::None);
}

// ---------------------------------------------------------------- a workspace

/// `n` jobs named "Fox <i>", newest first, each a minute older than the one
/// before, that share one picture.
fn foxes(dir: &tempfile::TempDir, n: usize) -> Vec<CutEntry> {
    let name = cutlog::write_thumbnail(dir.path(), "shared", &png(320)).unwrap();
    (0..n)
        .map(|i| {
            let date = jiff::Timestamp::from_second(1_765_000_000 - 60 * i as i64)
                .unwrap()
                .to_string();
            let mut e = bladed(entry(&format!("e{i:02}"), &format!("Fox {i:02}"), &date));
            e.thumbnail = Some(name.clone());
            e
        })
        .collect()
}

/// To Prepare in the middle of a note and back: the search, the order,
/// the pick, the scroll place and the words are there, and a job logged
/// meanwhile is in the list. Elsewhere no picture is held.
#[test]
fn the_journal_keeps_its_place() {
    let dir = tempfile::tempdir().unwrap();
    for e in foxes(&dir, 60) {
        log(&dir, &e);
    }
    log(&dir, &entry("owl", "Owl", "2026-12-01T10:00:00Z"));
    let (_s, mut h) = window(&dir);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    open(&mut h);
    retype(&mut h, jn::SEARCH_NAME, "fox");
    node(&h, Role::Button, jn::COL_DOCUMENT).click();
    h.run_plan();
    assert_eq!(rows(&h).len(), 60);
    scroll_down(&mut h, 600.0);
    h.run_plan();
    pick_only(&mut h, "Fox 25");
    retype(&mut h, jn::NEW_NOTE, "half a no");
    // Its picture, large: the one the mouse rests on.
    let thumb = node(&h, Role::Image, "Picture of Fox 25").rect().center();
    h.hover_at(thumb);
    step_until(&mut h, "the large picture", |h| {
        app(h).ui.journal.large_held().is_some() && app(h).ui.journal.thumbs_held() > 0
    });
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let top = |h: &AppHarness| node(h, Role::Image, "Picture of Fox 25").rect().top();
    let was = (rows(&h), picked(&h), top(&h));

    leave(&mut h, Workspace::Prepare);
    assert_eq!(app(&h).ui.journal.thumbs_held(), 0);
    assert!(app(&h).ui.journal.large_held().is_none());
    assert!(!app(&h).ui.journal.loading());
    let mut new = entry("new", "Fox 99", "2026-12-20T10:00:00Z");
    new.machine = Some("Cameo B".into());
    log(&dir, &new);
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(app(&h).ui.journal.thumbs_held(), 0, "none comes in later");

    open(&mut h);
    step_until(&mut h, "the new job is listed", |h| rows(h).len() == 61);
    h.run_plan();
    let mut want = was.0.clone();
    want.push("new".into());
    assert_eq!(rows(&h), want, "the search and the order");
    assert_eq!(arrow(&h, jn::COL_DOCUMENT).as_deref(), Some("^"));
    let search = node(&h, Role::TextInput, jn::SEARCH_NAME);
    assert_eq!(search.accesskit_node().value().as_deref(), Some("fox"));
    assert_eq!(picked(&h), was.1);
    assert!((top(&h) - was.2).abs() < 0.5, "the scroll place");
    assert_eq!(detail_field(&mut h, jn::NEW_NOTE), "half a no");
    step_until(&mut h, "the pictures come back", |h| {
        app(h).ui.journal.thumbs_held() > 0
    });
}

/// A search, a filter or "All recipes" that hides the picked job keeps
/// what the person wrote in its details, and the window settles.
#[test]
fn a_hidden_pick_keeps_its_half_written_note() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = jobs();
    list[2].recipe = Some("Owl cards".into());
    let (_s, mut h, _log) = journal_of(&dir, list, vec![]);
    pick_only(&mut h, "Bee");
    retype(&mut h, jn::NEW_NOTE, "half a no");
    retype(&mut h, jn::RECIPE_NAME, "Best bee");
    let kept = |h: &mut AppHarness, what: &str| {
        assert_eq!(picked(h), ["bee"], "{what}");
        assert_eq!(detail_field(h, jn::NEW_NOTE), "half a no", "{what}");
        assert_eq!(detail_field(h, jn::RECIPE_NAME), "Best bee", "{what}");
    };
    let hidden = |h: &mut AppHarness, what: &str| {
        assert!(picked(h).is_empty(), "{what}");
        assert!(in_detail(h, jn::NONE_PICKED), "{what}");
        // It settles: it does not ask for frame after frame.
        h.run_plan();
    };
    retype(&mut h, jn::SEARCH_NAME, "owl");
    hidden(&mut h, "a search");
    retype(&mut h, jn::SEARCH_NAME, "");
    kept(&mut h, "a search");
    choose(&mut h, jn::FILTER_MACHINE, "Cameo B");
    hidden(&mut h, "a filter");
    choose(&mut h, jn::FILTER_MACHINE, jn::ANY_MACHINE);
    kept(&mut h, "a filter");
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::ShowRecipes]);
    h.run_plan();
    hidden(&mut h, "All recipes");
    press(&mut h, jn::RECIPES);
    kept(&mut h, "All recipes");
    // Another pick starts with fields of its own.
    pick_only(&mut h, "Fox");
    assert_eq!(detail_field(&mut h, jn::NEW_NOTE), "");
    assert_eq!(detail_field(&mut h, jn::RECIPE_NAME), "Fox");
}

/// An archive that could not be read for a moment is read again on the
/// next visit; the rows that were there stay until then.
#[cfg(unix)]
#[test]
fn a_partly_read_journal_is_read_again_on_the_next_visit() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    archive(&dir, 2025, &[entry("old", "Ant", "2025-06-01T10:00:00Z")]);
    log(&dir, &entry("new", "Bee", "2026-12-01T10:00:00Z"));
    let file = cutlog::archive_path(dir.path(), 2025);
    let mode = |m| std::fs::set_permissions(&file, std::fs::Permissions::from_mode(m)).unwrap();
    let (_s, mut h) = window(&dir);
    let (calls, (go, wait)) = (Arc::new(Mutex::new(0)), mpsc::channel::<()>());
    let (n, wait) = (calls.clone(), Mutex::new(wait));
    with_reader(
        &mut h,
        Arc::new(move |p| {
            let call = {
                let mut n = n.lock().unwrap();
                *n += 1;
                *n
            };
            if call > 1 {
                wait.lock().unwrap().recv().ok();
            }
            cutlog::read_all(p)
        }),
    );
    mode(0o000);
    open(&mut h);
    mode(0o644);
    assert_eq!(rows(&h), ["new"]);
    assert!(shown(&h, jn::PARTLY_READ));
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(*calls.lock().unwrap(), 1, "not again by itself");
    leave(&mut h, Workspace::Home);
    enter(&mut h);
    let n = calls.clone();
    step_until(&mut h, "it is read again", |_| *n.lock().unwrap() == 2);
    assert_eq!(rows(&h), ["new"], "the rows stay meanwhile");
    assert!(!app(&h).ui.journal.loading());
    // The read still runs: another visit starts no second one.
    leave(&mut h, Workspace::Home);
    enter(&mut h);
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(*calls.lock().unwrap(), 2, "one read at a time");
    go.send(()).unwrap();
    step_until(&mut h, "the archive is in", |h| rows(h) == ["new", "old"]);
    h.run_plan();
    assert!(!shown(&h, jn::PARTLY_READ));
}

/// A dialog or an open list has the arrow keys: the pick stays.
#[test]
fn a_dialog_and_an_open_list_keep_the_arrow_keys() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    pick_only(&mut h, "Bee");
    let down = |h: &mut AppHarness| {
        h.key_press(egui::Key::ArrowDown);
        h.run_plan();
        picked(h)
    };
    // The About window, which has no use for the key itself.
    app_mut(&mut h).ui.about.open = true;
    h.run_plan();
    assert!(flatcraft::ui::modal_open(app(&h)));
    assert_eq!(down(&mut h), ["bee"], "a dialog");
    app_mut(&mut h).ui.about.open = false;
    h.run_plan();
    // The right-click menu or list of anything that leaves the focus.
    let id = egui::Id::unique("a list of the test");
    egui::Popup::open_id(&h.ctx, id);
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.key_press(egui::Key::ArrowDown);
    h.step();
    assert_eq!(picked(&h), ["bee"], "an open list");
    egui::Popup::close_all(&h.ctx);
    h.run_plan();
    assert_eq!(down(&mut h), ["redfox"], "back to the table");
}

/// What the bar changes shows in the table in the same frame.
#[test]
fn the_table_follows_the_bar_in_the_same_frame() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    let painted = |h: &AppHarness| common::painted_texts(h).iter().any(|t| t == "Red fox");
    assert!(painted(&h));
    node(&h, Role::Button, jn::RECIPES).click();
    for _ in 0..10 {
        h.step();
        if rows(&h).is_empty() {
            assert!(!painted(&h), "the old rows in the frame of the click");
            return;
        }
    }
    panic!("the click never came");
}

/// "All recipes" shows all of them, from the first one on, whatever
/// machine was picked and however far down the list stood.
#[test]
fn all_recipes_starts_at_the_top_and_on_any_machine() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = foxes(&dir, 60);
    for (i, e) in list.iter_mut().enumerate() {
        e.recipe = Some(format!("Recipe {i:02}"));
        e.machine = Some(if i == 0 { "Cameo B" } else { "Cameo A" }.into());
    }
    let (_s, mut h, _log) = journal_of(&dir, list, vec![]);
    choose(&mut h, jn::FILTER_MACHINE, "Cameo A");
    assert_eq!(rows(&h).len(), 59);
    scroll_down(&mut h, 900.0);
    h.run_plan();
    assert!(!in_journal(&h, "Recipe 01"), "scrolled away");
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::ShowRecipes]);
    h.run_plan();
    assert_eq!(rows(&h).len(), 60, "also the one of Cameo B");
    assert!(in_journal(&h, "Recipe 00"), "the first one shows");
}

/// A frame in which nothing changed walks no list, with a job picked and
/// with none, however many jobs there are.
#[test]
fn an_idle_frame_walks_no_list() {
    let dir = tempfile::tempdir().unwrap();
    let list: Vec<CutEntry> = (0..500)
        .map(|i| {
            entry(
                &format!("e{i}"),
                &format!("Job {i}"),
                "2026-12-01T10:00:00Z",
            )
        })
        .collect();
    let (_s, mut h, _log) = journal_of(&dir, list, vec![]);
    let idle = |h: &mut AppHarness| {
        h.run_plan();
        let before = app(h).ui.journal.list_walks();
        for _ in 0..5 {
            h.step();
        }
        app(h).ui.journal.list_walks() - before
    };
    assert_eq!(idle(&mut h), 0, "nothing picked");
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(picked(&h).len(), 1);
    assert_eq!(idle(&mut h), 0, "one picked");
}

/// A row says to a screen reader which job it is.
#[test]
fn a_row_has_a_name() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = jobs();
    list[1].recipe = Some("Red fox cards".into());
    let mut own = entry(
        "own",
        flatcraft_engine::job::DEFAULT_NAME,
        "2026-10-01T10:00:00Z",
    );
    own.path = None;
    list.push(own);
    let (_s, h, _log) = journal_of(&dir, list, vec![]);
    let tz = jiff::tz::TimeZone::system();
    let when = |at: &str| jn::list_when(at, &tz);
    let names: Vec<String> = h
        .query_all_by_role(Role::Row)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    let want = [
        format!(
            "Red fox cards, Recipe of Red fox, {}, Failed",
            when("2026-12-06T10:00:00Z")
        ),
        format!("Fox, {}, Done", when("2026-12-05T10:00:00Z")),
        format!("Unsaved design, {}, Done", when("2026-10-01T10:00:00Z")),
    ];
    for name in want {
        assert!(names.contains(&name), "{name}: {names:?}");
    }
}

/// A picture still being read when the person leaves is let go unseen.
#[test]
fn a_picture_that_comes_late_is_let_go() {
    let dir = tempfile::tempdir().unwrap();
    log_pictured(&dir, 4);
    let (_s, mut h) = window(&dir);
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let reads = Arc::new(Mutex::new(0));
    let n = reads.clone();
    let w = std::mem::take(&mut app_mut(&mut h).ui.journal);
    app_mut(&mut h).ui.journal = w.with_picture_reader(Arc::new(move |p| {
        *n.lock().unwrap() += 1;
        // Without a word any more it reads at once.
        wait.lock().unwrap().recv().ok();
        std::fs::read(p).ok()
    }));
    enter(&mut h);
    let r = reads.clone();
    step_until(&mut h, "a picture is read", |_| *r.lock().unwrap() > 0);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.step();
    drop(go);
    step_until(&mut h, "the read ended", |h| {
        !app(h).ui.journal.reads_pictures()
    });
    assert_eq!(app(&h).ui.journal.thumbs_held(), 0);
    enter(&mut h);
    step_until(&mut h, "they come on the next visit", |h| {
        app(h).ui.journal.thumbs_held() == 4
    });
}

/// A file that moved while the person was elsewhere is seen on the next
/// visit, without picking the job again.
#[test]
fn a_moved_file_is_seen_on_the_next_visit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Fox.flatcraft");
    std::fs::write(&path, b"zip").unwrap();
    let (_s, mut h, _log) = journal_of(&dir, vec![filed("f", "Fox", Some(&path))], vec![]);
    pick_only(&mut h, "Fox");
    assert!(!dimmed(&mut h, jn::SHOW_FILE));
    leave(&mut h, Workspace::Jobs);
    std::fs::remove_file(&path).unwrap();
    open(&mut h);
    assert_eq!(picked(&h), ["f"]);
    assert!(dimmed(&mut h, jn::SHOW_FILE));
}

/// Escape leaves the workspace as it is, the menus stay on, and a job that
/// begins to wait says so with the way to Jobs.
#[test]
fn the_journal_is_no_dialog() {
    use flatcraft::ui::toasts;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::import_square(&s);
    let machine = common::held::test_machine(&s);
    let start = Instant::now();
    let mut h = common::harness_sized(&dir, s.clone(), [1400.0, 900.0], 4, move |a| {
        a.with_clock(move || start)
    });
    h.run_plan();
    open(&mut h);
    assert!(!flatcraft::ui::modal_open(app(&h)));
    for cmd in [Cmd::Materials, Cmd::Journal, Cmd::Open, Cmd::Settings] {
        assert!(menu_enabled(&h, &cmd), "{cmd:?}");
    }
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Journal);
    let job = common::held::send(&s, &machine);
    step_until(&mut h, "the notice", |h| {
        h.query_by_label(toasts::SHOW_JOB).is_some()
    });
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(" waits for you on ")
            .next()
            .is_some()
    );
    h.get_by_role_and_label(Role::Button, toasts::SHOW_JOB)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    common::held::runner(&s).stop(job);
}

/// The Machines button of the app bar has nothing to open here, and its
/// card says where the machines that need the person are.
#[test]
fn the_machines_button_says_where_to_look() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir);
    open(&mut h);
    let name = flatcraft::ui::machines_panel::TITLE;
    assert!(
        h.get_by_role_and_label(Role::Button, name)
            .accesskit_node()
            .is_disabled()
    );
    assert!(card_shows(
        &mut h,
        name,
        "The Machines panel shows in Home, Layout and Prepare. Go to Machines to see your machines."
    ));
}

// ---------------------------------------------------------------- the way to the earlier job

/// `e` run again from the entry `of`.
fn again(mut e: CutEntry, of: &str) -> CutEntry {
    e.again_of = Some(of.into());
    e
}

/// Fox (a), its repeat (b) and a repeat of that (c).
fn repeats() -> Vec<CutEntry> {
    let day = |id: &str, d: u8| bladed(entry(id, "Fox", &format!("2026-12-{d}T10:00:00Z")));
    vec![
        day("a", 10),
        again(day("b", 11), "a"),
        again(day("c", 12), "b"),
    ]
}

/// The link to the job "Fox" sent at `date`.
fn fox_link(date: &str) -> String {
    let tz = jiff::tz::TimeZone::system();
    format!("Fox, {}", jn::list_when(date, &tz))
}

/// The rows as a screen reader hears them.
fn row_names(h: &AppHarness) -> Vec<String> {
    h.query_all_by_role(Role::Row)
        .filter_map(|n| n.accesskit_node().label())
        .collect()
}

/// How often the table shows the text `label`.
fn cells(h: &AppHarness, label: &str) -> usize {
    let table = app(h).ui.journal.rect.expect("the table is drawn");
    let detail = app(h).ui.journal.detail;
    h.query_all_by_role_and_label(Role::Label, label)
        .map(|n| n.rect().center())
        .filter(|c| table.contains(*c) && !detail.is_some_and(|d| d.contains(*c)))
        .count()
}

/// Whether the row whose name starts with `name` shows whole.
fn row_in_view(h: &AppHarness, name: &str) -> bool {
    let table = app(h).ui.journal.rect.expect("the table is drawn");
    h.query_all_by_role(Role::Row)
        .filter(|n| {
            let label = n.accesskit_node().label();
            label.is_some_and(|l| l.starts_with(name))
        })
        .any(|n| table.contains_rect(n.rect()))
}

fn search_text(h: &AppHarness) -> String {
    let field = node(h, Role::TextInput, jn::SEARCH_NAME);
    field.accesskit_node().value().unwrap_or_default()
}

#[test]
fn the_texts_of_the_earlier_job_are_as_written() {
    let texts = [
        jn::AGAIN_FROM,
        jn::AGAIN_FROM_CARD,
        jn::EARLIER_REMOVED_CARD,
        jn::EARLIER_GONE,
        jn::EARLIER_UNREAD,
        jn::MAYBE_ONE_STEP,
    ];
    assert_eq!(
        texts,
        [
            "Run again from",
            "Shows the earlier job that this one repeats, with its settings, its rating and your notes.",
            "You removed the earlier job. A click shows it in the list of removed jobs, where you can put it back.",
            "An earlier job that is not in the journal any more.",
            "An earlier job that is not in the journal any more, or in a part that could not be read.",
            "This job was run again from an earlier one, maybe only one step of it. The earlier job has the settings of all its steps: pick this job in the Journal and click the one after Run again from.",
        ]
    );
}

#[test]
fn a_repeated_job_says_so_and_leads_to_the_earlier_one() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, repeats(), vec![]);
    let tz = jiff::tz::TimeZone::system();
    let name = |mark: &str, d: u8| {
        let when = jn::list_when(&format!("2026-12-{d}T10:00:00Z"), &tz);
        format!("Fox, {mark}{when}, Done")
    };
    let want = [
        name("run again, ", 12),
        name("run again, ", 11),
        name("", 10),
    ];
    assert_eq!(row_names(&h), want);
    assert_eq!(cells(&h, "run again"), 2, "under the names of b and c");
    let (to_a, to_b) = (
        fox_link("2026-12-10T10:00:00Z"),
        fox_link("2026-12-11T10:00:00Z"),
    );
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(picked(&h), ["c"]);
    assert!(in_detail(&h, jn::AGAIN_FROM));
    assert!(detail_card(&mut h, &to_b, jn::AGAIN_FROM_CARD));
    // As a click on another row does: the fields start from the new pick.
    retype(&mut h, jn::NEW_NOTE, "half a no");
    detail_button(&mut h, &to_b).click();
    h.run_plan();
    assert_eq!(picked(&h), ["b"]);
    assert_eq!(detail_field(&mut h, jn::NEW_NOTE), "");
    assert_eq!(detail_field(&mut h, jn::RECIPE_NAME), "Fox");
    // The next one with Tab and Enter.
    node(&h, Role::TextInput, jn::SEARCH_NAME).click();
    h.run_plan();
    let mut reached = false;
    for _ in 0..40 {
        h.key_press(egui::Key::Tab);
        h.run_plan();
        reached = h
            .query_all_by_role_and_label(Role::Button, &to_a)
            .any(|n| n.accesskit_node().is_focused());
        if reached {
            break;
        }
    }
    assert!(reached, "Tab reaches the link");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(picked(&h), ["a"]);
    assert!(!in_detail(&h, jn::AGAIN_FROM), "a repeats none");
    // The pick is a pick like any other: the arrows go on from it.
    h.key_press(egui::Key::ArrowUp);
    h.run_plan();
    assert_eq!(picked(&h), ["b"]);
}

/// A repeat that is a recipe has both on the line under its name.
#[test]
fn a_repeated_recipe_says_both() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = repeats();
    list[1].recipe = Some("Best fox".into());
    let (_s, h, _log) = journal_of(&dir, list, vec![]);
    assert_eq!(cells(&h, "Best fox"), 1);
    assert_eq!(cells(&h, "Recipe of Fox, run again"), 1);
    assert_eq!(cells(&h, "run again"), 1, "c");
    let first = &row_names(&h)[0];
    assert!(
        first.starts_with("Best fox, Recipe of Fox, run again, "),
        "{first}"
    );
}

#[test]
fn the_link_arrives_through_filters() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = foxes(&dir, 60);
    let link = {
        let tz = jiff::tz::TimeZone::system();
        format!("Fox 59, {}", jn::list_when(&list[59].date, &tz))
    };
    list.push(again(
        bladed(entry("b", "Fox again", "2026-12-20T10:00:00Z")),
        "e59",
    ));
    let (_s, mut h) = window(&dir);
    movable_clock(&mut h, "2026-12-22T12:00:00Z");
    let read = Arc::new(Mutex::new(CutLog {
        entries: list,
        ..CutLog::default()
    }));
    shared_reader(&mut h, &read);
    open(&mut h);
    node(&h, Role::Button, jn::COL_DOCUMENT).click();
    h.run_plan();
    choose(&mut h, jn::FILTER_WHEN, "This month");
    retype(&mut h, jn::SEARCH_NAME, "again");
    assert_eq!(rows(&h), ["b"]);
    pick_only(&mut h, "Fox again");
    detail_button(&mut h, &link).click();
    h.run_plan();
    assert_eq!(picked(&h), ["e59"]);
    assert_eq!(rows(&h).len(), 61, "every filter is back");
    assert_eq!(search_text(&h), "");
    assert!(
        node(&h, Role::Button, jn::CLEAR_FILTERS)
            .accesskit_node()
            .is_disabled()
    );
    assert_eq!(arrow(&h, jn::COL_DOCUMENT).as_deref(), Some("^"));
    assert!(row_in_view(&h, "Fox 59"), "scrolled to");
    // Listed already, out of sight at the other end: the search stays.
    retype(&mut h, jn::SEARCH_NAME, "fox");
    node(&h, Role::Button, jn::COL_WHEN).click();
    h.run_plan();
    scroll_down(&mut h, -5000.0);
    h.run_plan();
    pick_only(&mut h, "Fox again");
    assert!(!row_in_view(&h, "Fox 59"));
    detail_button(&mut h, &link).click();
    h.run_plan();
    assert_eq!(picked(&h), ["e59"]);
    assert_eq!(search_text(&h), "fox");
    assert!(row_in_view(&h, "Fox 59"));
}

#[test]
fn a_removed_earlier_job_shows_in_the_removed_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = repeats();
    list[0].machine = Some("Cameo A".into());
    list[1].machine = Some("Cameo B".into());
    for e in &list {
        log(&dir, e);
    }
    let (s, mut h) = window(&dir);
    let gone = ["a".to_string()];
    s.lock().unwrap().remove_cut_entries(&gone).unwrap();
    open(&mut h);
    assert_eq!(rows(&h), ["c", "b"]);
    choose(&mut h, jn::FILTER_MACHINE, "Cameo B");
    assert_eq!(rows(&h), ["b"]);
    pick_only(&mut h, "Fox");
    let link = format!("{} (removed)", fox_link("2026-12-10T10:00:00Z"));
    assert!(detail_card(&mut h, &link, jn::EARLIER_REMOVED_CARD));
    detail_button(&mut h, &link).click();
    h.run_plan();
    assert_eq!((rows(&h), picked(&h)), (vec!["a".into()], vec!["a".into()]));
    // Show removed is on, and the filter that hid it is gone, from the
    // list of machines too.
    assert_eq!(
        choices(&mut h, jn::FILTER_MACHINE),
        [jn::ANY_MACHINE, "Cameo A"]
    );
    press(&mut h, jn::PUT_BACK);
    step_until(&mut h, "it is back", |h| rows(h).is_empty());
    h.run_plan();
    press(&mut h, jn::REMOVED);
    assert_eq!(rows(&h), ["c", "b", "a"]);
}

/// The other way round: a removed repeat of a job that is not removed.
#[test]
fn a_removed_repeat_leads_out_of_the_removed_list() {
    let dir = tempfile::tempdir().unwrap();
    for e in &repeats() {
        log(&dir, e);
    }
    let (s, mut h) = window(&dir);
    let gone = ["b".to_string()];
    s.lock().unwrap().remove_cut_entries(&gone).unwrap();
    open(&mut h);
    press(&mut h, jn::REMOVED);
    assert_eq!(rows(&h), ["b"]);
    pick_only(&mut h, "Fox");
    let link = fox_link("2026-12-10T10:00:00Z");
    detail_button(&mut h, &link).click();
    h.run_plan();
    assert_eq!(rows(&h), ["c", "a"]);
    assert_eq!(picked(&h), ["a"]);
}

#[test]
fn an_earlier_job_that_is_gone_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let e = again(filed("b", "Fox", None), "gone");
    let (_s, mut h, _log) = journal_of(&dir, vec![e], vec![]);
    pick_only(&mut h, "Fox");
    assert!(in_detail(&h, jn::AGAIN_FROM));
    assert!(in_detail(&h, jn::EARLIER_GONE));
    let rect = app(&h).ui.journal.detail.unwrap();
    let links: Vec<_> = h
        .query_all_by_role(Role::Button)
        .filter(|n| rect.contains(n.rect().center()))
        .filter_map(|n| n.accesskit_node().label())
        .filter(|l| l.starts_with("Fox, ") || l == jn::EARLIER_GONE)
        .collect();
    assert!(links.is_empty(), "{links:?}");
    // Read in part, the journal cannot know.
    let dir = tempfile::tempdir().unwrap();
    let e = again(filed("b", "Fox", None), "gone");
    let skipped = vec!["cut-log-2025.jsonl".to_string()];
    let (_s, mut h, _log) = journal_of(&dir, vec![e], skipped);
    pick_only(&mut h, "Fox");
    assert!(in_detail(&h, jn::EARLIER_UNREAD));
    assert!(!in_detail(&h, jn::EARLIER_GONE));
}

/// Lines as 0.1.0 and 0.3.0 wrote them, without `again_of`.
#[test]
fn an_old_log_shows_no_such_line() {
    let dir = tempfile::tempdir().unwrap();
    let old = r#"{"kind":"cut","id":"c-1","date":"2026-12-10T10:00:00Z","document":"Fox","plotter_id":"silhouette-cameo-2","plotter":"Silhouette Cameo 2","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":1200,"toolpaths":3,"cut_mm":400.0,"travel_mm":120.0},"target":{"kind":"usb"}}"#;
    let new = r#"{"kind":"cut","id":"c-3","date":"2026-12-19T10:00:00.250000000Z","document":"Bee","path":"/designs/Bee.flatcraft","plotter_id":"jinka-xl-pro-1351","plotter":"Jinka XL Pro 1351","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"roll","mat":"Roll","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":900,"toolpaths":2,"cut_mm":300.0,"travel_mm":80.0},"target":{"kind":"usb"},"machine_id":"m-fedcba9876543210","machine":"Jinka","end":{"state":"done"},"steps":[{"name":"Cut","tool":"blade","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","speed":5,"force":12,"passes":1,"state":"done","step_id":1,"material_type":"vinyl"}],"thumbnail":"c-3.png","unsaved_changes":true,"language":"hpgl","hpgl_speed":20}"#;
    std::fs::write(dir.path().join(cutlog::FILE), format!("{old}\n{new}\n")).unwrap();
    let (_s, mut h) = window(&dir);
    open(&mut h);
    assert_eq!(rows(&h), ["c-3", "c-1"]);
    assert_eq!(cells(&h, "run again"), 0);
    assert!(row_names(&h).iter().all(|n| !n.contains("run again")));
    for doc in ["Bee", "Fox"] {
        pick_only(&mut h, doc);
        assert!(in_detail(&h, jn::MAT), "{doc}");
        assert!(!in_detail(&h, jn::AGAIN_FROM), "{doc}");
    }
}

#[test]
fn a_job_without_a_file_is_an_unsaved_design() {
    let dir = tempfile::tempdir().unwrap();
    let own = flatcraft_engine::job::DEFAULT_NAME;
    let path = dir.path().join("flatcraft-job.flatcraft");
    let mut kept = filed("r", own, None);
    kept.recipe = Some("Best one".into());
    let mut named = filed("f", own, Some(&path));
    named.date = "2026-12-09T10:00:00Z".into();
    let mut later = again(filed("l", own, None), "u");
    later.date = "2026-12-11T10:00:00Z".into();
    let list = vec![filed("u", own, None), kept, named, later];
    let (_s, mut h, _log) = journal_of(&dir, list, vec![]);
    assert_eq!(rows(&h), ["r", "l", "u", "f"]);
    assert_eq!(cells(&h, "Unsaved design"), 2, "u and l");
    assert_eq!(cells(&h, "Recipe of Unsaved design"), 1);
    assert_eq!(cells(&h, own), 1, "the one with a file keeps its name");
    let starts = [
        "Best one, Recipe of Unsaved design, ",
        "Unsaved design, run again, ",
        "Unsaved design, ",
        "flatcraft-job, ",
    ];
    for (name, start) in row_names(&h).iter().zip(starts) {
        assert!(name.starts_with(start), "{name}");
    }
    let icon = |h: &AppHarness, of: &str| {
        let name = format!("Picture of {of}");
        h.query_all_by_label(&name).count()
    };
    assert_eq!((icon(&h, "Unsaved design"), icon(&h, own)), (3, 1));
    let tz = jiff::tz::TimeZone::system();
    let link = format!(
        "Unsaved design, {}",
        jn::list_when("2026-12-10T10:00:00Z", &tz)
    );
    for (title, field) in [
        ("Unsaved design", "Best one"),
        ("Unsaved design", "Unsaved design"),
        ("Unsaved design", "Unsaved design"),
        (own, own),
    ] {
        h.key_press(egui::Key::ArrowDown);
        h.run_plan();
        let id = picked(&h).concat();
        assert!(in_detail(&h, title), "{id}: {title}");
        assert_eq!(detail_field(&mut h, jn::RECIPE_NAME), field, "{id}");
        if id == "l" {
            detail_button(&mut h, &link);
        }
    }
}

#[test]
fn a_one_step_repeat_says_where_the_other_settings_are() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    two_steps(&s);
    let path = dir.path().join("Fox.flatcraft");
    exec(&s, "project.save", serde_json::json!({ "path": path }));
    let mut first = fox_job(Some(&path));
    first.id = "a".into();
    first.document = "Plain fox".into();
    let mut h = use_window(&dir, &s, vec![first, again(fox_job(Some(&path)), "a")]);
    let why = "This job had 1 steps and the open document has 2, so FlatCraft cannot tell which settings go where.";
    for (doc, detail) in [("Fox", Some(jn::MAYBE_ONE_STEP)), ("Plain fox", None)] {
        pick_only(&mut h, doc);
        use_it(&mut h, jn::USE);
        let t = app(&h).ui.toasts.last().unwrap();
        assert_eq!((t.text.as_str(), t.detail.as_deref()), (why, detail));
        open(&mut h);
    }
}

/// One half-written note per job stays while the Journal does something
/// else, and goes once it is added or emptied.
#[test]
fn each_job_keeps_its_half_written_note() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = repeats();
    list[2].document = "Owl".into();
    list[1].document = "Bee".into();
    let (_s, mut h, _log) = journal_of(&dir, list, vec![]);
    let note = |h: &mut AppHarness, doc: &str| {
        pick_only(h, doc);
        detail_field(h, jn::NEW_NOTE)
    };
    pick_only(&mut h, "Owl");
    retype(&mut h, jn::NEW_NOTE, "half an owl");
    assert_eq!(note(&mut h, "Bee"), "");
    retype(&mut h, jn::NEW_NOTE, "half a bee");
    // The link leads away from Bee, too.
    detail_button(&mut h, &fox_link("2026-12-10T10:00:00Z")).click();
    h.run_plan();
    assert_eq!(detail_field(&mut h, jn::NEW_NOTE), "");
    leave(&mut h, Workspace::Home);
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    h.run_plan();
    assert_eq!(note(&mut h, "Bee"), "half a bee");
    assert_eq!(note(&mut h, "Owl"), "half an owl");
    // An emptied one is gone.
    retype(&mut h, jn::NEW_NOTE, "");
    assert_eq!(note(&mut h, "Bee"), "half a bee");
    assert_eq!(note(&mut h, "Owl"), "");
}

/// Two designs: Fox opens slowly, then the person asks for Owl, which is
/// open already. Owl was asked for last, so it is in front at the end.
#[test]
fn the_last_click_decides_which_design_is_in_front() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let fox = saved_fox(&dir, &s);
    let owl = dir.path().join("Owl.flatcraft");
    std::fs::copy(&fox, &owl).unwrap();
    exec(&s, "project.open", serde_json::json!({ "path": owl }));
    let mut b = fox_job(Some(&owl));
    b.id = "o".into();
    b.document = "Owl".into();
    let mut h = use_window(&dir, &s, vec![fox_job(Some(&fox)), b]);
    let go = hold_opens(&mut h, |_| {});
    for doc in ["Fox", "Owl"] {
        app_mut(&mut h).ui.workspace = Workspace::Journal;
        pick_only_now(&mut h, doc);
        node(&h, Role::Button, jn::USE).click();
        for _ in 0..3 {
            h.step();
        }
    }
    for _ in 0..2 {
        let _ = go.send(());
    }
    step_until(&mut h, "both are done", |h| !app(h).long.busy());
    h.run_plan();
    let front = active_file(&s).unwrap();
    assert_eq!(front.file_name(), owl.file_name());
    assert_eq!(speed_force(&s), (Some(3), Some(15)));
}

/// Jobs come in between a pick and the frame that scrolls to it: the table
/// shows the picked row, not the one that stands in its old place.
#[test]
fn the_pick_scrolls_into_view_when_jobs_come_in() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = foxes(&dir, 60);
    let tz = jiff::tz::TimeZone::system();
    let link = format!("Fox 59, {}", jn::list_when(&list[59].date, &tz));
    for i in 0..8 {
        let mut t = entry(&format!("t{i}"), "Test run", "2026-12-24T10:00:00Z");
        t.target = Target::Test;
        list.push(t);
    }
    let repeat = bladed(entry("b", "Fox again", "2026-12-20T10:00:00Z"));
    list.push(again(repeat, "e59"));
    let (s, mut h, _log) = journal_of(&dir, list, vec![]);
    pick_only(&mut h, "Fox again");
    detail_button(&mut h, &link).click();
    for _ in 0..10 {
        if picked(&h) == ["e59"] {
            break;
        }
        h.step();
    }
    assert_eq!(picked(&h), ["e59"]);
    // The test jobs stand for jobs that end in this very moment.
    s.lock().unwrap().prefs.developer = true;
    h.run_plan();
    assert_eq!(rows(&h).len(), 69);
    assert!(row_in_view(&h, "Fox 59, "));
}

/// The search and the Document head go by the name the table shows; the
/// engine's own name of an unsaved design still finds it.
#[test]
fn an_unsaved_design_is_found_and_sorted_by_its_shown_name() {
    let dir = tempfile::tempdir().unwrap();
    let own = flatcraft_engine::job::DEFAULT_NAME;
    let list = vec![
        filed("u", own, None),
        filed("a", "Ant", None),
        filed("g", "Goose", None),
        filed("z", "Zebra", None),
    ];
    let (_s, mut h, _log) = journal_of(&dir, list, vec![]);
    retype(&mut h, jn::SEARCH_NAME, "unsaved");
    assert_eq!(rows(&h), ["u"]);
    retype(&mut h, jn::SEARCH_NAME, own);
    assert_eq!(rows(&h), ["u"]);
    retype(&mut h, jn::SEARCH_NAME, "");
    node(&h, Role::Button, jn::COL_DOCUMENT).click();
    h.run_plan();
    assert_eq!(rows(&h), ["a", "g", "u", "z"]);
}

/// A narrow table shortens the name of a recipe that was run again, never
/// the words "run again" after it. A screen reader hears the whole line.
#[test]
fn a_narrow_row_keeps_run_again() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = repeats();
    list[1].document = "Autumn leaves garland for the door".into();
    list[1].recipe = Some("Garland".into());
    let s = session(&dir);
    let mut h = common::harness_sized(&dir, s, [900.0, 600.0], 4, |a| a);
    let log = Arc::new(Mutex::new(CutLog {
        entries: list,
        ..CutLog::default()
    }));
    shared_reader(&mut h, &log);
    open(&mut h);
    let whole = "Recipe of Autumn leaves garland for the door, run again";
    assert_eq!(cells(&h, whole), 1);
    let drawn: Vec<(String, bool)> = common::painted(&h)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.galley.elided)),
            _ => None,
        })
        .filter(|(t, _)| t.starts_with("Recipe of A"))
        .collect();
    let [(line, elided)] = drawn.as_slice() else {
        panic!("{drawn:?}");
    };
    assert!(line.ends_with("\u{2026}, run again"), "{line}");
    assert!(!elided, "{line}");
}

/// Tab reaches the table as one control, with a ring around it; then the
/// arrows move the pick, and the next Tab goes on.
#[test]
fn tab_reaches_the_table_and_the_arrows_move_the_pick() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    let on_table = |h: &AppHarness| {
        node(h, Role::ListBox, Workspace::Journal.name())
            .accesskit_node()
            .is_focused()
    };
    let ring = |h: &AppHarness| {
        let table = node(h, Role::ListBox, Workspace::Journal.name()).rect();
        let stroke = h.ctx.global_style().visuals.selection.stroke;
        common::painted(h)
            .iter()
            .any(|s| matches!(s, egui::Shape::Rect(r) if r.rect == table && r.stroke == stroke))
    };
    node(&h, Role::TextInput, jn::SEARCH_NAME).click();
    h.run_plan();
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert!(picked(&h).is_empty(), "the field has the arrows");
    assert!(!ring(&h));
    let mut tabs = 0;
    while !on_table(&h) {
        assert!(tabs < 40, "Tab never reaches the table");
        tabs += 1;
        h.key_press(egui::Key::Tab);
        h.run_plan();
    }
    assert!(ring(&h));
    for want in ["cal", "bee", "redfox"] {
        h.key_press(egui::Key::ArrowDown);
        h.run_plan();
        assert_eq!(picked(&h), [want]);
        assert!(on_table(&h), "{want}: the arrows leave the table");
    }
    h.key_press(egui::Key::ArrowUp);
    h.run_plan();
    assert_eq!(picked(&h), ["bee"]);
    assert!(on_table(&h), "the arrows leave the table");
    h.key_press(egui::Key::Tab);
    h.run_plan();
    assert!(!on_table(&h) && !ring(&h));
}

/// The link to a removed job turns Show removed on and leaves a filter
/// alone that the job passes.
#[test]
fn the_link_keeps_a_filter_that_fits() {
    let dir = tempfile::tempdir().unwrap();
    let list = repeats();
    for e in &list {
        log(&dir, e);
    }
    let (s, mut h) = window(&dir);
    let gone = ["a".to_string()];
    s.lock().unwrap().remove_cut_entries(&gone).unwrap();
    open(&mut h);
    retype(&mut h, jn::SEARCH_NAME, "fox");
    choose(&mut h, jn::FILTER_MACHINE, "File Output");
    h.key_press(egui::Key::Escape);
    h.run_plan();
    let row = h
        .query_all_by_role(Role::Row)
        .last()
        .expect("the row of b")
        .rect();
    h.hover_at(row.left_center() + egui::vec2(60.0, 0.0));
    h.drag_at(row.left_center() + egui::vec2(60.0, 0.0));
    h.drop_at(row.left_center() + egui::vec2(60.0, 0.0));
    h.run_plan();
    assert_eq!(picked(&h), ["b"]);
    let link = format!("{} (removed)", fox_link("2026-12-10T10:00:00Z"));
    detail_button(&mut h, &link).click();
    h.run_plan();
    assert_eq!((rows(&h), picked(&h)), (vec!["a".into()], vec!["a".into()]));
    assert_eq!(search_text(&h), "fox");
    let machine = node(&h, Role::ComboBox, jn::FILTER_MACHINE);
    assert_eq!(
        machine.accesskit_node().value().as_deref(),
        Some("File Output")
    );
}

/// The link leaves the anchor on the job it went to: a Shift-click picks
/// from there.
#[test]
fn a_shift_click_after_the_link_picks_from_there() {
    let dir = tempfile::tempdir().unwrap();
    let mut list = repeats();
    list[2].document = "Owl".into();
    list[1].document = "Bee".into();
    let (_s, mut h, _log) = journal_of(&dir, list, vec![]);
    pick_only(&mut h, "Bee");
    detail_button(&mut h, &fox_link("2026-12-10T10:00:00Z")).click();
    h.run_plan();
    assert_eq!(picked(&h), ["a"]);
    pick_row(&mut h, "Owl", egui::Modifiers::SHIFT);
    assert_eq!(picked(&h), ["c", "b", "a"]);
}

/// The link shows the focus by its underline, and Tab scrolls the details
/// to it.
#[test]
fn the_link_shows_the_focus() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = common::harness_sized(&dir, s, [900.0, 600.0], 4, |a| a);
    let log = Arc::new(Mutex::new(CutLog {
        entries: repeats(),
        ..CutLog::default()
    }));
    shared_reader(&mut h, &log);
    open(&mut h);
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    let link = fox_link("2026-12-11T10:00:00Z");
    let underlined = |h: &AppHarness| {
        common::painted(h).iter().any(|s| match s {
            egui::Shape::Text(t) if t.galley.text() == link => {
                let format = &t.galley.job.sections[0].format;
                format.underline != egui::Stroke::NONE
            }
            _ => false,
        })
    };
    h.hover_at(egui::pos2(1.0, 1.0));
    // To the foot of the details, so the link is out of view.
    reveal(&mut h, Role::Button, jn::ADD_NOTE);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    assert!(!underlined(&h));
    node(&h, Role::TextInput, jn::SEARCH_NAME).click();
    h.run_plan();
    let focused = |h: &AppHarness| {
        h.query_all_by_role_and_label(Role::Button, &link)
            .find(|n| n.accesskit_node().is_focused())
            .map(|n| n.rect())
    };
    for _ in 0..40 {
        if focused(&h).is_some() {
            break;
        }
        h.key_press(egui::Key::Tab);
        h.run_plan();
    }
    let at = focused(&h).expect("Tab reaches the link");
    let detail = app(&h).ui.journal.detail.unwrap();
    assert!(detail.contains_rect(at), "{at:?} in {detail:?}");
    assert!(underlined(&h));
}

/// The person leaves the Journal before the disk says whether the picked
/// job's file is there: the answer is taken elsewhere too, nothing is asked
/// there, and it counts when they come back.
#[test]
fn a_file_look_ends_in_another_workspace() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("Fox.flatcraft");
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let mut h = common::harness_sized(&dir, s, [1400.0, 900.0], 4, |a| a);
    let w = std::mem::take(&mut app_mut(&mut h).ui.journal);
    app_mut(&mut h).ui.journal = w.with_file_check(Arc::new(move |_| {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        wait.lock().unwrap().recv().is_ok()
    }));
    let log = Arc::new(Mutex::new(CutLog {
        entries: vec![fox_job(Some(&path))],
        ..CutLog::default()
    }));
    shared_reader(&mut h, &log);
    enter(&mut h);
    step_until(&mut h, "the journal is read", |h| {
        !app(h).ui.journal.loading()
    });
    h.key_press(egui::Key::ArrowDown);
    step_until(&mut h, "the look runs", |h| {
        app(h).ui.journal.looks_for_files()
    });
    assert!(common::workers(app(&h)).contains(&"journal files"));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.step();
    go.send(()).unwrap();
    step_until(&mut h, "the answer is taken in Prepare", |h| {
        !app(h).ui.journal.looks_for_files()
    });
    h.run_plan();
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// Undo in the fields of the details brings back words of this job only.
#[test]
fn undo_in_a_field_stays_with_its_job() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _log) = journal_of(&dir, jobs(), vec![]);
    for field in [jn::NEW_NOTE, jn::RECIPE_NAME] {
        pick_only(&mut h, "Bee");
        let start = detail_field(&mut h, field);
        retype(&mut h, field, "words of the bee");
        pick_only(&mut h, "Owl");
        let owl = detail_field(&mut h, field);
        reveal(&mut h, Role::TextInput, field);
        node(&h, Role::TextInput, field).click();
        h.run_plan();
        for _ in 0..4 {
            h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::Z);
            h.run_plan();
            assert_eq!(detail_field(&mut h, field), owl, "{field}, was {start}");
        }
    }
}

/// The ladder of a machine with several blades: the blade it was cut with
/// is new. One that is not in the list any more is named once.
#[test]
fn a_new_blade_for_a_ladder_is_the_blade_of_the_ladder() {
    use flatcraft_materials::record::CutResult;
    for removed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h) = window(&dir);
        let (machine, wide) = common::jinka_with_blade(&s, 0.9);
        let first = {
            let mut s = s.lock().unwrap();
            let first = s.machines.get(&machine).unwrap().tools[0].id.clone();
            s.put_tool_in(&machine, &first).unwrap();
            if removed {
                s.remove_tool(&machine, &wide).unwrap();
            }
            // Marks of a while ago.
            let mut all = flatcraft_engine::machines::Machines::load(dir.path());
            let m = all.list.iter_mut().find(|m| m.id == machine).unwrap();
            for t in &mut m.tools {
                t.new_blade_at = Some("2026-01-01T00:00:00Z".into());
            }
            all.save(dir.path()).unwrap();
            s.machines = all;
            first
        };
        let mut e = bladed(entry("lad", "Ladder", "2026-12-10T10:00:00Z"));
        e.machine_id = Some(machine.clone());
        let ladder = flatcraft_core::test_pattern::Ladder {
            start_force: 6,
            step: 2,
            count: 2,
        };
        let mut run = e.steps[0].clone();
        run.blade = Some(wide.clone());
        run.ladder = Some(ladder);
        e.steps = (ladder.forces().into_iter())
            .map(|force| cutlog::LoggedStep {
                force,
                ..run.clone()
            })
            .collect();
        archive(&dir, 2025, std::slice::from_ref(&e));
        let marks = || {
            let s = s.lock().unwrap();
            let m = s.machines.get(&machine).unwrap();
            let of = |id: &str| m.tool(id).and_then(|t| t.new_blade_at.clone());
            (of(&first), of(&wide))
        };
        let was = marks();
        let ctx = h.ctx.clone();
        app_mut(&mut h).apply(
            &ctx,
            vec![Action::RecordOutcome {
                entry: e.id.clone(),
                blocks: Vec::new(),
                ladders: vec![(0, vec![(6, Some(CutResult::Worked)), (8, None)])],
                note: String::new(),
                new_blade: true,
                loaded: Some(Box::new(e.clone())),
            }],
        );
        let is = marks();
        assert_eq!(is.0, was.0, "the other blade");
        assert_eq!(is.1 != was.1, !removed);
        let toasts = &app(&h).ui.toasts;
        let said = |t: &str| {
            toasts
                .iter()
                .map(|x| x.text.matches(t).count())
                .sum::<usize>()
        };
        assert_eq!(said("The new blade was not noted:"), usize::from(removed));
        assert_eq!(
            said("does not have that blade any more."),
            usize::from(removed)
        );
    }
}

/// A job put another blade in: the window knows it in its next frame,
/// also while it is covered and without a command.
#[test]
fn the_window_follows_the_tool_a_job_put_in() {
    use flatcraft_engine::jobs::JobState;
    use flatcraft_engine::session::Origin;
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir);
    let (machine, wide) = common::jinka_with_blade(&s, 0.9);
    common::import_square(&s);
    let job = {
        let mut g = s.lock().unwrap();
        let first = g.machines.get(&machine).unwrap().tools[0].id.clone();
        g.put_tool_in(&machine, &first).unwrap();
        g.doc_mut().document.job.steps[0].tool_id = Some(wide.clone());
        let m = g.machines.get(&machine).unwrap().clone();
        flatcraft_engine::jobs::freeze(&g, g.doc().id(), &m, None, None).unwrap()
    };
    // Every machine is a fake one that is let go at once.
    let hold = common::held::Hold::default();
    hold.release();
    let runner = {
        let mut g = s.lock().unwrap();
        g.use_transports(Box::new(common::held::HoldAll(hold)));
        g.jobs.clone()
    };
    let id = runner.submit(job);
    let until = |done: &dyn Fn(&JobState) -> bool| {
        let begin = Instant::now();
        while !done(&runner.get(id).unwrap().state) {
            assert!(begin.elapsed() < Duration::from_secs(10));
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    until(&|s| matches!(s, JobState::Waiting(_)));
    runner.start(id, Origin::User, false).unwrap();
    until(&|s| *s == JobState::Done);
    let is_in = || {
        let g = s.lock().unwrap();
        g.machines.get(&machine).unwrap().blade.clone()
    };
    assert_ne!(is_in().as_deref(), Some(&*wide), "nobody asked yet");
    // All that eframe runs of a covered window. A shown one may have asked
    // with a command of its own.
    let ctx = h.ctx.clone();
    let mut frame = eframe::Frame::_new_kittest();
    eframe::App::logic(app_mut(&mut h), &ctx, &mut frame);
    assert_eq!(is_in().as_deref(), Some(&*wide));
}
