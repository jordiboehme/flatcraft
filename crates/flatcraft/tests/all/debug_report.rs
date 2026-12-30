//! Save debug report in the Debug window: the button, its two boxes and
//! the zip it writes, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use std::io::Read as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use common::held::step_until;
use common::{
    AppHarness, FakePicker, app, app_mut, harness_with, import_square, session, wait_for_long,
};
use egui::accesskit::{Role, Toggled};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::debug::{self, RowKind};
use flatcraft::ui::files::filter;
use flatcraft::ui::toasts::ToastKind;
use flatcraft_mcp::SharedSession;

/// The window's clock, moved by hand.
type Clock = Arc<Mutex<Instant>>;

/// A window on Cut with the Debug panel open, answering its file dialogs
/// from `picker`.
fn window(dir: &tempfile::TempDir, s: SharedSession, picker: FakePicker) -> (AppHarness, Clock) {
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let c = clock.clone();
    let mut h = harness_with(dir, s, move |a| {
        a.with_clock(move || *c.lock().unwrap())
            .with_file_picker(picker)
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    app_mut(&mut h).ui.show_debug = true;
    h.run_plan();
    h.run_plan();
    (h, clock)
}

fn save_report(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, debug::SAVE_REPORT)
        .click();
    h.run_plan();
    wait_for_long(h);
}

fn disabled(h: &AppHarness, label: &str) -> bool {
    h.get_by_role_and_label(Role::CheckBox, label)
        .accesskit_node()
        .is_disabled()
}

fn toggled(h: &AppHarness, label: &str) -> Option<Toggled> {
    h.get_by_role_and_label(Role::CheckBox, label)
        .accesskit_node()
        .toggled()
}

fn tick(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::CheckBox, label).click();
    h.run_plan();
}

/// The names of the zip's entries.
fn names(path: &Path) -> Vec<String> {
    let zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    zip.file_names().map(|n| n.unwrap().into_owned()).collect()
}

/// The text of the zip's entry `name`.
fn entry(path: &Path, name: &str) -> String {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
    let mut text = String::new();
    zip.by_name(name)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    text
}

/// Whether a node's label or value holds `text`.
fn shows(h: &AppHarness, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.root().children_recursive().any(|n| {
        let a = n.accesskit_node();
        a.label().is_some_and(|l| l.contains(text)) || a.value().is_some_and(|v| v.contains(text))
    })
}

/// Whether hovering the control `label` of `role` shows a card with `text`.
fn card_says(h: &mut AppHarness, role: Role, label: &str, text: &str) -> bool {
    h.get_by_role_and_label(role, label).hover();
    h.run_plan();
    h.run_plan();
    let found = shows(h, text);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    found
}

#[test]
fn save_debug_report_asks_where_and_writes_the_zip() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("report.zip");
    let picker = FakePicker::answering([out.clone()]);
    let (mut h, _) = window(&dir, session(&dir), picker.clone());
    assert!(card_says(
        &mut h,
        Role::Button,
        debug::SAVE_REPORT,
        debug::SAVE_REPORT_CARD
    ));
    save_report(&mut h);
    let reqs = picker.requests.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].title, "Save debug report");
    assert_eq!(reqs[0].filters, vec![filter("Zip archive", &["zip"])]);
    let name = reqs[0].file_name.clone().unwrap();
    assert!(name.starts_with("flatcraft-debug-report-"), "{name}");
    assert!(name.ends_with(".zip"), "{name}");
    assert_eq!(picker.kinds.lock().unwrap().as_slice(), ["save_file"]);
    let files = names(&out);
    assert!(files.iter().any(|f| f == "report.json"), "{files:?}");
    // Both boxes start off: neither the design nor a serial goes in.
    assert!(!files.iter().any(|f| f == "design.flatcraft"), "{files:?}");
    let toast = app(&h).ui.toasts.last().cloned().unwrap();
    assert_eq!(toast.kind, ToastKind::Success);
    assert_eq!(toast.text, "Debug report saved. Time to hunt some bugs!");
    assert_eq!(
        toast.detail.as_deref(),
        Some("Wrote report.zip. Attach it to your bug report.")
    );
    assert_eq!(toast.reveal.as_deref(), Some(out.as_path()));
}

