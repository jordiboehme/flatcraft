//! The jobs list window: every job of this run and the cut log's
//! history in one table, with filters and the row actions.

mod common;
use common::RunPlan;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{AppHarness, FakeRevealer, app, app_mut, harness_with, import_square, session};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::jobs as jb;
use flatcraft::ui::jobs_window as jw;
use flatcraft::ui::machines_panel as panel;
use flatcraft::ui::outcome;
use flatcraft::ui::start_check;
use flatcraft_core::document::CutStrategy;
use flatcraft_device::PresetInfo;
use flatcraft_engine::cutlog::{self, CutEntry, CutLanguage, JobEnd, JobSize, LoggedStep, Target};
use flatcraft_engine::jobs::state::{CheckReason, JobState, JobView};
use flatcraft_engine::jobs::{JobId, JobRunner};
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::prefs::JobsListLimit;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

// ---------------------------------------------------------------- helpers

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

fn runner(s: &SharedSession) -> Arc<JobRunner> {
    s.lock().unwrap().jobs.clone()
}

fn job(s: &SharedSession, id: JobId) -> JobView {
    runner(s).get(id).unwrap()
}

/// The test machine "Workbench test", with the developer switch on and
/// the document on its preset.
/// The tab of the unsaved design these tests send.
const UNSAVED_TAB: &str = "Untitled 1";

fn test_machine(s: &SharedSession) -> MachineId {
    let mut g = s.lock().unwrap();
    g.prefs.developer = true;
    let info = PresetInfo {
        id: "test-machine".into(),
        name: "Workbench test".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let dir = g.config_dir.clone();
    let mut id = None;
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
        id = Some(m.add(&info, info.id != "test-machine"))
    });
    written.unwrap();
    g.machines = fresh;
    drop(g);
    run(s, "job.set_plotter", json!({ "id": "test-machine" }));
    run(s, "job.set_material", json!({ "id": "cardstock-light" }));
    id.unwrap()
}

