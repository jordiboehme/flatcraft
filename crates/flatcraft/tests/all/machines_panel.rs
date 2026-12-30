//! The Machines panel and its indicator in the app bar: what each machine
//! is doing, its jobs in a line each with the way to Jobs, and what a
//! job's buttons in Jobs do.

use crate::common;
use common::RunPlan;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{
    AppHarness, FakePicker, FakeRevealer, app, app_mut, harness_with, import_square, painted,
    session,
};
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::machines_panel as panel;
use flatcraft::ui::rails::{self, SidePanel};
use flatcraft::ui::{Workspace, metrics, start_check, toasts};
use flatcraft_device::PresetInfo;
use flatcraft_engine::jobs::state::{CheckReason, JobState, JobView};
use flatcraft_engine::jobs::{JobId, JobRunner};
use flatcraft_engine::machines::{MachineId, Machines, SaveTo};
use flatcraft_engine::prefs::PanelUser;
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

/// Adds a machine of the preset `profile` named `name`, saving into
/// `folder` (a file machine) or with no folder yet.
fn add_machine(s: &SharedSession, profile: &str, name: &str, folder: Option<PathBuf>) -> MachineId {
    let mut g = s.lock().unwrap();
    let info = PresetInfo {
        id: profile.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let dir = g.config_dir.clone();
    let mut id = None;
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
        let new = m.add(&info, info.id != "test-machine");
        if let Some(f) = &folder
            && let Some(m) = m.list.iter_mut().find(|m| m.id == new)
        {
            m.save_to = Some(SaveTo::Remember(Some(f.clone())));
        }
        id = Some(new);
    });
    written.unwrap();
    g.machines = fresh;
    id.unwrap()
}

/// The tab of the unsaved design these tests send.
const UNSAVED_TAB: &str = "Untitled 1";

/// The test machine "Workbench test", with the developer switch on and
/// the document on its preset (cardstock).
fn test_machine(s: &SharedSession) -> MachineId {
    s.lock().unwrap().prefs.developer = true;
    let id = add_machine(s, "test-machine", "Workbench test", None);
    run(s, "job.set_plotter", json!({ "id": "test-machine" }));
    run(s, "job.set_material", json!({ "id": "cardstock-light" }));
    id
}

fn runner(s: &SharedSession) -> Arc<JobRunner> {
    s.lock().unwrap().jobs.clone()
}

fn jobs(s: &SharedSession) -> Vec<JobView> {
    runner(s).jobs()
}

fn job(s: &SharedSession, id: JobId) -> JobView {
    runner(s).get(id).unwrap()
}

/// A send of `origin` to `machine`, as an agent or the person's own
/// command would make it. Returns the job.
fn send(s: &SharedSession, machine: &MachineId, origin: Origin) -> JobId {
    let s2 = s.clone();
    let m = machine.0.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(&s2, "job.send", json!({ "machine_id": m }), origin)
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

/// The window's clock, moved by hand.
type Clock = Arc<Mutex<Instant>>;

fn past_quiet(h: &mut AppHarness, clock: &Clock) {
    // Drawn first: the moment counts from there.
    h.run_plan();
    *clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
    h.run_plan();
}

/// Holds every test machine step at 42% until it is let go, honouring
/// pause and stop like a plotter between commands. Other machines run
/// as usual.
#[derive(Clone, Default)]
struct Hold(Arc<AtomicBool>, Arc<AtomicBool>);

impl Hold {
    fn release(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    /// The next steps fail, as a jammed plotter would.
    fn jam(&self) {
        self.1.store(true, Ordering::SeqCst);
    }
}

struct HeldTransport(Arc<AtomicBool>, Arc<AtomicBool>);

/// The reason a jammed step fails with.
const JAMMED: &str = "The carriage jammed.";

impl flatcraft_device::Transport for HeldTransport {
    fn send_job(
        &mut self,
        job: &flatcraft_device::gpgl::CheckedJob,
        _name: &str,
        _log: &mut flatcraft_device::bytelog::ByteLog,
        ctl: &mut dyn flatcraft_device::RunControl,
    ) -> Result<flatcraft_device::SendReport, flatcraft_device::TransportError> {
        ctl.progress(0.42);
        if self.1.load(Ordering::SeqCst) {
            return Err(flatcraft_device::TransportError::Io(JAMMED.into()));
        }
        while !self.0.load(Ordering::SeqCst) {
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
        self.0.release();
    }
}

/// A window with a square on the test machine, its steps held at 42%.
fn held_window() -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    Clock,
    MachineId,
    LetGo,
) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let machine = test_machine(&s);
    let hold = Hold::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
    });
    h.run_plan();
    (dir, s, h, clock, machine, LetGo(hold))
}

/// The person's job on the test machine, started and held at 42%.
fn running_job(h: &mut AppHarness, s: &SharedSession, machine: &MachineId) -> JobId {
    let id = send(s, machine, Origin::User);
    runner(s).start(id, Origin::User, false).unwrap();
    step_until(
        h,
        "the job runs at 42%",
        |_| matches!(job(s, id).state, JobState::Running { progress, .. } if progress > 0.4),
    );
    h.run_plan();
    id
}

fn indicator(h: &AppHarness) -> String {
    let t = panel::indicator_label(&app(h).ui.machines.counts());
    t.to_string()
}

/// The name of the docked panel's chevron.
fn chevron() -> String {
    rails::collapse_name(SidePanel::Machines)
}

/// Opens the panel, unless it is open already (a window 1600 pt or wider
/// opens it on its own). The indicator does it only while nothing waits.
fn open_panel(h: &mut AppHarness) {
    app_mut(h).set_machines_open(true);
    h.run_plan();
    assert!(app(h).machines_open(), "the panel opens");
    h.get_by_role_and_label(Role::Button, &chevron());
}

/// Shows Jobs, where a job's buttons are; with one job, it is the pick.
fn show_jobs(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    h.run_plan();
}

fn panel_shown(h: &AppHarness) -> bool {
    h.query_by_role_and_label(Role::Button, &chevron())
        .is_some()
}

/// Every painted text with its colour and whether it is struck through.
fn texts(h: &AppHarness) -> Vec<(String, egui::Color32, bool)> {
    let mut out = Vec::new();
    for shape in painted(h) {
        if let egui::Shape::Text(t) = shape {
            for section in &t.galley.job.sections {
                let text = t.galley.job.text[section.byte_range.start.0..section.byte_range.end.0]
                    .to_string();
                let color = t.override_text_color.unwrap_or(section.format.color);
                out.push((text, color, section.format.strikethrough.width > 0.0));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- tests

#[test]
fn the_indicator_counts_running_and_waiting_jobs() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    // Nothing going on: the icon alone, named Machines.
    h.get_by_role_and_label(Role::Button, panel::TITLE);
    assert!(!texts(&h).iter().any(|(t, _, _)| t.contains("cutting")));
    running_job(&mut h, &s, &machine);
    // An agent's job on a file machine without a folder waits for the
    // person.
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let waiting = send(&s, &spare, Origin::Agent);
    assert!(
        matches!(&job(&s, waiting).state, JobState::Waiting(c) if c.reason == CheckReason::Folder)
    );
    h.run_plan();
    let label = format!("1 cutting{}", panel::waiting_part(1));
    assert_eq!(label, "1 cutting \u{b7} 1 waiting for you");
    h.get_by_role_and_label(Role::Button, &label);
    // "1 cutting" in the bar's text colour, the waiting part in amber.
    let t = app(&h).tokens;
    let shown = texts(&h);
    assert!(
        shown
            .iter()
            .any(|(text, c, _)| text == "1 cutting" && *c != t.warn_text),
        "{shown:?}"
    );
    assert!(
        shown
            .iter()
            .any(|(text, c, _)| text == &panel::waiting_part(1) && *c == t.warn_text),
        "{shown:?}"
    );
    // Its hover card says where the click goes.
    h.get_by_role_and_label(Role::Button, &label).hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains("picked, the job that waits for you")
            .next()
            .is_some(),
        "the indicator's hover card shows"
    );
    // A click leads to the job, and the panel stays as it was.
    assert!(!panel_shown(&h));
    h.get_by_role_and_label(Role::Button, &label).click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert_eq!(picked(&h), Some(waiting));
    assert!(!app(&h).machines_open());
    // Nothing waits any more: a click opens the panel, another closes it.
    runner(&s).cancel(waiting);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "1 cutting").hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains("The panel shows what each machine is doing")
            .next()
            .is_some()
    );
    h.get_by_role_and_label(Role::Button, "1 cutting").click();
    h.run_plan();
    assert!(panel_shown(&h));
    h.get_by_role_and_label(Role::Button, "1 cutting").click();
    h.run_plan();
    assert!(!panel_shown(&h));
}

