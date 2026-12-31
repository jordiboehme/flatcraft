//! The window side of USB: a plotter found on USB is added in Manage
//! machines, the Machines panel says whether it is connected and whether
//! it needs a reset (with "I turned it off and on again"), an untested model is
//! marked, and Pause and Stop say that the plotter may go on for a moment.
//!
//! Every session here lists plotters through a `FakeFinder`
//! (`Session::with_finder`), never the real USB ports, and the window
//! lists them on the frame thread (`Polling::Inline`), so a poll lands in
//! the frame that asked for it.

use crate::common;
use common::RunPlan;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{AppHarness, app, app_mut, harness_with, import_square};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::devices::{self as usb_ui, Polling};
use flatcraft::ui::outcome;
use flatcraft::ui::toasts::ToastAction;
use flatcraft::ui::{machines_panel as panel, manage_machines as manage};
use flatcraft_device::PresetInfo;
use flatcraft_device::link::fake::{FakeEvent, FakeFinder};
use flatcraft_device::link::{Finder, Found};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::machines::{Machine, MachineId, Machines};
use flatcraft_engine::session::{Origin, Session};
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

// ---------------------------------------------------------------- helpers

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

/// A plotter on the fake bus.
fn plotter(pid: u16, serial: Option<&str>, port: &str) -> Found {
    Found {
        strings: Default::default(),
        vid: 0x0b4d,
        pid,
        serial: serial.map(str::to_string),
        port: port.into(),
    }
}

const CAMEO_2: u16 = 0x112b;
const CAMEO_4: u16 = 0x1137;

/// A fake bus with `plotters`, each answering "ready" a few times.
fn finder(plotters: Vec<Found>) -> Arc<FakeFinder> {
    Arc::new(FakeFinder::new(
        plotters
            .into_iter()
            .map(|f| (f, vec![FakeEvent::status("0"); 4]))
            .collect(),
    ))
}

/// A session on a tempdir that reaches the plotters of `bus` only, with
/// File Output and the USB machines `usb` (preset id, name, serial).
fn usb_session(
    dir: &tempfile::TempDir,
    bus: &Arc<FakeFinder>,
    usb: &[(&str, &str, Option<&str>)],
) -> (SharedSession, Vec<MachineId>) {
    std::fs::create_dir_all(dir.path().join("output")).unwrap();
    let mut machines = Machines::seeded(Some(dir.path().join("output")));
    let ids = usb
        .iter()
        .map(|(preset, name, serial)| {
            let info = PresetInfo {
                id: (*preset).into(),
                name: (*name).into(),
                system: true,
                inherits: None,
                simulator: false,
                developer: false,
                import_hint: None,
            };
            machines.add_with_serial(&info, false, serial.map(str::to_string))
        })
        .collect();
    machines.save(dir.path()).unwrap();
    let profiles = flatcraft_device::ProfileStore::load(&dir.path().join("profiles")).unwrap();
    let s = Session::with_finder(
        profiles,
        // These tests send unsaved designs; `tests/all/save_offer.rs` has the offer.
        flatcraft_engine::prefs::Preferences {
            offer_save: false,
            ..flatcraft_engine::prefs::Preferences::default()
        },
        true,
        dir.path().to_path_buf(),
        Arc::clone(bus) as Arc<dyn Finder>,
    );
    (Arc::new(Mutex::new(s)), ids)
}

/// The window's clock, moved by hand.
type Clock = Arc<Mutex<Instant>>;

/// A window that polls the fake bus on the frame thread, on `clock`.
fn window(dir: &tempfile::TempDir, s: &SharedSession) -> (AppHarness, Clock) {
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(dir, s.clone(), move |a| {
        a.with_clock(move || *c.lock().unwrap())
            .with_device_polling(Polling::Inline)
    });
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.run_plan();
    (h, clock)
}

/// Moves the clock past the poll interval and lets the window poll.
fn next_poll(h: &mut AppHarness, clock: &Clock) {
    *clock.lock().unwrap() += usb_ui::POLL_EVERY + Duration::from_millis(1);
    h.run_plan();
    h.run_plan();
}

fn stored(dir: &Path) -> Vec<Machine> {
    Machines::read(dir).unwrap().list
}

fn stored_one(dir: &Path, id: &MachineId) -> Machine {
    stored(dir).into_iter().find(|m| &m.id == id).unwrap()
}

fn open_panel(h: &mut AppHarness) {
    if !app(h).machines_open() {
        app_mut(h).set_machines_open(true);
        h.run_plan();
    }
}

/// Waits for the start check card of `job` and shows it in Jobs.
fn card_in_jobs(h: &mut AppHarness, job: flatcraft_engine::jobs::JobId) {
    step_until(h, "the start check card", |h| {
        app(h).ui.start_check.card(job).is_some()
    });
    app_mut(h).ui.workspace = flatcraft::ui::Workspace::Jobs;
    h.run_plan();
    if let Some(start) = h.query_by_role_and_label(Role::Button, "Start cutting") {
        start.scroll_to_me();
        h.run_plan();
    }
}

/// Shows Jobs, where a job's lines and its buttons are.
fn show_jobs(h: &mut AppHarness) {
    app_mut(h).ui.workspace = flatcraft::ui::Workspace::Jobs;
    h.run_plan();
    h.run_plan();
}

/// Leaves Jobs for the design, where the Machines panel and Manage
/// machines are.
fn back_to_prepare(h: &mut AppHarness) {
    app_mut(h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
}

fn open_manage(h: &mut AppHarness) {
    app_mut(h).ui.workspace = flatcraft::ui::Workspace::Machines;
    h.run_plan();
    h.run_plan();
}

fn open_add_menu(h: &mut AppHarness) {
    h.get_by_label(manage::ADD).click();
    h.run_plan();
}

/// Hovers the widget `label` (the first one: a card shown before repeats
/// its label in its title) and says whether a card with `text` shows.
fn card_says(h: &mut AppHarness, label: &str, text: &str) -> bool {
    // Away first, so the card of the widget hovered before goes.
    h.input_mut()
        .events
        .push(egui::Event::PointerMoved(egui::pos2(1.0, 1.0)));
    h.run_plan();
    let before = common::cards_saying(h, text);
    h.query_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("no {label}"))
        .hover();
    h.run_plan();
    h.run_plan();
    common::cards_saying(h, text) > before
}

/// The labels that start with `start` (a "Connected, ..." line is not a
/// "Not connected, ..." one, whatever the case).
fn lines_starting(h: &AppHarness, start: &str) -> Vec<String> {
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() != Role::TextRun)
        .filter_map(|n| {
            let a = n.accesskit_node();
            a.label().or_else(|| a.value())
        })
        .filter(|l| l.starts_with(start))
        .collect()
}

/// The one connection line that starts with `start`.
fn connection_line(h: &AppHarness, start: &str) -> String {
    let lines = lines_starting(h, start);
    assert_eq!(lines.len(), 1, "{lines:?}");
    lines[0].clone()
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

/// A send of the person's to `machine`. Returns the job.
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

fn runner(s: &SharedSession) -> Arc<flatcraft_engine::jobs::JobRunner> {
    s.lock().unwrap().jobs.clone()
}

/// A session whose Cameo 2 machine "Cameo" (serial SER1) is on the bus,
/// with a square on the mat and the first job write held until `go`.
#[allow(clippy::type_complexity)]
fn held_usb_job() -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    MachineId,
    JobId,
    std::sync::mpsc::Sender<()>,
) {
    held_usb_job_beside(Vec::new())
}

/// [`held_usb_job`] with the plotters `others` on the bus as well.
#[allow(clippy::type_complexity)]
fn held_usb_job_beside(
    others: Vec<Found>,
) -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    MachineId,
    JobId,
    std::sync::mpsc::Sender<()>,
) {
    let dir = tempfile::tempdir().unwrap();
    let mut on_bus = vec![plotter(CAMEO_2, Some("SER1"), "usb-1")];
    on_bus.extend(others);
    let bus = finder(on_bus);
    let (inside_tx, inside_rx) = std::sync::mpsc::channel::<()>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new(Some((inside_tx, go_rx)));
    bus.on_write("usb-1", move |bytes| {
        if bytes != [0x1b, 0x05]
            && let Some((inside, go)) = held.lock().unwrap().take()
        {
            inside.send(()).unwrap();
            go.recv().unwrap();
        }
    });
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    import_square(&s);
    let (mut h, _clock) = window(&dir, &s);
    let id = send(&s, &ids[0]);
    runner(&s).wait_settled(id);
    runner(&s).start(id, Origin::User, false).unwrap();
    inside_rx.recv().unwrap();
    h.run_plan();
    (dir, s, h, ids[0].clone(), id, go_tx)
}

// ---------------------------------------------------------------- tests

#[test]
fn add_lists_the_connected_plotters() {
    // Nothing on the bus: the group says what to do.
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(Vec::new());
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    h.get_by_label(manage::USB);
    let none = h.get_by_role_and_label(Role::Button, usb_ui::NO_PLOTTER_FOUND);
    assert!(none.accesskit_node().is_disabled());
    assert!(card_says(&mut h, usb_ui::NO_PLOTTER_FOUND, "Plug"));
    // Once, not twice.
    assert_eq!(
        h.query_all_by_label_contains("Plug the plotter in").count(),
        1,
        "the card says what to do once"
    );
    // No preset is offered as a plotter over USB any more.
    assert!(
        h.query_by_role_and_label(Role::Button, "Silhouette Cameo 2")
            .is_none()
    );
    drop(h);
    let _ = clock;

    // A Cameo 2 on the bus: listed by its preset's name, and added with
    // its serial.
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER9"), "usb-9")]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    let cameo = h.get_by_role_and_label(Role::Button, "Silhouette Cameo 2");
    assert!(!cameo.accesskit_node().is_disabled());
    assert!(h.query_by_label(usb_ui::NO_PLOTTER_FOUND).is_none());
    let before = stored(dir.path()).len();
    h.get_by_role_and_label(Role::Button, "Silhouette Cameo 2")
        .click();
    h.run_plan();
    let all = stored(dir.path());
    assert_eq!(all.len(), before + 1);
    let added = all.last().unwrap();
    assert_eq!(added.profile_id, "silhouette-cameo-2");
    assert_eq!(added.serial.as_deref(), Some("SER9"));
    assert!(added.save_to.is_none(), "a plotter saves no files");
    assert!(!added.needs_reset);
    // Picked at once, and connected in the list.
    assert_eq!(app(&h).ui.manage.selected.as_ref(), Some(&added.id));
    // The same plotter cannot be added twice: the menu's entry (not the
    // list's row of the new machine) is dimmed and says why.
    open_add_menu(&mut h);
    let again = h
        .query_all_by_role_and_label(Role::Button, "Silhouette Cameo 2")
        .find(|n| n.accesskit_node().is_disabled())
        .expect("the dimmed entry of the menu");
    assert!(again.accesskit_node().is_disabled());
    again.hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(&usb_ui::already_added("Silhouette Cameo 2"))
            .next()
            .is_some()
    );
}

#[test]
fn an_unknown_silhouette_is_listed_but_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(0x11ff, Some("X1"), "usb-7")]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    let name = usb_ui::unknown_model(0x0b4d, 0x11ff);
    assert_eq!(name, "Unknown Silhouette (0b4d:11ff)");
    let b = h.get_by_role_and_label(Role::Button, &name);
    assert!(b.accesskit_node().is_disabled(), "listed, dimmed");
    assert!(card_says(&mut h, &name, usb_ui::UNKNOWN_WHY));
    assert_eq!(
        usb_ui::UNKNOWN_WHY,
        "FlatCraft does not know this model yet. Report it with the link below."
    );
    let before = stored(dir.path()).len();
    h.get_by_role_and_label(Role::Button, &name).click();
    h.run_plan();
    assert_eq!(stored(dir.path()).len(), before, "nothing added");
    // A line asks to report the model by its id, and a link opens the
    // plotter form of the issue tracker with the id filled in.
    if h.query_by_label(&name).is_none() {
        open_add_menu(&mut h);
    }
    let ask = usb_ui::unknown_report(0x0b4d, 0x11ff);
    assert_eq!(
        ask,
        "Tell me about it with its id 0b4d:11ff, so a later FlatCraft can learn it."
    );
    assert!(h.query_by_label(&ask).is_some(), "the line shows");
    assert_eq!(usb_ui::REPORT_MODEL, "Report this model");
    assert!(card_says(
        &mut h,
        usb_ui::REPORT_MODEL,
        usb_ui::REPORT_MODEL_CARD
    ));
    let url = usb_ui::report_url(0x0b4d, 0x11ff);
    assert!(
        url.starts_with(flatcraft::ui::help::PLOTTER_URL) && url.ends_with("&usb=0b4d%3A11ff"),
        "{url}"
    );
    let opened = common::capture(&mut h, |h| {
        h.get_by_role_and_label(Role::Link, usb_ui::REPORT_MODEL)
            .click();
        h.run_plan();
    });
    assert_eq!(opened.urls(), [url]);
    for t in [
        ask.as_str(),
        usb_ui::REPORT_MODEL,
        usb_ui::REPORT_MODEL_CARD,
    ] {
        assert!(!t.contains('\u{2014}'), "{t}");
    }
}

#[test]
fn an_untested_model_says_so_in_add_card_and_check() {
    assert_eq!(usb_ui::UNTESTED, "Untested");
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![
        plotter(CAMEO_4, Some("C4"), "usb-4"),
        plotter(CAMEO_2, Some("C2"), "usb-2"),
    ]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    // The Cameo 4 is marked, the Cameo 2 (tested) is not.
    assert_eq!(h.query_all_by_label(usb_ui::UNTESTED).count(), 1);
    assert!(card_says(&mut h, usb_ui::UNTESTED, usb_ui::UNTESTED_CARD));
    assert!(card_says(
        &mut h,
        "Silhouette Cameo 4",
        &usb_ui::add_card_with("Silhouette Cameo 4", Some(usb_ui::Untested::Answers), "")
    ));
    h.get_by_role_and_label(Role::Button, "Silhouette Cameo 4")
        .click();
    h.run_plan();
    let cameo4 = stored(dir.path())
        .into_iter()
        .find(|m| m.profile_id == "silhouette-cameo-4")
        .expect("added");
    // Add the Cameo 2 as well: a tested model, never marked.
    open_add_menu(&mut h);
    h.query_all_by_role_and_label(Role::Button, "Silhouette Cameo 2")
        .last()
        .unwrap()
        .click();
    h.run_plan();
    h.run_plan();
    // The Cameo 4's row in Machines says it, the Cameo 2's not.
    assert_eq!(h.query_all_by_label(usb_ui::UNTESTED).count(), 1);
    assert!(card_says(&mut h, usb_ui::UNTESTED, usb_ui::UNTESTED_CARD));
    // The machine cards in the Machines panel: the same.
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
    open_panel(&mut h);
    assert_eq!(h.query_all_by_label(usb_ui::UNTESTED).count(), 1);
    assert!(card_says(&mut h, usb_ui::UNTESTED, usb_ui::UNTESTED_CARD));
    app_mut(&mut h).set_machines_open(false);
    // Send a job: the start check says it too.
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-4" }));
    import_square(&s);
    h.run_plan();
    let id = send(&s, &cameo4.id);
    runner(&s).wait_settled(id);
    card_in_jobs(&mut h, id);
    let check = app(&h).ui.start_check.card(id).unwrap().check.clone();
    assert!(check.untested, "the check carries it");
    assert!(check.connected);
    h.get_by_label(usb_ui::UNTESTED);
    assert!(card_says(&mut h, usb_ui::UNTESTED, usb_ui::UNTESTED_CARD));
    runner(&s).cancel(id);
}

#[test]
fn the_card_shows_connected_and_not_connected() {
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    let (mut h, clock) = window(&dir, &s);
    open_panel(&mut h);
    // The first poll ran at the window's start: it is there.
    h.get_by_label(&panel::connected(None));
    assert!(h.query_by_label(&panel::not_connected(None)).is_none());
    assert!(card_says(&mut h, &panel::connected(None), "USB"));
    // Unplugged: the next poll sees it.
    bus.unplug("usb-1");
    next_poll(&mut h, &clock);
    h.get_by_label(&panel::not_connected(None));
    assert!(h.query_by_label(&panel::connected(None)).is_none());
    assert!(card_says(
        &mut h,
        &panel::not_connected(None),
        "Plug the plotter in"
    ));
    // Back again.
    bus.plug_in("usb-1");
    next_poll(&mut h, &clock);
    h.get_by_label(&panel::connected(None));
    // Its card says Linux needs the udev rule (shown on Linux only).
    let linux = usb_ui::not_connected_card(true);
    assert!(
        linux.contains(&flatcraft_device::link::udev_rule()),
        "{linux}"
    );
    assert!(linux.contains("Then plug the plotter in again."), "{linux}");
    assert!(
        linux.contains("/etc/udev/rules.d/70-flatcraft.rules"),
        "{linux}"
    );
    assert!(!usb_ui::not_connected_card(false).contains("udev"));
    // The Manage machines list shows the same dot.
    let _ = ids;
}