#[test]
fn the_design_box_is_dimmed_on_an_empty_document_and_adds_the_design() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("design.zip");
    let s = session(&dir);
    let picker = FakePicker::answering([out.clone()]);
    let (mut h, _) = window(&dir, s.clone(), picker.clone());
    assert!(disabled(&h, debug::ADD_DESIGN));
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        debug::ADD_DESIGN,
        debug::ADD_DESIGN_EMPTY
    ));
    // A box ticked while dimmed never sneaks a design in later: it is
    // cleared, so it must be ticked again on purpose.
    app_mut(&mut h).ui.debug.report_design = true;
    h.run_plan();
    assert_eq!(toggled(&h, debug::ADD_DESIGN), Some(Toggled::False));
    assert!(!app(&h).ui.debug.report_design);
    // Saved now, it is left out.
    let first = dir.path().join("first.zip");
    picker.answers.lock().unwrap().insert(0, first.clone());
    save_report(&mut h);
    let files = names(&first);
    assert!(!files.iter().any(|f| f == "design.flatcraft"), "{files:?}");
    import_square(&s);
    h.run_plan();
    h.run_plan();
    assert!(!disabled(&h, debug::ADD_DESIGN));
    // The card says what the design file shows, and that pictures and
    // PDFs go in as they are.
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        debug::ADD_DESIGN,
        debug::ADD_DESIGN_CARD
    ));
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        debug::ADD_DESIGN,
        debug::ADD_DESIGN_CLEANED
    ));
    assert_eq!(toggled(&h, debug::ADD_DESIGN), Some(Toggled::False));
    tick(&mut h, debug::ADD_DESIGN);
    assert!(app(&h).ui.debug.report_design);
    assert_eq!(toggled(&h, debug::ADD_DESIGN), Some(Toggled::True));
    save_report(&mut h);
    let files = names(&out);
    assert!(files.iter().any(|f| f == "design.flatcraft"), "{files:?}");
    // The document empties: the tick goes, and the box comes back
    // unticked with the next design.
    let ids: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .map(|o| o.id.0)
        .collect();
    s.lock()
        .unwrap()
        .execute(
            "object.delete",
            serde_json::json!({ "ids": ids }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    h.run_plan();
    assert!(disabled(&h, debug::ADD_DESIGN));
    assert!(!app(&h).ui.debug.report_design);
    import_square(&s);
    h.run_plan();
    assert!(!disabled(&h, debug::ADD_DESIGN));
    assert_eq!(toggled(&h, debug::ADD_DESIGN), Some(Toggled::False));
}

#[test]
fn the_serials_box_is_dimmed_without_a_known_serial() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (mut h, _) = window(&dir, s.clone(), FakePicker::default());
    assert!(disabled(&h, debug::ADD_SERIALS));
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        debug::ADD_SERIALS,
        debug::NO_SERIALS
    ));
    // A machine with a saved serial: now there is one to keep.
    s.lock().unwrap().machines.list[0].serial = Some("AB12345".into());
    h.run_plan();
    h.run_plan();
    assert!(!disabled(&h, debug::ADD_SERIALS));
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        debug::ADD_SERIALS,
        debug::ADD_SERIALS_CARD
    ));
    tick(&mut h, debug::ADD_SERIALS);
    assert!(app(&h).ui.debug.report_serials);
    // A blank serial is none, and the tick goes with it.
    s.lock().unwrap().machines.list[0].serial = Some("  ".into());
    h.run_plan();
    h.run_plan();
    assert!(disabled(&h, debug::ADD_SERIALS));
    assert!(!app(&h).ui.debug.report_serials);
    s.lock().unwrap().machines.list[0].serial = Some("AB12345".into());
    h.run_plan();
    assert!(!disabled(&h, debug::ADD_SERIALS));
    assert_eq!(toggled(&h, debug::ADD_SERIALS), Some(Toggled::False));
}

#[test]
fn a_report_into_a_missing_folder_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("missing").join("r.zip");
    let (mut h, _) = window(&dir, session(&dir), FakePicker::answering([out.clone()]));
    save_report(&mut h);
    let toast = app(&h).ui.toasts.last().cloned().unwrap();
    assert_eq!(toast.kind, ToastKind::Error);
    assert_eq!(
        toast.text,
        "Cannot save the debug report r.zip: the folder is not there."
    );
    plain_words(&toast, dir.path());
    assert!(!out.exists());
}