/// The job picked in Jobs.
fn picked(h: &AppHarness) -> Option<JobId> {
    match &app(h).ui.jobs.picked.as_ref()?.key {
        flatcraft::ui::jobs::tree::RowKey::Job(id) => Some(*id),
        flatcraft::ui::jobs::tree::RowKey::Entry(_) => None,
    }
}

/// While a job waits the indicator leads to it, and the rail still opens
/// the panel.
#[test]
fn the_rail_opens_the_panel_while_a_job_waits() {
    let (_d, s, mut h, _clock, _machine, _go) = held_window();
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    send(&s, &spare, Origin::Agent);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "1 waiting for you");
    assert!(!panel_shown(&h));
    h.get_by_label_contains("Open the Machines panel").click();
    h.run_plan();
    assert!(panel_shown(&h));
    assert_ne!(app(&h).ui.workspace, Workspace::Jobs);
}

/// Several jobs wait: the click leads to the one that waits longest, not
/// to the oldest job, and its card names it. In Jobs it works too.
#[test]
fn a_click_on_the_indicator_leads_to_the_longest_wait() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let older = running_job(&mut h, &s, &machine);
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let first = send(&s, &spare, Origin::Agent);
    h.run_plan();
    // The older job starts to wait after the newer one.
    runner(&s).pause(older);
    step_until(&mut h, "the older job is paused", |_| {
        matches!(job(&s, older).state, JobState::Paused { .. })
    });
    h.run_plan();
    let label = "2 waiting for you";
    assert!(common::last_good::card_says(
        &mut h,
        label,
        "waits for you the longest"
    ));
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert_eq!(picked(&h), Some(first));
    // That one is done with: in Jobs the click goes on to the other one.
    runner(&s).cancel(first);
    h.run_plan();
    let left = h.get_by_role_and_label(Role::Button, "1 waiting for you");
    assert!(!left.accesskit_node().is_disabled());
    left.click();
    h.run_plan();
    assert_eq!(picked(&h), Some(older));
}

#[test]
fn the_panel_docks_and_the_canvas_makes_room() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    // Below 1600 pt the panel starts folded to its rail.
    let rail = "Open the Machines panel";
    assert!(h.query_by_label_contains(rail).is_some(), "the rail shows");
    assert!(!panel_shown(&h));
    let send = "Send to File Output";
    let before = (
        h.get_by_role_and_label(Role::Button, send).rect(),
        app(&h).ui.cut.canvas_rect,
    );
    let toggled = |h: &AppHarness| {
        h.get_by_role_and_label(Role::Button, panel::TITLE)
            .accesskit_node()
            .toggled()
    };
    assert_eq!(toggled(&h), Some(Toggled::False));
    // The indicator opens it, docked: the canvas makes room, Send stays.
    h.get_by_role_and_label(Role::Button, panel::TITLE).click();
    h.run_plan();
    assert!(panel_shown(&h));
    let rect = app(&h).ui.machines.rect.expect("the panel's rect");
    let canvas = app(&h).ui.cut.canvas_rect;
    let send_now = h.get_by_role_and_label(Role::Button, send).rect();
    assert!(
        canvas.right() <= before.1.right() - (metrics::MACHINES_PANEL_W - rails::RAIL_W) + 0.5,
        "{canvas:?} from {:?}",
        before.1
    );
    assert_eq!(send_now, before.0, "Send stays where it is");
    assert!(
        rect.right() <= send_now.left(),
        "{rect:?} left of {send_now:?}"
    );
    assert!(
        rect.top() >= flatcraft::ui::app_bar::BAR_HEIGHT - 0.5,
        "{rect:?}"
    );
    assert!(
        (rect.width() - metrics::MACHINES_PANEL_W).abs() < 0.5,
        "{rect:?}"
    );
    // No overlay floats over the workspace any more.
    for layer in h.ctx.memory(|m| m.areas().visible_layer_ids()) {
        if !matches!(layer.order, egui::Order::Middle | egui::Order::Foreground) {
            continue;
        }
        if let Some(area) = h.ctx.memory(|m| m.area_rect(layer.id)) {
            assert!(
                !area.intersects(rect),
                "layer {layer:?} at {area:?} floats over the panel at {rect:?}"
            );
        }
    }
    assert!(
        !include_str!("../../src/ui/machines_panel.rs").contains("egui::Area"),
        "the panel holds no Area"
    );
    assert_eq!(
        toggled(&h),
        Some(Toggled::True),
        "the indicator looks pressed"
    );
    // One card per machine, and the footer.
    h.get_by_label("File Output");
    h.get_by_role_and_label(Role::Button, &panel::show_in_jobs(0));
    h.get_by_role_and_label(Role::Button, panel::MANAGE);
    // The chevron folds it.
    h.get_by_role_and_label(Role::Button, &chevron()).click();
    h.run_plan();
    assert!(!panel_shown(&h));
    assert_eq!(toggled(&h), Some(Toggled::False));
    assert_eq!(app(&h).ui.cut.canvas_rect, before.1);
    // The rail opens it.
    h.get_by_label_contains(rail).click();
    h.run_plan();
    assert!(panel_shown(&h));
    // Escape leaves a docked panel alone, and Cut keeps its job view.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(panel_shown(&h), "Escape does not fold it");
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    // The choice is kept: a restart shows it open.
    step_until(&mut h, "the choice is stored", |_| {
        s.lock().unwrap().prefs.panel_machines == PanelUser::Open
    });
    // On disk too, as a restart reads it (the test session starts from
    // fixed preferences, so the new window shares this one).
    let stored = flatcraft_engine::prefs::Preferences::read(dir.path()).unwrap();
    assert_eq!(stored.panel_machines, PanelUser::Open);
    drop(h);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(panel_shown(&h), "open again after a restart");
}

#[test]
fn the_panel_docks_in_prepare_and_home() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    app_mut(&mut h).set_machines_open(true);
    h.run_plan();
    // Prepare: right beside the Object and Job panel (its "Lines" section
    // starts one panel padding in), right of the canvas.
    let rect = app(&h).ui.machines.rect.expect("docked in Prepare");
    let canvas = app(&h).ui.prepare.canvas_rect;
    // The Lines section's heading is a button in the Object and Job panel,
    // the nearest one right of the canvas.
    let cut = h
        .query_all_by_role_and_label(Role::Button, "Lines")
        .map(|n| n.rect())
        .filter(|r| r.left() >= canvas.right())
        .min_by(|a, b| a.left().total_cmp(&b.left()))
        .expect("the Object and Job panel's Lines section heading");
    assert!(rect.right() <= cut.left(), "{rect:?} left of {cut:?}");
    assert!(
        cut.left() - rect.right() <= metrics::PANEL_PAD_X + 1.0,
        "{rect:?} right beside {cut:?}"
    );
    assert!(
        canvas.right() <= rect.left() + 0.5,
        "{canvas:?} and {rect:?}"
    );
    // Home: at the window's right edge.
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    let rect = app(&h).ui.machines.rect.expect("docked on Home");
    // The test harness draws the window 8 pt in from the screen's edge.
    let edge = h.ctx.content_rect().right() - 8.0;
    assert!((rect.right() - edge).abs() < 0.5, "{rect:?}");
    assert!(panel_shown(&h));
}