#[test]
fn needs_reset_shows_the_button_and_it_clears() {
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![
        plotter(CAMEO_2, Some("SER1"), "usb-1"),
        plotter(CAMEO_4, Some("SER4"), "usb-4"),
    ]);
    let (s, ids) = usb_session(
        &dir,
        &bus,
        &[
            ("silhouette-cameo-2", "Cameo", Some("SER1")),
            ("silhouette-cameo-4", "Big Cameo", Some("SER4")),
        ],
    );
    for id in &ids {
        let mut all = Machines::read(dir.path()).unwrap();
        all.mark_needs_reset(dir.path(), id).unwrap();
    }
    let (mut h, clock) = window(&dir, &s);
    open_panel(&mut h);
    // Both say so, each with the button.
    assert_eq!(
        h.query_all_by_label(flatcraft_engine::jobs::usb::NEEDS_RESET)
            .count(),
        2
    );
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, usb_ui::RESET_BUTTON)
            .count(),
        2
    );
    assert!(card_says(&mut h, usb_ui::RESET_BUTTON, usb_ui::RESET_HINT));
    // The person's click clears the first one at once.
    h.query_all_by_role_and_label(Role::Button, usb_ui::RESET_BUTTON)
        .next()
        .unwrap()
        .click();
    h.run_plan();
    assert!(!stored_one(dir.path(), &ids[0]).needs_reset);
    assert!(stored_one(dir.path(), &ids[1]).needs_reset);
    assert!(!s.lock().unwrap().machines.get(&ids[0]).unwrap().needs_reset);
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, usb_ui::RESET_BUTTON)
            .count(),
        1
    );
    // The second plotter goes away and comes back (a re-plug looks the
    // same as a switch off and on): the mark stays, and the card says what
    // FlatCraft saw and points at the button.
    assert!(
        h.query_all_by_label_contains(usb_ui::BACK_AGAIN)
            .next()
            .is_none(),
        "nothing seen yet"
    );
    bus.unplug("usb-4");
    next_poll(&mut h, &clock);
    bus.plug_in("usb-4");
    next_poll(&mut h, &clock);
    assert!(
        stored_one(dir.path(), &ids[1]).needs_reset,
        "the mark stays"
    );
    assert!(s.lock().unwrap().machines.get(&ids[1]).unwrap().needs_reset);
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, usb_ui::RESET_BUTTON)
            .count(),
        1,
        "the button is still offered"
    );
    assert!(
        h.query_all_by_label_contains(usb_ui::BACK_AGAIN)
            .next()
            .is_some(),
        "it says the plotter went away and came back"
    );
    // The person's click clears it, and the line goes with the mark.
    h.get_by_role_and_label(Role::Button, usb_ui::RESET_BUTTON)
        .click();
    h.run_plan();
    assert!(!stored_one(dir.path(), &ids[1]).needs_reset);
    assert!(
        h.query_all_by_label_contains(usb_ui::BACK_AGAIN)
            .next()
            .is_none()
    );
}

#[test]
fn a_plotter_only_switched_on_is_not_away_and_back() {
    // FlatCraft starts with a mark while the plotter is off. Switching it
    // on is no "away and back": FlatCraft never saw it go away.
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    bus.unplug("usb-1");
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    let mut all = Machines::read(dir.path()).unwrap();
    all.mark_needs_reset(dir.path(), &ids[0]).unwrap();
    let (mut h, clock) = window(&dir, &s);
    open_panel(&mut h);
    next_poll(&mut h, &clock);
    bus.plug_in("usb-1");
    next_poll(&mut h, &clock);
    next_poll(&mut h, &clock);
    let line = |h: &AppHarness| {
        h.query_all_by_label_contains(usb_ui::BACK_AGAIN)
            .next()
            .is_some()
    };
    assert!(!line(&h), "only switched on: FlatCraft never saw it away");
    assert!(stored_one(dir.path(), &ids[0]).needs_reset);
    // Now it really goes away and comes back while marked.
    bus.unplug("usb-1");
    next_poll(&mut h, &clock);
    assert!(!line(&h), "away, not back yet");
    bus.plug_in("usb-1");
    next_poll(&mut h, &clock);
    assert!(line(&h), "seen away and back");
    assert!(stored_one(dir.path(), &ids[0]).needs_reset, "still marked");
}

#[test]
fn the_reset_button_says_it_like_the_help_desk() {
    assert_eq!(usb_ui::RESET_BUTTON, "I turned it off and on again");
    assert!(
        usb_ui::RESET_HINT.contains("Have you tried turning it off and on again?"),
        "{}",
        usb_ui::RESET_HINT
    );
    // It still says plainly what the button does and why a re-plug is
    // not enough.
    assert!(
        usb_ui::RESET_HINT.contains("Tells FlatCraft that you switched the plotter off and on")
    );
    assert!(usb_ui::RESET_HINT.contains("cable"));
    assert!(!usb_ui::RESET_HINT.contains("on its own"));
    assert!(
        usb_ui::BACK_AGAIN.contains(usb_ui::RESET_BUTTON) || usb_ui::BACK_AGAIN.contains("below")
    );
    for t in [usb_ui::RESET_BUTTON, usb_ui::RESET_HINT, usb_ui::BACK_AGAIN] {
        assert!(!t.contains('\u{2014}'), "{t}");
    }
}

#[test]
fn a_running_usb_job_shows_no_reset() {
    let (dir, s, mut h, machine, id, go) = held_usb_job();
    // The job's own mark is on disk while it sends (so a crash leaves it).
    assert!(stored_one(dir.path(), &machine).needs_reset);
    // Neither view says the plotter needs a reset: it does not, the job
    // runs fine.
    let no_reset = |h: &AppHarness| {
        h.query_all_by_label_contains(flatcraft_engine::jobs::usb::NEEDS_RESET)
            .next()
            .is_none()
            && h.query_by_label(usb_ui::RESET_BUTTON).is_none()
    };
    open_panel(&mut h);
    assert!(no_reset(&h), "the panel during a healthy job");
    app_mut(&mut h).set_machines_open(false);
    open_manage(&mut h);
    h.get_by_role_and_label(Role::Button, "Cameo").click();
    h.run_plan();
    assert!(no_reset(&h), "Machines during a healthy job");
    // A click from a frame drawn before the job started finds the job
    // holding the plotter: the job's mark stays.
    app_mut(&mut h).clear_reset_mark(&machine);
    h.run_plan();
    assert!(stored_one(dir.path(), &machine).needs_reset, "kept");
    assert!(
        s.lock()
            .unwrap()
            .machines
            .get(&machine)
            .unwrap()
            .needs_reset
    );
    go.send(()).unwrap();
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
    assert!(!stored_one(dir.path(), &machine).needs_reset);
}

#[test]
fn a_machine_without_its_preset_can_be_reset_in_manage_machines() {
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(Vec::new());
    let (s, ids) = usb_session(&dir, &bus, &[("gone-plotter", "Old cutter", Some("OLD"))]);
    let mut all = Machines::read(dir.path()).unwrap();
    all.mark_needs_reset(dir.path(), &ids[0]).unwrap();
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    h.get_by_role_and_label(Role::Button, "Old cutter").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, usb_ui::RESET_BUTTON)
        .click();
    h.run_plan();
    assert!(!stored_one(dir.path(), &ids[0]).needs_reset);
}

#[test]
fn pause_and_stop_say_the_plotter_may_go_on() {
    assert_eq!(
        panel::PAUSE_HINT,
        "Pause stops sending. The plotter still finishes what it already has, and that can be the whole job."
    );
    // Pause is dimmed on USB, and its card points at the plotter, not at
    // Stop: Stop does not halt the knife there.
    assert!(
        flatcraft_engine::jobs::runner::PAUSE_WAITS.contains("touchscreen"),
        "{}",
        flatcraft_engine::jobs::runner::PAUSE_WAITS
    );
    let (_dir, s, mut h, _machine, id, go) = held_usb_job();
    show_jobs(&mut h);
    let pause = h.get_by_role_and_label(Role::Button, panel::PAUSE);
    assert!(pause.accesskit_node().is_disabled());
    assert!(card_says(
        &mut h,
        panel::PAUSE,
        flatcraft_engine::jobs::runner::PAUSE_WAITS
    ));
    assert!(card_says(&mut h, panel::PAUSE, panel::PAUSE_HINT));
    // Stop asks first, and says the plotter may cut on, maybe the whole
    // job.
    h.get_by_role_and_label(Role::Button, panel::STOP).click();
    h.run_plan();
    h.get_by_label(usb_ui::STOP_PLOTTER);
    assert_eq!(
        usb_ui::STOP_PLOTTER,
        "The plotter goes on until its buffer is empty, maybe the whole job. Only its touchscreen or its power switch stops it."
    );
    h.get_by_role_and_label(Role::Button, panel::KEEP_GOING)
        .click();
    h.run_plan();
    go.send(()).unwrap();
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
}

#[test]
fn the_start_check_asks_if_the_plotter_stopped() {
    // A send-only plotter never says it is done: the next check asks.
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    bus.send_only("usb-1");
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    import_square(&s);
    let (mut h, _clock) = window(&dir, &s);
    let first = send(&s, &ids[0]);
    runner(&s).wait_settled(first);
    runner(&s).start(first, Origin::User, false).unwrap();
    assert_eq!(
        runner(&s).wait_finished(first).unwrap().state,
        JobState::Done
    );
    h.run_plan();
    let second = send(&s, &ids[0]);
    runner(&s).wait_settled(second);
    card_in_jobs(&mut h, second);
    h.get_by_label_contains(flatcraft_engine::jobs::check::END_NOT_SEEN);
    runner(&s).cancel(second);
    back_to_prepare(&mut h);
    // The Machines panel asks the same, with its own button.
    open_panel(&mut h);
    h.get_by_label(usb_ui::END_NOT_SEEN_TEXT);
    h.get_by_role_and_label(Role::Button, usb_ui::END_SEEN_BUTTON);
}

#[test]
fn the_plotter_picker_saves_the_serial_and_waits_for_a_reset() {
    use flatcraft_engine::jobs::usb::SEVERAL;
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![
        plotter(CAMEO_2, Some("SER1"), "usb-1"),
        plotter(CAMEO_2, Some("SER2"), "usb-2"),
        plotter(CAMEO_2, None, "usb-3"),
    ]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", None)]);
    let (mut h, clock) = window(&dir, &s);
    // Several of its model and no serial: the panel says so, with a card.
    open_panel(&mut h);
    h.get_by_label(SEVERAL);
    assert!(card_says(&mut h, SEVERAL, usb_ui::SEVERAL_CARD));
    assert!(usb_ui::SEVERAL_CARD.contains("only one of them at a time"));
    app_mut(&mut h).set_machines_open(false);
    // Manage machines: the Plotter choice lists the ones with a serial.
    open_manage(&mut h);
    h.get_by_role_and_label(Role::Button, "Cameo").click();
    h.run_plan();
    assert!(card_says(&mut h, manage::PLOTTER, manage::PLOTTER_HINT));
    assert!(manage::PLOTTER_HINT.contains("only one of them at a time"));
    h.get_by_role_and_label(Role::ComboBox, manage::PLOTTER)
        .click();
    h.run_plan();
    assert!(h.query_by_label("usb-3").is_none(), "no serial, not listed");
    h.get_by_label("SER2").click();
    h.run_plan();
    assert_eq!(
        stored_one(dir.path(), &ids[0]).serial.as_deref(),
        Some("SER2")
    );
    assert_eq!(
        s.lock()
            .unwrap()
            .machines
            .get(&ids[0])
            .unwrap()
            .serial
            .as_deref(),
        Some("SER2")
    );
    // With a reset mark the choice waits: the plotter it is on may still
    // hold part of a job, and its watch follows that plotter.
    let mut all = Machines::read(dir.path()).unwrap();
    all.mark_needs_reset(dir.path(), &ids[0]).unwrap();
    next_poll(&mut h, &clock);
    let combo = h.get_by_role_and_label(Role::ComboBox, manage::PLOTTER);
    assert!(combo.accesskit_node().is_disabled(), "dimmed while marked");
    assert!(card_says(&mut h, manage::PLOTTER, manage::PLOTTER_MARKED));
    // A pick from a frame drawn before the mark is refused.
    app_mut(&mut h).pick_plotter(&ids[0], Some("SER1".into()));
    h.run_plan();
    let m = stored_one(dir.path(), &ids[0]);
    assert_eq!(m.serial.as_deref(), Some("SER2"), "refused");
    assert!(m.needs_reset, "the mark stays");
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == manage::PLOTTER_MARKED)
    );
}

#[test]
fn the_plotter_choice_waits_while_a_job_is_sent() {
    let (dir, s, mut h, machine, id, go) =
        held_usb_job_beside(vec![plotter(CAMEO_2, Some("SER2"), "usb-2")]);
    open_manage(&mut h);
    h.get_by_role_and_label(Role::Button, "Cameo").click();
    h.run_plan();
    let combo = h.get_by_role_and_label(Role::ComboBox, manage::PLOTTER);
    assert!(combo.accesskit_node().is_disabled(), "dimmed while sending");
    assert!(card_says(&mut h, manage::PLOTTER, manage::PLOTTER_BUSY));
    // A pick from a frame drawn before the job started is refused.
    app_mut(&mut h).pick_plotter(&machine, Some("SER2".into()));
    h.run_plan();
    assert_eq!(
        stored_one(dir.path(), &machine).serial.as_deref(),
        Some("SER1"),
        "refused"
    );
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == manage::PLOTTER_BUSY)
    );
    go.send(()).unwrap();
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
}

#[test]
fn a_second_plotter_without_a_serial_is_not_added_twice() {
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, None, "usb-1")]);
    let (s, _) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", None)]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    let entry = h.get_by_role_and_label(Role::Button, "Silhouette Cameo 2");
    assert!(entry.accesskit_node().is_disabled());
    // (The list's row of "Cameo" names its preset too: hover the entry.)
    entry.hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(&usb_ui::same_model_added("Cameo"))
            .next()
            .is_some()
    );
    let before = stored(dir.path()).len();
    h.get_by_role_and_label(Role::Button, "Silhouette Cameo 2")
        .click();
    h.run_plan();
    assert_eq!(stored(dir.path()).len(), before, "nothing added");
}

#[test]
fn the_cut_bar_never_adds_a_plotter_over_usb() {
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(Vec::new());
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    let before = stored(dir.path()).len();
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![flatcraft::ui::Action::AddMachine {
            doc_id,
            preset_id: "silhouette-cameo-2".into(),
        }],
    );
    h.run_plan();
    assert_eq!(stored(dir.path()).len(), before, "nothing added");
    assert!(
        app(&h).ui.toasts.iter().any(|t| t.text == manage::USB_WHY),
        "it says where a plotter over USB is added"
    );
}

/// The phrases of the time USB was not there yet.
const SOON: [&str; 12] = [
    "usb cutting comes",
    "comes with usb cutting",
    "cutting over usb comes next",
    "usb is coming",
    "over usb yet",
    "usb yet",
    "usb support, which comes",
    "usb cutting is not there",
    "usb is not there",
    "until usb",
    "usb comes later",
    "cutting over usb, the cameo 2 first",
];

/// The files of the window, the README and docs/. The website is not read: CI
/// counts most of `site/` as documentation, so a test may read only the
/// files it classes as code (`tests/all/ci_paths.rs`).
fn texts() -> Vec<(PathBuf, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = Vec::new();
    let mut dirs = vec![root.join("src")];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push((p.clone(), std::fs::read_to_string(&p).unwrap()));
            }
        }
    }
    out.push(read(root.join("../../README.md")));
    // Every text under docs/, but the history: the plans and research
    // notes say what was true when they were written.
    let docs = root.join("../../docs");
    let history = [docs.join("superpowers"), docs.join("protocol/research")];
    let mut dirs = vec![docs.clone()];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if history.iter().any(|h| p.starts_with(h)) {
                continue;
            }
            if p.is_dir() {
                dirs.push(p);
            } else if let Ok(text) = std::fs::read_to_string(&p) {
                out.push((p, text));
            }
        }
    }
    out
}