/// A toast in plain words: no folder path (it shows the account name),
/// no "Failed:" and no OS error code. People screenshot it.
fn plain_words(toast: &flatcraft::ui::toasts::Toast, dir: &Path) {
    let all = format!(
        "{} {}",
        toast.text,
        toast.detail.clone().unwrap_or_default()
    );
    let dir = dir.to_str().unwrap();
    for bad in [dir, "Failed:", "os error"] {
        assert!(!all.contains(bad), "{bad} in {all}");
    }
}

#[cfg(unix)]
#[test]
fn a_report_into_a_locked_folder_says_why() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o555)).unwrap();
    let out = locked.join("r.zip");
    let (mut h, _) = window(&dir, session(&dir), FakePicker::answering([out.clone()]));
    save_report(&mut h);
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o755)).unwrap();
    let toast = app(&h).ui.toasts.last().cloned().unwrap();
    assert_eq!(toast.kind, ToastKind::Error);
    assert_eq!(
        toast.text,
        "Cannot save the debug report r.zip: FlatCraft may not write there."
    );
    plain_words(&toast, dir.path());
    assert!(!out.exists());
}

/// Sends the job to File Output and waits for the end line of a job.
/// Send rests a moment after a send, so the clock moves past that first.
fn send(h: &mut AppHarness, clock: &Clock) {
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
            .any(|r| r.kind == RowKind::Marker && r.meaning.contains("ended: "))
    });
    h.run_plan();
}

#[test]
fn a_cleared_byte_log_is_still_in_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("r.zip");
    let s = session(&dir);
    import_square(&s);
    let (mut h, clock) = window(&dir, s, FakePicker::answering([out.clone()]));
    send(&mut h, &clock);
    let job = app(&h).ui.debug.log_rows[0].job.unwrap();
    h.get_by_role_and_label(Role::Button, debug::CLEAR).click();
    h.run_plan();
    assert_eq!(app(&h).ui.debug.shown_rows().count(), 0);
    save_report(&mut h);
    let log = entry(&out, "bytelog.jsonl");
    let rows: Vec<serde_json::Value> = log
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    // The job's start and end lines, and every row of the session log.
    let markers = rows.iter().filter(|r| r["job"] == job.0).count();
    assert_eq!(markers, 2, "{log}");
    let runner = app(&h).session.lock().unwrap().jobs.clone();
    let total = runner.with_log(|l| l.len());
    assert!(total > 2);
    assert_eq!(rows.len(), total, "{log}");
}

#[test]
fn no_em_dash_in_the_report_texts() {
    for text in [
        debug::SAVE_REPORT,
        debug::SAVE_REPORT_CARD,
        debug::ADD_DESIGN,
        debug::ADD_DESIGN_CARD,
        debug::ADD_DESIGN_EMPTY,
        debug::ADD_SERIALS,
        debug::ADD_SERIALS_CARD,
        debug::NO_SERIALS,
        debug::ADD_DESIGN_CLEANED,
        flatcraft_engine::debug_report::DESIGN_PICTURES_NOTE,
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

#[test]
fn save_is_dimmed_while_a_long_command_runs() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("r.zip");
    let (mut h, _) = window(&dir, session(&dir), FakePicker::answering([out.clone()]));
    // A worker that waits for the test: frames are stepped meanwhile,
    // since `run_plan` waits for long commands.
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    app_mut(&mut h).long.set_runner(move |s, work| {
        let _ = wait.lock().unwrap().recv();
        flatcraft::ui::long::run(s, work)
    });
    h.get_by_role_and_label(Role::Button, debug::SAVE_REPORT)
        .click();
    h.step();
    h.step();
    assert!(app(&h).long.busy());
    assert_eq!(
        app(&h).long.note().as_deref(),
        Some("Packing the debug report...")
    );
    let save = h.get_by_role_and_label(Role::Button, debug::SAVE_REPORT);
    assert!(save.accesskit_node().is_disabled());
    save.hover();
    step_until(&mut h, "the card shows why", |h| {
        shows(h, flatcraft::ui::long::BUSY_CARD)
    });
    h.hover_at(egui::pos2(1.0, 1.0));
    go.send(()).unwrap();
    wait_for_long(&mut h);
    assert!(out.exists());
    let save = h.get_by_role_and_label(Role::Button, debug::SAVE_REPORT);
    assert!(!save.accesskit_node().is_disabled());
}