/// A send of the person to `machine`. Returns the job.
fn send(s: &SharedSession, machine: &MachineId) -> JobId {
    let s2 = s.clone();
    let m = machine.0.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": m }),
            Origin::User,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    JobId(r["job_id"].as_u64().unwrap())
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

/// Holds every test machine step at 42% until it is let go, honouring
/// pause and stop like a plotter between commands.
#[derive(Clone, Default)]
struct Hold(Arc<AtomicBool>, Arc<AtomicU64>);

impl Hold {
    /// The held step reports one more point of progress.
    fn tick(&self) {
        self.1.fetch_add(1, Ordering::SeqCst);
    }
}

struct HeldTransport(Arc<AtomicBool>, Arc<AtomicU64>);

impl flatcraft_device::Transport for HeldTransport {
    fn send_job(
        &mut self,
        job: &flatcraft_device::gpgl::CheckedJob,
        _name: &str,
        _log: &mut flatcraft_device::bytelog::ByteLog,
        ctl: &mut dyn flatcraft_device::RunControl,
    ) -> Result<flatcraft_device::SendReport, flatcraft_device::TransportError> {
        ctl.progress(0.42);
        let mut ticked = 0;
        while !self.0.load(Ordering::SeqCst) {
            let ticks = self.1.load(Ordering::SeqCst);
            if ticks != ticked {
                ticked = ticks;
                ctl.progress((42.5 + ticks as f64) / 100.0);
            }
            if ctl.checkpoint() == flatcraft_device::Checkpoint::Stop {
                return Err(flatcraft_device::TransportError::Stopped);
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        ctl.progress(1.0);
        Ok(flatcraft_device::SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl flatcraft_engine::jobs::TransportFactory for Hold {
    fn open(
        &self,
        machine: &flatcraft_engine::machines::Machine,
        profile: &flatcraft_device::PlotterProfile,
        folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        if profile.transport == flatcraft_device::TransportSpec::Test {
            return Ok(Box::new(HeldTransport(self.0.clone(), self.1.clone())));
        }
        flatcraft_engine::jobs::runner::DeviceTransports.open(machine, profile, folder, estimate_s)
    }
}

/// Lets the held steps go when a test ends, so no worker outlives it.
struct LetGo(Hold);

impl Drop for LetGo {
    fn drop(&mut self) {
        self.0.0.store(true, Ordering::SeqCst);
    }
}

/// A window with a square on the test machine, its steps held at 42%,
/// and a running job of the person on it.
fn running_window() -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    MachineId,
    JobId,
    LetGo,
) {
    let (dir, s, h, machine, id, go, _clock) = running_window_sized([1400.0, 900.0]);
    (dir, s, h, machine, id, go)
}

/// The window's clock, moved by hand.
type Clock = Arc<Mutex<Instant>>;

/// [`running_window`] in a window of `size`, with its clock.
fn running_window_sized(
    size: [f32; 2],
) -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    MachineId,
    JobId,
    LetGo,
    Clock,
) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = test_machine(&s);
    let hold = Hold::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = common::harness_sized(&dir, s.clone(), size, 4, move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    h.run_plan();
    let id = send(&s, &machine);
    runner(&s).start(id, Origin::User, false).unwrap();
    step_until(
        &mut h,
        "the job runs at 42%",
        |_| matches!(job(&s, id).state, JobState::Running { progress, .. } if progress > 0.4),
    );
    h.run_plan();
    (dir, s, h, machine, id, LetGo(hold), clock)
}

/// A cut log entry named `document`, ended `end`, on `target`, at
/// `date`.
fn entry(id: &str, document: &str, target: Target, end: JobEnd, date: &str) -> CutEntry {
    CutEntry {
        id: id.into(),
        date: date.into(),
        document: document.into(),
        path: None,
        plotter_id: "silhouette-cameo-2".into(),
        plotter: "Silhouette Cameo 2".into(),
        material_id: "adhesive-vinyl-permanent".into(),
        material: "Adhesive vinyl".into(),
        mat_id: "standard".into(),
        mat: "Standard mat".into(),
        speed: 5,
        force: 10,
        passes: 1,
        strategy: CutStrategy::default(),
        keep_mode: None,
        size: JobSize {
            bytes: 10,
            toolpaths: 1,
            cut_mm: 10.0,
            travel_mm: 5.0,
        },
        target,
        calibration: None,
        machine_id: None,
        machine: Some("Cameo in the attic".into()),
        end: Some(end),
        // One blade step: a cut that can be rated.
        steps: vec![LoggedStep {
            name: "Step 1".into(),
            tool: flatcraft_core::document::Tool::Blade,
            material_id: "adhesive-vinyl-permanent".into(),
            material: "Adhesive vinyl".into(),
            speed: 5,
            force: 10,
            passes: 1,
            state: flatcraft_engine::jobs::StepState::Done,
            blade: None,
            blade_depth: None,
            cut_intent: None,
            ladder: None,
            step_id: Some(1),
            material_type: "adhesive-vinyl-permanent".into(),
            bounds: None,
            material_colour: None,
        }],
        thumbnail: None,
        blade: None,
        blade_depth: None,
        cut_intent: None,
        blade_cut_m: None,
        unsaved_changes: false,
        language: CutLanguage::Gpgl,
        hpgl_speed: None,
        rating: None,
        recipe: None,
        notes: Vec::new(),
    }
}

fn log(dir: &tempfile::TempDir, e: &CutEntry) {
    cutlog::append(dir.path(), e).unwrap();
}

/// A window on a session without jobs of this run.
fn plain_window(
    dir: &tempfile::TempDir,
    setup: impl FnOnce(flatcraft::ui::FlatCraftApp) -> flatcraft::ui::FlatCraftApp,
) -> (SharedSession, AppHarness) {
    let s = session(dir);
    let mut h = harness_with(dir, s.clone(), setup);
    h.run_plan();
    (s, h)
}

/// Opens the jobs list from the Machines panel's footer.
fn open_from_panel(h: &mut AppHarness) {
    if !app(h).machines_open() {
        let label = panel::indicator_label(&app(h).ui.machines.counts());
        h.get_by_role_and_label(Role::Button, &label).click();
        h.run_plan();
    }
    let all = h
        .root()
        .children_recursive()
        .find(|n| {
            n.accesskit_node().role() == Role::Button
                && n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.starts_with("All jobs ("))
        })
        .expect("the panel's All jobs button");
    assert!(
        !all.accesskit_node().is_disabled(),
        "All jobs is not dimmed"
    );
    all.click();
    h.run_plan();
    assert!(app(h).ui.jobs_list.open, "the jobs list opens");
    assert!(app(h).machines_open(), "the panel stays as it is");
    // Folded, so only the list names the jobs.
    app_mut(h).set_machines_open(false);
    h.run_plan();
}

/// The window's rect, as drawn last.
fn window_rect(h: &AppHarness) -> egui::Rect {
    app(h).ui.jobs_list.rect.expect("the jobs list is drawn")
}

/// The nodes labelled `label` inside the jobs window, top to bottom.
fn in_window<'a>(
    h: &'a AppHarness,
    role: Option<Role>,
    label: &str,
) -> Vec<egui_kittest::Node<'a>> {
    let rect = window_rect(h);
    let mut found: Vec<_> = h
        .root()
        .children_recursive()
        .filter(|n| {
            let r = n.accesskit_node().role();
            r != Role::TextRun && role.is_none_or(|want| r == want)
        })
        .filter(|n| {
            let a = n.accesskit_node();
            a.label().or_else(|| a.value()).is_some_and(|l| l == label)
        })
        .filter(|n| rect.contains(n.rect().center()))
        .collect();
    found.sort_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    found
}

fn shown(h: &AppHarness, label: &str) -> bool {
    !in_window(h, None, label).is_empty()
}

fn top_of(h: &AppHarness, label: &str) -> f32 {
    in_window(h, None, label)
        .first()
        .unwrap_or_else(|| panic!("{label} is in the list"))
        .rect()
        .top()
}

fn chip(h: &mut AppHarness, label: &str) {
    in_window(h, Some(Role::Button), label)
        .first()
        .unwrap_or_else(|| panic!("the {label} filter"))
        .click();
    h.run_plan();
}

// ---------------------------------------------------------------- tests

#[test]
fn the_list_shows_queue_rows_above_history() {
    let (dir, s, mut h, machine, running, _go) = running_window();
    // A second job waits behind the running one.
    let queued = send(&s, &machine);
    // History, newer than both: still below them.
    log(
        &dir,
        &entry(
            "h1",
            "Old birthday card",
            Target::File {
                files: vec![dir.path().join("output/card.gpgl")],
            },
            JobEnd::Done,
            "2099-01-01T00:00:00Z",
        ),
    );
    h.run_plan();
    open_from_panel(&mut h);
    assert_eq!(
        job(&s, queued).name,
        job(&s, running).name,
        "both jobs carry the document's name"
    );
    // A design without a file: the rows say its tab's name.
    let name = UNSAVED_TAB;
    let rows = in_window(&h, None, name);
    assert_eq!(rows.len(), 2, "the running and the queued job");
    let history = top_of(&h, "Old birthday card");
    assert!(
        rows.iter().all(|r| r.rect().top() < history),
        "the queue rows sit above the history"
    );
    // The table's columns, and the row's machine and state.
    for head in [
        jw::COL_JOB,
        jw::COL_MACHINE,
        jw::COL_STATE,
        jw::COL_WHEN,
        jw::COL_RATING,
    ] {
        assert!(shown(&h, head), "column {head}");
    }
    assert!(shown(&h, "Workbench test"));
    assert!(shown(&h, "Cameo in the attic"));
    assert!(shown(&h, "Done"));
    // The running row has Pause and Stop, the queued one Cancel.
    assert_eq!(in_window(&h, Some(Role::Button), panel::PAUSE).len(), 1);
    assert_eq!(in_window(&h, Some(Role::Button), panel::STOP).len(), 1);
    assert_eq!(in_window(&h, Some(Role::Button), panel::CANCEL).len(), 1);
    // Cancel takes the queued job out; its row goes.
    in_window(&h, Some(Role::Button), panel::CANCEL)[0].click();
    h.run_plan();
    assert_eq!(job(&s, queued).state, JobState::Cancelled);
    assert!(job(&s, running).state.is_active());
    assert_eq!(in_window(&h, None, name).len(), 1);
    runner(&s).stop(running);
}

#[test]
fn filters_narrow_the_rows() {
    let (dir, s, mut h, _machine, running, _go) = running_window();
    let file = |n: &str| Target::File {
        files: vec![dir.path().join("output").join(n)],
    };
    log(
        &dir,
        &entry(
            "d1",
            "Done sticker",
            file("a.gpgl"),
            JobEnd::Done,
            "2026-11-01T10:00:00Z",
        ),
    );
    log(
        &dir,
        &entry(
            "f1",
            "Failed sticker",
            file("b.gpgl"),
            JobEnd::Failed {
                reason: "The disk is full.".into(),
            },
            "2026-11-02T10:00:00Z",
        ),
    );
    log(
        &dir,
        &entry(
            "s1",
            "Stopped sticker",
            Target::Usb,
            JobEnd::Stopped,
            "2026-11-03T10:00:00Z",
        ),
    );
    h.run_plan();
    open_from_panel(&mut h);
    // A design without a file: the rows say its tab's name.
    let name = UNSAVED_TAB.to_string();
    let all = [
        "Done sticker",
        "Failed sticker",
        "Stopped sticker",
        name.as_str(),
    ];
    for n in all {
        assert!(shown(&h, n), "{n} under All");
    }
    assert_eq!(app(&h).ui.jobs_list.filter, jw::Filter::All);
    let only = |h: &AppHarness, want: &[&str]| {
        for n in all {
            assert_eq!(shown(h, n), want.contains(&n), "{n}");
        }
    };
    chip(&mut h, jw::RUNNING);
    only(&h, &[name.as_str()]);
    chip(&mut h, jb::DONE);
    only(&h, &["Done sticker"]);
    chip(&mut h, jb::FAILED);
    only(&h, &["Failed sticker", "Stopped sticker"]);
    chip(&mut h, jw::ALL);
    only(&h, &all);
    runner(&s).stop(running);
}

#[test]
fn show_in_finder_is_dimmed_for_a_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let there = dir.path().join("output/there.gpgl");
    let gone = dir.path().join("output/gone.gpgl");
    let revealed = FakeRevealer::default();
    let r = revealed.clone();
    let (_s, mut h) = plain_window(&dir, move |a| a.with_revealer(r));
    std::fs::write(&there, b"H").unwrap();
    log(
        &dir,
        &entry(
            "e1",
            "Kept sticker",
            Target::File {
                files: vec![there.clone()],
            },
            JobEnd::Done,
            "2026-11-01T10:00:00Z",
        ),
    );
    log(
        &dir,
        &entry(
            "e2",
            "Lost sticker",
            Target::File { files: vec![gone] },
            JobEnd::Done,
            "2026-11-02T10:00:00Z",
        ),
    );
    open_from_panel(&mut h);
    let label = flatcraft::ui::files::show_in_label();
    let buttons = in_window(&h, Some(Role::Button), label);
    assert_eq!(buttons.len(), 2, "one per done file job");
    // Newest first: the lost one on top, dimmed; the kept one below.
    assert!(top_of(&h, "Lost sticker") < top_of(&h, "Kept sticker"));
    assert!(
        buttons[0].accesskit_node().is_disabled(),
        "the gone file's button is dimmed"
    );
    assert!(!buttons[1].accesskit_node().is_disabled());
    buttons[0].hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(jb::MISSING).next().is_some(),
        "its card says why"
    );
    assert_eq!(jb::MISSING, "The file was moved or deleted.");
    in_window(&h, Some(Role::Button), label)[1].click();
    h.run_plan();
    assert_eq!(
        revealed.0.lock().unwrap().as_slice(),
        std::slice::from_ref(&there)
    );
    // The check is not made again every frame: a file that comes back
    // shows only at the next opening.
    std::fs::remove_file(&there).unwrap();
    h.run_plan();
    assert!(
        !in_window(&h, Some(Role::Button), label)[1]
            .accesskit_node()
            .is_disabled()
    );
}