fn read(p: PathBuf) -> (PathBuf, String) {
    let text = std::fs::read_to_string(&p).unwrap();
    (p, text)
}

#[test]
fn no_text_says_usb_is_coming() {
    for (path, text) in texts() {
        let lower = text.to_lowercase().replace('\n', " ");
        let lower = lower.split_whitespace().collect::<Vec<_>>().join(" ");
        for phrase in SOON {
            assert!(
                !lower.contains(phrase),
                "{} still says \"{phrase}\"",
                path.display()
            );
        }
    }
}

#[test]
fn usb_texts_have_no_em_dash() {
    let all = usb_ui::texts();
    assert!(all.len() > 10, "{all:?}");
    for text in all {
        assert!(!text.contains('\u{2014}'), "{text}");
        assert!(!text.contains("Task"), "{text}");
        assert!(!text.to_lowercase().contains("milestone"), "{text}");
    }
}

/// The wording checks cover the dimmed reasons of the HPGL USB rows in
/// Profiles, and the Speed card says the preset's speed replaces the
/// panel's.
#[test]
fn usb_texts_cover_the_hpgl_usb_rows() {
    let all = usb_ui::texts();
    for t in [
        flatcraft_device::store::HPGL_USB_IDS_ONLY,
        flatcraft::ui::profiles_window::HPGL_USB_IDS_FIXED,
    ] {
        assert!(all.iter().any(|a| a == t), "{t}");
    }
    let speed = flatcraft::ui::cut_bar::usb_speed_sent(20);
    assert!(
        speed.contains("VS20 from this cutter's preset, instead of the speed on its panel."),
        "{speed}"
    );
}

/// No window test can reach the real USB ports: every session of the
/// window's code and tests lists plotters through a fake finder (only
/// `main` builds a session on the real ports), and only `main` turns the
/// worker poll on. The patterns are put together here, so this file does
/// not match itself.
#[test]
fn no_window_test_reaches_the_real_usb_ports() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let real_session = format!("{}::{}(", "Session", "new");
    let worker = format!("{}::{}", "Polling", "Worker");
    let mut files = Vec::new();
    let mut dirs = vec![root.join("src"), root.join("tests")];
    while let Some(d) = dirs.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "rs") {
                files.push(p);
            }
        }
    }
    // The screenshots are a window test too.
    files.push(root.join("../../docs/images/readme_shots.rs"));
    for p in files {
        let text = std::fs::read_to_string(&p).unwrap();
        let main = p.ends_with("src/main.rs");
        if !main {
            assert!(
                !text.contains(&real_session),
                "{} builds a session on the real USB ports: use Session::with_finder with a FakeFinder",
                p.display()
            );
        }
        let allowed = main || p.ends_with("src/ui/devices.rs");
        assert!(
            allowed || !text.contains(&worker),
            "{} lists the real USB ports on a worker",
            p.display()
        );
    }
}

// ---------------------------------------------------------------- other windows, reset state in the start check

/// Holds the sending lock of machine `id` from a handle of its own, as
/// another FlatCraft process does while it sends to that machine.
fn hold_sending_lock(dir: &Path, id: &MachineId) -> std::fs::File {
    let path = flatcraft_engine::locks::sending_lock_path(dir, id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let f = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .unwrap();
    f.lock().unwrap();
    f
}

#[test]
fn a_job_sent_by_another_window_shows_no_reset() {
    use flatcraft_engine::jobs::usb::{NEEDS_RESET, SENDING_ELSEWHERE};
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    let mut all = Machines::read(dir.path()).unwrap();
    all.mark_needs_reset(dir.path(), &ids[0]).unwrap();
    // Another window sends to it: the mark is that job's own.
    let other = hold_sending_lock(dir.path(), &ids[0]);
    let (mut h, clock) = window(&dir, &s);
    open_panel(&mut h);
    h.run_plan();
    assert!(
        h.query_all_by_label(SENDING_ELSEWHERE).next().is_some(),
        "the panel says another window is sending"
    );
    assert!(h.query_all_by_label(NEEDS_RESET).next().is_none());
    assert!(h.query_by_label(usb_ui::RESET_BUTTON).is_none());
    // Manage machines says the same, with no button.
    app_mut(&mut h).set_machines_open(false);
    open_manage(&mut h);
    h.get_by_role_and_label(Role::Button, "Cameo").click();
    h.run_plan();
    assert!(h.query_by_label(usb_ui::RESET_BUTTON).is_none());
    assert!(h.query_all_by_label(NEEDS_RESET).next().is_none());
    // A click from a frame drawn before leaves the other job's guard.
    app_mut(&mut h).clear_reset_mark(&ids[0]);
    h.run_plan();
    assert!(stored_one(dir.path(), &ids[0]).needs_reset, "kept");
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == usb_ui::RESET_ELSEWHERE),
        "it says why"
    );
    // That job crashed and left its mark: now it is a reset to ask for.
    // The window looks at the lock file at most every ELSEWHERE_EVERY,
    // not at every frame.
    drop(other);
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    open_panel(&mut h);
    h.run_plan();
    assert!(
        h.query_all_by_label(SENDING_ELSEWHERE).next().is_some(),
        "not looked at again yet"
    );
    *clock.lock().unwrap() += usb_ui::ELSEWHERE_EVERY;
    h.run_plan();
    assert!(h.query_all_by_label(NEEDS_RESET).next().is_some());
    assert!(h.query_by_label(usb_ui::RESET_BUTTON).is_some());
}

#[test]
fn an_eject_mark_of_a_job_sent_by_another_window_says_sending_elsewhere() {
    use flatcraft_engine::jobs::usb::SENDING_ELSEWHERE;
    use flatcraft_engine::machines::EjectReason;
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    // Another window's job is in its watch: only "end not seen" on disk.
    let mut all = Machines::read(dir.path()).unwrap();
    all.set_marks(dir.path(), &ids[0], false, Some(EjectReason::EndNotSeen))
        .unwrap();
    let _other = hold_sending_lock(dir.path(), &ids[0]);
    let (mut h, _clock) = window(&dir, &s);
    open_panel(&mut h);
    h.run_plan();
    assert!(
        h.query_all_by_label(SENDING_ELSEWHERE).next().is_some(),
        "the panel says another window is sending"
    );
}

#[test]
fn the_start_check_follows_a_mark_of_another_machine_on_the_plotter() {
    use flatcraft_engine::jobs::usb::needs_reset_of;
    // "Cameo" (marked) and "Cameo B" (no serial) reach the one plotter.
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(
        &dir,
        &bus,
        &[
            ("silhouette-cameo-2", "Cameo", Some("SER1")),
            ("silhouette-cameo-2", "Cameo B", None),
        ],
    );
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    import_square(&s);
    let mut all = Machines::read(dir.path()).unwrap();
    all.mark_needs_reset(dir.path(), &ids[0]).unwrap();
    let (mut h, clock) = window(&dir, &s);
    let id = send(&s, &ids[1]);
    runner(&s).wait_settled(id);
    card_in_jobs(&mut h, id);
    *clock.lock().unwrap() += Duration::from_secs(1);
    h.run_plan();
    let start = h.get_by_role_and_label(Role::Button, "Start cutting");
    assert!(start.accesskit_node().is_disabled(), "Start is dimmed");
    assert!(card_says(&mut h, "Start cutting", &needs_reset_of("Cameo")));
    // The person switched the plotter off and on and cleared Cameo's mark.
    app_mut(&mut h).clear_reset_mark(&ids[0]);
    h.run_plan();
    h.run_plan();
    let start = h.get_by_role_and_label(Role::Button, "Start cutting");
    assert!(!start.accesskit_node().is_disabled(), "Start is back");
    runner(&s).cancel(id);
}

#[test]
fn the_start_check_dims_start_while_the_plotter_needs_a_reset() {
    use flatcraft_engine::jobs::usb::NEEDS_RESET;
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    import_square(&s);
    let mut all = Machines::read(dir.path()).unwrap();
    all.mark_needs_reset(dir.path(), &ids[0]).unwrap();
    let (mut h, clock) = window(&dir, &s);
    let id = send(&s, &ids[0]);
    runner(&s).wait_settled(id);
    card_in_jobs(&mut h, id);
    // Past the quiet moment of a check that opened by itself.
    *clock.lock().unwrap() += Duration::from_secs(1);
    h.run_plan();
    // The card says it twice: its mark line, and the start button's card.
    assert!(
        h.query_all_by_label_contains("needs a reset")
            .next()
            .is_some()
    );
    let start = h.get_by_role_and_label(Role::Button, "Start cutting");
    assert!(start.accesskit_node().is_disabled(), "Start is dimmed");
    assert!(card_says(&mut h, "Start cutting", NEEDS_RESET));
    // The person switched the plotter off and on and says so: Start is
    // there again.
    app_mut(&mut h).clear_reset_mark(&ids[0]);
    h.run_plan();
    h.run_plan();
    let start = h.get_by_role_and_label(Role::Button, "Start cutting");
    assert!(!start.accesskit_node().is_disabled(), "Start is back");
    runner(&s).cancel(id);
}

/// A waiting job's machine with an Eject mark: its card in Jobs says it,
/// with the Machines panel's button, and the button clears the mark.
#[test]
fn an_eject_mark_shows_on_the_waiting_card() {
    use flatcraft_engine::machines::EjectReason;
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    import_square(&s);
    let mut all = Machines::read(dir.path()).unwrap();
    all.set_marks(
        dir.path(),
        &ids[0],
        false,
        Some(EjectReason::CancelledAtPlotter),
    )
    .unwrap();
    let (mut h, clock) = window(&dir, &s);
    let id = send(&s, &ids[0]);
    runner(&s).wait_settled(id);
    card_in_jobs(&mut h, id);
    h.get_by_label(usb_ui::EJECT_TEXT);
    h.get_by_role_and_label(Role::Button, usb_ui::EJECT_BUTTON)
        .scroll_to_me();
    h.run_plan();
    // A press that began in the card's quiet moment does not count.
    let button = h.get_by_role_and_label(Role::Button, usb_ui::EJECT_BUTTON);
    let at = button.rect().center();
    h.drag_at(at);
    h.step();
    *clock.lock().unwrap() += Duration::from_secs(1);
    h.drop_at(at);
    h.run_plan();
    assert!(stored_one(dir.path(), &ids[0]).eject.is_some());
    h.get_by_role_and_label(Role::Button, usb_ui::EJECT_BUTTON)
        .click();
    h.run_plan();
    assert_eq!(stored_one(dir.path(), &ids[0]).eject, None);
    h.run_plan();
    assert!(h.query_by_label(usb_ui::EJECT_TEXT).is_none());
    assert!(
        app(&h).ui.start_check.card(id).is_some(),
        "the job still waits"
    );
    runner(&s).cancel(id);
}

#[test]
fn a_broken_send_card_says_not_connected_and_back_again() {
    // #64, the way the window gets there: a write breaks off in part
    // during a send, so the job leaves the power-cycle mark. No seeded
    // mark.
    use flatcraft_device::link::LinkError;
    use flatcraft_engine::jobs::usb::NEEDS_RESET;
    let dir = tempfile::tempdir().unwrap();
    let bus = Arc::new(FakeFinder::new(vec![(
        plotter(CAMEO_2, Some("SER1"), "usb-1"),
        vec![
            FakeEvent::status("0"),
            FakeEvent::FailWriteAfter {
                bytes: 2 + 100,
                kind: LinkError::MaybePartial("the cable".into()),
            },
        ],
    )]));
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    import_square(&s);
    let (mut h, clock) = window(&dir, &s);
    open_panel(&mut h);
    let id = send(&s, &ids[0]);
    runner(&s).wait_settled(id);
    runner(&s).start(id, Origin::User, false).unwrap();
    let end = runner(&s).wait_finished(id).unwrap();
    assert!(
        matches!(end.state, JobState::Failed(_)),
        "the write broke off: {:?}",
        end.state
    );
    assert!(stored_one(dir.path(), &ids[0]).needs_reset, "the mark");
    // The meta line is the connection line ("..., last used ..." after
    // the job); the mark has a line of its own.
    let connected = |h: &AppHarness| lines_starting(h, "Connected, ").len();
    let not_connected = |h: &AppHarness| lines_starting(h, "Not connected, ").len();
    next_poll(&mut h, &clock);
    h.get_by_label(NEEDS_RESET);
    h.get_by_role_and_label(Role::Button, usb_ui::RESET_BUTTON);
    assert_eq!(connected(&h), 1, "the card says Connected");
    // Unplugged: the card says the mark and that it is not connected.
    bus.unplug("usb-1");
    next_poll(&mut h, &clock);
    h.get_by_label(NEEDS_RESET);
    assert_eq!(not_connected(&h), 1, "the card says Not connected");
    assert_eq!(connected(&h), 0);
    assert!(
        h.query_all_by_label_contains(usb_ui::BACK_AGAIN)
            .next()
            .is_none(),
        "away, not back yet"
    );
    // Back: the card says FlatCraft saw it go away and come back, above
    // the button.
    bus.plug_in("usb-1");
    next_poll(&mut h, &clock);
    assert_eq!(connected(&h), 1, "the card says Connected again");
    h.get_by_label(NEEDS_RESET);
    let back = h.get_by_label(usb_ui::BACK_AGAIN).rect();
    let button = h
        .get_by_role_and_label(Role::Button, usb_ui::RESET_BUTTON)
        .rect();
    assert!(back.max.y <= button.min.y, "the line is above the button");
    assert!(
        stored_one(dir.path(), &ids[0]).needs_reset,
        "the mark stays"
    );
}

#[test]
fn the_reset_button_clears_an_eject_mark_too() {
    // A power cycle also sends the head home: one click clears both marks.
    use flatcraft_engine::jobs::usb::NEEDS_RESET;
    use flatcraft_engine::machines::EjectReason;
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    let mut all = Machines::read(dir.path()).unwrap();
    all.set_marks(
        dir.path(),
        &ids[0],
        true,
        Some(EjectReason::CancelledAtPlotter),
    )
    .unwrap();
    let (mut h, _clock) = window(&dir, &s);
    open_panel(&mut h);
    h.get_by_label(NEEDS_RESET);
    h.get_by_role_and_label(Role::Button, usb_ui::RESET_BUTTON)
        .click();
    h.run_plan();
    let m = stored_one(dir.path(), &ids[0]);
    assert!(!m.needs_reset, "the reset mark is gone");
    assert_eq!(m.eject, None, "the Eject mark is gone too");
    let mine = s.lock().unwrap().machines.get(&ids[0]).unwrap().clone();
    assert!(!mine.has_mark(), "and in the session");
    // The card asks nothing any more.
    h.run_plan();
    assert!(h.query_all_by_label(NEEDS_RESET).next().is_none());
    assert!(h.query_by_label(usb_ui::RESET_BUTTON).is_none());
}

// ---------------------------------------------------------------- the watch after H, the Eject card

/// A session whose Cameo 2 machine "Cameo" (serial SER1) answers its
/// status questions with `script`, with a square on the mat and a window
/// that polls the bus. The watch does not sleep between its questions.
fn scripted_usb(
    script: &[&str],
) -> (
    tempfile::TempDir,
    Arc<FakeFinder>,
    SharedSession,
    AppHarness,
    Clock,
    MachineId,
) {
    let dir = tempfile::tempdir().unwrap();
    let bus = Arc::new(FakeFinder::new(vec![(
        plotter(CAMEO_2, Some("SER1"), "usb-1"),
        script.iter().map(|a| FakeEvent::status(a)).collect(),
    )]));
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    s.lock().unwrap().set_usb_sleep(Arc::new(|_| {}));
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    import_square(&s);
    let (h, clock) = window(&dir, &s);
    (dir, bus, s, h, clock, ids[0].clone())
}