#[test]
fn the_rail_says_what_is_going_on() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    running_job(&mut h, &s, &machine);
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let waiting = send(&s, &spare, Origin::Agent);
    h.run_plan();
    assert!(!panel_shown(&h), "folded below 1600 pt");
    let rail = h.get_by_label_contains("Open the Machines panel");
    let name = rail
        .accesskit_node()
        .label()
        .unwrap_or_default()
        .to_string();
    assert!(
        name.contains("1 cutting \u{b7} 1 waiting for you"),
        "{name}"
    );
    assert!(name.contains("A job waits for you"), "{name}");
    assert_eq!(rails::Dot::WaitsForYou.label(), "A job waits for you");
    assert_eq!(rails::Dot::Cutting.label(), "A job is running");
    // Only cutting: the cut colour's dot.
    let only = rails::machines_summary(panel::Counts {
        cutting: 1,
        tool: Some(flatcraft_core::document::Tool::Blade),
        waiting: 0,
    });
    assert_eq!(only.dot, Some(rails::Dot::Cutting));
    assert_eq!(only.parts, vec!["1 cutting".to_string()]);
    // Several jobs say their tool while they share it, else "running".
    use flatcraft_core::document::Tool;
    for (tool, says) in [
        (Some(Tool::Blade), "2 cutting"),
        (Some(Tool::Pen), "2 drawing"),
        (None, "2 running"),
    ] {
        let c = panel::Counts {
            cutting: 2,
            tool,
            waiting: 0,
        };
        assert_eq!(panel::indicator_label(&c), says);
    }
    let none = rails::machines_summary(panel::Counts::default());
    assert_eq!(none.dot, None);
    assert_eq!(none.parts, vec![panel::TITLE.to_string()]);
    runner(&s).cancel(waiting);
}

#[test]
fn a_not_connected_machine_shows_greyed_with_last_used() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cameo = add_machine(&s, "silhouette-cameo-2", "Cameo in the attic", None);
    {
        let mut g = s.lock().unwrap();
        let dir = g.config_dir.clone();
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
            let m = m.list.iter_mut().find(|m| m.id == cameo).unwrap();
            m.remembered.last_used = Some("2026-11-30T12:00:00Z".into());
        });
        written.unwrap();
        g.machines = fresh;
    }
    let now = "2026-12-02T12:00:00Z".parse::<jiff::Timestamp>().unwrap();
    let wall = std::time::SystemTime::try_from(now).unwrap();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_wall_clock(move || wall));
    open_panel(&mut h);
    let meta = panel::not_connected(Some("2 days ago"));
    assert_eq!(meta, "Not connected, last used 2 days ago");
    h.get_by_label(&meta);
    assert_eq!(panel::not_connected(None), "Not connected, never used");
    // Its card has a rest, so it starts with what to do.
    let cards = common::cards::drawn(&h.ctx);
    let (_, card) = (cards.iter())
        .find(|(title, _)| title == "Not connected")
        .expect("its card");
    let (short, rest) = flatcraft::ui::groups::parts(card);
    assert!(
        short.ends_with("Plug the plotter in and switch it on."),
        "{card}"
    );
    assert!(rest.is_some_and(|r| r.starts_with("FlatCraft looks every two seconds")));
    // Greyed: its name and its tag in the dimmed text colour.
    let t = app(&h).tokens;
    let shown = texts(&h);
    for want in ["Cameo in the attic", "Cameo 2"] {
        assert!(
            shown
                .iter()
                .any(|(text, c, _)| text == want && *c == t.text_dim),
            "{want} greyed: {shown:?}"
        );
    }
    // File Output is not greyed.
    assert!(
        shown
            .iter()
            .any(|(text, c, _)| text == "File Output" && *c == t.text),
        "{shown:?}"
    );
}

#[test]
fn a_multi_step_job_lists_its_steps() {
    let (_d, s, mut h, clock, machine, go) = held_window();
    {
        let mut g = s.lock().unwrap();
        let job = &mut g.doc_mut().document.job;
        let material = job.primary().material_id.clone();
        job.steps.push(flatcraft_core::document::Step::new(
            flatcraft_core::document::StepId(2),
            "Draw",
            material,
        ));
        common::square_in_step(&mut g, 2);
    }
    let id = running_job(&mut h, &s, &machine);
    show_jobs(&mut h);
    let first = "Step 1".to_string();
    assert_eq!(job(&s, id).steps[0].0, first);
    let has = |h: &AppHarness, want: &str| texts(h).iter().any(|(text, _, _)| text == want);
    assert!(has(&h, &first), "{:?}", texts(&h));
    assert!(has(&h, "Step 2 Draw"));
    assert!(has(&h, "42%"));
    // Step 1 ends: the job waits between its steps, step 2 for the
    // person.
    go.0.release();
    step_until(
        &mut h,
        "the job waits for step 2",
        |_| matches!(&job(&s, id).state, JobState::Waiting(c) if c.reason == CheckReason::NextStep),
    );
    past_quiet(&mut h, &clock);
    assert!(has(&h, &first));
    assert!(has(&h, "Step 2 Draw"));
    assert!(has(&h, "Waits for you"), "{:?}", texts(&h));
    runner(&s).stop(id);
}

#[test]
fn stop_asks_first() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    show_jobs(&mut h);
    // A design without a file: the question names its tab, not the
    // runner's name for the job.
    assert_eq!(job(&s, id).name, flatcraft_engine::job::DEFAULT_NAME);
    let name = UNSAVED_TAB;
    h.get_by_role_and_label(Role::Button, panel::STOP).click();
    h.run_plan();
    let title = panel::stop_title(name);
    assert_eq!(title, format!("Stop {name}?"));
    h.get_by_label(&title);
    h.get_by_label(panel::STOP_BODY);
    assert_eq!(panel::STOP_BODY, "The job stays unfinished.");
    // A dialog: it owns the keys, and nothing stopped yet.
    assert!(flatcraft::ui::modal_open(app(&h)));
    assert!(matches!(job(&s, id).state, JobState::Running { .. }));
    // Keep going: the job goes on.
    h.get_by_role_and_label(Role::Button, panel::KEEP_GOING)
        .click();
    h.run_plan();
    assert!(h.query_by_label(&title).is_none());
    assert!(matches!(job(&s, id).state, JobState::Running { .. }));
    // Asked again and confirmed: the job stops.
    h.get_by_role_and_label(Role::Button, panel::STOP).click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, panel::STOP_CONFIRM)
        .click();
    h.run_plan();
    step_until(&mut h, "the job stops", |_| {
        job(&s, id).state == JobState::Stopped
    });
}

#[test]
fn pause_and_resume_on_a_knife_machine_lead_to_the_start_check() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    show_jobs(&mut h);
    h.get_by_role_and_label(Role::Button, panel::PAUSE).click();
    h.run_plan();
    assert!(matches!(job(&s, id).state, JobState::Paused { .. }));
    h.get_by_role_and_label(Role::Button, panel::RESUME).click();
    h.run_plan();
    assert!(matches!(&job(&s, id).state, JobState::Waiting(c) if c.reason == CheckReason::Resume));
    // Resume leads to Jobs, where the check waits as a card under its
    // step.
    step_until(&mut h, "the resume check", |h| {
        app(h).ui.start_check.card(id).is_some()
    });
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    let card = app(&h).ui.start_check.card(id).unwrap();
    assert_eq!(card.check.reason, CheckReason::Resume);
    let title = card.title();
    h.run_plan();
    h.get_by_label(&title);
    runner(&s).stop(id);
}

#[test]
fn a_done_file_job_offers_show_in_finder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let revealed = FakeRevealer::default();
    let r = revealed.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_revealer(r));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    step_until(&mut h, "the file is written", |_| {
        jobs(&s).iter().any(|j| j.state == JobState::Done)
    });
    h.run_plan();
    let file = jobs(&s)[0].files[0].clone();
    // The send's toast has a link of its own; this is about the panel's.
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    open_panel(&mut h);
    let label = flatcraft::ui::files::show_in_label();
    if cfg!(target_os = "macos") {
        assert_eq!(label, "Show in Finder");
    } else if cfg!(target_os = "windows") {
        assert_eq!(label, "Show in Explorer");
    } else {
        assert_eq!(label, "Show in folder");
    }
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_plan();
    assert_eq!(revealed.0.lock().unwrap().as_slice(), [file]);
}