#[test]
fn rate_opens_the_outcome_dialog_for_that_job() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    log(
        &dir,
        &entry(
            "u1",
            "First cut",
            Target::Usb,
            JobEnd::Done,
            "2026-11-01T10:00:00Z",
        ),
    );
    log(
        &dir,
        &entry(
            "u2",
            "Second cut",
            Target::Usb,
            JobEnd::Done,
            "2026-11-02T10:00:00Z",
        ),
    );
    // A rated cut and a failed cut offer no Rate; a File Output job
    // does (`outcome::can_rate`).
    log(
        &dir,
        &entry(
            "u3",
            "Rated cut",
            Target::Usb,
            JobEnd::Done,
            "2026-11-03T10:00:00Z",
        ),
    );
    rate_worked(&s, "u3", "clean");
    log(
        &dir,
        &entry(
            "u4",
            "Torn cut",
            Target::Usb,
            JobEnd::Failed {
                reason: "Jam.".into(),
            },
            "2026-11-04T10:00:00Z",
        ),
    );
    log(
        &dir,
        &entry(
            "u5",
            "File job",
            Target::File {
                files: vec![dir.path().join("output/x.gpgl")],
            },
            JobEnd::Done,
            "2026-11-05T10:00:00Z",
        ),
    );
    h.run_plan();
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    let rate = in_window(&h, Some(Role::Button), jb::RATE);
    assert_eq!(
        rate.len(),
        3,
        "the three unrated done cuts, File Output too"
    );
    // Newest first: File job, Second cut, then First cut. The lowest one
    // is First.
    assert!(top_of(&h, "File job") < top_of(&h, "Second cut"));
    assert!(top_of(&h, "Second cut") < top_of(&h, "First cut"));
    assert!((rate[0].rect().center().y - top_of(&h, "File job")).abs() < jb::ROW_H);
    assert!((rate[2].rect().center().y - top_of(&h, "First cut")).abs() < jb::ROW_H);
    // The rated one shows its result in a word.
    assert!(shown(&h, "Worked"));
    rate[2].click();
    h.run_plan();
    let open = app(&h).ui.outcome.as_ref().expect("How did it go? opens");
    assert_eq!(open.entry, "u1");
    h.get_by_label(outcome::THROUGH_Q);
    // The jobs list stays open below it.
    assert!(app(&h).ui.jobs_list.open);
    // Escape closes the question, not the list.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none());
    assert!(app(&h).ui.jobs_list.open);
    // Saving a rating takes the Rate button away.
    in_window(&h, Some(Role::Button), jb::RATE)[0].click();
    h.run_plan();
    assert_eq!(app(&h).ui.outcome.as_ref().unwrap().entry, "u5");
    h.get_by_role_and_label(Role::RadioButton, outcome::THROUGH_NO)
        .click();
    h.run_plan();
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Dialog)
        .find(|d| d.query_by_label(outcome::THROUGH_Q).is_some())
        .expect("the question is open")
        .get_by_role_and_label(Role::Button, outcome::SAVE)
        .click();
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none());
    assert_eq!(in_window(&h, Some(Role::Button), jb::RATE).len(), 2);
    // A Rate click never opens over another dialog.
    app_mut(&mut h).ui.machines.stop = Some(panel::StopAsk {
        job: JobId(999),
        name: "Elsewhere".into(),
        plotter: false,
    });
    in_window(&h, Some(Role::Button), jb::RATE)[0].click();
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none(), "not over another dialog");
    app_mut(&mut h).ui.machines.stop = None;
    h.run_plan();
}

/// An entry that does not say how its job ended is no Done job: no Rate
/// and no rating cell, as the rating itself sees it.
#[test]
fn an_entry_without_its_end_is_not_done() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = plain_window(&dir, |a| a);
    let mut e = entry(
        "n1",
        "Unknown end",
        Target::Usb,
        JobEnd::Done,
        "2026-11-01T10:00:00Z",
    );
    e.end = None;
    log(&dir, &e);
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert!(shown(&h, "Unknown end"));
    assert!(in_window(&h, Some(Role::Button), jb::RATE).is_empty());
    assert!(in_window(&h, None, jb::NOT_RATED).is_empty());
    chip(&mut h, jb::DONE);
    assert!(!shown(&h, "Unknown end"), "not under Done");
    chip(&mut h, jb::FAILED);
    assert!(shown(&h, "Unknown end"), "under Failed");
    // Its state card says why.
    let state = in_window(&h, None, jb::FAILED)
        .into_iter()
        .find(|n| n.accesskit_node().role() != Role::Button)
        .expect("the row's state");
    state.hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(jb::NO_END).next().is_some(),
        "the card says why"
    );
}