/// Holds every write to the plotter until the test lets it go: `inside`
/// gets the bytes first, then the write waits for `go`. Once `go` is
/// dropped, the writes run on.
fn hold_writes(
    bus: &FakeFinder,
) -> (
    std::sync::mpsc::Receiver<Vec<u8>>,
    std::sync::mpsc::Sender<()>,
) {
    let (inside_tx, inside_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let (go_tx, go_rx) = std::sync::mpsc::channel::<()>();
    let held = Mutex::new((inside_tx, go_rx));
    bus.on_write("usb-1", move |bytes| {
        let held = held.lock().unwrap();
        if held.0.send(bytes.to_vec()).is_ok() {
            let _ = held.1.recv();
        }
    });
    (inside_rx, go_tx)
}

/// The phase of job `id` while it runs.
fn phase_of(s: &SharedSession, id: JobId) -> Option<flatcraft_engine::jobs::JobPhase> {
    match runner(s).get(id).unwrap().state {
        JobState::Running { phase, .. } => Some(phase),
        _ => None,
    }
}

/// Lets the held writes go one by one until job `id` is in `phase`: the
/// write that is held then is the one the job waits in.
fn until_phase(
    s: &SharedSession,
    id: JobId,
    inside: &std::sync::mpsc::Receiver<Vec<u8>>,
    go: &std::sync::mpsc::Sender<()>,
    phase: flatcraft_engine::jobs::JobPhase,
) {
    loop {
        inside
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_else(|_| panic!("no write before {phase:?}"));
        if phase_of(s, id) == Some(phase) {
            return;
        }
        go.send(()).unwrap();
    }
}

/// A job of the person's on `machine`, started past its start check.
fn started(s: &SharedSession, machine: &MachineId) -> JobId {
    let id = send(s, machine);
    runner(s).wait_settled(id);
    runner(s).start(id, Origin::User, false).unwrap();
    id
}

/// The script of a job cancelled on the plotter's touchscreen: ready,
/// cutting, paused, cancelled, ready.
const CANCEL_SCRIPT: [&str; 5] = ["0", "1", "3", "4", "0"];

#[test]
fn the_card_shows_sent_and_cutting_apart() {
    use flatcraft_engine::jobs::JobPhase;
    // Ready, cutting, paused on the touchscreen, cutting again, ready.
    let (_dir, bus, s, mut h, _clock, machine) = scripted_usb(&["0", "1", "3", "1", "0"]);
    let (inside, go) = hold_writes(&bus);
    let id = started(&s, &machine);
    show_jobs(&mut h);
    // The job write: still sending, the share sent so far.
    until_phase(&s, id, &inside, &go, JobPhase::Sending);
    let progress = match runner(&s).get(id).unwrap().state {
        JobState::Running { progress, .. } => progress,
        other => panic!("{other:?}"),
    };
    h.run_plan();
    h.get_by_label(&panel::sent_line(progress));
    assert_eq!(panel::sent_line(0.45), "Sent 45%");
    // The plotter has it all and cuts.
    go.send(()).unwrap();
    until_phase(&s, id, &inside, &go, JobPhase::Cutting);
    h.run_plan();
    h.get_by_label(panel::SENT_ALL);
    let cutting = lines_starting(&h, "Cutting, ");
    assert!(
        !cutting.is_empty()
            && cutting
                .iter()
                .all(|l| *l == panel::time_left(BLADE, 0.0) || l.ends_with("(estimate)")),
        "the cutting line with its estimate: {cutting:?}"
    );
    assert_eq!(
        app(&h).ui.machines.counts().cutting,
        1,
        "the dot says cutting"
    );
    // "3": paused on the touchscreen.
    go.send(()).unwrap();
    until_phase(&s, id, &inside, &go, JobPhase::PausedOnPlotter);
    h.run_plan();
    h.get_by_label(panel::PAUSED_ON_PLOTTER);
    h.get_by_label(panel::SENT_ALL);
    // It waits for the person, as its row says: the counts, the rail, the
    // switcher's marker and the machine's dot agree.
    let waits = panel::Counts {
        waiting: 1,
        ..panel::Counts::default()
    };
    assert_eq!(app(&h).ui.machines.counts(), waits);
    assert_eq!(app(&h).indicator_counts(), waits);
    assert_eq!(flatcraft::ui::frame::jobs_marker(app(&h)), 1);
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(flatcraft::ui::rails::SidePanel::Jobs, true);
    h.run_plan();
    h.get_by_label("Open the Jobs panel. 1 job \u{b7} A job waits for you");
    back_to_prepare(&mut h);
    open_panel(&mut h);
    let dot = |h: &mut AppHarness, name: &str| {
        let title = h.get_by_label("Cameo").rect();
        h.hover_at(egui::pos2(title.left() - 10.0, title.center().y));
        h.run_plan();
        h.run_plan();
        h.query_all_by_label(name).next().is_some()
    };
    assert!(dot(&mut h, "Waiting for you"), "the machine's dot");
    assert!(!dot(&mut h, "Cutting"));
    drop(go);
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
}

/// The tool of the steps here, for the time left.
const BLADE: Option<flatcraft_core::document::Tool> = Some(flatcraft_core::document::Tool::Blade);

#[test]
fn the_cutting_line_counts_down() {
    assert_eq!(panel::time_left(BLADE, 0.0), "Cutting, should be done soon");
    assert_eq!(
        panel::time_left(BLADE, 30.0),
        "Cutting, less than a minute left (estimate)"
    );
    assert_eq!(
        panel::time_left(BLADE, 200.0),
        "Cutting, about 4 min left (estimate)"
    );
    assert_eq!(
        panel::time_left(BLADE, 7.0 * 3600.0 + 49.5 * 60.0),
        "Cutting, about 7 h 50 min left (estimate)"
    );
    let pen = Some(flatcraft_core::document::Tool::Pen);
    assert_eq!(
        panel::time_left(pen, 200.0),
        "Drawing, about 4 min left (estimate)"
    );
    assert_eq!(panel::time_left(pen, 0.0), "Drawing, should be done soon");
    assert_eq!(panel::time_left(None, 0.0), "Running, should be done soon");
    assert_eq!(panel::SENT_ALL, "Sent: the plotter has the whole job");
    assert_eq!(
        panel::PAUSED_ON_PLOTTER,
        "Paused on the plotter. Go on or cancel on its touchscreen."
    );
}

#[test]
fn stop_on_a_usb_job_says_what_it_reaches() {
    let (_dir, s, mut h, _machine, id, go) = held_usb_job();
    show_jobs(&mut h);
    assert!(card_says(&mut h, panel::STOP, panel::STOP_USB_HINT));
    h.get_by_role_and_label(Role::Button, panel::STOP).click();
    h.run_plan();
    h.get_by_label(usb_ui::STOP_PLOTTER);
    h.get_by_role_and_label(Role::Button, panel::KEEP_GOING)
        .click();
    h.run_plan();
    go.send(()).unwrap();
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
}

#[test]
fn a_cancel_on_the_plotter_shows_the_eject_card_and_the_button_clears_it() {
    use flatcraft_engine::machines::EjectReason;
    let (dir, _bus, s, mut h, _clock, machine) = scripted_usb(&CANCEL_SCRIPT);
    let id = started(&s, &machine);
    assert_eq!(
        runner(&s).wait_finished(id).unwrap().state,
        JobState::CancelledAtPlotter
    );
    assert_eq!(
        stored_one(dir.path(), &machine).eject,
        Some(EjectReason::CancelledAtPlotter)
    );
    h.run_plan();
    open_panel(&mut h);
    h.get_by_label(usb_ui::EJECT_TEXT);
    h.get_by_role_and_label(Role::Button, usb_ui::EJECT_BUTTON);
    assert!(h.query_by_label(usb_ui::RESET_BUTTON).is_none());
    assert!(card_says(&mut h, usb_ui::EJECT_BUTTON, usb_ui::EJECT_HINT));
    // The connection line's card is true with the mark set.
    let line = connection_line(&h, "Connected, ");
    assert!(card_says(&mut h, &line, usb_ui::CONNECTED_MARKED_CARD));
    h.get_by_role_and_label(Role::Button, usb_ui::EJECT_BUTTON)
        .click();
    h.run_plan();
    assert_eq!(stored_one(dir.path(), &machine).eject, None);
    assert!(!s.lock().unwrap().machines.get(&machine).unwrap().has_mark());
    h.run_plan();
    assert!(h.query_by_label(usb_ui::EJECT_TEXT).is_none());
    assert!(h.query_by_label(usb_ui::EJECT_BUTTON).is_none());
}

#[test]
fn end_not_seen_shows_its_own_button() {
    use flatcraft_engine::machines::EjectReason;
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    let mut all = Machines::read(dir.path()).unwrap();
    all.set_marks(dir.path(), &ids[0], false, Some(EjectReason::EndNotSeen))
        .unwrap();
    let (mut h, _clock) = window(&dir, &s);
    open_panel(&mut h);
    h.get_by_label(usb_ui::END_NOT_SEEN_TEXT);
    h.get_by_role_and_label(Role::Button, usb_ui::END_SEEN_BUTTON);
    assert!(h.query_by_label(usb_ui::EJECT_BUTTON).is_none());
    assert!(h.query_by_label(usb_ui::RESET_BUTTON).is_none());
    assert!(card_says(
        &mut h,
        usb_ui::END_SEEN_BUTTON,
        usb_ui::END_SEEN_HINT
    ));
    // The keyboard reaches it: Tab to the button, then Enter.
    h.get_by_role_and_label(Role::Button, usb_ui::END_SEEN_BUTTON)
        .focus();
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(stored_one(dir.path(), &ids[0]).eject, None);
}

#[test]
fn the_eject_button_waits_while_a_job_is_sent() {
    use flatcraft_engine::jobs::JobPhase;
    use flatcraft_engine::machines::EjectReason;
    let (dir, bus, s, mut h, _clock, machine) = scripted_usb(&["0", "1", "0"]);
    let (inside, go) = hold_writes(&bus);
    let id = started(&s, &machine);
    // The watch runs: its own "end not seen" mark is on disk.
    until_phase(&s, id, &inside, &go, JobPhase::Cutting);
    assert_eq!(
        stored_one(dir.path(), &machine).eject,
        Some(EjectReason::EndNotSeen)
    );
    h.run_plan();
    open_panel(&mut h);
    assert!(h.query_by_label(usb_ui::END_SEEN_BUTTON).is_none());
    assert!(h.query_by_label(usb_ui::EJECT_BUTTON).is_none());
    // A click from a frame drawn before the job started changes nothing.
    app_mut(&mut h).ui.toasts.clear();
    app_mut(&mut h).clear_eject_mark(&machine);
    h.run_plan();
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == usb_ui::RESET_BUSY),
        "it says the job holds the plotter"
    );
    assert_eq!(
        stored_one(dir.path(), &machine).eject,
        Some(EjectReason::EndNotSeen),
        "kept"
    );
    drop(go);
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
    assert_eq!(stored_one(dir.path(), &machine).eject, None);
}

/// Sends the active document to `machine` through the window, as the
/// person does, and starts it at its start check.
fn send_in_window(h: &mut AppHarness, clock: &Clock, s: &SharedSession, machine: &MachineId) {
    send_in_window_to(h, clock, s, machine, "Send to Cameo");
}