#[test]
fn turning_developer_off_keeps_a_running_test_job_counted() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    // The developer pref goes off while the test machine cuts.
    s.lock().unwrap().prefs.developer = false;
    for _ in 0..3 {
        h.step();
    }
    h.run_plan();
    assert!(matches!(job(&s, id).state, JobState::Running { .. }));
    h.get_by_role_and_label(Role::Button, "1 cutting");
    // The panel still shows its machine while the job is not finished,
    // with the way to its Stop.
    open_panel(&mut h);
    h.get_by_label("Workbench test");
    h.get_by_role_and_label(Role::Button, panel::SHOW_IN_JOBS)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, panel::STOP);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_label("Workbench test");
    runner(&s).stop(id);
    step_until(&mut h, "the job stops", |_| {
        job(&s, id).state == JobState::Stopped
    });
    h.run_plan();
    // Once it ended, the hidden machine leaves the panel and the count.
    assert!(h.query_by_label("Workbench test").is_none());
    h.get_by_role_and_label(Role::Button, panel::TITLE);
}

#[test]
fn a_waiting_knife_job_offers_the_start_check() {
    let (_d, s, mut h, clock, machine, _go) = held_window();
    let id = send(&s, &machine, Origin::User);
    step_until(&mut h, "the start check", |h| {
        app(h).ui.start_check.card(id).is_some()
    });
    past_quiet(&mut h, &clock);
    // The panel is a way to the card: it says the job waits, and Show in
    // Jobs leads to the check.
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    open_panel(&mut h);
    h.get_by_label(&panel::job_line(UNSAVED_TAB, "Waits for you"));
    h.get_by_role_and_label(Role::Button, panel::SHOW_IN_JOBS)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert!(!app(&h).ui.start_check.folded(id));
    let title = app(&h).ui.start_check.card(id).unwrap().title();
    h.get_by_label(&title);
    runner(&s).cancel(id);
}

#[test]
fn a_folder_wait_offers_pick_a_folder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let out = dir.path().join("picked");
    std::fs::create_dir_all(&out).unwrap();
    // The person's own pick fails first (no folder), then works.
    let picker = FakePicker::answering([dir.path().join("not-there"), out.clone()]);
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(p));
    h.run_plan();
    // An agent's job: a message offers the picker; the person closes it.
    let agents = send(&s, &spare, Origin::Agent);
    step_until(&mut h, "the folder message", |h| {
        h.query_by_role_and_label(Role::Button, toasts::PICK_FOLDER)
            .is_some()
    });
    h.get_by_role_and_label(Role::Button, toasts::CLOSE_NAME)
        .click();
    h.run_plan();
    assert!(
        h.query_by_role_and_label(Role::Button, toasts::PICK_FOLDER)
            .is_none()
    );
    // Jobs has the way back: the button under the step that waits.
    show_jobs(&mut h);
    h.get_by_role_and_label(Role::Button, toasts::PICK_FOLDER)
        .click();
    h.run_plan();
    // The picker answered a folder that is not there: the job still
    // waits, and Jobs still offers the picker.
    step_until(&mut h, "the failed pick", |_| {
        picker.kinds.lock().unwrap().len() == 1
    });
    h.run_plan();
    assert!(
        matches!(&job(&s, agents).state, JobState::Waiting(c) if c.reason == CheckReason::Folder)
    );
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, toasts::PICK_FOLDER)
        .click();
    h.run_plan();
    step_until(&mut h, "the agent's job is written", |_| {
        job(&s, agents).state == JobState::Done
    });
    assert!(job(&s, agents).files[0].starts_with(&out));
    // The person's own job on a machine that always asks: the picker
    // opens at once; a failed pick leaves it waiting, and Jobs
    // offers the picker again.
    {
        let mut g = s.lock().unwrap();
        let dir = g.config_dir.clone();
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
            m.list.iter_mut().find(|m| m.id == spare).unwrap().save_to = Some(SaveTo::Ask);
        });
        written.unwrap();
        g.machines = fresh;
    }
    picker
        .answers
        .lock()
        .unwrap()
        .extend([dir.path().join("not-there"), out.clone()]);
    let mine = send(&s, &spare, Origin::User);
    step_until(&mut h, "the person's first pick", |_| {
        picker.kinds.lock().unwrap().len() == 3
    });
    h.run_plan();
    assert!(
        matches!(&job(&s, mine).state, JobState::Waiting(c) if c.reason == CheckReason::Folder)
    );
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, toasts::PICK_FOLDER)
        .click();
    h.run_plan();
    step_until(&mut h, "the person's job is written", |_| {
        job(&s, mine).state == JobState::Done
    });
}

#[test]
fn a_queued_job_that_finishes_later_says_sent() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let spare = add_machine(&s, "file-output-gpgl-cameo2", "Spare", None);
    let out = dir.path().join("picked");
    std::fs::create_dir_all(&out).unwrap();
    let picker = FakePicker::answering([out.clone()]);
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| a.with_file_picker(p));
    // An agent's job waits for a folder on Spare.
    let agents = send(&s, &spare, Origin::Agent);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let doc = s.lock().unwrap().doc().id();
    s.lock().unwrap().pick_machine(doc, Some(spare.clone()));
    h.run_plan();
    // The agent's send was the document's last sent job so far.
    let rev = s.lock().unwrap().doc().last_sent_rev();
    // The person's send queues behind it.
    h.get_by_role_and_label(Role::Button, "Send to Spare")
        .click();
    h.run_plan();
    step_until(&mut h, "the send is queued", |h| {
        h.query_by_label(flatcraft::ui::QUEUED).is_some()
    });
    let mine = jobs(&s).into_iter().find(|j| j.id != agents).unwrap().id;
    assert_eq!(job(&s, mine).state, JobState::Queued);
    // Nothing went out yet: it is not the last sent job.
    assert_eq!(s.lock().unwrap().doc().last_sent_rev(), rev);
    app_mut(&mut h).ui.toasts.clear();
    // The agent's job gets its folder: both jobs are written.
    app_mut(&mut h).sends.ask_first(agents);
    h.run_plan();
    step_until(&mut h, "both jobs are written", |_| {
        jobs(&s).iter().all(|j| j.state == JobState::Done)
    });
    // The person's send says so, as an instant send does: the toast with
    // its file, and the document's last sent job.
    step_until(&mut h, "the Sent toast", |h| {
        app(h).ui.toasts.iter().any(|t| t.text.starts_with("Sent"))
    });
    let file = job(&s, mine).files[0].clone();
    let toast = app(&h)
        .ui
        .toasts
        .iter()
        .find(|t| t.text.starts_with("Sent"))
        .unwrap()
        .clone();
    assert_eq!(toast.reveal.as_ref(), Some(&file));
    let last = s.lock().unwrap().doc().last_sent().cloned().unwrap();
    assert_eq!(
        last.sent.as_ref().and_then(|r| r.files.first().cloned()),
        Some(file)
    );
    assert_eq!(s.lock().unwrap().doc().last_sent_rev(), rev + 1);
    // Once.
    for _ in 0..3 {
        h.step();
    }
    let sent = app(&h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.text.starts_with("Sent"))
        .count();
    assert_eq!(sent, 1);
}