/// A long list draws as many rows as fit: no blank room under the last
/// row while more rows follow.
#[test]
fn a_long_list_draws_as_many_rows_as_fit() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    s.lock().unwrap().prefs.jobs_list = JobsListLimit::Last(365);
    let names: Vec<String> = (0..60).map(|i| format!("Sticker {i:02}")).collect();
    for (i, name) in names.iter().enumerate() {
        let date = format!("2026-11-01T10:{:02}:00Z", 59 - i);
        log(
            &dir,
            &entry(&format!("e{i}"), name, Target::Usb, JobEnd::Done, &date),
        );
    }
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    let drawn: Vec<f32> = names
        .iter()
        .filter_map(|n| in_window(&h, None, n).first().map(|x| x.rect().center().y))
        .collect();
    assert!(drawn.len() < names.len(), "the list scrolls");
    // The last drawn row reaches the list's bottom edge, inside the
    // window's padding.
    let last = drawn.iter().copied().fold(f32::MIN, f32::max) + jb::ROW_H / 2.0;
    let bottom = window_rect(&h).bottom() - flatcraft::ui::metrics::WINDOW_PAD;
    assert!(
        last >= bottom,
        "{} rows drawn, the last ends at {last}, the list at {bottom}",
        drawn.len()
    );
}

#[test]
fn test_jobs_have_no_rate() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    s.lock().unwrap().prefs.developer = true;
    let mut fake = entry(
        "t1",
        "Pretend cut",
        Target::Test,
        JobEnd::Done,
        "2026-11-01T10:00:00Z",
    );
    fake.machine = Some("Workbench test".into());
    log(&dir, &fake);
    log(
        &dir,
        &entry(
            "u1",
            "Real cut",
            Target::Usb,
            JobEnd::Done,
            "2026-11-02T10:00:00Z",
        ),
    );
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert!(
        shown(&h, "Pretend cut"),
        "shown with the developer switch on"
    );
    let rate = in_window(&h, Some(Role::Button), jb::RATE);
    assert_eq!(rate.len(), 1, "only the real cut");
    assert!((rate[0].rect().center().y - top_of(&h, "Real cut")).abs() < jb::ROW_H);
    // Its rating cell says why it is not rated.
    let cell = in_window(&h, None, jb::NOT_RATED);
    assert_eq!(cell.len(), 1);
    cell[0].hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(cutlog::TEST_NOT_RATED)
            .next()
            .is_some(),
        "the card says why"
    );
    // With the switch off, finished test jobs leave the list.
    s.lock().unwrap().prefs.developer = false;
    h.run_plan();
    assert!(!shown(&h, "Pretend cut"));
    assert!(shown(&h, "Real cut"));
}

/// A cut on a plotter that only drew with the pen offers no Rate: its
/// rating cell says why. A force ladder offers Rate (its grid rates it),
/// and once rated its cell reads "Rated", with the squares in its card.
#[test]
fn a_pen_job_says_why_it_is_not_rated_and_a_ladder_is_rated() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    let mut pen = entry(
        "p1",
        "Pen drawing",
        Target::Usb,
        JobEnd::Done,
        "2026-11-01T10:00:00Z",
    );
    pen.steps[0].tool = flatcraft_core::document::Tool::Pen;
    log(&dir, &pen);
    let mut ladder = entry(
        "l1",
        "Force ladder",
        Target::Usb,
        JobEnd::Done,
        "2026-11-02T10:00:00Z",
    );
    ladder.steps[0].ladder = Some(flatcraft_core::test_pattern::Ladder {
        start_force: 8,
        step: 2,
        count: 3,
    });
    log(&dir, &ladder);
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert_eq!(
        in_window(&h, Some(Role::Button), jb::RATE).len(),
        1,
        "the ladder"
    );
    assert_eq!(
        in_window(&h, None, jb::NOT_RATED).len(),
        1,
        "the pen drawing"
    );
    in_window(&h, None, jb::NOT_RATED)[0].hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(cutlog::PEN_NOT_RATED)
            .next()
            .is_some(),
        "the card says why"
    );
    s.lock()
        .unwrap()
        .record_ladder(
            "l1",
            0,
            &[(10, Some(flatcraft_materials::record::CutResult::Worked))],
            "",
        )
        .unwrap();
    app_mut(&mut h).ui.jobs_list.open = false;
    h.run_plan();
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert!(in_window(&h, Some(Role::Button), jb::RATE).is_empty());
    assert!(shown(&h, "Rated"));
}

#[test]
fn stop_in_a_row_asks_over_the_list() {
    let (_dir, s, mut h, _machine, running, _go) = running_window();
    open_from_panel(&mut h);
    in_window(&h, Some(Role::Button), panel::STOP)[0].click();
    h.run_plan();
    // The question still names the job as the runner has it.
    let name = job(&s, running).name;
    h.get_by_label(&panel::stop_title(&name));
    // Escape answers the question with Keep going; the list stays.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.machines.stop.is_none());
    assert!(app(&h).ui.jobs_list.open, "Escape went to the question");
    assert!(job(&s, running).state.is_active());
    // Asked again, a click stops it.
    in_window(&h, Some(Role::Button), panel::STOP)[0].click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, panel::STOP_CONFIRM)
        .click();
    h.run_plan();
    step_until(&mut h, "the job stops", |_| {
        job(&s, running).state == JobState::Stopped
    });
    h.run_plan();
    // Escape closes the list once nothing else has the keys.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(!app(&h).ui.jobs_list.open);
}

#[test]
fn a_row_acts_only_on_the_state_it_showed() {
    let (_dir, s, mut h, machine, running, _go) = running_window();
    let next = send(&s, &machine);
    // The row showed the job queued.
    let seen = job(&s, next);
    assert_eq!(seen.state, JobState::Queued);
    // Meanwhile it moved on: the job before it stopped, and it started.
    runner(&s).stop(running);
    step_until(&mut h, "the next job waits at its check", |_| {
        matches!(job(&s, next).state, JobState::Waiting(_))
    });
    runner(&s).start(next, Origin::User, false).unwrap();
    step_until(&mut h, "the next job runs", |_| {
        matches!(job(&s, next).state, JobState::Running { .. })
    });
    // The row's Cancel lands now: it does nothing, it does not ask to
    // stop a job that runs.
    app_mut(&mut h).act_on_job(panel::JobAsk::new(panel::JobVerb::Cancel, &seen));
    assert!(app(&h).ui.machines.stop.is_none());
    assert!(matches!(job(&s, next).state, JobState::Running { .. }));
    // Stop of a job that ended meanwhile asks nothing either.
    let shown = job(&s, next);
    runner(&s).stop(next);
    step_until(&mut h, "it stops", |_| !job(&s, next).state.is_active());
    app_mut(&mut h).act_on_job(panel::JobAsk::new(panel::JobVerb::Stop, &shown));
    assert!(app(&h).ui.machines.stop.is_none());
}

#[test]
fn resume_in_a_row_opens_the_start_check_over_the_list() {
    let (_dir, s, mut h, _machine, running, _go) = running_window();
    open_from_panel(&mut h);
    in_window(&h, Some(Role::Button), panel::PAUSE)[0].click();
    h.run_plan();
    step_until(&mut h, "the job pauses", |_| {
        matches!(job(&s, running).state, JobState::Paused { .. })
    });
    h.run_plan();
    in_window(&h, Some(Role::Button), panel::RESUME)[0].click();
    h.run_plan();
    let open = app(&h)
        .ui
        .start_check
        .open
        .as_ref()
        .expect("the start check opens");
    assert_eq!(open.check.reason, CheckReason::Resume);
    assert!(app(&h).ui.jobs_list.open, "the list stays below it");
    // The check is on top: its start button takes the click.
    let start = start_check::start_label(&open.check);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, &start).click();
    h.run_plan();
    step_until(&mut h, "the job runs again", |_| {
        matches!(job(&s, running).state, JobState::Running { .. })
    });
    assert!(app(&h).ui.start_check.open.is_none());
    assert!(app(&h).ui.jobs_list.open);
    runner(&s).stop(running);
}