/// [`send_in_window`] with the send button `send` (it names the machine).
fn send_in_window_to(
    h: &mut AppHarness,
    clock: &Clock,
    s: &SharedSession,
    machine: &MachineId,
    send: &str,
) {
    app_mut(h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
    let doc = s.lock().unwrap().doc().id();
    s.lock().unwrap().pick_machine(doc, Some(machine.clone()));
    h.run_plan();
    h.get_by_role_and_label(Role::Button, send).click();
    h.run_plan();
    step_until(h, "the start check card", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    app_mut(h).ui.workspace = flatcraft::ui::Workspace::Jobs;
    h.run_plan();
    *clock.lock().unwrap() += Duration::from_secs(1);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .click();
    h.run_plan();
    // Back to the design: the notes are read there.
    app_mut(h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
}

/// The person's last job, once it ended, and a few frames after.
fn ended(h: &mut AppHarness, s: &SharedSession) -> flatcraft_engine::jobs::state::JobView {
    step_until(h, "the job ends", |h| {
        runner(&app(h).session)
            .jobs()
            .last()
            .is_some_and(|j| !j.state.is_active())
    });
    for _ in 0..4 {
        h.step();
    }
    h.run_plan();
    runner(s).jobs().last().unwrap().clone()
}

/// The Rate action of a notice, if one offers the rating.
fn rating_offered(h: &AppHarness) -> Option<ToastAction> {
    app(h).ui.toasts.iter().find_map(|t| match &t.action {
        Some(a @ ToastAction::Rate { .. }) => Some(a.clone()),
        _ => None,
    })
}

/// The status answers of a few jobs with an end the plotter confirms.
const DONE_SCRIPT: [&str; 16] = ["0"; 16];

/// A USB job of the person's sent through the window that ended Done.
fn usb_job_done() -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    Clock,
    MachineId,
) {
    let (dir, _bus, s, mut h, clock, machine) = scripted_usb(&DONE_SCRIPT);
    send_in_window(&mut h, &clock, &s, &machine);
    assert_eq!(ended(&mut h, &s).state, JobState::Done);
    (dir, s, h, clock, machine)
}

/// The newest cut log entry.
fn newest_entry(s: &SharedSession) -> flatcraft_engine::cutlog::CutEntry {
    s.lock().unwrap().cut_log().entries.last().unwrap().clone()
}

/// Clicks the notice button `label` and lets the window answer.
fn tap(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_plan();
    h.run_plan();
}

/// The notices with the text `text`.
fn toasts_saying(h: &AppHarness, text: &str) -> Vec<flatcraft::ui::Toast> {
    app(h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.text == text)
        .cloned()
        .collect()
}

#[test]
fn a_confirmed_end_offers_the_rating_on_the_end_note() {
    // The control of the two tests below: the same send with an end the
    // plotter confirmed offers the rating on its end note at once.
    let (_dir, s, mut h, _clock, _machine) = usb_job_done();
    let entry = newest_entry(&s);
    match rating_offered(&h) {
        Some(ToastAction::Rate { entry: e, step }) => {
            assert_eq!(e, entry.id);
            assert_eq!(step, Some(0));
        }
        other => panic!("no rating on the end note: {other:?}"),
    }
    assert!(app(&h).ui.outcome.is_none() && app(&h).ui.outcome_next.is_empty());
    // The four buttons with their cards, in one row in this order.
    let buttons = [
        (outcome::TOO_SHALLOW, outcome::TOO_SHALLOW_CARD),
        (outcome::WORKED, outcome::WORKED_CARD),
        (outcome::TOO_DEEP, outcome::TOO_DEEP_CARD),
        (outcome::MORE_TAP, outcome::MORE_TAP_CARD),
    ];
    // In reading order: right of the one before, or on a row below it.
    let mut before: Option<egui::Rect> = None;
    for (label, card) in buttons {
        let at = h.get_by_role_and_label(Role::Button, label).rect();
        if let Some(b) = before {
            assert!(
                (at.top() == b.top() && at.left() > b.left()) || at.top() >= b.bottom(),
                "{label} comes after the one before"
            );
        }
        before = Some(at);
        assert!(card_says(&mut h, label, card), "{label}");
        assert!(!card.contains('\u{2014}') && !label.contains('\u{2014}'));
    }
    assert_eq!(outcome::TOO_SHALLOW, "Too shallow");
    assert_eq!(outcome::WORKED, "Worked");
    assert_eq!(outcome::TOO_DEEP, "Too deep");
    assert_eq!(outcome::MORE_TAP, "More...");
    assert_eq!(
        outcome::TOO_SHALLOW_CARD,
        "The blade did not get all the way through. FlatCraft keeps it as too shallow and suggests more force next time."
    );
    assert_eq!(
        outcome::WORKED_CARD,
        "Cut through, backing fine. FlatCraft keeps it, and these values become your setting for this material on this machine."
    );
    assert_eq!(
        outcome::TOO_DEEP_CARD,
        "It cut into the backing or the mat. FlatCraft keeps it as too deep and suggests less force next time."
    );
    assert_eq!(
        outcome::MORE_TAP_CARD,
        "Opens How did it go? for this cut: for Other, a note, the blade depth you used or a new blade."
    );
}

#[test]
fn worked_in_the_note_records_the_rating_and_says_thanks() {
    use flatcraft_materials::record::{CutResult, RecordOrigin};
    let (_dir, s, mut h, _clock, _machine) = usb_job_done();
    let entry = newest_entry(&s);
    tap(&mut h, outcome::WORKED);
    let rated = newest_entry(&s);
    assert_eq!(rated.id, entry.id);
    assert_eq!(
        rated.rating.as_ref().map(|r| r.steps.clone()),
        Some(vec![(0, CutResult::Worked)])
    );
    let log = s.lock().unwrap().cut_log();
    let record = log
        .records()
        .iter()
        .find(|r| r.local.entry.as_deref() == Some(entry.id.as_str()))
        .expect("an own record")
        .clone();
    assert_eq!(record.record.origin, RecordOrigin::Send);
    assert_eq!(outcome::THANKS_SETTING, "Thanks! This is your setting now.");
    let thanks = toasts_saying(&h, outcome::THANKS_SETTING);
    assert_eq!(thanks.len(), 1, "one thanks, in the same note");
    assert_eq!(
        thanks[0].action,
        Some(ToastAction::ChangeRating { entry: entry.id })
    );
    assert!(rating_offered(&h).is_none());
    assert!(h.query_by_label(outcome::WORKED).is_none());
    h.get_by_role_and_label(Role::Button, outcome::CHANGE_TAP);
    assert_eq!(outcome::CHANGE_TAP, "Change...");
    assert!(card_says(
        &mut h,
        outcome::CHANGE_TAP,
        outcome::CHANGE_TAP_CARD
    ));
    assert_eq!(
        outcome::CHANGE_TAP_CARD,
        "Opens How did it go? with your answer in it, so you can change it or add a note.\nClicked the wrong one? No worries, it happens to everyone."
    );
}

#[test]
fn the_thanks_note_fades_with_change_on_it() {
    let (_dir, _s, mut h, clock, _machine) = usb_job_done();
    // The pointer rests on the note for a while before the tap.
    h.get_by_role_and_label(Role::Button, outcome::WORKED)
        .hover();
    h.run_plan();
    *clock.lock().unwrap() += Duration::from_secs(30);
    h.run_plan();
    tap(&mut h, outcome::WORKED);
    assert_eq!(toasts_saying(&h, outcome::THANKS_SETTING).len(), 1);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    *clock.lock().unwrap() += flatcraft::ui::toasts::LIFETIME + Duration::from_millis(100);
    h.run_plan();
    h.run_plan();
    assert!(
        toasts_saying(&h, outcome::THANKS_SETTING).is_empty(),
        "the thanks fades like a success notice"
    );
}

#[test]
fn change_opens_how_did_it_go_with_the_answer() {
    use flatcraft_engine::materials::{Backing, Through};
    let (_dir, s, mut h, _clock, _machine) = usb_job_done();
    let entry = newest_entry(&s);
    tap(&mut h, outcome::WORKED);
    tap(&mut h, outcome::CHANGE_TAP);
    let d = app(&h).ui.outcome.as_ref().expect("How did it go? opens");
    assert_eq!(d.entry, entry.id);
    assert_eq!(d.blocks[0].through, Some(Through::Yes));
    assert_eq!(d.blocks[0].backing, Some(Backing::No));
    assert!(h.query_by_label(outcome::CHANGE_TAP).is_none());
}

#[test]
fn too_shallow_and_too_deep_record_their_result() {
    use flatcraft_materials::record::CutResult;
    let (_dir, bus, s, mut h, clock, machine) = scripted_usb(&DONE_SCRIPT);
    drop(bus);
    for (label, result) in [
        (outcome::TOO_SHALLOW, CutResult::TooShallow),
        (outcome::TOO_DEEP, CutResult::TooDeep),
    ] {
        *clock.lock().unwrap() += Duration::from_secs(10);
        send_in_window(&mut h, &clock, &s, &machine);
        assert_eq!(ended(&mut h, &s).state, JobState::Done);
        let entry = newest_entry(&s);
        tap(&mut h, label);
        let rated = s.lock().unwrap().cut_log().get(&entry.id).unwrap().clone();
        assert_eq!(
            rated.rating.map(|r| r.steps),
            Some(vec![(0, result)]),
            "{label}"
        );
        assert_eq!(outcome::THANKS, "Thanks! FlatCraft will remember.");
        assert_eq!(toasts_saying(&h, outcome::THANKS).len(), 1, "{label}");
        app_mut(&mut h).ui.toasts.clear();
        h.run_plan();
    }
}

#[test]
fn more_opens_how_did_it_go_and_the_buttons_go() {
    let (_dir, s, mut h, _clock, _machine) = usb_job_done();
    let entry = newest_entry(&s);
    tap(&mut h, outcome::MORE_TAP);
    let d = app(&h).ui.outcome.as_ref().expect("How did it go? opens");
    assert_eq!(d.entry, entry.id);
    assert!(rating_offered(&h).is_none(), "the buttons go");
    assert!(newest_entry(&s).rating.is_none(), "nothing recorded yet");
}

#[test]
fn the_rating_note_stays_until_answered() {
    let (_dir, s, mut h, clock, _machine) = usb_job_done();
    *clock.lock().unwrap() += Duration::from_secs(60);
    h.run_plan();
    h.run_plan();
    assert!(rating_offered(&h).is_some(), "still there after a minute");
    let x = h
        .query_all_by_label(flatcraft::ui::toasts::CLOSE_NAME)
        .map(|n| n.rect())
        .max_by(|a, b| a.top().total_cmp(&b.top()))
        .expect("its ×")
        .center();
    h.hover_at(x);
    h.run_plan();
    common::click_at(&mut h, x);
    h.run_plan();
    assert!(rating_offered(&h).is_none(), "closed");
    assert!(newest_entry(&s).rating.is_none(), "nothing recorded");
    assert!(app(&h).ui.outcome.is_none() && app(&h).ui.outcome_next.is_empty());
}

#[test]
fn a_new_rating_note_takes_the_buttons_off_the_older_one() {
    let (_dir, bus, s, mut h, clock, machine) = scripted_usb(&DONE_SCRIPT);
    drop(bus);
    send_in_window(&mut h, &clock, &s, &machine);
    assert_eq!(ended(&mut h, &s).state, JobState::Done);
    let first = newest_entry(&s);
    *clock.lock().unwrap() += Duration::from_secs(10);
    send_in_window(&mut h, &clock, &s, &machine);
    assert_eq!(ended(&mut h, &s).state, JobState::Done);
    let second = newest_entry(&s);
    assert_ne!(first.id, second.id);
    let rating: Vec<_> = app(&h)
        .ui
        .toasts
        .iter()
        .filter_map(|t| match &t.action {
            Some(ToastAction::Rate { entry, .. }) => Some(entry.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(rating, [second.id], "only the newer note has the buttons");
    assert_eq!(
        h.query_all_by_role_and_label(Role::Button, outcome::WORKED)
            .count(),
        1
    );
    // The older note fades from now.
    let ends = app(&h).ui.toasts.len();
    assert!(ends >= 2, "both end notes show");
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    *clock.lock().unwrap() += flatcraft::ui::toasts::LIFETIME + Duration::from_millis(100);
    h.run_plan();
    h.run_plan();
    assert_eq!(app(&h).ui.toasts.len(), 1, "the older note faded");
    assert!(rating_offered(&h).is_some());
}

#[test]
fn a_job_with_two_blade_steps_shows_only_rate() {
    let (_dir, bus, s, mut h, clock, machine) = scripted_usb(&DONE_SCRIPT);
    drop(bus);
    {
        let mut g = s.lock().unwrap();
        let other = g
            .execute(
                "object.import_svg",
                json!({ "svg": common::SQUARE_SVG.replace("x=\"20\"", "x=\"120\""), "name": "other" }),
                Origin::User,
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        g.execute("steps.add", json!({ "ids": [other] }), Origin::User)
            .unwrap();
    }
    send_in_window(&mut h, &clock, &s, &machine);
    // The second step waits at its own check: the person goes on.
    step_until(&mut h, "the job ends", |h| {
        let r = runner(&app(h).session);
        let last = r.jobs().last().cloned();
        if let Some(j) = &last
            && matches!(j.state, JobState::Waiting(_))
        {
            let _ = r.start(j.id, Origin::User, false);
        }
        last.is_some_and(|j| !j.state.is_active())
    });
    assert_eq!(ended(&mut h, &s).state, JobState::Done);
    assert!(matches!(
        rating_offered(&h),
        Some(ToastAction::Rate { step: None, .. })
    ));
    assert!(h.query_by_label(outcome::WORKED).is_none());
    assert_eq!(outcome::RATE_TAP, "Rate...");
    assert!(card_says(&mut h, outcome::RATE_TAP, outcome::RATE_TAP_CARD));
    assert_eq!(
        outcome::RATE_TAP_CARD,
        "Opens How did it go? for this cut. It has several blade steps or a force ladder, so each one gets its own answer."
    );
    tap(&mut h, outcome::RATE_TAP);
    let d = app(&h).ui.outcome.as_ref().expect("How did it go? opens");
    assert_eq!(d.blocks.len(), 2);
    assert!(rating_offered(&h).is_none());
}

/// A job run again asks how it went like any other cut, about itself: the
/// rating of the earlier one stays.
#[test]
fn a_repeated_job_asks_how_it_went() {
    use flatcraft::ui::jobs::again::RUN_AGAIN;
    use flatcraft_materials::record::CutResult;
    let (_dir, s, mut h, clock, _machine) = usb_job_done();
    let first = newest_entry(&s);
    tap(&mut h, outcome::WORKED);
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Jobs;
    h.run_plan();
    // Its data is written after its line.
    step_until(&mut h, "it can run again", |h| {
        let b = h.query_by_role_and_label(Role::Button, RUN_AGAIN);
        b.is_some_and(|b| !b.accesskit_node().is_disabled())
    });
    let writes = runner(&s).jobs().len();
    tap(&mut h, RUN_AGAIN);
    step_until(&mut h, "the start check card", |h| {
        !app(h).ui.start_check.cards.is_empty()
    });
    assert_eq!(runner(&s).jobs().len(), writes + 1);
    *clock.lock().unwrap() += Duration::from_secs(1);
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Start cutting")
        .scroll_to_me();
    h.run_plan();
    tap(&mut h, "Start cutting");
    assert_eq!(ended(&mut h, &s).state, JobState::Done);
    let new = newest_entry(&s);
    assert_eq!(new.again_of.as_deref(), Some(first.id.as_str()));
    match rating_offered(&h) {
        Some(ToastAction::Rate { entry, .. }) => assert_eq!(entry, new.id),
        other => panic!("no rating on the end note: {other:?}"),
    }
    tap(&mut h, outcome::MORE_TAP);
    let d = app(&h).ui.outcome.as_ref().expect("How did it go? opens");
    assert_eq!(d.entry, new.id);
    let log = s.lock().unwrap().cut_log();
    let rated = |id: &str| log.get(id).unwrap().rating.clone().map(|r| r.steps);
    assert_eq!(rated(&first.id), Some(vec![(0, CutResult::Worked)]));
    assert_eq!(rated(&new.id), None);
}

#[test]
fn an_agents_job_gets_no_rating_buttons() {
    let (_dir, _bus, s, mut h, _clock, machine) = scripted_usb(&DONE_SCRIPT);
    let s2 = s.clone();
    let m = machine.0.clone();
    let r = std::thread::spawn(move || {
        flatcraft_engine::unlocked::execute(
            &s2,
            "job.send",
            json!({ "machine_id": m }),
            Origin::Agent,
        )
    })
    .join()
    .unwrap()
    .unwrap();
    let id = JobId(r["job_id"].as_u64().unwrap());
    runner(&s).wait_settled(id);
    runner(&s).start(id, Origin::User, false).unwrap();
    assert_eq!(ended(&mut h, &s).state, JobState::Done);
    assert!(rating_offered(&h).is_none());
    assert!(app(&h).ui.outcome.is_none() && app(&h).ui.outcome_next.is_empty());
}

#[test]
fn tab_reaches_the_rating_buttons() {
    let (_dir, _s, mut h, _clock, _machine) = usb_job_done();
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let mut reached = false;
    for _ in 0..80 {
        h.key_press(egui::Key::Tab);
        h.run_plan();
        if h.get_by_role_and_label(Role::Button, outcome::WORKED)
            .accesskit_node()
            .is_focused()
        {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reaches Worked");
}

#[test]
fn a_send_only_hpgl_job_gets_no_rating_buttons() {
    // Ruling X2: a send-only cutter never says when it is done, so the
    // end note offers no rating and no question opens. "Rate..." stays.
    // (A Cameo 2 job with a confirmed end offers it:
    // a_confirmed_end_offers_the_rating_on_the_end_note.)
    use flatcraft::ui::jobs as jb;
    let dir = tempfile::tempdir().unwrap();
    let jinka = Found {
        strings: Default::default(),
        vid: 0x0483,
        pid: 0x5750,
        serial: None,
        port: "usb-1".into(),
    };
    let bus = Arc::new(FakeFinder::new(vec![(jinka, Vec::new())]));
    let (s, ids) = usb_session(&dir, &bus, &[("jinka-xl-pro-721", "Jinka", None)]);
    s.lock().unwrap().set_usb_sleep(Arc::new(|_| {}));
    run(&s, "job.set_plotter", json!({ "id": "jinka-xl-pro-721" }));
    import_square(&s);
    let (mut h, clock) = window(&dir, &s);
    send_in_window_to(&mut h, &clock, &s, &ids[0], "Send to Jinka");
    let job = ended(&mut h, &s);
    assert_eq!(job.state, JobState::Done);
    assert!(!bus.log("usb-1").unwrap().written().is_empty());
    assert!(rating_offered(&h).is_none(), "no rating buttons");
    assert!(app(&h).ui.outcome.is_none(), "no question");
    assert!(app(&h).ui.outcome_next.is_empty(), "none queued either");
    let stored = stored_one(dir.path(), &ids[0]);
    assert!(!stored.has_mark(), "{stored:?}");
    // Rateable later, in Jobs.
    let entry = job.cut_log_entry.expect("in the cut log");
    let log = flatcraft_engine::cutlog::read(dir.path());
    let logged = log.entries.iter().find(|e| e.id == entry).unwrap();
    assert!(flatcraft::ui::outcome::can_rate(logged));
    show_jobs(&mut h);
    h.get_by_role_and_label(Role::Button, jb::RATE);
}

#[test]
fn no_rating_question_while_the_end_was_not_seen() {
    use flatcraft::ui::jobs as jb;
    use flatcraft_engine::machines::EjectReason;
    let (dir, bus, s, mut h, clock, machine) = scripted_usb(&["0", "0", "0"]);
    bus.send_only("usb-1");
    send_in_window(&mut h, &clock, &s, &machine);
    assert_eq!(ended(&mut h, &s).state, JobState::Done);
    assert_eq!(
        stored_one(dir.path(), &machine).eject,
        Some(EjectReason::EndNotSeen)
    );
    assert!(
        rating_offered(&h).is_none(),
        "no rating while the plotter may cut"
    );
    assert!(app(&h).ui.outcome.is_none() && app(&h).ui.outcome_next.is_empty());
    // The person says it is done; Jobs offers Rate.
    open_panel(&mut h);
    h.get_by_role_and_label(Role::Button, usb_ui::END_SEEN_BUTTON)
        .click();
    h.run_plan();
    assert_eq!(stored_one(dir.path(), &machine).eject, None);
    show_jobs(&mut h);
    h.get_by_role_and_label(Role::Button, jb::RATE);
    // The next start check takes the person's word: it does not ask again.
    let next = send(&s, &machine);
    let check = match runner(&s).wait_settled(next).unwrap().state {
        JobState::Waiting(c) => c,
        other => panic!("{other:?}"),
    };
    assert!(
        !check
            .hand_actions
            .iter()
            .any(|a| a == flatcraft_engine::jobs::check::END_NOT_SEEN),
        "{check:?}"
    );
    runner(&s).cancel(next);
}

#[test]
fn a_job_cancelled_on_the_plotter_is_never_rated() {
    use flatcraft::ui::jobs as jb;
    let (dir, bus, s, mut h, clock, machine) = scripted_usb(&CANCEL_SCRIPT);
    send_in_window(&mut h, &clock, &s, &machine);
    assert_eq!(ended(&mut h, &s).state, JobState::CancelledAtPlotter);
    assert!(rating_offered(&h).is_none());
    assert!(app(&h).ui.outcome.is_none() && app(&h).ui.outcome_next.is_empty());
    let list = |h: &mut AppHarness| {
        show_jobs(h);
        assert!(
            h.query_all_by_label_contains(jb::CANCELLED_AT_PLOTTER)
                .next()
                .is_some()
        );
        assert!(h.query_by_label(jb::RATE).is_none(), "no Rate...");
        back_to_prepare(h);
    };
    list(&mut h);
    // The Eject mark cleared: still not.
    open_panel(&mut h);
    h.get_by_role_and_label(Role::Button, usb_ui::EJECT_BUTTON)
        .click();
    h.run_plan();
    list(&mut h);
    // A new start on the same config dir: still not, and the card says
    // why.
    drop(h);
    let profiles = flatcraft_device::ProfileStore::load(&dir.path().join("profiles")).unwrap();
    let s2: SharedSession = Arc::new(Mutex::new(Session::with_finder(
        profiles,
        flatcraft_engine::prefs::Preferences::default(),
        true,
        dir.path().to_path_buf(),
        Arc::clone(&bus) as Arc<dyn Finder>,
    )));
    let (mut h, _clock) = window(&dir, &s2);
    list(&mut h);
    show_jobs(&mut h);
    let name = app(&h).ui.jobs.rows[0].name.clone();
    assert!(card_says(
        &mut h,
        &name,
        flatcraft_engine::cutlog::CANCELLED_NOT_RATED
    ));
}

#[test]
fn quit_during_a_watch_says_the_plotter_keeps_cutting() {
    use flatcraft_engine::jobs::JobPhase;
    let (_dir, bus, s, mut h, clock, machine) = scripted_usb(&["0", "1", "0"]);
    let (inside, go) = hold_writes(&bus);
    let id = started(&s, &machine);
    until_phase(&s, id, &inside, &go, JobPhase::Cutting);
    h.run_plan();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Quit]);
    h.run_plan();
    // The square was never saved: that question comes first.
    h.get_by_role_and_label(Role::Button, "Don't Save").click();
    h.run_plan();
    // Past the quiet moment of a question that follows another.
    *clock.lock().unwrap() += Duration::from_secs(1);
    h.run_plan();
    h.get_by_label(flatcraft::ui::QUIT_JOBS_TITLE);
    h.get_by_label(flatcraft::ui::QUIT_WATCH_LINE);
    assert!(
        h.query_all_by_label_contains("A running cut stops")
            .next()
            .is_none(),
        "it does not promise a stop the plotter will not make"
    );
    assert!(card_says(
        &mut h,
        "Quit anyway",
        flatcraft::ui::QUIT_WATCH_HINT
    ));
    // Quit anyway: the notice does not wait for the plotter to stop.
    h.get_by_role_and_label(Role::Button, "Quit anyway").click();
    h.run_plan();
    let toasts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(
        toasts
            .iter()
            .any(|t| t == flatcraft::ui::QUIT_STOPPING_WATCH),
        "{toasts:?}"
    );
    assert!(!toasts.iter().any(|t| t == flatcraft::ui::QUIT_STOPPING));
    drop(go);
    let end = runner(&s).wait_finished(id).unwrap().state;
    assert!(!end.is_active(), "{end:?}");
}

/// FlatCraft closes in the middle of a cut, with a plotter that stops and with
/// one that never answers: the next start has the cut as an earlier one.
#[test]
fn quit_anyway_leaves_an_earlier_cut() {
    use flatcraft_engine::cutlog::JobEnd;
    use flatcraft_engine::jobs::JobPhase;
    use flatcraft_engine::{cutlog, earlier};
    for answers in [true, false] {
        let (dir, bus, s, mut h, clock, machine) = scripted_usb(&["0", "1", "0"]);
        // Long enough that a stop comes before all of it went out.
        let squares: String = (0..36)
            .map(|i| {
                let (x, y) = (12 * (i % 6), 12 * (i / 6));
                format!(r#"<rect x="{x}" y="{y}" width="8" height="8"/>"#)
            })
            .collect();
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="80mm" viewBox="0 0 80 80">{squares}</svg>"#
        );
        run(
            &s,
            "object.import_svg",
            json!({ "svg": svg, "name": "many" }),
        );
        {
            let mut s = s.lock().unwrap();
            let key = earlier::key(&s).unwrap();
            earlier::set(&mut s, &key, true).unwrap();
        }
        let (inside, go) = hold_writes(&bus);
        let id = started(&s, &machine);
        until_phase(&s, id, &inside, &go, JobPhase::Sending);
        // The first of the job, not the question before it.
        while !dir.path().join(flatcraft_engine::begun::DIR).exists() {
            go.send(()).unwrap();
            inside.recv_timeout(Duration::from_secs(10)).unwrap();
        }
        h.run_plan();
        let ctx = h.ctx.clone();
        app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Quit]);
        h.run_plan();
        h.get_by_role_and_label(Role::Button, "Don't Save").click();
        h.run_plan();
        *clock.lock().unwrap() += Duration::from_secs(1);
        h.run_plan();
        h.get_by_role_and_label(Role::Button, "Quit anyway").click();
        h.run_plan();
        assert!(!app(&h).ui.closing, "it waits for the plotter");
        let mut go = Some(go);
        if answers {
            go.take();
            runner(&s).wait_finished(id).unwrap();
        } else {
            app_mut(&mut h).ui.quit_after_stop = Some(Instant::now());
        }
        step_until(&mut h, "FlatCraft closes", |h| app(h).ui.closing);
        // What is on the disk now, without the locks of this process.
        let left = tempfile::tempdir().unwrap();
        let mut folders = vec![(dir.path().to_path_buf(), left.path().to_path_buf())];
        while let Some((from, to)) = folders.pop() {
            std::fs::create_dir_all(&to).unwrap();
            for file in std::fs::read_dir(from).unwrap().flatten() {
                let to = to.join(file.file_name());
                match file.file_type().unwrap().is_dir() {
                    true if file.file_name() == "locks" => {}
                    true => folders.push((file.path(), to)),
                    false => {
                        std::fs::copy(file.path(), to).unwrap();
                    }
                }
            }
        }
        let next = Session::with_finder(
            flatcraft_device::ProfileStore::load(&left.path().join("profiles")).unwrap(),
            flatcraft_engine::prefs::Preferences::default(),
            true,
            left.path().to_path_buf(),
            Arc::clone(&bus) as Arc<dyn Finder>,
        );
        let log = cutlog::read(left.path());
        assert_eq!(log.entries.len(), 1);
        let e = &log.entries[0];
        match answers {
            true => assert_eq!(e.end, Some(JobEnd::Stopped)),
            false => assert!(e.end.as_ref().unwrap().is_unknown()),
        }
        let sheets = &next
            .machines
            .get(&machine)
            .unwrap()
            .remembered
            .earlier
            .sheets;
        let ticked: Vec<&String> = sheets.iter().flat_map(|t| &t.jobs).collect();
        assert_eq!(ticked, [&e.id], "answers: {answers}");
        drop(go);
        runner(&s).wait_finished(id).unwrap();
    }
}

#[test]
fn a_hidden_window_keeps_polling_the_plotters() {
    // #64: while the window is covered or minimized, eframe runs only
    // `App::logic`, never the ui. The poll must run there too, or a
    // re-plug in that time is never seen.
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    let mut all = Machines::read(dir.path()).unwrap();
    all.mark_needs_reset(dir.path(), &ids[0]).unwrap();
    let (mut h, clock) = window(&dir, &s);
    open_panel(&mut h);
    let hidden = egui::RawInput {
        viewports: std::iter::once((
            egui::ViewportId::ROOT,
            egui::ViewportInfo {
                minimized: Some(true),
                ..Default::default()
            },
        ))
        .collect(),
        ..Default::default()
    };
    let logic_pass = |h: &mut AppHarness| {
        *clock.lock().unwrap() += usb_ui::POLL_EVERY + Duration::from_millis(1);
        let ctx = h.ctx.clone();
        let _ = ctx.run_logic(&hidden, |c| {
            eframe::App::logic(app_mut(h), c, &mut eframe::Frame::_new_kittest());
        });
        assert!(
            ctx.has_requested_repaint(),
            "the next poll wakes the hidden window"
        );
    };
    let before = bus.listings();
    bus.unplug("usb-1");
    logic_pass(&mut h);
    bus.plug_in("usb-1");
    logic_pass(&mut h);
    assert!(bus.listings() >= before + 2, "it listed while hidden");
    // Shown again: the card says what FlatCraft saw meanwhile.
    h.run_plan();
    h.get_by_label(usb_ui::BACK_AGAIN);
}

/// A second square in a step of its own: a job of two steps.
fn second_step(s: &SharedSession) {
    let piece = run(
        s,
        "object.import_svg",
        json!({
            "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="100" y="100" width="30" height="30"/></svg>"#,
            "name": "piece"
        }),
    )["id"]
        .as_u64()
        .unwrap();
    let step = run(s, "steps.add", json!({ "tool": "blade" }))["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.set_step",
        json!({ "ids": [piece], "step": step }),
    );
}

/// The dock's one line follows the plotter in the words of Jobs: the
/// share sent, "Cutting", and "Paused" once someone paused it on its
/// touchscreen.
#[test]
fn the_dock_line_follows_the_plotter() {
    use flatcraft_engine::jobs::JobPhase;
    let (_dir, bus, s, mut h, _clock, machine) = scripted_usb(&["0", "1", "3", "1", "0"]);
    let (inside, go) = hold_writes(&bus);
    let id = started(&s, &machine);
    open_panel(&mut h);
    until_phase(&s, id, &inside, &go, JobPhase::Sending);
    let progress = match runner(&s).get(id).unwrap().state {
        JobState::Running { progress, .. } => progress,
        other => panic!("{other:?}"),
    };
    h.run_plan();
    let word = if progress > 0.0 {
        panel::sent_line(progress)
            .trim_start_matches("Sent ")
            .to_string()
    } else {
        "Cutting".into()
    };
    h.get_by_label(&panel::job_line("Untitled 1", &word));
    go.send(()).unwrap();
    until_phase(&s, id, &inside, &go, JobPhase::Cutting);
    h.run_plan();
    h.get_by_label(&panel::job_line("Untitled 1", "Cutting"));
    go.send(()).unwrap();
    until_phase(&s, id, &inside, &go, JobPhase::PausedOnPlotter);
    h.run_plan();
    let paused = panel::job_line("Untitled 1", "Paused");
    assert!(
        card_says(&mut h, &paused, panel::PAUSED_ON_PLOTTER),
        "the line's card says where it is paused"
    );
    assert!(card_says(&mut h, &paused, panel::SHOW_IN_JOBS_HINT));
    drop(go);
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
}

/// A pen draws: while the pen step runs, the job row and its step, the
/// time left, the dock's line and dot and the title bar say "Drawing" and
/// none says "Cutting"; the blade step after it says "Cutting".
#[test]
fn a_running_pen_step_says_drawing() {
    use flatcraft_engine::jobs::JobPhase;
    let (_dir, bus, s, mut h, _clock, machine) = scripted_usb(&["0", "1", "0", "0", "1", "0"]);
    second_step(&s);
    run(&s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let (inside, go) = hold_writes(&bus);
    let id = started(&s, &machine);
    let says = |h: &mut AppHarness, word: &str, not: &str| {
        let small = word.to_lowercase();
        show_jobs(h);
        assert!(h.query_all_by_label(word).count() >= 1, "the row: {word}");
        assert_eq!(lines_starting(h, &format!("{word}, ")).len(), 1);
        assert!(lines_starting(h, not).is_empty(), "no {not} in Jobs");
        back_to_prepare(h);
        open_panel(h);
        h.get_by_label(&panel::job_line("Untitled 1", word));
        h.get_by_role_and_label(Role::Button, &format!("1 {small}"));
        assert!(lines_starting(h, not).is_empty(), "no {not} in the dock");
    };
    until_phase(&s, id, &inside, &go, JobPhase::Cutting);
    h.run_plan();
    says(&mut h, "Drawing", "Cutting");
    // Step 1 ends; the person changes the tool and starts step 2.
    go.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !matches!(runner(&s).get(id).unwrap().state, JobState::Waiting(_)) {
        assert!(std::time::Instant::now() < deadline, "step 2 never waited");
        if inside.recv_timeout(Duration::from_millis(20)).is_ok() {
            go.send(()).unwrap();
        }
    }
    runner(&s).start(id, Origin::User, false).unwrap();
    // The phase goes back to Sending only when a step starts: step 2.
    until_phase(&s, id, &inside, &go, JobPhase::Sending);
    go.send(()).unwrap();
    until_phase(&s, id, &inside, &go, JobPhase::Cutting);
    h.run_plan();
    says(&mut h, "Cutting", "Drawing");
    drop(go);
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
}

#[test]
fn a_step_of_two_says_the_plotter_has_this_step() {
    use flatcraft_engine::jobs::JobPhase;
    let (_dir, bus, s, mut h, _clock, machine) = scripted_usb(&["0", "1", "0", "0", "0", "0"]);
    second_step(&s);
    let (inside, go) = hold_writes(&bus);
    let id = started(&s, &machine);
    assert_eq!(runner(&s).get(id).unwrap().steps.len(), 2);
    until_phase(&s, id, &inside, &go, JobPhase::Cutting);
    show_jobs(&mut h);
    let sent = panel::of_step(0, 2, panel::SENT_STEP_ALL);
    assert_eq!(
        sent,
        "step 1 of 2 \u{b7} Sent: the plotter has all of this step"
    );
    h.get_by_label(&sent);
    assert!(
        h.query_by_label_contains(panel::SENT_ALL).is_none(),
        "not the whole job"
    );
    // Under step 1, what the plotter cuts, once.
    let cutting = lines_starting(&h, "Cutting, ");
    assert_eq!(cutting.len(), 1, "{cutting:?}");
    drop(go);
    runner(&s).stop(id);
    let end = runner(&s).wait_finished(id).unwrap().state;
    assert!(!end.is_active(), "{end:?}");
}

/// A job of two steps: once the plotter said step 1 is done and the
/// person started step 2, step 2 goes out, and FlatCraft no longer
/// watches a plotter cut. "Quit FlatCraft?"
/// then says a running job stops, not that the plotter cuts on.
#[test]
fn the_next_step_being_sent_is_no_watch() {
    use flatcraft_engine::jobs::JobPhase;
    let (_dir, bus, s, h, _clock, machine) = scripted_usb(&["0", "1", "0", "0", "1", "0"]);
    second_step(&s);
    let (inside, go) = hold_writes(&bus);
    let id = started(&s, &machine);
    until_phase(&s, id, &inside, &go, JobPhase::Cutting);
    assert!(app(&h).watching_a_plotter(), "step 1 is being cut");
    // Step 1 ends; step 2 waits for its start check.
    go.send(()).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !matches!(runner(&s).get(id).unwrap().state, JobState::Waiting(_)) {
        assert!(std::time::Instant::now() < deadline, "step 2 never waited");
        if inside.recv_timeout(Duration::from_millis(20)).is_ok() {
            go.send(()).unwrap();
        }
    }
    assert!(!app(&h).watching_a_plotter(), "step 2 waits for the person");
    runner(&s).start(id, Origin::User, false).unwrap();
    // The phase goes back to Sending only when a step starts: step 2.
    until_phase(&s, id, &inside, &go, JobPhase::Sending);
    assert!(
        matches!(
            runner(&s).get(id).unwrap().state,
            JobState::Running { step: 1, .. }
        ),
        "{:?}",
        runner(&s).get(id).unwrap().state
    );
    assert!(!app(&h).watching_a_plotter(), "step 2 is being sent");
    // Step 2 is cut again: watched.
    go.send(()).unwrap();
    until_phase(&s, id, &inside, &go, JobPhase::Cutting);
    assert!(app(&h).watching_a_plotter(), "step 2 is being cut");
    drop(go);
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
    assert!(!app(&h).watching_a_plotter(), "the job is over");
}

#[test]
fn an_eject_mark_counts_as_waiting_for_you() {
    use flatcraft_engine::machines::EjectReason;
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    let mut all = Machines::read(dir.path()).unwrap();
    all.set_marks(
        dir.path(),
        &ids[0],
        false,
        Some(EjectReason::CancelledAtPlotter),
    )
    .unwrap();
    let (mut h, _clock) = window(&dir, &s);
    let counts = app(&h).indicator_counts();
    assert_eq!(counts.waiting, 1, "{counts:?}");
    // No job waits, so the click shows Jobs, where the machine is on top.
    let label = panel::indicator_label(&counts);
    assert!(card_says(
        &mut h,
        &label,
        "No job waits, but Cameo needs you"
    ));
    h.get_by_role_and_label(Role::Button, &label).click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, flatcraft::ui::Workspace::Jobs);
    h.get_by_role_and_label(Role::Button, usb_ui::EJECT_BUTTON);
    back_to_prepare(&mut h);
    // Cleared: nothing waits any more.
    open_panel(&mut h);
    h.get_by_role_and_label(Role::Button, usb_ui::EJECT_BUTTON)
        .click();
    h.run_plan();
    assert_eq!(app(&h).indicator_counts(), panel::Counts::default());
}

// ---------------------------------------------------------------- plotter preset

/// A user plotter preset `id` (named `id`) in the session's store
/// (`dir/profiles/plotters`), with the TOML lines `body`.
fn user_preset(dir: &Path, id: &str, body: &str) {
    let plotters = dir.join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join(format!("{id}.toml")),
        format!("id = \"{id}\"\nname = \"{id}\"\n{body}"),
    )
    .unwrap();
}

/// A copy of the Cameo 2 that sends FC20.
fn fc20(dir: &Path) {
    user_preset(
        dir,
        "fc20",
        "inherits = \"silhouette-cameo-2\"\nknife_compensation = { Firmware = { fc = 20 } }\n",
    );
}

/// Manage machines open on the machine "Cameo".
fn manage_cameo(h: &mut AppHarness) {
    open_manage(h);
    h.get_by_role_and_label(Role::Button, "Cameo").click();
    h.run_plan();
}

#[test]
fn the_preset_choice_lists_the_family_and_saves_the_pick() {
    let dir = tempfile::tempdir().unwrap();
    fc20(dir.path());
    user_preset(dir.path(), "c4copy", "inherits = \"silhouette-cameo-4\"\n");
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    let (mut h, _clock) = window(&dir, &s);
    manage_cameo(&mut h);
    let combo = h.get_by_role_and_label(Role::ComboBox, manage::PRESET);
    assert!(!combo.accesskit_node().is_disabled());
    assert_eq!(
        combo.accesskit_node().value().as_deref(),
        Some("Silhouette Cameo 2")
    );
    assert!(card_says(&mut h, manage::PRESET, manage::PRESET_HINT));
    // The machine list names the File Output machine's preset already.
    let count = |h: &AppHarness, name: &str| h.query_all_by_label(name).count();
    let file_output = count(&h, "File Output (GPGL Cameo 2)");
    let cameo_2 = count(&h, "Silhouette Cameo 2");
    h.get_by_role_and_label(Role::ComboBox, manage::PRESET)
        .click();
    h.run_plan();
    assert!(h.query_by_label("fc20").is_some());
    assert_eq!(count(&h, "Silhouette Cameo 2"), cameo_2 + 1);
    assert!(h.query_by_label("c4copy").is_none(), "another model");
    assert_eq!(
        count(&h, "File Output (GPGL Cameo 2)"),
        file_output,
        "not a plotter over USB"
    );
    h.get_by_label("fc20").click();
    h.run_plan();
    assert_eq!(stored_one(dir.path(), &ids[0]).profile_id, "fc20");
    assert_eq!(
        s.lock().unwrap().machines.get(&ids[0]).unwrap().profile_id,
        "fc20"
    );
}

#[test]
fn only_the_system_preset_says_how_to_make_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, _) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    let (mut h, _clock) = window(&dir, &s);
    manage_cameo(&mut h);
    assert!(
        h.query_by_role_and_label(Role::ComboBox, manage::PRESET)
            .is_none()
    );
    // The row without a choice reads as its name and the preset.
    let line = manage::preset_line("Silhouette Cameo 2");
    assert!(card_says(&mut h, &line, manage::PRESET_ONLY_SYSTEM));
    // One card, the hint first.
    assert!(
        h.query_all_by_label_contains(&format!(
            "{} {}",
            flatcraft::ui::groups::full(manage::PRESET_HINT),
            manage::PRESET_ONLY_SYSTEM
        ))
        .next()
        .is_some()
    );
}

#[test]
fn a_preset_that_left_its_model_has_no_choice_and_no_copy_hint() {
    // A copy of the Cameo 2 re-aimed at another USB id: no family.
    let dir = tempfile::tempdir().unwrap();
    user_preset(
        dir.path(),
        "aimed",
        "inherits = \"silhouette-cameo-2\"\ntransport = { Usb = { vid = 0x0b4d, pid = 0x1137 } }\n",
    );
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("aimed", "Cameo", Some("SER1"))]);
    {
        let s = s.lock().unwrap();
        assert!(s.machines.presets_for(&s.profiles, &ids[0]).is_empty());
    }
    let (mut h, _clock) = window(&dir, &s);
    manage_cameo(&mut h);
    assert!(
        h.query_by_role_and_label(Role::ComboBox, manage::PRESET)
            .is_none()
    );
    let line = manage::preset_line("aimed");
    assert!(card_says(&mut h, &line, manage::PRESET_HINT));
    assert!(
        h.query_all_by_label_contains(manage::PRESET_ONLY_SYSTEM)
            .next()
            .is_none(),
        "no copy to make: the preset is a copy already"
    );
}