#[test]
fn the_panel_reads_what_the_runner_wrote_about_a_machine() {
    let (_d, s, mut h, _clock, machine, go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    open_panel(&mut h);
    h.get_by_label("Pretends to cut and writes nothing");
    go.0.release();
    step_until(&mut h, "the job is done", |_| {
        job(&s, id).state == JobState::Done
    });
    h.run_plan();
    // The runner kept the machine's last use in machines.toml; the window
    // read it again.
    let remembered = {
        let g = s.lock().unwrap();
        g.machines.get(&machine).unwrap().remembered.clone()
    };
    assert!(remembered.last_used.is_some());
    assert_eq!(remembered.material_id.as_deref(), Some("cardstock-light"));
    assert!(
        h.query_all_by_label_contains("Last: Cardstock")
            .next()
            .is_some(),
        "the card names the last material"
    );
}

// ---------------------------------------------------------------- fix round 1

fn toasts_like(h: &AppHarness, f: impl Fn(&toasts::Toast) -> bool) -> usize {
    app(h).ui.toasts.iter().filter(|t| f(t)).count()
}

fn sent_toasts(h: &AppHarness) -> usize {
    toasts_like(h, |t| {
        t.text.starts_with("Sent") || t.text == flatcraft::ui::PUNCH_IT
    })
}

fn error_toasts(h: &AppHarness) -> usize {
    toasts_like(h, |t| t.kind == toasts::ToastKind::Error)
}

/// The person's Send of the document to the test machine, from Cut.
fn send_from_window(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
}

/// Waits for the start check card, shows it in Jobs and moves past its
/// quiet moment, with its start button in view.
fn check_shown(h: &mut AppHarness, clock: &Clock) {
    check_waits(h);
    app_mut(h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    past_quiet(h, clock);
    if let Some(start) = h.query_by_role_and_label(Role::Button, "Start cutting") {
        start.scroll_to_me();
        h.run_plan();
    }
}

/// Waits for a start check card; the person stays where they are.
fn check_waits(h: &mut AppHarness) {
    step_until(h, "the start check", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
}

fn an_outcome() -> flatcraft::ui::outcome::RatingDialog {
    flatcraft::ui::outcome::RatingDialog {
        entry: "x".into(),
        about: "A cut".into(),
        ..Default::default()
    }
}

/// Makes the cut log's newest entry a cut on a USB plotter, the only
/// kind whose end note offers the rating (USB sends are refused at the click
/// for now, so a test machine's entry stands in for one).
fn as_usb_cut(s: &SharedSession) {
    let path = flatcraft_engine::cutlog::path(&s.lock().unwrap().config_dir);
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let last = lines.last_mut().unwrap();
    assert!(last.contains(r#""kind":"test""#), "{last}");
    *last = last.replace(r#""kind":"test""#, r#""kind":"usb""#);
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
}

#[test]
fn the_outcome_question_waits_for_the_stop_question() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    show_jobs(&mut h);
    h.get_by_role_and_label(Role::Button, panel::STOP).click();
    h.run_plan();
    let title = panel::stop_title(UNSAVED_TAB);
    h.get_by_label(&title);
    // A cut ends meanwhile: its question waits for Stop's.
    app_mut(&mut h).ui.outcome_next.push_back(an_outcome());
    for _ in 0..3 {
        h.step();
    }
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none());
    h.get_by_label(&title);
    h.get_by_role_and_label(Role::Button, panel::KEEP_GOING)
        .click();
    h.run_plan();
    assert!(
        app(&h).ui.outcome.is_some(),
        "asked once Stop's question closed"
    );
    assert!(h.query_by_label(&title).is_none());
    // And Stop's question waits while the outcome question is open.
    app_mut(&mut h).ui.machines.stop = Some(panel::StopAsk {
        job: id,
        name: UNSAVED_TAB.into(),
        plotter: false,
    });
    h.run_plan();
    assert!(h.query_by_label(&title).is_none());
    app_mut(&mut h).ui.outcome = None;
    h.run_plan();
    h.get_by_label(&title);
    assert!(matches!(job(&s, id).state, JobState::Running { .. }));
    runner(&s).stop(id);
}

#[test]
fn enter_does_not_stop_the_job() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    show_jobs(&mut h);
    let title = panel::stop_title(UNSAVED_TAB);
    for key in [egui::Key::Enter, egui::Key::Escape] {
        h.get_by_role_and_label(Role::Button, panel::STOP).click();
        h.run_plan();
        h.get_by_label(&title);
        h.key_press(key);
        h.run_plan();
        assert!(h.query_by_label(&title).is_none(), "{key:?} keeps going");
        // A stop would end the held step at its next checkpoint, within
        // a few milliseconds.
        std::thread::sleep(Duration::from_millis(100));
        assert!(
            matches!(job(&s, id).state, JobState::Running { .. }),
            "{key:?} stopped the job"
        );
    }
    runner(&s).stop(id);
}

#[test]
fn a_knife_job_at_its_start_check_says_nothing_until_done() {
    let (_d, s, mut h, clock, machine, go) = held_window();
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let rev = s.lock().unwrap().doc().last_sent_rev();
    // The window's Send, as `FlatCraftApp::send` makes it, with the job
    // at its start check before the window takes the reply: the reply
    // says "waiting", not "queued".
    let doc_id = s.lock().unwrap().doc().id();
    let id = flatcraft_engine::unlocked::queue_window_send(
        &s,
        doc_id,
        "test-machine",
        Some(machine.0.as_str()),
        None,
    )
    .unwrap();
    app_mut(&mut h).sends.watch(flatcraft::ui::sends::Pending {
        id,
        doc_id: Some(doc_id),
        material: None,
        only: false,
    });
    let start = Instant::now();
    while !matches!(job(&s, id).state, JobState::Waiting(_)) {
        assert!(start.elapsed() < Duration::from_secs(10), "the job waits");
        std::thread::sleep(Duration::from_millis(2));
    }
    h.step();
    assert_eq!(sent_toasts(&h), 0, "nothing went out yet");
    assert_eq!(s.lock().unwrap().doc().last_sent_rev(), rev);
    check_shown(&mut h, &clock);
    assert_eq!(sent_toasts(&h), 0, "nothing went out yet");
    assert_eq!(s.lock().unwrap().doc().last_sent_rev(), rev);
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    step_until(&mut h, "the job runs", |_| {
        matches!(job(&s, id).state, JobState::Running { .. })
    });
    assert_eq!(sent_toasts(&h), 0);
    go.0.release();
    step_until(&mut h, "the Sent toast", |h| sent_toasts(h) == 1);
    assert_eq!(job(&s, id).state, JobState::Done);
    assert_eq!(s.lock().unwrap().doc().last_sent_rev(), rev + 1);
    for _ in 0..3 {
        h.step();
    }
    assert_eq!(sent_toasts(&h), 1, "once");
}

#[test]
fn two_held_back_questions_are_both_asked() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    show_jobs(&mut h);
    h.get_by_role_and_label(Role::Button, panel::STOP).click();
    h.run_plan();
    // Two cuts end while Stop's question is open.
    let mut first = an_outcome();
    first.entry = "first".into();
    let mut second = an_outcome();
    second.entry = "second".into();
    app_mut(&mut h).ui.outcome_next.extend([first, second]);
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none());
    h.get_by_role_and_label(Role::Button, panel::KEEP_GOING)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.outcome.as_ref().unwrap().entry, "first");
    // The first is answered: the second follows.
    app_mut(&mut h).ui.outcome = None;
    h.run_plan();
    assert_eq!(app(&h).ui.outcome.as_ref().unwrap().entry, "second");
    app_mut(&mut h).ui.outcome = None;
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none());
    assert!(app(&h).ui.outcome_next.is_empty());
    runner(&s).stop(id);
}

#[test]
fn a_queued_knife_job_offers_the_rating_once() {
    let (_d, s, mut h, clock, machine, go) = held_window();
    go.0.release();
    send_from_window(&mut h);
    check_waits(&mut h);
    // Send rests a moment after a send.
    *clock.lock().unwrap() += Duration::from_secs(2);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    step_until(&mut h, "two jobs", |_| jobs(&s).len() == 2);
    let (first, second) = (jobs(&s)[0].id, jobs(&s)[1].id);
    step_until(&mut h, "the second is queued", |_| {
        job(&s, second).state == JobState::Queued
    });
    // The first runs and ends; the second reaches its check.
    runner(&s).start(first, Origin::User, false).unwrap();
    runner(&s).wait_finished(first);
    step_until(&mut h, "the second waits", |_| {
        matches!(job(&s, second).state, JobState::Waiting(_))
    });
    // The second runs while the window is not drawn; its cut stands in
    // for a cut on a plotter.
    runner(&s).start(second, Origin::User, false).unwrap();
    runner(&s).wait_finished(second);
    as_usb_cut(&s);
    step_until(&mut h, "the rating note", |h| rating_notes(h) == 1);
    let entry = job(&s, second).cut_log_entry.unwrap();
    assert!(app(&h).ui.toasts.iter().any(|t| matches!(
        &t.action,
        Some(toasts::ToastAction::Rate { entry: e, .. }) if *e == entry
    )));
    // No question opens by itself, and the note comes once: closed, it
    // does not come back.
    assert!(app(&h).ui.outcome.is_none());
    assert!(app(&h).ui.outcome_next.is_empty());
    app_mut(&mut h).ui.toasts.clear();
    for _ in 0..5 {
        h.step();
    }
    h.run_plan();
    assert_eq!(rating_notes(&h), 0);
    assert!(app(&h).ui.outcome.is_none());
    assert!(app(&h).ui.outcome_next.is_empty());
    // An agent's job never gets the person's question.
    let agents = send(&s, &machine, Origin::Agent);
    runner(&s).start(agents, Origin::User, false).unwrap();
    runner(&s).wait_finished(agents);
    as_usb_cut(&s);
    for _ in 0..5 {
        h.step();
    }
    h.run_plan();
    assert_eq!(rating_notes(&h), 0, "an agent's job gets no rating note");
    assert!(app(&h).ui.outcome.is_none());
    assert!(app(&h).ui.outcome_next.is_empty());
}