#[test]
fn a_narrow_window_keeps_the_row_buttons_whole() {
    let (_dir, s, mut h, machine, running, _go, clock) = running_window_sized([900.0, 600.0]);
    // The next job waits at its start check, which the person put off.
    let next = send(&s, &machine);
    runner(&s).stop(running);
    step_until(&mut h, "the start check opens", |h| {
        app(h)
            .ui
            .start_check
            .open
            .as_ref()
            .is_some_and(|o| o.job == next)
    });
    *clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, start_check::NOT_NOW)
        .click();
    h.run_plan();
    assert!(app(&h).ui.start_check.open.is_none());
    app_mut(&mut h).ui.toasts.clear();
    open_from_panel(&mut h);
    let window = window_rect(&h);
    for label in [start_check::OPEN_AGAIN, panel::CANCEL] {
        let b = in_window(&h, Some(Role::Button), label);
        assert_eq!(b.len(), 1, "{label}");
        let r = b[0].rect();
        assert!(
            window.contains(r.min) && window.contains(r.max),
            "{label} is whole: {r:?} in {window:?}"
        );
    }
    // The way back works from the list: the check opens over it.
    in_window(&h, Some(Role::Button), start_check::OPEN_AGAIN)[0].click();
    h.run_plan();
    assert_eq!(
        app(&h).ui.start_check.open.as_ref().map(|o| o.job),
        Some(next)
    );
    assert!(app(&h).ui.jobs_list.open);
    runner(&s).stop(next);
}

#[test]
fn progress_ticks_do_not_rebuild_the_rows() {
    let (_dir, s, mut h, _machine, running, go) = running_window();
    open_from_panel(&mut h);
    h.run_plan();
    let builds = app(&h).ui.jobs.builds();
    assert!(shown(&h, "Cutting 42%"));
    for n in 1..=5u64 {
        let before = runner(&s).revision();
        go.0.tick();
        step_until(&mut h, "the tick lands", |_| {
            runner(&s).revision() != before
        });
        h.run_plan();
        let want = format!("Cutting {}%", 42 + n);
        assert!(shown(&h, &want), "the row shows {want}");
    }
    assert_eq!(
        app(&h).ui.jobs.builds(),
        builds,
        "progress alone builds nothing"
    );
    // A change of state does build them again.
    runner(&s).pause(running);
    h.run_plan();
    assert!(app(&h).ui.jobs.builds() > builds);
    runner(&s).stop(running);
}

/// A "How did it go?" question about a cut on a plotter.
fn question(dir: &tempfile::TempDir, s: &SharedSession) -> outcome::RatingDialog {
    let e = entry(
        "q1",
        "Held back cut",
        Target::Usb,
        JobEnd::Done,
        "2026-11-01T10:00:00Z",
    );
    log(dir, &e);
    outcome::RatingDialog::about(&e, &s.lock().unwrap()).unwrap()
}

/// Rates the one step of `entry`: all the way through, a clean backing.
fn rate_worked(s: &SharedSession, entry: &str, note: &str) {
    let block = flatcraft_engine::materials::StepAnswer {
        step: 0,
        through: flatcraft_engine::materials::Through::Yes,
        backing: Some(flatcraft_engine::materials::Backing::No),
        something_else: false,
        blade_depth: None,
    };
    s.lock()
        .unwrap()
        .record_rating(entry, &[block], note, false)
        .unwrap();
}

#[test]
fn a_held_back_question_opens_over_the_jobs_list() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    let q = question(&dir, &s);
    app_mut(&mut h).ui.outcome_next.push_back(q);
    h.run_plan();
    assert_eq!(
        app(&h).ui.outcome.as_ref().map(|o| o.entry.as_str()),
        Some("q1"),
        "the question opens with the list open"
    );
    assert!(app(&h).ui.jobs_list.open);
    h.get_by_label(outcome::THROUGH_Q);
}

#[test]
fn a_held_back_question_waits_for_manage_or_stop_with_the_list_behind() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    app_mut(&mut h).ui.jobs_list.show();
    app_mut(&mut h).ui.manage.show();
    h.run_plan();
    let q = question(&dir, &s);
    app_mut(&mut h).ui.outcome_next.push_back(q.clone());
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none(), "not over Manage machines");
    app_mut(&mut h).ui.manage.open = false;
    h.run_plan();
    assert!(app(&h).ui.outcome.is_some(), "once Manage closed");
    app_mut(&mut h).ui.outcome = None;
    // The same with Stop's question.
    app_mut(&mut h).ui.machines.stop = Some(panel::StopAsk {
        job: JobId(999),
        name: "Elsewhere".into(),
        plotter: false,
    });
    app_mut(&mut h).ui.outcome_next.push_back(q);
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none(), "not over the Stop question");
    app_mut(&mut h).ui.machines.stop = None;
    h.run_plan();
    assert!(
        app(&h).ui.outcome.is_some(),
        "once the Stop question closed"
    );
    assert!(app(&h).ui.jobs_list.open);
}

/// A live job of several steps says on its state's card each step by name
/// and how far it got; a job of one step has no such card.
#[test]
fn the_state_card_lists_the_steps() {
    use flatcraft_engine::jobs::state::StepState;
    let steps = vec![
        ("Pen lines".to_string(), StepState::Done),
        ("Kiss cut".to_string(), StepState::Running),
        ("Cut out".to_string(), StepState::Pending),
    ];
    assert_eq!(
        jb::steps_text(&steps).as_deref(),
        Some("1. Pen lines - done\n2. Kiss cut - running\n3. Cut out - to come")
    );
    assert_eq!(jb::steps_text(&steps[..1]), None);
}

#[test]
fn a_job_cancelled_on_the_plotter_says_so_and_cannot_be_rated() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = plain_window(&dir, |a| a);
    let e = entry(
        "c1",
        "Cancelled star",
        Target::Usb,
        JobEnd::CancelledAtPlotter,
        "2026-11-03T10:00:00Z",
    );
    log(&dir, &e);
    assert!(!outcome::can_rate(&e));
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert!(shown(&h, jb::CANCELLED_AT_PLOTTER));
    assert_eq!(jb::CANCELLED_AT_PLOTTER, "Cancelled on the plotter");
    assert!(in_window(&h, Some(Role::Button), jb::RATE).is_empty());
    // The rating cell says why.
    in_window(&h, None, jb::NOT_RATED)[0].hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(cutlog::CANCELLED_NOT_RATED)
            .next()
            .is_some(),
        "the card says why"
    );
    // It did not finish: Failed lists it, Done does not.
    chip(&mut h, jb::DONE);
    assert!(!shown(&h, jb::CANCELLED_AT_PLOTTER));
    chip(&mut h, jb::FAILED);
    assert!(shown(&h, jb::CANCELLED_AT_PLOTTER));
}

