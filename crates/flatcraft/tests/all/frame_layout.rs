//! Golden layout of the workspaces (Home, Arrange, Send, Jobs, Journal,
//! Materials, Machines) at
//! three window widths: one line per labelled accesskit node with its
//! role, label and rect, plus the canvas, Jobs preview and Machines rects.
//!
//! The goldens in `tests/frame_layout/` are permanent. A task that changes
//! a screen on purpose re-blesses them with
//! `FLATCRAFT_BLESS_FRAME=1 cargo nextest run -p flatcraft --test all frame_layout::`
//! and the reviewer reads the diff.
//!
//! This is a layout dump and not a picture: kittest image snapshots need
//! the `wgpu` feature, which only `cargo xtask readme-shots` turns on. The
//! app bar and the shortcut names differ per OS, so the goldens are
//! blessed and checked on macOS only.
#![cfg_attr(not(target_os = "macos"), allow(unused))]

use crate::common;
use common::{
    AppHarness, app, app_mut, harness_sized, import_square, session, settle, wait_for_source_check,
};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::{Workspace, rails::SidePanel};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

fn golden(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/frame_layout")
        .join(format!("{name}.txt"))
}

fn r(v: f32) -> String {
    format!("{}", v.round())
}

fn rect(rc: egui::Rect) -> String {
    format!(
        "{} {} {} {}",
        r(rc.min.x),
        r(rc.min.y),
        r(rc.max.x),
        r(rc.max.y)
    )
}

fn opt(rc: Option<egui::Rect>) -> String {
    rc.map_or("none".into(), rect)
}

fn normalise(s: &str, dir: &Path) -> String {
    let mut out = s.to_string();
    let plain = dir.to_string_lossy().to_string();
    let mut forms = vec![plain.clone()];
    if let Ok(c) = dir.canonicalize() {
        forms.push(c.to_string_lossy().to_string());
    }
    // Longest first: the canonical form contains the plain one.
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    for f in forms {
        out = out.replace(&f, "<dir>");
    }
    out.replace(env!("CARGO_PKG_VERSION"), "<version>")
        .replace('\n', " ")
}

fn fingerprint(h: &AppHarness, dir: &Path) -> String {
    let a = app(h);
    let debug = if a.ui.show_debug {
        a.ui.debug.window_rect
    } else {
        None
    };
    let mut out = String::new();
    for n in h.query_all_by(|_| true) {
        let Some(label) = n.accesskit_node().label() else {
            continue;
        };
        let rc = n.rect();
        if debug.is_some_and(|d| d.contains_rect(rc)) {
            continue;
        }
        let _ = writeln!(
            out,
            "{:?}\t{}\t{}",
            n.accesskit_node().role(),
            normalise(&label, dir),
            rect(rc)
        );
    }
    let _ = writeln!(out, "canvas.prepare\t{}", rect(a.ui.prepare.canvas_rect));
    let _ = writeln!(out, "canvas.cut\t{}", rect(a.ui.cut.canvas_rect));
    let _ = writeln!(out, "canvas.jobs\t{}", opt(a.ui.jobs.preview.rect));
    let _ = writeln!(out, "machines.rect\t{}", opt(a.ui.machines.rect));
    let _ = writeln!(out, "machines.rail\t{}", opt(a.ui.machines.rail));
    if debug.is_some() {
        let _ = writeln!(out, "debug.window\t{}", opt(debug));
    }
    out
}

/// The head of a line (role and label) and its coordinates.
fn split(line: &str) -> (String, Vec<f32>) {
    let (head, nums) = line.rsplit_once('\t').unwrap_or((line, ""));
    let nums = nums
        .split(' ')
        .filter_map(|v| v.parse::<f32>().ok())
        .collect();
    (head.to_string(), nums)
}