/// The notices that offer the one-tap rating.
fn rating_notes(h: &AppHarness) -> usize {
    app(h)
        .ui
        .toasts
        .iter()
        .filter(|t| matches!(t.action, Some(toasts::ToastAction::Rate { .. })))
        .count()
}

#[test]
fn a_queued_job_that_fails_gives_one_error_toast() {
    let (_d, s, mut h, clock, _machine, go) = held_window();
    go.0.jam();
    send_from_window(&mut h);
    check_shown(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    step_until(&mut h, "the job fails", |_| {
        matches!(jobs(&s)[0].state, JobState::Failed(_))
    });
    step_until(&mut h, "the error toast", |h| error_toasts(h) == 1);
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| { t.text == format!("Untitled 1 failed on Workbench test: {JAMMED}") }),
        "{:?}",
        app(&h).ui.toasts
    );
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(error_toasts(&h), 1, "once");
    assert_eq!(sent_toasts(&h), 0);
}

#[test]
fn a_queued_job_that_is_stopped_or_cancelled_stays_silent() {
    let (_d, s, mut h, clock, _machine, _go) = held_window();
    // Cancelled at its start check.
    send_from_window(&mut h);
    check_waits(&mut h);
    let first = jobs(&s)[0].id;
    runner(&s).cancel(first);
    for _ in 0..5 {
        h.step();
    }
    h.run_plan();
    assert_eq!(job(&s, first).state, JobState::Cancelled);
    // Stopped while it runs.
    *clock.lock().unwrap() += Duration::from_secs(2);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Send to Workbench test")
        .click();
    h.run_plan();
    check_shown(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    let second = jobs(&s)[1].id;
    step_until(&mut h, "the job runs", |_| {
        matches!(job(&s, second).state, JobState::Running { .. })
    });
    runner(&s).stop(second);
    step_until(&mut h, "the job stops", |_| {
        job(&s, second).state == JobState::Stopped
    });
    for _ in 0..5 {
        h.step();
    }
    h.run_plan();
    assert_eq!(sent_toasts(&h), 0, "{:?}", app(&h).ui.toasts);
    assert_eq!(error_toasts(&h), 0, "{:?}", app(&h).ui.toasts);
    assert!(app(&h).ui.outcome.is_none() && app(&h).ui.outcome_next.is_empty());
}

#[test]
fn escape_leaves_the_docked_panel_open() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    open_panel(&mut h);
    // A field in the ribbon has the keyboard: Escape only leaves it.
    h.get_by_role_and_label(Role::TextInput, "X (mm)").click();
    h.run_plan();
    assert!(h.ctx.egui_wants_keyboard_input());
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(panel_shown(&h));
    // Docked like the other panels: Escape never folds it.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(panel_shown(&h));
}

#[test]
fn a_job_whose_machine_is_gone_keeps_a_card() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let id = running_job(&mut h, &s, &machine);
    {
        let mut g = s.lock().unwrap();
        let dir = g.config_dir.clone();
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| m.remove(&machine));
        written.unwrap();
        g.machines = fresh;
    }
    open_panel(&mut h);
    h.get_by_label(panel::GONE);
    h.get_by_label("Workbench test");
    h.get_by_role_and_label(Role::Button, panel::SHOW_IN_JOBS)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, panel::STOP).click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, panel::STOP_CONFIRM)
        .click();
    h.run_plan();
    step_until(&mut h, "the job stops", |_| {
        job(&s, id).state == JobState::Stopped
    });
}

#[test]
fn cancel_on_a_job_that_ran_a_step_asks_like_stop() {
    let (_d, s, mut h, clock, _machine, go) = held_window();
    {
        let mut g = s.lock().unwrap();
        let job = &mut g.doc_mut().document.job;
        let material = job.primary().material_id.clone();
        job.steps.push(flatcraft_core::document::Step::new(
            flatcraft_core::document::StepId(2),
            "Draw",
            material,
        ));
        common::square_in_step(&mut g, 2);
    }
    go.0.release();
    send_from_window(&mut h);
    check_shown(&mut h, &clock);
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    let id = jobs(&s)[0].id;
    step_until(
        &mut h,
        "between the steps",
        |_| matches!(&job(&s, id).state, JobState::Waiting(c) if c.reason == CheckReason::NextStep),
    );
    check_waits(&mut h);
    show_jobs(&mut h);
    // A job that ran a step offers Stop, which asks; Cancel is dimmed.
    assert!(
        h.get_by_role_and_label(Role::Button, panel::CANCEL)
            .accesskit_node()
            .is_disabled()
    );
    h.get_by_role_and_label(Role::Button, panel::STOP).click();
    h.run_plan();
    h.get_by_label(&panel::stop_title(UNSAVED_TAB));
    assert!(matches!(job(&s, id).state, JobState::Waiting(_)));
    h.get_by_role_and_label(Role::Button, panel::KEEP_GOING)
        .click();
    h.run_plan();
    runner(&s).stop(id);
}

#[test]
fn turning_developer_off_keeps_a_queued_test_job_in_jobs() {
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    let running = running_job(&mut h, &s, &machine);
    let queued = send(&s, &machine, Origin::User);
    assert_eq!(job(&s, queued).state, JobState::Queued);
    s.lock().unwrap().prefs.developer = false;
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    for _ in 0..3 {
        h.step();
    }
    h.run_plan();
    // Both jobs are not finished: they stay listed, so they can be
    // stopped or cancelled. A design without a file: the rows say its
    // tab's name.
    assert_eq!(
        h.query_all_by_role_and_label(Role::ListItem, UNSAVED_TAB)
            .count(),
        2,
        "the running and the queued job"
    );
    runner(&s).stop(running);
    runner(&s).cancel(queued);
}