/// The card of a job cancelled on the plotter after hovering its state,
/// for a cut log entry with `later` steps after the cancelled one, which
/// were not sent.
fn cancelled_card_shown(later: usize) -> String {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = plain_window(&dir, |a| a);
    let mut e = entry(
        "c1",
        "Cancelled star",
        Target::Usb,
        JobEnd::CancelledAtPlotter,
        "2026-11-03T10:00:00Z",
    );
    e.steps[0].state = flatcraft_engine::jobs::StepState::Stopped;
    for n in 0..later {
        let mut s = e.steps[0].clone();
        s.name = format!("Step {}", n + 2);
        s.state = flatcraft_engine::jobs::StepState::Pending;
        e.steps.push(s);
    }
    log(&dir, &e);
    cancelled_card_of(&mut h)
}

/// Opens the jobs list and hovers the one "Cancelled on the plotter"
/// state: the card it shows.
fn cancelled_card_of(h: &mut AppHarness) -> String {
    app_mut(h).ui.jobs_list.show();
    h.run_plan();
    in_window(h, None, jb::CANCELLED_AT_PLOTTER)[0].hover();
    h.run_plan();
    let cards: Vec<String> = h
        .query_all_by_label_contains("cancelled this job")
        .map(|n| {
            let a = n.accesskit_node();
            a.value().or(a.label()).unwrap_or_default().to_string()
        })
        .collect();
    assert_eq!(cards.len(), 1, "{cards:?}");
    cards[0].clone()
}

/// A job of one step has no later step to talk about; a job of several
/// says how many of its steps were not sent.
#[test]
fn the_cancelled_card_names_later_steps_only_when_there_were_some() {
    assert_eq!(
        jb::cancelled_card(0),
        "Someone cancelled this job on the plotter's touchscreen while it cut. There is no finished cut, so it cannot be rated."
    );
    assert_eq!(
        jb::cancelled_card(1),
        "Someone cancelled this job on the plotter's touchscreen while it cut. The next step was not sent. There is no finished cut, so it cannot be rated."
    );
    assert_eq!(jb::not_sent_line(1), "The next step was not sent.");
    assert_eq!(jb::not_sent_line(2), "The 2 steps after it were not sent.");
    let one = cancelled_card_shown(0);
    assert!(one.contains(&jb::cancelled_card(0)), "{one}");
    assert!(!one.contains("not sent"), "{one}");
    let two = cancelled_card_shown(1);
    assert!(two.contains(&jb::cancelled_card(1)), "{two}");
    assert!(two.contains(&jb::not_sent_line(1)), "{two}");
}

/// Cancels every step of the test machine as if on the plotter's
/// touchscreen; other machines get the real transports.
struct CancelOnPlotter;

struct CancelledTransport;

impl flatcraft_device::Transport for CancelledTransport {
    fn send_job(
        &mut self,
        _job: &flatcraft_device::gpgl::CheckedJob,
        _name: &str,
        _log: &mut flatcraft_device::bytelog::ByteLog,
        _ctl: &mut dyn flatcraft_device::RunControl,
    ) -> Result<flatcraft_device::SendReport, flatcraft_device::TransportError> {
        Err(flatcraft_device::TransportError::CancelledAtPlotter)
    }
}

impl flatcraft_engine::jobs::TransportFactory for CancelOnPlotter {
    fn open(
        &self,
        machine: &flatcraft_engine::machines::Machine,
        profile: &flatcraft_device::PlotterProfile,
        folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        if profile.transport == flatcraft_device::TransportSpec::Test {
            return Ok(Box::new(CancelledTransport));
        }
        flatcraft_engine::jobs::runner::DeviceTransports.open(machine, profile, folder, estimate_s)
    }
}

/// A job of this run cancelled on the plotter in its first of two steps,
/// whose cut log entry could not be written: its row comes from the
/// runner, and its card says the next step was not sent.
#[test]
fn a_live_job_cancelled_on_the_plotter_names_the_step_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = test_machine(&s);
    {
        let mut g = s.lock().unwrap();
        let step = g.execute("steps.add", json!({}), Origin::User).unwrap()["id"]
            .as_u64()
            .unwrap();
        common::square_in_step(&mut g, u32::try_from(step).unwrap());
    }
    // The cut log cannot be written: a folder stands in its place.
    std::fs::create_dir(cutlog::path(dir.path())).unwrap();
    s.lock().unwrap().use_transports(Box::new(CancelOnPlotter));
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.run_plan();
    let id = send(&s, &machine);
    runner(&s).start(id, Origin::User, false).unwrap();
    step_until(&mut h, "the job is cancelled on the plotter", |_| {
        job(&s, id).state == JobState::CancelledAtPlotter
    });
    let j = job(&s, id);
    assert_eq!(
        j.cut_log_entry, None,
        "no cut log entry: the live row shows"
    );
    assert_eq!(
        j.steps.iter().map(|(_, st)| *st).collect::<Vec<_>>(),
        [
            flatcraft_engine::jobs::StepState::Stopped,
            flatcraft_engine::jobs::StepState::Pending
        ]
    );
    let card = cancelled_card_of(&mut h);
    assert!(card.contains(&jb::cancelled_card(1)), "{card}");
    assert!(card.contains(&jb::not_sent_line(1)), "{card}");
}

// ---------------------------------------------------------------- Clear

fn clear_button<'a>(h: &'a AppHarness, label: &str) -> Option<egui_kittest::Node<'a>> {
    in_window(h, Some(Role::Button), label).into_iter().next()
}

fn click_clear(h: &mut AppHarness, label: &str) {
    clear_button(h, label)
        .unwrap_or_else(|| panic!("the {label} button"))
        .click();
    h.run_plan();
}