fn check(name: &str, h: &AppHarness, dir: &Path) {
    let got = fingerprint(h, dir);
    let path = golden(name);
    if std::env::var_os("FLATCRAFT_BLESS_FRAME").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, &got).unwrap();
        return;
    }
    let want = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; bless with FLATCRAFT_BLESS_FRAME=1",
            path.display()
        )
    });
    let (g, w): (Vec<_>, Vec<_>) = (got.lines().collect(), want.lines().collect());
    let mut diffs = Vec::new();
    for i in 0..g.len().max(w.len()) {
        let (a, b) = (g.get(i), w.get(i));
        let same = match (a, b) {
            (Some(a), Some(b)) => {
                let ((ha, na), (hb, nb)) = (split(a), split(b));
                ha == hb
                    && na.len() == nb.len()
                    && na
                        .iter()
                        .zip(&nb)
                        .all(|(x, y)| (x - y).abs() <= 1.0 || (x.is_infinite() && x == y))
            }
            _ => false,
        };
        if !same {
            diffs.push(format!(
                "line {}:\n  want {}\n  got  {}",
                i + 1,
                b.unwrap_or(&"(none)"),
                a.unwrap_or(&"(none)")
            ));
        }
    }
    assert!(
        diffs.is_empty(),
        "{name}: {} of {}/{} lines differ\n{}",
        diffs.len(),
        w.len(),
        g.len(),
        diffs.join("\n")
    );
}

fn scenario(name: &str, w: f32, ws: Workspace, setup: impl FnOnce(&mut AppHarness)) {
    scenario_clocked(name, w, ws, |h, _| setup(h));
}

/// The window's clock, moved by hand.
type Clock = std::sync::Arc<std::sync::Mutex<std::time::Instant>>;

/// [`scenario`] with the window's clock in the test's hand.
fn scenario_clocked(
    name: &str,
    w: f32,
    ws: Workspace,
    setup: impl FnOnce(&mut AppHarness, &Clock),
) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let clock: Clock = std::sync::Arc::new(std::sync::Mutex::new(std::time::Instant::now()));
    let c = clock.clone();
    let mut h = harness_sized(&dir, s.clone(), [w, 900.0], 8, move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    // A workspace that shows the document gets a square to show; Jobs
    // starts from a fresh session.
    if flatcraft::ui::frame::row(ws).document {
        import_square(&s);
    }
    app_mut(&mut h).ui.workspace = ws;
    setup(&mut h, &clock);
    wait_for_source_check(&mut h);
    settle(&mut h);
    check(name, &h, dir.path());
}

macro_rules! t {
    ($f:ident, $name:literal, $w:expr, $ws:expr) => {
        #[test]
        #[cfg_attr(not(target_os = "macos"), ignore = "goldens are blessed on macOS")]
        fn $f() {
            scenario($name, $w, $ws, |_| {});
        }
    };
}

t!(home_1000, "home_1000", 1000.0, Workspace::Home);
t!(home_1400, "home_1400", 1400.0, Workspace::Home);
t!(home_1700, "home_1700", 1700.0, Workspace::Home);
t!(arrange_1000, "arrange_1000", 1000.0, Workspace::Layout);
t!(arrange_1400, "arrange_1400", 1400.0, Workspace::Layout);
t!(arrange_1700, "arrange_1700", 1700.0, Workspace::Layout);
t!(send_1000, "send_1000", 1000.0, Workspace::Prepare);
t!(send_1400, "send_1400", 1400.0, Workspace::Prepare);
t!(send_1700, "send_1700", 1700.0, Workspace::Prepare);
t!(jobs_1000, "jobs_1000", 1000.0, Workspace::Jobs);
t!(jobs_1400, "jobs_1400", 1400.0, Workspace::Jobs);
t!(jobs_1700, "jobs_1700", 1700.0, Workspace::Jobs);
t!(journal_1000, "journal_1000", 1000.0, Workspace::Journal);
t!(journal_1400, "journal_1400", 1400.0, Workspace::Journal);
t!(journal_1700, "journal_1700", 1700.0, Workspace::Journal);
t!(
    materials_1000,
    "materials_1000",
    1000.0,
    Workspace::Materials
);
t!(
    materials_1400,
    "materials_1400",
    1400.0,
    Workspace::Materials
);
t!(
    materials_1700,
    "materials_1700",
    1700.0,
    Workspace::Materials
);
t!(machines_1000, "machines_1000", 1000.0, Workspace::Machines);
t!(machines_1400, "machines_1400", 1400.0, Workspace::Machines);
t!(machines_1700, "machines_1700", 1700.0, Workspace::Machines);

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "goldens are blessed on macOS")]
fn arrange_objects_folded_1400() {
    scenario(
        "arrange_objects_folded_1400",
        1400.0,
        Workspace::Layout,
        |h| {
            app_mut(h)
                .ui
                .prepare
                .panels
                .set_collapsed(SidePanel::Objects, true)
        },
    );
}

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "goldens are blessed on macOS")]
fn send_debug_1400() {
    scenario("send_debug_1400", 1400.0, Workspace::Prepare, |h| {
        app_mut(h).ui.show_debug = true
    });
}