#[test]
fn a_stale_preset_pick_is_refused() {
    use flatcraft_engine::machine_preset::{PRESET_BUSY, PRESET_MARKED};
    use flatcraft_engine::machines::EjectReason;
    // (a) A job is being sent.
    let (dir, s, mut h, machine, id, go) = held_usb_job_beside(Vec::new());
    fc20(dir.path());
    s.lock().unwrap().profiles.reload().unwrap();
    h.run_plan();
    manage_cameo(&mut h);
    let combo = h.get_by_role_and_label(Role::ComboBox, manage::PRESET);
    assert!(combo.accesskit_node().is_disabled(), "dimmed while sending");
    assert!(card_says(&mut h, manage::PRESET, PRESET_BUSY));
    app_mut(&mut h).pick_preset(&machine, "fc20");
    h.run_plan();
    assert_eq!(
        stored_one(dir.path(), &machine).profile_id,
        "silhouette-cameo-2"
    );
    assert!(app(&h).ui.toasts.iter().any(|t| t.text == PRESET_BUSY));
    go.send(()).unwrap();
    assert_eq!(runner(&s).wait_finished(id).unwrap().state, JobState::Done);
    // (b) A job that waits in the queue, not sent yet: it was planned for
    // the old preset.
    let dir = tempfile::tempdir().unwrap();
    fc20(dir.path());
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    import_square(&s);
    let (mut h, _clock) = window(&dir, &s);
    let id = send(&s, &ids[0]);
    runner(&s).wait_settled(id);
    let view = runner(&s).get(id).unwrap();
    assert!(
        matches!(view.state, JobState::Waiting(_)),
        "queued: {:?}",
        view.state
    );
    assert!(!runner(&s).sending_on(&ids[0]), "not being sent");
    h.run_plan();
    manage_cameo(&mut h);
    let combo = h.get_by_role_and_label(Role::ComboBox, manage::PRESET);
    assert!(combo.accesskit_node().is_disabled(), "dimmed while queued");
    assert!(card_says(&mut h, manage::PRESET, PRESET_BUSY));
    app_mut(&mut h).pick_preset(&ids[0], "fc20");
    h.run_plan();
    assert_eq!(
        stored_one(dir.path(), &ids[0]).profile_id,
        "silhouette-cameo-2"
    );
    assert!(app(&h).ui.toasts.iter().any(|t| t.text == PRESET_BUSY));
    // (c) A power-cycle mark, then an Eject mark.
    for eject in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        fc20(dir.path());
        let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
        let (s, ids) = usb_session(&dir, &bus, &[("silhouette-cameo-2", "Cameo", Some("SER1"))]);
        let mut all = Machines::read(dir.path()).unwrap();
        if eject {
            all.set_marks(dir.path(), &ids[0], false, Some(EjectReason::EndNotSeen))
                .unwrap();
        } else {
            all.mark_needs_reset(dir.path(), &ids[0]).unwrap();
        }
        s.lock().unwrap().machines = Machines::read(dir.path()).unwrap();
        let (mut h, _clock) = window(&dir, &s);
        manage_cameo(&mut h);
        let combo = h.get_by_role_and_label(Role::ComboBox, manage::PRESET);
        assert!(combo.accesskit_node().is_disabled(), "dimmed while marked");
        assert!(card_says(&mut h, manage::PRESET, PRESET_MARKED));
        app_mut(&mut h).pick_preset(&ids[0], "fc20");
        h.run_plan();
        let m = stored_one(dir.path(), &ids[0]);
        assert_eq!(m.profile_id, "silhouette-cameo-2", "refused");
        assert!(m.has_mark(), "the mark stays");
        assert!(app(&h).ui.toasts.iter().any(|t| t.text == PRESET_MARKED));
    }
}