#[test]
fn clear_hides_finished_jobs_of_this_session_only() {
    let (dir, s, mut h, machine, running, _go) = running_window();
    // A second job waits in line behind the held one.
    let queued = send(&s, &machine);
    assert_eq!(job(&s, queued).state, JobState::Queued);
    // History from before this session.
    log(
        &dir,
        &entry(
            "old1",
            "Old birthday card",
            Target::Usb,
            JobEnd::Done,
            "2026-11-01T10:00:00Z",
        ),
    );
    // A job of this session that ended: File Output, logged.
    let file_output = s
        .lock()
        .unwrap()
        .machines
        .list
        .iter()
        .find(|m| m.id != machine)
        .unwrap()
        .id
        .clone();
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    let ended = send(&s, &file_output);
    step_until(&mut h, "the file job ends", |_| {
        let j = job(&s, ended);
        j.state == JobState::Done && j.cut_log_entry.is_some()
    });
    h.run_plan();
    app_mut(&mut h).ui.outcome = None;
    app_mut(&mut h).ui.outcome_next.clear();
    h.run_plan();
    open_from_panel(&mut h);
    // A design without a file: the rows say its tab's name.
    let name = UNSAVED_TAB.to_string();
    assert_eq!(
        in_window(&h, None, &name).len(),
        3,
        "running, in line and ended"
    );
    assert!(shown(&h, "Old birthday card"));
    let count = app(&h).ui.jobs.count();
    let prefs = s.lock().unwrap().prefs.clone();
    let log_bytes = std::fs::read(cutlog::path(dir.path())).unwrap();
    let jobs = runner(&s).jobs().len();
    // The card says what Clear does.
    clear_button(&h, jb::CLEAR).unwrap().hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(jb::CLEAR_CARD)
            .next()
            .is_some()
    );
    click_clear(&mut h, jb::CLEAR);
    assert_eq!(
        in_window(&h, None, &name).len(),
        2,
        "the running job and the one in line stay"
    );
    assert_eq!(job(&s, queued).state, JobState::Queued);
    assert!(shown(&h, "Old birthday card"), "older rows stay");
    assert_eq!(app(&h).ui.jobs.count(), count - 1);
    assert!(clear_button(&h, jb::CLEAR).is_none());
    assert!(clear_button(&h, jb::UNDO_CLEAR).is_some());
    // Nothing is deleted.
    assert_eq!(s.lock().unwrap().prefs, prefs);
    assert_eq!(std::fs::read(cutlog::path(dir.path())).unwrap(), log_bytes);
    assert_eq!(runner(&s).jobs().len(), jobs);
    // Undo clear brings the row back.
    click_clear(&mut h, jb::UNDO_CLEAR);
    assert_eq!(in_window(&h, None, &name).len(), 3);
    assert_eq!(app(&h).ui.jobs.count(), count);
    assert!(clear_button(&h, jb::CLEAR).is_some());
    runner(&s).cancel(queued);
    runner(&s).stop(running);
    for text in [jb::CLEAR_CARD, jb::UNDO_CLEAR_CARD, jw::NOTHING_TO_CLEAR] {
        assert!(!text.contains('\u{2014}'));
    }
}

/// Cancels the first job as if on the plotter's touchscreen; every later
/// job gets the real transports.
struct CancelFirst(AtomicBool);

impl flatcraft_engine::jobs::TransportFactory for CancelFirst {
    fn open(
        &self,
        machine: &flatcraft_engine::machines::Machine,
        profile: &flatcraft_device::PlotterProfile,
        folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        if !self.0.swap(true, Ordering::SeqCst) {
            return Ok(Box::new(CancelledTransport));
        }
        flatcraft_engine::jobs::runner::DeviceTransports.open(machine, profile, folder, estimate_s)
    }
}

/// Clear and Undo clear never change what a row offers: a job of this
/// session cancelled on the plotter comes back without "Rate...", a done
/// blade cut beside it with one.
#[test]
fn undo_clear_brings_a_cancelled_job_back_without_rate() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock()
        .unwrap()
        .use_transports(Box::new(CancelFirst(AtomicBool::new(false))));
    let file_output = s.lock().unwrap().machines.list[0].id.clone();
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.run_plan();
    // A send to File Output runs at once; this one says it was cancelled.
    let s2 = s.clone();
    let m = file_output.0.clone();
    std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": m }),
            Origin::User,
        )
    })
    .join()
    .unwrap()
    .unwrap_err();
    let cancelled = runner(&s).jobs().last().unwrap().id;
    step_until(&mut h, "the job is cancelled on the plotter", |_| {
        job(&s, cancelled).state == JobState::CancelledAtPlotter
            && job(&s, cancelled).cut_log_entry.is_some()
    });
    let done = send(&s, &file_output);
    step_until(&mut h, "the second job is done", |_| {
        job(&s, done).state == JobState::Done && job(&s, done).cut_log_entry.is_some()
    });
    h.run_plan();
    // A held back "How did it go?" is not part of this test.
    app_mut(&mut h).ui.outcome = None;
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    let check = |h: &AppHarness| {
        assert!(shown(h, jb::CANCELLED_AT_PLOTTER));
        assert_eq!(
            in_window(h, Some(Role::Button), jb::RATE).len(),
            1,
            "only the done cut offers Rate"
        );
        let rate = in_window(h, Some(Role::Button), jb::RATE)[0].rect();
        let cancelled = top_of(h, jb::CANCELLED_AT_PLOTTER);
        assert!(
            (rate.center().y - cancelled).abs() > jb::ROW_H / 2.0,
            "Rate is not on the cancelled row"
        );
    };
    check(&h);
    click_clear(&mut h, jb::CLEAR);
    assert!(!shown(&h, jb::CANCELLED_AT_PLOTTER));
    assert!(in_window(&h, Some(Role::Button), jb::RATE).is_empty());
    assert_eq!(app(&h).ui.jobs.count(), 0);
    click_clear(&mut h, jb::UNDO_CLEAR);
    check(&h);
    assert_eq!(app(&h).ui.jobs.count(), 2);
}

#[test]
fn clear_is_dimmed_with_nothing_finished() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = plain_window(&dir, |a| a);
    // Only history from before this session.
    log(
        &dir,
        &entry(
            "old1",
            "Old birthday card",
            Target::Usb,
            JobEnd::Done,
            "2026-11-01T10:00:00Z",
        ),
    );
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert!(shown(&h, "Old birthday card"));
    let clear = clear_button(&h, jb::CLEAR).expect("Clear stays visible");
    assert!(clear.accesskit_node().is_disabled());
    clear.hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(jw::NOTHING_TO_CLEAR)
            .next()
            .is_some(),
        "the card says why"
    );
}

/// A File Output send of this session, done; its held back "How did it
/// go?" is not part of these tests.
fn file_job(s: &SharedSession, h: &mut AppHarness) -> JobId {
    let file_output = s.lock().unwrap().machines.list[0].id.clone();
    let id = send(s, &file_output);
    step_until(h, "the file job is done", |_| {
        job(s, id).state == JobState::Done && job(s, id).cut_log_entry.is_some()
    });
    h.run_plan();
    app_mut(h).ui.outcome = None;
    app_mut(h).ui.outcome_next.clear();
    h.run_plan();
    id
}

#[test]
fn a_second_clear_takes_the_new_finished_jobs_and_replaces_the_undo() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.run_plan();
    file_job(&s, &mut h);
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 1);
    click_clear(&mut h, jb::CLEAR);
    assert_eq!(app(&h).ui.jobs.count(), 0);
    // Nothing new yet: only Undo clear.
    assert!(clear_button(&h, jb::UNDO_CLEAR).is_some());
    assert!(clear_button(&h, jb::CLEAR).is_none());
    file_job(&s, &mut h);
    assert_eq!(app(&h).ui.jobs.count(), 1);
    // A new finished job: Clear is back beside Undo clear.
    assert!(clear_button(&h, jb::UNDO_CLEAR).is_some());
    let clear = clear_button(&h, jb::CLEAR).expect("Clear beside Undo clear");
    assert!(!clear.accesskit_node().is_disabled());
    click_clear(&mut h, jb::CLEAR);
    assert_eq!(app(&h).ui.jobs.count(), 0);
    assert!(clear_button(&h, jb::CLEAR).is_none());
    // Undo brings back only what the second Clear took off.
    click_clear(&mut h, jb::UNDO_CLEAR);
    assert_eq!(app(&h).ui.jobs.count(), 1);
    assert!(clear_button(&h, jb::UNDO_CLEAR).is_none());
}