/// The person's send of the active document to the test machine `m`,
/// from another thread, as the window never holds the session lock.
fn send_to(s: &flatcraft_mcp::SharedSession, m: &str) -> flatcraft_engine::jobs::JobId {
    let (s2, m) = (s.clone(), m.to_string());
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            serde_json::json!({ "machine_id": m }),
            flatcraft_engine::session::Origin::User,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    flatcraft_engine::jobs::JobId(r["job_id"].as_u64().unwrap())
}

/// Waits for the card of `job`'s start check and moves past its quiet
/// moment.
fn card_shown(h: &mut AppHarness, clock: &Clock, job: flatcraft_engine::jobs::JobId) {
    use common::RunPlan as _;
    common::jobs::step_until(h, "the start check card", |h| {
        app(h).ui.start_check.card(job).is_some()
    });
    h.run_plan();
    *clock.lock().unwrap() +=
        flatcraft::ui::start_check::QUIET + std::time::Duration::from_millis(1);
    h.run_plan();
}

/// Jobs with two jobs of the test machine: one done, one waiting at its
/// start check (the person said Not now: its card is folded).
#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "goldens are blessed on macOS")]
fn jobs_two_jobs_1400() {
    use common::RunPlan as _;
    use common::jobs::{step_until, test_machine};
    use egui::accesskit::Role;
    use flatcraft::ui::start_check::NOT_NOW;
    use flatcraft_engine::jobs::state::JobState;
    use flatcraft_engine::session::Origin;
    scenario_clocked("jobs_two_jobs_1400", 1400.0, Workspace::Jobs, |h, clock| {
        let s = app(h).session.clone();
        import_square(&s);
        let machine = test_machine(&s);
        // The test machine sleeps through the estimated time of a job, 8 s
        // here; this one ends its jobs at once.
        let at_once = common::held::Hold::default();
        at_once.release();
        s.lock().unwrap().use_transports(Box::new(at_once));
        let runner = s.lock().unwrap().jobs.clone();
        let done = send_to(&s, &machine.0);
        runner.start(done, Origin::User, false).unwrap();
        step_until(h, "the first job is done", |_| {
            runner.get(done).is_some_and(|j| j.state == JobState::Done)
        });
        let waiting = send_to(&s, &machine.0);
        card_shown(h, clock, waiting);
        // Not now: the card folds and the job keeps waiting.
        h.get_by_role_and_label(Role::Button, NOT_NOW)
            .scroll_to_me();
        h.run_plan();
        h.get_by_role_and_label(Role::Button, NOT_NOW).click();
        h.run_plan();
        assert!(app(h).ui.start_check.folded(waiting));
        assert!(matches!(
            runner.get(waiting).unwrap().state,
            JobState::Waiting(_)
        ));
        app_mut(h).ui.toasts.clear();
        app_mut(h).ui.outcome = None;
        h.run_plan();
    });
}

/// Jobs with a test-machine job at its start check: the card under its
/// step, the Jobs panel shown whatever the width.
fn jobs_waiting(name: &str, w: f32) {
    scenario_clocked(name, w, Workspace::Jobs, |h, clock| {
        let s = app(h).session.clone();
        import_square(&s);
        let machine = common::jobs::test_machine(&s);
        let waiting = send_to(&s, &machine.0);
        card_shown(h, clock, waiting);
        app_mut(h).ui.toasts.clear();
    });
}

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "goldens are blessed on macOS")]
fn jobs_waiting_1000() {
    jobs_waiting("jobs_waiting_1000", 1000.0);
}

#[test]
#[cfg_attr(not(target_os = "macos"), ignore = "goldens are blessed on macOS")]
fn jobs_waiting_1400() {
    jobs_waiting("jobs_waiting_1400", 1400.0);
}