#[test]
fn the_cut_bar_finds_the_machine_after_its_preset_changed() {
    let dir = tempfile::tempdir().unwrap();
    fc20(dir.path());
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, _) = usb_session(&dir, &bus, &[("fc20", "Cameo", Some("SER1"))]);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    import_square(&s);
    let (mut h, _clock) = window(&dir, &s);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(flatcraft::ui::cut_bar::machine_name(&snap), "Cameo");
    // The Machine list does not offer to add the Cameo 2 again.
    assert!(
        !snap
            .choice
            .add
            .iter()
            .any(|p| p.id == "silhouette-cameo-2" || p.id == "fc20")
    );
}

// ---------------------------------------------------------------- add with a preset

#[test]
fn add_machine_asks_for_the_preset_when_there_is_a_copy() {
    let dir = tempfile::tempdir().unwrap();
    fc20(dir.path());
    let bus = finder(vec![
        plotter(CAMEO_2, Some("SER1"), "usb-1"),
        plotter(CAMEO_4, Some("SER4"), "usb-4"),
    ]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    let count = |h: &AppHarness, name: &str| h.query_all_by_label(name).count();
    let cameo_4 = count(&h, "Silhouette Cameo 4");
    let cameo_2 = count(&h, "Silhouette Cameo 2");
    let file_output = count(&h, "File Output (GPGL Cameo 2)");
    assert_eq!(count(&h, "fc20"), 0);
    // The Cameo 4 has its system preset only: one click, no submenu.
    h.get_by_role_and_label(Role::Button, "Silhouette Cameo 4")
        .hover();
    h.run_plan();
    h.run_plan();
    assert!(h.query_by_label(manage::ADD_WITH_PRESET).is_none());
    h.get_by_label("Silhouette Cameo 2").click();
    h.run_plan();
    h.run_plan();
    // A submenu: its caption, then the Cameo 2 and its copy, nothing else.
    h.get_by_label(manage::ADD_WITH_PRESET);
    assert_eq!(count(&h, "Silhouette Cameo 2"), cameo_2 + 1);
    assert_eq!(count(&h, "fc20"), 1);
    assert_eq!(count(&h, "Silhouette Cameo 4"), cameo_4, "another model");
    assert_eq!(
        count(&h, "File Output (GPGL Cameo 2)"),
        file_output,
        "not a plotter over USB"
    );
    assert!(
        stored(dir.path()).iter().all(|m| m.serial.is_none()),
        "nothing added yet"
    );
    let card = manage::add_preset_card("fc20", "Silhouette Cameo 2");
    assert_eq!(h.query_all_by_label_contains(&card).count(), 0);
    h.get_by_role_and_label(Role::Button, "fc20").hover();
    h.run_plan();
    h.run_plan();
    assert!(h.query_all_by_label_contains(&card).next().is_some());
    h.get_by_role_and_label(Role::Button, "fc20").click();
    h.run_plan();
    let all = stored(dir.path());
    let added = all.last().unwrap();
    assert_eq!(added.profile_id, "fc20");
    assert_eq!(added.serial.as_deref(), Some("SER1"));
    assert_eq!(added.name, "fc20");
}

#[test]
fn a_usb_plotter_is_never_added_with_another_models_preset() {
    let dir = tempfile::tempdir().unwrap();
    fc20(dir.path());
    user_preset(dir.path(), "c4copy", "inherits = \"silhouette-cameo-4\"\n");
    let bus = finder(vec![plotter(CAMEO_2, Some("SER1"), "usb-1")]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    let before = stored(dir.path());
    // A Cameo 2 (SER1) with a preset of the Cameo 4, system or copy.
    for preset in ["silhouette-cameo-4", "c4copy"] {
        app_mut(&mut h).add_usb_plotter(preset, Some("SER1".into()), "silhouette-cameo-2");
        h.run_plan();
        assert_eq!(stored(dir.path()), before, "{preset}: nothing added");
    }
    // Its own model's copy is added.
    app_mut(&mut h).add_usb_plotter("fc20", Some("SER1".into()), "silhouette-cameo-2");
    h.run_plan();
    let all = stored(dir.path());
    assert_eq!(all.len(), before.len() + 1);
    assert_eq!(all.last().unwrap().profile_id, "fc20");
}

// ---------------------------------------------------------------- HPGL cutters on USB

/// A printer-class HPGL cutter on the fake bus, with its USB strings.
fn cutter(
    (vid, pid): (u16, u16),
    serial: Option<&str>,
    port: &str,
    (manufacturer, product): (Option<&str>, Option<&str>),
) -> Found {
    Found {
        strings: flatcraft_device::link::UsbStrings {
            manufacturer: manufacturer.map(str::to_string),
            product: product.map(str::to_string),
        },
        vid,
        pid,
        serial: serial.map(str::to_string),
        port: port.into(),
    }
}

const SHARED: (u16, u16) = (0x0483, 0x5750);
const MH_MK2: (u16, u16) = (0x7447, 0x5419);

/// A Jinka XL Pro on its STM32 board.
fn jinka() -> Found {
    cutter(
        SHARED,
        Some("STM3210"),
        "usb-j",
        (Some("XILI"), Some("STM32 USB DEVICE")),
    )
}

/// The five models of the shared id `0483:5750`, by their preset names.
const SHARED_MODELS: [&str; 5] = [
    "Jinka XL Pro 721",
    "Jinka XL Pro 1351",
    "Skycut / Monoprice MakerCraft",
    "Vevor EH-720TS",
    "Vevor SK-720T",
];

/// Opens the submenu of the offer `label` in Add machine.
fn open_offer(h: &mut AppHarness, label: &str) {
    h.get_by_label(label).click();
    h.run_plan();
    h.run_plan();
}

#[test]
fn a_shared_usb_id_offers_every_model_and_picks_none() {
    let label = "USB cutter 0483:5750 (XILI STM32 USB DEVICE)";
    assert_eq!(usb_ui::usb_printer_label(&jinka()), label);
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![jinka()]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    let before = stored(dir.path());
    // Never dimmed as an unknown model, and no report line.
    assert!(
        !h.get_by_label(label).accesskit_node().is_disabled(),
        "offered"
    );
    assert!(
        h.query_by_label(&usb_ui::unknown_report(SHARED.0, SHARED.1))
            .is_none()
    );
    open_offer(&mut h, label);
    h.get_by_label(usb_ui::PICK_MODEL);
    for name in SHARED_MODELS {
        let b = h.get_by_role_and_label(Role::Button, name);
        assert!(!b.accesskit_node().is_disabled(), "{name}");
    }
    assert!(
        h.query_by_label("USCutter MH MK2").is_none(),
        "another USB id"
    );
    assert_eq!(stored(dir.path()), before, "the listing adds nothing");
    // A model's card is the add card, with the HPGL untested card where
    // nobody has cut with it yet.
    let untested = usb_ui::Untested::SendOnly;
    let skycut = "Skycut / Monoprice MakerCraft";
    h.get_by_role_and_label(Role::Button, skycut).hover();
    h.run_plan();
    h.run_plan();
    let card = usb_ui::add_card_with(skycut, Some(untested), usb_ui::SKYCUT_WIDER);
    assert!(card.contains("Nobody has cut with this model") && card.contains("100 mm"));
    let card = flatcraft::ui::groups::full(&card);
    assert!(h.query_all_by_label_contains(&card).next().is_some());
    h.get_by_role_and_label(Role::Button, "Jinka XL Pro 1351")
        .hover();
    h.run_plan();
    h.run_plan();
    let card = flatcraft::ui::groups::full(&usb_ui::add_card("Jinka XL Pro 1351"));
    assert!(h.query_all_by_label_contains(&card).next().is_some());
    assert!(
        h.query_all_by_label_contains("Nobody has cut")
            .next()
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, "Jinka XL Pro 1351")
        .click();
    h.run_plan();
    h.run_plan();
    let all = stored(dir.path());
    assert_eq!(all.len(), before.len() + 1);
    let added = all.last().unwrap();
    assert_eq!(added.profile_id, "jinka-xl-pro-1351");
    assert_eq!(added.serial.as_deref(), Some("STM3210"));
    // The new machine is picked: its Plotter preset row is its own model,
    // never another model of the shared id.
    assert_eq!(app(&h).ui.manage.selected.as_ref(), Some(&added.id));
    h.get_by_label(&manage::preset_line("Jinka XL Pro 1351"));
    assert!(h.query_by_label("Vevor EH-720TS").is_none());
    assert!(
        h.query_by_role_and_label(Role::ComboBox, manage::PRESET)
            .is_none()
    );
}

/// The Add menu knows the Skycut model by its preset id: its card says
/// a C24 or D24 cuts wider, and no other model's card does.
#[test]
fn the_skycut_card_says_it_cuts_wider() {
    let ids = flatcraft_device::presets::presets_for(SHARED.0, SHARED.1);
    assert!(ids.contains(&"skycut-makercraft"), "{ids:?}");
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![jinka()]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    open_offer(&mut h, &usb_ui::usb_printer_label(&jinka()));
    let hover = |h: &mut AppHarness, name: &str| {
        h.input_mut()
            .events
            .push(egui::Event::PointerMoved(egui::pos2(1.0, 1.0)));
        h.run_plan();
        h.get_by_role_and_label(Role::Button, name).hover();
        h.run_plan();
        h.run_plan();
    };
    hover(&mut h, "Skycut / Monoprice MakerCraft");
    let card = usb_ui::add_card_with(
        "Skycut / Monoprice MakerCraft",
        Some(usb_ui::Untested::SendOnly),
        usb_ui::SKYCUT_WIDER,
    );
    assert!(card.contains(usb_ui::SKYCUT_WIDER), "{card}");
    let card = flatcraft::ui::groups::full(&card);
    assert!(h.query_all_by_label_contains(&card).next().is_some());
    hover(&mut h, "Vevor EH-720TS");
    assert!(
        h.query_all_by_label_contains(&flatcraft::ui::groups::full(&usb_ui::add_card_with(
            "Vevor EH-720TS",
            Some(usb_ui::Untested::SendOnly),
            ""
        )))
        .next()
        .is_some()
    );
    assert!(
        h.query_all_by_label_contains(usb_ui::SKYCUT_WIDER)
            .next()
            .is_none()
    );
}

/// A model of the shared id with a user copy is a submenu of its own:
/// the Plotter preset caption, then the system preset and the copy. The
/// other models stay one click.
#[test]
fn a_shared_id_model_with_a_copy_asks_for_the_preset() {
    let dir = tempfile::tempdir().unwrap();
    user_preset(dir.path(), "myjinka", "inherits = \"jinka-xl-pro-721\"\n");
    let bus = finder(vec![jinka()]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    open_offer(&mut h, &usb_ui::usb_printer_label(&jinka()));
    assert!(h.query_by_label(manage::ADD_WITH_PRESET).is_none());
    assert_eq!(h.query_all_by_label("myjinka").count(), 0);
    let before = h.query_all_by_label("Jinka XL Pro 721").count();
    h.get_by_role_and_label(Role::Button, "Jinka XL Pro 721")
        .click();
    h.run_plan();
    h.run_plan();
    h.get_by_label(manage::ADD_WITH_PRESET);
    assert_eq!(h.query_all_by_label("Jinka XL Pro 721").count(), before + 1);
    let stored_before = stored(dir.path()).len();
    h.get_by_role_and_label(Role::Button, "myjinka").click();
    h.run_plan();
    h.run_plan();
    let all = stored(dir.path());
    assert_eq!(all.len(), stored_before + 1);
    let added = all.last().unwrap();
    assert_eq!(added.profile_id, "myjinka");
    assert_eq!(added.serial.as_deref(), Some("STM3210"));
}

#[test]
fn the_mh_mk2_is_one_click() {
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![cutter(MH_MK2, Some("MK2"), "usb-m", (None, None))]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    assert!(h.query_by_label(usb_ui::PICK_MODEL).is_none());
    let b = h.get_by_role_and_label(Role::Button, "USCutter MH MK2");
    assert!(!b.accesskit_node().is_disabled());
    let before = stored(dir.path()).len();
    b.click();
    h.run_plan();
    let all = stored(dir.path());
    assert_eq!(all.len(), before + 1);
    let added = all.last().unwrap();
    assert_eq!(added.profile_id, "uscutter-mh-mk2");
    assert_eq!(added.serial.as_deref(), Some("MK2"));
}

#[test]
fn a_ch554_cdc_cutter_offer_says_it_needs_a_later_version() {
    let ch554 = cutter(SHARED, None, "usb-c", (None, Some("CH554_CDC")));
    let label = usb_ui::usb_printer_label(&ch554);
    assert_eq!(label, "USB cutter 0483:5750 (CH554_CDC)");
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![ch554]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    open_offer(&mut h, &label);
    h.get_by_label(usb_ui::PICK_MODEL).hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(usb_ui::CH554_LATER)
            .next()
            .is_some()
    );
    // A Jinka board does not say it.
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![jinka()]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    open_offer(&mut h, &usb_ui::usb_printer_label(&jinka()));
    h.get_by_label(usb_ui::PICK_MODEL).hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(&flatcraft::ui::groups::full(usb_ui::PICK_MODEL_CARD))
            .next()
            .is_some()
    );
    assert!(
        h.query_all_by_label_contains(usb_ui::CH554_LATER)
            .next()
            .is_none()
    );
}

#[test]
fn hpgl_untested_card_asks_for_a_100_mm_line() {
    assert!(usb_ui::UNTESTED_HPGL_CARD.contains("100 mm"));
    assert!(usb_ui::UNTESTED_HPGL_CARD.contains("GitHub"));
    assert_eq!(usb_ui::untested_card(true), usb_ui::UNTESTED_HPGL_CARD);
    assert_eq!(usb_ui::untested_card(false), usb_ui::UNTESTED_CARD);
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(vec![jinka(), plotter(0x1121, Some("C1"), "usb-c1")]);
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    // Both are marked: the Jinka offer first, then the Cameo 1.
    assert_eq!(h.query_all_by_label(usb_ui::UNTESTED).count(), 2);
    let tag = |h: &mut AppHarness, i: usize| {
        h.input_mut()
            .events
            .push(egui::Event::PointerMoved(egui::pos2(1.0, 1.0)));
        h.run_plan();
        h.query_all_by_label(usb_ui::UNTESTED)
            .nth(i)
            .unwrap()
            .hover();
        h.run_plan();
        h.run_plan();
    };
    // The offer is for five models, and the Jinkas are tested.
    tag(&mut h, 0);
    assert!(
        h.query_all_by_label_contains(usb_ui::UNTESTED_SOME_CARD)
            .next()
            .is_some()
    );
    tag(&mut h, 1);
    assert!(
        h.query_all_by_label_contains(&flatcraft::ui::groups::full(usb_ui::UNTESTED_CARD))
            .next()
            .is_some()
    );
    assert!(card_says(
        &mut h,
        "Silhouette Cameo",
        &usb_ui::add_card_with("Silhouette Cameo", Some(usb_ui::Untested::Answers), "")
    ));
    // The start check of a Vevor machine says it too.
    let dir = tempfile::tempdir().unwrap();
    let bus = Arc::new(FakeFinder::new(vec![(jinka(), Vec::new())]));
    let (s, ids) = usb_session(&dir, &bus, &[("vevor-sk-720t", "Vevor", Some("STM3210"))]);
    run(&s, "job.set_plotter", json!({ "id": "vevor-sk-720t" }));
    import_square(&s);
    let (mut h, _clock) = window(&dir, &s);
    let id = send(&s, &ids[0]);
    runner(&s).wait_settled(id);
    card_in_jobs(&mut h, id);
    let check = app(&h).ui.start_check.card(id).unwrap().check.clone();
    assert!(check.untested && check.send_only);
    assert!(card_says(
        &mut h,
        usb_ui::UNTESTED,
        usb_ui::UNTESTED_HPGL_CARD
    ));
    runner(&s).cancel(id);
    back_to_prepare(&mut h);
    // Its row in Machines says it with the machine's kind, its card in the
    // Machines panel as here.
    open_manage(&mut h);
    let mark = usb_ui::Untested::SendOnly;
    let row = manage::row_card("Plotter over USB", "Vevor SK-720T", Some(mark));
    for text in [
        mark.nobody(),
        mark.test(),
        usb_ui::TURNED,
        usb_ui::PANEL_SETS,
    ] {
        assert!(row.contains(text), "{row}");
    }
    let row = flatcraft::ui::groups::full(&row);
    assert!(card_says(&mut h, usb_ui::UNTESTED, &row));
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
    open_panel(&mut h);
    assert!(card_says(
        &mut h,
        usb_ui::UNTESTED,
        usb_ui::UNTESTED_HPGL_CARD
    ));
}

#[test]
fn no_plotter_card_names_the_printer_usb_mode() {
    assert!(
        usb_ui::NO_PLOTTER_DESC.ends_with(
            "\nA Jinka XL Pro shows up only when its panel's USB mode is set to Printer."
        )
    );
    let dir = tempfile::tempdir().unwrap();
    let bus = finder(Vec::new());
    let (s, _) = usb_session(&dir, &bus, &[]);
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    assert!(card_says(
        &mut h,
        usb_ui::NO_PLOTTER_FOUND,
        "USB mode is set to Printer"
    ));
}

#[test]
fn two_cutters_of_the_shared_id_are_told_apart_by_serial() {
    let dir = tempfile::tempdir().unwrap();
    let other = cutter(
        SHARED,
        Some("GD3299"),
        "usb-g",
        (Some("GigaDevice"), Some("GD32-USB_Printer")),
    );
    let bus = finder(vec![jinka(), other]);
    let (s, _) = usb_session(
        &dir,
        &bus,
        &[("jinka-xl-pro-721", "Jinka", Some("STM3210"))],
    );
    let (mut h, _clock) = window(&dir, &s);
    open_manage(&mut h);
    open_add_menu(&mut h);
    // The one in the list is dimmed and says so; the other is offered.
    let taken = h.get_by_label("USB cutter 0483:5750 (XILI STM32 USB DEVICE) (STM3210)");
    assert!(taken.accesskit_node().is_disabled());
    let free = h.get_by_label("USB cutter 0483:5750 (GigaDevice GD32-USB_Printer) (GD3299)");
    assert!(!free.accesskit_node().is_disabled());
}

/// A cut rated another way ("Rate this cut" on the Cut screen, Rate... in
/// Jobs or the Journal) is not asked about again: the note loses
/// its buttons and fades.
#[test]
fn a_cut_rated_elsewhere_takes_the_buttons_off_the_note() {
    let (_dir, s, mut h, clock, _machine) = usb_job_done();
    let entry = newest_entry(&s);
    assert!(rating_offered(&h).is_some());
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    h.run_plan();
    h.query_all_by_role_and_label(Role::Button, flatcraft::ui::cut::RATE_THIS_CUT)
        .next()
        .expect("Rate this cut")
        .click();
    h.run_plan();
    h.run_plan();
    for label in [outcome::THROUGH_YES, outcome::BACKING_NO] {
        h.get_by_role_and_label(Role::RadioButton, label).click();
        h.run_plan();
    }
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Dialog)
        .find(|d| d.query_by_label(outcome::TITLE).is_some())
        .expect("How did it go? is open")
        .get_by_role_and_label(Role::Button, outcome::SAVE)
        .click();
    h.run_plan();
    h.run_plan();
    assert!(newest_entry(&s).rating.is_some(), "rated in the question");
    h.run_plan();
    assert!(rating_offered(&h).is_none(), "the note asks no more");
    assert!(h.query_by_label(outcome::WORKED).is_none());
    // It fades like a plain note.
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    *clock.lock().unwrap() += flatcraft::ui::toasts::LIFETIME + Duration::from_millis(100);
    h.run_plan();
    h.run_plan();
    assert!(
        !app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text.starts_with("Sent") || t.text == flatcraft::ui::PUNCH_IT),
        "the end note faded"
    );
    assert_eq!(
        newest_entry(&s).rating.map(|r| r.steps),
        entry.rating.map(|r| r.steps).or(Some(vec![(
            0,
            flatcraft_materials::record::CutResult::Worked
        )]))
    );
}