/// A window whose session reaches one scripted Cameo 2 on USB (a fake
/// finder, never the real ports), with a USB machine "Cameo" bound to it
/// and a square on the mat. The first job write is held until `go` is
/// sent.
fn usb_window() -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    MachineId,
    std::sync::mpsc::Receiver<()>,
    std::sync::mpsc::Sender<()>,
) {
    use flatcraft_device::link::fake::{FakeEvent, FakeFinder};
    use flatcraft_device::link::{Finder, Found};
    let dir = tempfile::tempdir().unwrap();
    let mut machines = Machines::seeded(None);
    let info = PresetInfo {
        id: "silhouette-cameo-2".into(),
        name: "Cameo".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let machine = machines.add_with_serial(&info, false, Some("SER1".into()));
    machines.save(dir.path()).unwrap();
    let plotter = Found {
        strings: Default::default(),
        vid: 0x0b4d,
        pid: 0x112b,
        serial: Some("SER1".into()),
        port: "usb-1".into(),
    };
    let finder = Arc::new(FakeFinder::new(vec![(
        plotter,
        vec![FakeEvent::status("0"), FakeEvent::status("0")],
    )]));
    let (inside_tx, inside_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(Some((inside_tx, go_rx)));
    finder.on_write("usb-1", move |bytes| {
        if bytes != [0x1b, 0x05]
            && let Some((inside, go)) = held.lock().unwrap().take()
        {
            inside.send(()).unwrap();
            go.recv().unwrap();
        }
    });
    let profiles = flatcraft_device::ProfileStore::load(&dir.path().join("profiles")).unwrap();
    let s: SharedSession = Arc::new(Mutex::new(flatcraft_engine::session::Session::with_finder(
        profiles,
        flatcraft_engine::prefs::Preferences::default(),
        true,
        dir.path().to_path_buf(),
        finder as Arc<dyn Finder>,
    )));
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    import_square(&s);
    let h = harness_with(&dir, s.clone(), |a| a);
    (dir, s, h, machine, inside_rx, go_tx)
}

#[test]
fn pause_is_dimmed_for_a_usb_job() {
    let (_d, s, mut h, machine, inside, go) = usb_window();
    let id = send(&s, &machine, Origin::User);
    runner(&s).wait_settled(id);
    runner(&s).start(id, Origin::User, false).unwrap();
    inside.recv().unwrap();
    h.run_plan();
    assert!(matches!(job(&s, id).state, JobState::Running { .. }));
    show_jobs(&mut h);
    let pause = h.get_by_role_and_label(Role::Button, panel::PAUSE);
    assert!(pause.accesskit_node().is_disabled(), "dimmed, still shown");
    // Its card says why and what to do.
    let before = h
        .query_all_by_label_contains(flatcraft_engine::jobs::runner::PAUSE_WAITS)
        .count();
    h.get_by_role_and_label(Role::Button, panel::PAUSE).hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(flatcraft_engine::jobs::runner::PAUSE_WAITS)
            .count()
            > before,
        "the card gives the reason"
    );
    // Stop stays offered.
    assert!(
        !h.get_by_role_and_label(Role::Button, panel::STOP)
            .accesskit_node()
            .is_disabled()
    );
    go.send(()).unwrap();
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
}

// ---------------------------------------------------------------- polish (0.3.0)

/// The footer's buttons stay inside the window, with the panel's bottom
/// padding under them.
#[test]
fn the_footer_buttons_stay_inside_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    // More cards than the panel has room for: the list scrolls.
    for i in 1..=8 {
        add_machine(&s, "file-output-gpgl-cameo2", &format!("Spare {i}"), None);
    }
    let mut h = common::harness_sized(&dir, s.clone(), [1440.0, 900.0], 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    app_mut(&mut h).set_machines_open(true);
    h.run_plan();
    // The window's bottom: the harness draws the window inside the
    // margin of egui's central panel.
    let margin = egui::Frame::central_panel(&h.ctx.global_style()).inner_margin;
    let bottom = h.ctx.content_rect().bottom() - f32::from(margin.bottom);
    for label in [panel::MANAGE.to_string(), panel::show_in_jobs(0)] {
        let r = h.get_by_role_and_label(Role::Button, &label).rect();
        assert!(
            r.bottom() <= bottom - metrics::PANEL_PAD_BOTTOM + 0.5,
            "{label} {r:?} keeps the panel's bottom padding above {bottom}"
        );
    }
}

/// A filled frame painted right at `r` in the last frame.
fn framed(h: &AppHarness, r: egui::Rect) -> bool {
    painted(h).into_iter().any(|s| match s {
        egui::Shape::Rect(rs) => {
            (rs.rect.center() - r.center()).length() < 1.0
                && (rs.rect.width() - r.width()).abs() < 3.0
                && (rs.rect.height() - r.height()).abs() < 3.0
                && rs.fill.a() > 0
        }
        _ => false,
    })
}

/// The indicator looks pressed while the panel is open: its selected
/// frame shows without the pointer on it, as the icon alone and with the
/// counts.
#[test]
fn the_indicator_looks_pressed_while_the_panel_is_open() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = common::harness_sized(&dir, s.clone(), [1440.0, 900.0], 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let rect = |h: &AppHarness| h.get_by_role_and_label(Role::Button, &indicator(h)).rect();
    assert!(!framed(&h, rect(&h)), "no frame while folded");
    app_mut(&mut h).set_machines_open(true);
    h.run_plan();
    assert!(framed(&h, rect(&h)), "the icon alone looks pressed");
    // With the counts: a job waiting at its start check.
    test_machine(&s);
    run(&s, "job.send", json!({}));
    let start = Instant::now();
    while indicator(&h) == panel::TITLE {
        assert!(start.elapsed() < Duration::from_secs(10), "the job waits");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    h.run_plan();
    assert!(
        !framed(&h, rect(&h)),
        "a click leads to the job now, not to the panel"
    );
    // Nothing waits: pressed again.
    let id = runner(&s).jobs()[0].id;
    runner(&s).cancel(id);
    h.run_plan();
    assert!(framed(&h, rect(&h)), "pressed again");
}

/// Resume of a job that goes on without a start check (a file job)
/// leaves the person where they are: only a Resume check shows in Jobs.
#[test]
fn resume_of_a_file_job_stays_in_prepare() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let hold = common::held::HoldAll::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let _go = common::held::LetGo(hold.0.clone());
    let machine = s.lock().unwrap().machines.list[0].id.clone();
    let mut h = harness_with(&dir, s.clone(), |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    // A file send answers once the file is written: it is held, so the
    // send waits on a thread of its own.
    let s2 = s.clone();
    let m = machine.0.clone();
    let sending = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": m }),
            Origin::User,
        )
    });
    let r = runner(&s);
    step_until(&mut h, "the file job runs", |_| {
        r.jobs()
            .iter()
            .any(|j| matches!(j.state, JobState::Running { .. }))
    });
    let id = r.jobs()[0].id;
    r.pause(id);
    step_until(&mut h, "it pauses", |_| {
        matches!(job(&s, id).state, JobState::Paused { .. })
    });
    let seen = job(&s, id);
    app_mut(&mut h).act_on_job(panel::JobAsk::new(panel::JobVerb::Resume, &seen));
    h.step();
    assert!(
        !matches!(job(&s, id).state, JobState::Paused { .. }),
        "it goes on"
    );
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    hold.0.release();
    step_until(&mut h, "it is done", |_| {
        job(&s, id).state == JobState::Done
    });
    sending.join().unwrap().unwrap();
}

/// [`common::held::HoldAll`] with a preset that can go unreadable.
struct WithPreset(
    common::held::HoldAll,
    Arc<Mutex<Option<flatcraft_device::PlotterProfile>>>,
);

impl flatcraft_engine::jobs::TransportFactory for WithPreset {
    fn open(
        &self,
        machine: &flatcraft_engine::machines::Machine,
        profile: &flatcraft_device::PlotterProfile,
        folder: Option<flatcraft_engine::jobs::runner::OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn flatcraft_device::Transport + Send>, flatcraft_device::TransportError> {
        self.0.open(machine, profile, folder, estimate_s)
    }

    fn profile_now(&self, _: &MachineId) -> Option<flatcraft_device::PlotterProfile> {
        self.1.lock().unwrap().clone()
    }
}

/// Resume of a repeated job whose preset cannot be read says why, and the
/// job stays paused.
#[test]
fn a_resume_that_is_refused_says_why() {
    use flatcraft_engine::jobs::again::PRESET_UNREADABLE_PAUSED;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let hold = common::held::HoldAll::default();
    let preset = Arc::new(Mutex::new(None));
    s.lock()
        .unwrap()
        .use_transports(Box::new(WithPreset(hold.clone(), Arc::clone(&preset))));
    let _go = common::held::LetGo(hold.0.clone());
    let mut h = harness_with(&dir, s.clone(), |a| a);
    let r = runner(&s);
    let id = {
        let g = s.lock().unwrap();
        let machine = &g.machines.list[0];
        let mut job = flatcraft_engine::jobs::freeze(&g, g.doc().id(), machine, None, None)
            .unwrap_or_else(|e| panic!("freeze failed: {e}"));
        *preset.lock().unwrap() = Some(job.profile.clone());
        job.again = Some(flatcraft_engine::jobs::Again {
            of: "18c2f-7".into(),
            unsaved_changes: false,
            then: flatcraft_engine::jobs::Then {
                profile: job.profile.clone(),
                media: vec![job.steps[0].result.as_ref().map(|r| r.media.clone())],
            },
        });
        r.submit(job)
    };
    step_until(&mut h, "the file job runs", |_| {
        matches!(job(&s, id).state, JobState::Running { .. })
    });
    r.pause(id);
    *preset.lock().unwrap() = None;
    let seen = job(&s, id);
    app_mut(&mut h).act_on_job(panel::JobAsk::new(panel::JobVerb::Resume, &seen));
    h.run_plan();
    h.get_by_label(PRESET_UNREADABLE_PAUSED);
    assert!(matches!(job(&s, id).state, JobState::Paused { .. }));
    r.stop(id);
}

// ---------------------------------------------------------------- one line per job (0.4.0)

/// The buttons named `label` inside the docked panel.
fn in_dock<'a>(h: &'a AppHarness, label: &'a str) -> Vec<egui_kittest::Node<'a>> {
    let dock = app(h).ui.machines.rect.expect("the panel is docked");
    h.query_all_by_role_and_label(Role::Button, label)
        .filter(|n| dock.contains(n.rect().center()))
        .collect()
}

/// A job that runs and one in line behind it on the test machine, seen
/// from Prepare with the panel open.
fn two_jobs() -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    JobId,
    JobId,
    LetGo,
) {
    let (d, s, mut h, _clock, machine, go) = held_window();
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    let running = running_job(&mut h, &s, &machine);
    let queued = send(&s, &machine, Origin::User);
    step_until(&mut h, "the second job waits in line", |_| {
        job(&s, queued).state == JobState::Queued
    });
    open_panel(&mut h);
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    (d, s, h, running, queued, go)
}