/// Test machine jobs the list does not show (Developer off) are not
/// cleared behind the person's back.
#[test]
fn clear_leaves_hidden_test_jobs_alone() {
    let (_dir, s, mut h, machine, running, _go) = running_window();
    let file_output = s
        .lock()
        .unwrap()
        .machines
        .list
        .iter()
        .find(|m| m.id != machine)
        .unwrap()
        .id
        .clone();
    runner(&s).stop(running);
    step_until(&mut h, "the test job ends", |_| {
        !job(&s, running).state.is_active()
    });
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    let id = send(&s, &file_output);
    step_until(&mut h, "the file job is done", |_| {
        job(&s, id).state == JobState::Done
    });
    s.lock().unwrap().prefs.developer = false;
    app_mut(&mut h).ui.outcome = None;
    app_mut(&mut h).ui.outcome_next.clear();
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 1, "the test job is hidden");
    click_clear(&mut h, jb::CLEAR);
    assert_eq!(app(&h).ui.jobs.count(), 0);
    // With Developer on, the test job is still listed.
    s.lock().unwrap().prefs.developer = true;
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 1);
}

// ---------------------------------------------------------------- the limit

/// `n` logged USB cuts named "Old job <i>", one a minute, the newest
/// first in `0..n`.
fn log_old_jobs(dir: &tempfile::TempDir, n: usize) {
    for i in 0..n {
        let date = format!("2026-11-01T10:{:02}:00Z", 59 - i);
        log(
            dir,
            &entry(
                &format!("old{i}"),
                &format!("Old job {i}"),
                Target::Usb,
                JobEnd::Done,
                &date,
            ),
        );
    }
}

#[test]
fn the_list_shows_only_the_last_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = plain_window(&dir, |a| a);
    assert_eq!(s.lock().unwrap().prefs.jobs_list, JobsListLimit::Last(7));
    log_old_jobs(&dir, 9);
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 7);
    assert!(shown(&h, "Old job 0"), "the newest is listed");
    assert!(shown(&h, "Old job 6"));
    assert!(
        !shown(&h, "Old job 7"),
        "the older ones wait in the journal"
    );
    app_mut(&mut h).set_machines_open(true);
    h.run_plan();
    assert!(h.query_by_label(&panel::all_jobs(7)).is_some());
}

#[test]
fn the_list_shows_the_jobs_of_the_last_days() {
    let dir = tempfile::tempdir().unwrap();
    let now = "2026-12-18T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
    let wall = std::time::UNIX_EPOCH + Duration::from_secs(now.as_second() as u64);
    let (s, mut h) = plain_window(&dir, move |a| a.with_wall_clock(move || wall));
    s.lock().unwrap().prefs.jobs_list = JobsListLimit::Days(2);
    for (days, name) in [
        (1, "One day old"),
        (3, "Three days old"),
        (5, "Five days old"),
    ] {
        let date = now
            .checked_sub(jiff::SignedDuration::from_hours(24 * days))
            .unwrap()
            .to_string();
        log(&dir, &entry(name, name, Target::Usb, JobEnd::Done, &date));
    }
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 1);
    assert!(shown(&h, "One day old"));
    assert!(!shown(&h, "Three days old"));
}

#[test]
fn running_jobs_always_show() {
    let (dir, s, mut h, _machine, running, _go) = running_window();
    s.lock().unwrap().prefs.jobs_list = JobsListLimit::Last(1);
    log_old_jobs(&dir, 3);
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 2, "the running job and one more");
    assert!(shown(&h, UNSAVED_TAB));
    assert!(shown(&h, "Old job 0"));
    runner(&s).stop(running);
}

#[test]
fn a_removed_job_of_this_session_leaves_the_jobs_list() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.run_plan();
    let id = file_job(&s, &mut h);
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 1);
    let entry = job(&s, id).cut_log_entry.unwrap();
    s.lock().unwrap().remove_cut_entries(&[entry]).unwrap();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 0, "no row for the removed job");
}

#[test]
fn clear_does_not_fill_the_list_from_older_jobs() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock().unwrap().prefs.jobs_list = JobsListLimit::Last(2);
    log_old_jobs(&dir, 2);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    h.run_plan();
    file_job(&s, &mut h);
    file_job(&s, &mut h);
    app_mut(&mut h).ui.jobs_list.show();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.count(), 2);
    assert!(!shown(&h, "Old job 0"));
    click_clear(&mut h, jb::CLEAR);
    assert_eq!(app(&h).ui.jobs.count(), 0, "no history rows");
    assert!(!shown(&h, "Old job 0"));
}

// ------------------------------------------------- polish (0.3.0)

/// A finished row says when in plain words; its card has the date.
#[test]
fn the_when_cell_has_the_date_in_its_card() {
    let dir = tempfile::tempdir().unwrap();
    let date = "2026-11-28T16:30:00Z";
    log(
        &dir,
        &entry(
            "h1",
            "Old birthday card",
            Target::File { files: vec![] },
            JobEnd::Done,
            date,
        ),
    );
    let (_s, mut h) = plain_window(&dir, |a| a);
    open_from_panel(&mut h);
    let rect = window_rect(&h);
    let when = h
        .query_all_by_label_contains(" ago")
        .find(|n| n.accesskit_node().role() == Role::Label && rect.contains(n.rect().center()))
        .expect("a relative time")
        .rect();
    h.hover_at(when.center());
    h.run_plan();
    h.run_plan();
    let full = flatcraft::ui::journal_window::sent_text(date, &jiff::tz::TimeZone::system());
    assert!(
        h.query_all_by_label_contains(&full).next().is_some(),
        "the card shows {full}"
    );
}

/// A row without a picture shows the file icon in its square, small and
/// dimmed, as Home's recipe rows do.
#[test]
fn a_row_without_a_picture_shows_the_file_icon() {
    use flatcraft::ui::icons::{self, Icon};
    use flatcraft::ui::metrics;
    let dir = tempfile::tempdir().unwrap();
    log(
        &dir,
        &entry(
            "h1",
            "Old birthday card",
            Target::File { files: vec![] },
            JobEnd::Done,
            "2026-11-28T16:30:00Z",
        ),
    );
    let (_s, mut h) = plain_window(&dir, |a| a);
    open_from_panel(&mut h);
    let t = app(&h).tokens;
    let tex = icons::texture_colored(&h.ctx, Icon::SvgFile, metrics::ICON_SMALL, t.text_dim).id();
    let square = in_window(&h, Some(Role::Image), jb::PICTURE_NAME)[0].rect();
    let found = common::painted(&h).into_iter().any(|s| match s {
        // An image is a rect filled with its texture.
        egui::Shape::Rect(r) if r.brush.as_ref().is_some_and(|b| b.fill_texture_id == tex) => {
            (r.rect.center() - square.center()).length() < 0.5
                && (r.rect.width() - metrics::ICON_SMALL).abs() < 0.5
        }
        _ => false,
    });
    assert!(found, "no file icon in {square:?}");
}