/// A cut removed in the Journal is not asked about any more.
#[test]
fn a_cut_removed_from_the_journal_takes_the_buttons_off_the_note() {
    let (_dir, s, mut h, _clock, _machine) = usb_job_done();
    let entry = newest_entry(&s);
    s.lock()
        .unwrap()
        .remove_cut_entries(std::slice::from_ref(&entry.id))
        .unwrap();
    h.run_plan();
    h.run_plan();
    assert!(rating_offered(&h).is_none());
    assert!(h.query_by_label(outcome::WORKED).is_none());
}

/// A rating button that had the keyboard before a dialog opened over the
/// notices cannot be pressed with Enter behind it.
#[test]
fn enter_never_rates_behind_a_dialog() {
    let (_dir, s, mut h, _clock, _machine) = usb_job_done();
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let mut reached = false;
    for _ in 0..80 {
        h.key_press(egui::Key::Tab);
        h.run_plan();
        if h.get_by_role_and_label(Role::Button, outcome::WORKED)
            .accesskit_node()
            .is_focused()
        {
            reached = true;
            break;
        }
    }
    assert!(reached, "Tab never reaches Worked");
    // A dialog opens over the notices (About; a start check or the Stop
    // question the same).
    app_mut(&mut h).ui.about.open = true;
    // Enter comes in the very frame the dialog opens over the notices.
    h.key_press(egui::Key::Enter);
    h.run_plan();
    h.run_plan();
    assert!(
        newest_entry(&s).rating.is_none(),
        "Enter rated behind the dialog"
    );
}

/// A one-tap rating that cannot be kept (the cut log cannot be written)
/// says so with the dialog's words, and the buttons stay for another try.
#[cfg(unix)]
#[test]
fn a_failed_one_tap_keeps_the_buttons_and_says_why() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, s, mut h, _clock, _machine) = usb_job_done();
    let entry = newest_entry(&s);
    let log = flatcraft_engine::cutlog::path(dir.path());
    let mut perms = std::fs::metadata(&log).unwrap().permissions();
    perms.set_mode(0o444);
    std::fs::set_permissions(&log, perms.clone()).unwrap();
    tap(&mut h, outcome::WORKED);
    perms.set_mode(0o644);
    std::fs::set_permissions(&log, perms).unwrap();
    assert!(newest_entry(&s).rating.is_none(), "nothing kept");
    let errors: Vec<String> = app(&h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.kind == flatcraft::ui::toasts::ToastKind::Error)
        .map(|t| t.text.clone())
        .collect();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].starts_with("The answers were not saved: "),
        "{errors:?}"
    );
    match rating_offered(&h) {
        Some(ToastAction::Rate { entry: e, step }) => {
            assert_eq!(e, entry.id);
            assert_eq!(step, Some(0));
        }
        other => panic!("the buttons went: {other:?}"),
    }
    h.get_by_role_and_label(Role::Button, outcome::WORKED);
}

/// A job that cut only a force ladder: the end note offers "Rate...",
/// which opens the ladder's grid with no questions.
#[test]
fn a_ladder_only_job_shows_only_rate() {
    let (_dir, bus, s, mut h, clock, machine) = scripted_usb(&DONE_SCRIPT);
    drop(bus);
    // The square of `scripted_usb` goes: the ladder alone is cut.
    let square = s.lock().unwrap().doc().document.objects[0].id.0;
    run(&s, "object.delete", json!({ "ids": [square] }));
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    run(&s, "materials.force_ladder", json!({ "id": "copy-paper" }));
    send_in_window(&mut h, &clock, &s, &machine);
    step_until(&mut h, "the job ends", |h| {
        let r = runner(&app(h).session);
        let last = r.jobs().last().cloned();
        if let Some(j) = &last
            && matches!(j.state, JobState::Waiting(_))
        {
            let _ = r.start(j.id, Origin::User, false);
        }
        last.is_some_and(|j| !j.state.is_active())
    });
    assert_eq!(ended(&mut h, &s).state, JobState::Done);
    assert!(matches!(
        rating_offered(&h),
        Some(ToastAction::Rate { step: None, .. })
    ));
    assert!(h.query_by_label(outcome::WORKED).is_none());
    tap(&mut h, outcome::RATE_TAP);
    let d = app(&h).ui.outcome.as_ref().expect("How did it go? opens");
    assert!(d.blocks.is_empty(), "no questions");
    assert_eq!(d.ladders.len(), 1);
}

/// More... on the end note in the Journal: "How did it go?" opens there.
#[test]
fn more_opens_how_did_it_go_in_the_journal() {
    let (_dir, s, mut h, _clock, _machine) = usb_job_done();
    let entry = newest_entry(&s);
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Journal;
    h.run_plan();
    tap(&mut h, outcome::MORE_TAP);
    let d = app(&h).ui.outcome.as_ref().expect("How did it go? opens");
    assert_eq!(d.entry, entry.id);
    assert_eq!(app(&h).ui.workspace, flatcraft::ui::Workspace::Journal);
}