#[test]
fn the_dock_shows_each_job_in_one_line_with_a_way_to_jobs() {
    let (_d, s, mut h, running, queued, _go) = two_jobs();
    // The name and the state word its row in Jobs has: a design without
    // a file goes by its tab.
    let first = h.get_by_label("Untitled 1: 42%").rect();
    let second = h.get_by_label("Untitled 1: Up next").rect();
    let buttons: Vec<_> = in_dock(&h, "Show in Jobs")
        .iter()
        .map(|n| n.rect())
        .collect();
    assert_eq!(buttons.len(), 2, "one per job");
    for (line, button) in [(first, buttons[0]), (second, buttons[1])] {
        assert!(
            (line.center().y - button.center().y).abs() < 1.0,
            "{line:?} and {button:?} in one line"
        );
        assert!(line.right() <= button.left(), "{line:?} {button:?}");
    }
    // The footer counts the rows of the tree.
    assert_eq!(app(&h).ui.jobs.count(), 2);
    assert_eq!(in_dock(&h, "Show in Jobs (2)").len(), 1);
    // A job that waits for the person says so in amber.
    runner(&s).pause(running);
    step_until(&mut h, "it pauses", |_| {
        matches!(job(&s, running).state, JobState::Paused { .. })
    });
    h.run_plan();
    let t = app(&h).tokens;
    assert!(
        texts(&h)
            .iter()
            .any(|(text, c, _)| text == "Untitled 1: Paused" && *c == t.warn_text)
    );
    runner(&s).cancel(queued);
    runner(&s).stop(running);
}

#[test]
fn the_dock_has_no_job_controls() {
    let (_d, s, h, running, queued, _go) = two_jobs();
    let none = |h: &AppHarness| {
        for label in [
            "Pause",
            "Resume",
            "Stop",
            "Cancel",
            "Continue...",
            start_check::OPEN_AGAIN,
            toasts::PICK_FOLDER,
        ] {
            assert!(in_dock(h, label).is_empty(), "{label} is in the dock");
        }
    };
    none(&h);
    // Neither for a job that waits at its start check.
    let mut h = h;
    runner(&s).stop(running);
    step_until(&mut h, "the second waits at its check", |_| {
        matches!(job(&s, queued).state, JobState::Waiting(_))
    });
    h.run_plan();
    h.get_by_label("Untitled 1: Waits for you");
    none(&h);
    runner(&s).cancel(queued);
}

#[test]
fn show_in_jobs_from_the_dock_picks_that_job() {
    use flatcraft::ui::jobs::tree::RowKey;
    let (_d, s, mut h, running, queued, _go) = two_jobs();
    let picked = |h: &AppHarness| app(h).ui.jobs.picked.clone().map(|p| p.key);
    in_dock(&h, "Show in Jobs")[1].click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert_eq!(picked(&h), Some(RowKey::Job(queued)));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    in_dock(&h, "Show in Jobs")[0].click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert_eq!(picked(&h), Some(RowKey::Job(running)));
    // The footer switches and leaves the pick as it is.
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    in_dock(&h, "Show in Jobs (2)")[0].click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Jobs);
    assert_eq!(picked(&h), Some(RowKey::Job(running)));
    assert!(app(&h).machines_open(), "the panel's choice stays");
    runner(&s).cancel(queued);
    runner(&s).stop(running);
}

#[test]
fn an_idle_machine_keeps_its_eject_mark_in_the_dock() {
    use flatcraft::ui::devices;
    let (dir, s, mut h, machine, _inside, _go) = usb_window();
    Machines::read(dir.path())
        .unwrap()
        .set_marks(
            dir.path(),
            &machine,
            false,
            Some(flatcraft_engine::machines::EjectReason::CancelledAtPlotter),
        )
        .unwrap();
    s.lock().unwrap().machines = Machines::read(dir.path()).unwrap();
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    app_mut(&mut h).set_machines_open(true);
    h.run_plan();
    h.get_by_label(devices::EJECT_TEXT);
    in_dock(&h, devices::EJECT_BUTTON)[0].click();
    h.run_plan();
    assert!(!s.lock().unwrap().machines.get(&machine).unwrap().has_mark());
    assert!(h.query_by_label(devices::EJECT_TEXT).is_none());
}

/// Jobs has no Machines panel, so the indicator has nothing to open or
/// fold there: dimmed, not pressed, with the reason on its card.
#[test]
fn jobs_has_no_dock_and_the_indicator_says_why() {
    const WHY: &str = "Jobs has no Machines panel: every job and every machine that needs you is in the list on the right.";
    let (_d, s, mut h, _clock, machine, _go) = held_window();
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).set_machines_open(true);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    assert!(app(&h).ui.machines.rect.is_none(), "no dock");
    assert!(app(&h).ui.machines.rail.is_none(), "no rail");
    let check = |h: &mut AppHarness, label: &str| {
        let n = h.get_by_role_and_label(Role::Button, label);
        let node = n.accesskit_node();
        assert!(node.is_disabled(), "{label} is dimmed");
        assert_eq!(node.toggled(), Some(Toggled::False), "{label}");
        let r = n.rect();
        assert!(!framed(h, r), "{label} does not look pressed");
        assert!(common::last_good::card_says(h, label, WHY), "{label}");
        h.get_by_role_and_label(Role::Button, label).click();
        h.run_plan();
        assert!(app(h).machines_open(), "a click folds nothing");
    };
    check(&mut h, panel::TITLE);
    // With a job it still shows its counts.
    let id = running_job(&mut h, &s, &machine);
    check(&mut h, "1 cutting");
    runner(&s).stop(id);
    // Back in Prepare it works as before.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let label = indicator(&h);
    let n = h.get_by_role_and_label(Role::Button, &label);
    assert!(!n.accesskit_node().is_disabled());
    assert_eq!(n.accesskit_node().toggled(), Some(Toggled::True));
}

/// A long name is cut short in its line: "Show in Jobs" stays whole, and
/// the line's card has the whole of it.
#[test]
fn a_long_job_name_leaves_show_in_jobs_whole() {
    const NAME: &str = "A birthday card with far too many balloons and one more line of text";
    let (d, s, mut h, _clock, machine, _go) = held_window();
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    let path = d.path().join(format!("{NAME}.flatcraft"));
    run(&s, "project.save", json!({ "path": path }));
    let id = running_job(&mut h, &s, &machine);
    open_panel(&mut h);
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    let dock = app(&h).ui.machines.rect.unwrap();
    let button = in_dock(&h, "Show in Jobs")[0].rect();
    assert!(dock.contains_rect(button), "{button:?} in {dock:?}");
    let line = panel::job_line(NAME, "42%");
    let label = h.get_by_label(&line).rect();
    assert!(label.right() <= button.left(), "{label:?} {button:?}");
    assert!(label.height() < metrics::CONTROL, "one line");
    assert!(common::last_good::card_says(
        &mut h,
        &line,
        panel::SHOW_IN_JOBS_HINT
    ));
    runner(&s).stop(id);
}
