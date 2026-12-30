//! The Export dialog, File > Export... in the app bar and the menu bar,
//! and the toasts of an export, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use std::path::PathBuf;

use common::{
    AppHarness, FakePicker, app, app_mut, harness, harness_with, import_square, session, to_layout,
};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::export_dialog::{self, ExportDialog};
use flatcraft::ui::files::{FilePicker, FileRequest, filter};
use flatcraft::ui::menu_model::{Cmd, MenuInput, MenuModel};
use flatcraft::ui::toasts::{Toast, ToastKind};
use flatcraft::ui::{Action, Workspace};
use flatcraft_engine::export::{ExportFormat, ExportLayers, ExportScope};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn exec(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

fn doc_id(s: &SharedSession) -> u64 {
    s.lock().unwrap().doc().id()
}

/// Prepare with `n` squares and a picker that answers `answers`.
fn rig(
    n: usize,
    answers: Vec<PathBuf>,
) -> (
    tempfile::TempDir,
    SharedSession,
    AppHarness,
    FakePicker,
    Vec<u64>,
) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids: Vec<u64> = (0..n).map(|_| import_square(&s)).collect();
    exec(&s, "object.select", json!({ "ids": [] }));
    let picker = FakePicker::answering(answers);
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |app| app.with_file_picker(p));
    to_layout(&mut h);
    h.run_plan();
    (dir, s, h, picker, ids)
}

fn open_from_app_bar(h: &mut AppHarness) {
    h.get_by_label("File").click();
    h.run_plan();
    h.get_by_label(flatcraft::ui::menu_model::EXPORT_TITLE)
        .click();
    h.run_plan();
    h.run_plan();
}

fn dialog_open(h: &AppHarness) -> bool {
    h.query_by_label_contains(export_dialog::TITLE).is_some()
}

fn disabled(h: &AppHarness, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().is_disabled()
}

fn click_export(h: &mut AppHarness) {
    // The dialog's primary button (the File menu is closed by now).
    h.get_by_role_and_label(Role::Button, export_dialog::EXPORT)
        .click();
    h.run_plan();
    h.run_plan();
}

fn last_toast(h: &AppHarness) -> Option<Toast> {
    app(h).ui.toasts.last().cloned()
}

// ---------------------------------------------------------------- dialog

#[test]
fn file_export_writes_the_chosen_format_with_the_document_name() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("out.dxf");
    let (_d, _s, mut h, picker, _) = rig(1, vec![out.clone()]);
    open_from_app_bar(&mut h);
    assert!(dialog_open(&h));
    // A dialog owns the keyboard.
    assert!(flatcraft::ui::modal_open(app(&h)));
    // Nothing selected: All objects, and Selected objects says why not.
    assert!(disabled(&h, export_dialog::SELECTED));
    h.get_by_label("DXF").click();
    h.run_plan();
    assert_eq!(
        app(&h).ui.export.as_ref().unwrap().format,
        ExportFormat::Dxf
    );
    click_export(&mut h);
    assert!(!dialog_open(&h));
    let reqs = picker.requests.lock().unwrap().clone();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].title, "Export");
    assert_eq!(reqs[0].filters, vec![filter("DXF", &["dxf"])]);
    assert_eq!(reqs[0].file_name.as_deref(), Some("Untitled 1.dxf"));
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(text.contains("AC1009"), "{text}");
    let toast = last_toast(&h).unwrap();
    assert_eq!(toast.kind, ToastKind::Success);
    assert_eq!(toast.detail.as_deref(), Some("Wrote 1 shape to out.dxf"));
    assert_eq!(toast.reveal.as_deref(), Some(out.as_path()));
}

#[test]
fn the_default_name_follows_the_project_file() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("Star Badge.flatcraft");
    let out = dir.path().join("x.pdf");
    let (_d, s, mut h, picker, _) = rig(1, vec![out.clone()]);
    exec(&s, "project.save", json!({ "path": project }));
    h.run_plan();
    let doc = doc_id(&s);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::Export(ExportDialog {
            doc_id: doc,
            format: ExportFormat::Pdf,
            scope: ExportScope::All,
            include_skipped: false,
            picked: None,
            layers: ExportLayers::Objects,
        })],
    );
    common::wait_for_long(&mut h);
    let reqs = picker.requests.lock().unwrap().clone();
    assert_eq!(reqs[0].file_name.as_deref(), Some("Star Badge.pdf"));
    assert_eq!(reqs[0].directory.as_deref(), Some(dir.path()));
    assert!(std::fs::read(&out).unwrap().starts_with(b"%PDF-"));
}

#[test]
fn cancel_in_the_save_dialog_writes_nothing() {
    let (_d, _s, mut h, picker, _) = rig(1, vec![]);
    open_from_app_bar(&mut h);
    let before = app(&h).ui.toasts.len();
    click_export(&mut h);
    assert_eq!(picker.requests.lock().unwrap().len(), 1);
    assert_eq!(app(&h).ui.toasts.len(), before);
}

#[test]
fn a_failed_write_shows_an_error_toast_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("missing-folder").join("x.svg");
    let (_d, _s, mut h, _p, _) = rig(1, vec![out.clone()]);
    open_from_app_bar(&mut h);
    click_export(&mut h);
    let toast = last_toast(&h).unwrap();
    assert_eq!(toast.kind, ToastKind::Error, "{toast:?}");
    assert_eq!(toast.text, "Cannot export x.svg: the folder is not there.");
    // No folder path (it shows the account name), no "Failed:" and no
    // OS error code.
    let all = format!(
        "{} {}",
        toast.text,
        toast.detail.clone().unwrap_or_default()
    );
    for bad in [dir.path().to_str().unwrap(), "Failed:", "os error"] {
        assert!(!all.contains(bad), "{bad} in {all}");
    }
    assert!(!out.exists());
}

#[test]
fn the_scope_starts_on_the_selection_and_can_take_all() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.svg");
    let (_d, s, mut h, _p, ids) = rig(2, vec![out.clone(), out.clone()]);
    exec(&s, "object.select", json!({ "ids": [ids[0]] }));
    h.run_plan();
    open_from_app_bar(&mut h);
    assert_eq!(
        app(&h).ui.export.as_ref().unwrap().scope,
        ExportScope::Selected
    );
    click_export(&mut h);
    let svg = std::fs::read_to_string(&out).unwrap();
    assert_eq!(svg.matches("<g ").count(), 1);

    open_from_app_bar(&mut h);
    h.get_by_label(export_dialog::ALL).click();
    h.run_plan();
    click_export(&mut h);
    let svg = std::fs::read_to_string(&out).unwrap();
    assert_eq!(svg.matches("<g ").count(), 2);
}

#[test]
fn skipped_objects_dim_export_until_the_box_is_ticked() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("x.svg");
    let (_d, s, mut h, _p, ids) = rig(1, vec![out.clone()]);
    exec(
        &s,
        "object.set_cut",
        json!({ "ids": [ids[0]], "cut": false }),
    );
    h.run_plan();
    open_from_app_bar(&mut h);
    assert!(disabled(&h, export_dialog::EXPORT));
    assert!(h.query_by_label(export_dialog::ALL_SKIPPED).is_some());
    assert!(!disabled(&h, export_dialog::INCLUDE_SKIPPED));
    h.get_by_label(export_dialog::INCLUDE_SKIPPED).click();
    h.run_plan();
    assert!(!disabled(&h, export_dialog::EXPORT));
    click_export(&mut h);
    assert!(out.exists());
}

#[test]
fn the_include_box_is_dimmed_when_nothing_is_skipped() {
    let (_d, _s, mut h, _p, _) = rig(1, vec![]);
    open_from_app_bar(&mut h);
    assert!(disabled(&h, export_dialog::INCLUDE_SKIPPED));
    assert!(!disabled(&h, export_dialog::EXPORT));
}

#[test]
fn escape_closes_the_dialog() {
    let (_d, _s, mut h, _p, _) = rig(1, vec![]);
    open_from_app_bar(&mut h);
    assert!(dialog_open(&h));
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(!dialog_open(&h));
}

// ---------------------------------------------------------------- layers

fn checked(h: &AppHarness, label: &str) -> bool {
    h.get_by_label(label).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

/// The layers the window shows as picked.
#[track_caller]
fn shown_layers(h: &AppHarness) -> ExportLayers {
    let steps = checked(h, export_dialog::PER_STEP);
    assert_ne!(steps, checked(h, export_dialog::PER_OBJECT));
    if steps {
        ExportLayers::Steps
    } else {
        ExportLayers::Objects
    }
}

/// Three squares, the second one in a step of its own and the third one in
/// another.
fn three_steps(answers: Vec<PathBuf>) -> (tempfile::TempDir, SharedSession, AppHarness, Vec<u64>) {
    let (d, s, mut h, _p, ids) = rig(3, answers);
    exec(&s, "steps.add", json!({ "ids": [ids[1]] }));
    exec(&s, "steps.add", json!({ "ids": [ids[2]] }));
    exec(&s, "object.select", json!({ "ids": [] }));
    h.run_plan();
    (d, s, h, ids)
}

#[test]
fn the_layers_choice_follows_the_steps() {
    // One step: one per object.
    let (_d, _s, mut h, _p, _) = rig(2, vec![]);
    open_from_app_bar(&mut h);
    assert_eq!(shown_layers(&h), ExportLayers::Objects);

    let out = tempfile::tempdir().unwrap();
    let svg = out.path().join("x.svg");
    let (_d, s, mut h, ids) = three_steps(vec![svg.clone(), svg.clone()]);
    exec(&s, "object.select", json!({ "ids": [ids[1]] }));
    h.run_plan();
    open_from_app_bar(&mut h);
    // The selection lies on one step, all objects on three.
    assert_eq!(shown_layers(&h), ExportLayers::Objects);
    h.get_by_label(export_dialog::ALL).click();
    h.run_plan();
    assert_eq!(shown_layers(&h), ExportLayers::Steps);
    // What is not exported does not count: hidden, skipped (until the box
    // is ticked) and without a line to cut.
    let set = |cmd: &str, id: u64, key: &str, value: Value| {
        exec(&s, cmd, json!({ "ids": [id], key: value }));
    };
    set("object.set_visible", ids[0], "visible", json!(false));
    h.run_plan();
    assert_eq!(shown_layers(&h), ExportLayers::Steps);
    set("object.set_line_style", ids[1], "style", json!("none"));
    h.run_plan();
    assert_eq!(shown_layers(&h), ExportLayers::Objects);
    set("object.set_line_style", ids[1], "style", json!("cut"));
    set("object.set_cut", ids[1], "cut", json!(false));
    h.run_plan();
    assert_eq!(shown_layers(&h), ExportLayers::Objects);
    h.get_by_label(export_dialog::INCLUDE_SKIPPED).click();
    h.run_plan();
    assert_eq!(shown_layers(&h), ExportLayers::Steps);
    // And that is what is written.
    click_export(&mut h);
    let text = std::fs::read_to_string(&svg).unwrap();
    assert_eq!(text.matches("inkscape:groupmode=\"layer\"").count(), 2);
    // The selection alone is written as before.
    open_from_app_bar(&mut h);
    h.get_by_label(export_dialog::INCLUDE_SKIPPED).click();
    h.run_plan();
    assert_eq!(shown_layers(&h), ExportLayers::Objects);
    click_export(&mut h);
    let text = std::fs::read_to_string(&svg).unwrap();
    assert!(!text.contains("inkscape"), "{text}");
}

#[test]
fn a_pick_by_hand_stays() {
    let out = tempfile::tempdir().unwrap();
    let svg = out.path().join("x.svg");
    let (_d, s, mut h, ids) = three_steps(vec![svg.clone(), svg.clone()]);
    exec(&s, "object.select", json!({ "ids": [ids[1]] }));
    h.run_plan();
    open_from_app_bar(&mut h);
    // Per step for a selection of one step, whatever changes then.
    h.get_by_label(export_dialog::PER_STEP).click();
    h.run_plan();
    assert_eq!(shown_layers(&h), ExportLayers::Steps);
    h.get_by_label(export_dialog::ALL).click();
    h.run_plan();
    h.get_by_label(export_dialog::PER_OBJECT).click();
    h.run_plan();
    assert_eq!(shown_layers(&h), ExportLayers::Objects);
    h.get_by_role_and_label(Role::RadioButton, "PDF").click();
    h.run_plan();
    h.get_by_role_and_label(Role::RadioButton, "SVG").click();
    h.run_plan();
    h.get_by_label(export_dialog::SELECTED).click();
    h.run_plan();
    h.get_by_label(export_dialog::ALL).click();
    h.run_plan();
    assert_eq!(shown_layers(&h), ExportLayers::Objects);
    click_export(&mut h);
    let text = std::fs::read_to_string(&svg).unwrap();
    assert!(!text.contains("inkscape"), "{text}");
    // The next window starts with what fits again: nothing is kept.
    open_from_app_bar(&mut h);
    h.get_by_label(export_dialog::ALL).click();
    h.run_plan();
    assert_eq!(shown_layers(&h), ExportLayers::Steps);
    // The other way round: per step for one step.
    h.get_by_label(export_dialog::SELECTED).click();
    h.run_plan();
    h.get_by_label(export_dialog::PER_STEP).click();
    h.run_plan();
    click_export(&mut h);
    let text = std::fs::read_to_string(&svg).unwrap();
    assert_eq!(text.matches("inkscape:groupmode=\"layer\"").count(), 1);
}

/// The layers the file has: steps have Inkscape layers, objects have none.
fn written_layers(path: &std::path::Path) -> ExportLayers {
    let text = std::fs::read_to_string(path).unwrap();
    if text.contains("inkscape:groupmode") {
        ExportLayers::Steps
    } else {
        ExportLayers::Objects
    }
}

/// A square of `side` mm with its corner at `x`, 10 mm.
fn put_square(s: &SharedSession, side: u32, x: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}mm" height="{side}mm" viewBox="0 0 {side} {side}"><path d="M0 0H{side}V{side}H0Z"/></svg>"#
    );
    let id = exec(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "square" }),
    )["id"]
        .as_u64()
        .unwrap();
    exec(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": 10.0 }),
    );
    id
}

/// A step with a line the window counts and the cut does not: a square
/// with Visible outline that a skipped one covers. The file has the layers
/// the window shows.
#[test]
fn a_covered_step_is_written_as_the_window_shows_it() {
    let out = tempfile::tempdir().unwrap();
    let svg = out.path().join("x.svg");
    let (_d, s, mut h, _p, _) = rig(0, vec![svg.clone()]);
    let back = put_square(&s, 10, 20.0);
    let cover = put_square(&s, 40, 10.0);
    let other = put_square(&s, 20, 100.0);
    exec(
        &s,
        "object.set_cut_options",
        json!({ "ids": [back], "mode": "visible_outline" }),
    );
    exec(
        &s,
        "object.set_cut",
        json!({ "ids": [cover], "cut": false }),
    );
    exec(&s, "steps.add", json!({ "ids": [other] }));
    exec(&s, "object.select", json!({ "ids": [] }));
    h.run_plan();
    open_from_app_bar(&mut h);
    assert_eq!(shown_layers(&h), ExportLayers::Steps);
    click_export(&mut h);
    assert_eq!(written_layers(&svg), ExportLayers::Steps);
}

/// The other way round: a step whose only line is None and then gets Merged
/// outline, whose line has the style of the object and is cut.
#[test]
fn a_merged_none_line_is_written_as_the_window_shows_it() {
    let out = tempfile::tempdir().unwrap();
    let svg = out.path().join("x.svg");
    let (_d, s, mut h, _p, _) = rig(0, vec![svg.clone()]);
    let none = put_square(&s, 10, 20.0);
    let other = put_square(&s, 20, 100.0);
    exec(
        &s,
        "shape.set_line_style",
        json!({ "id": none, "shapes": [{ "shape": 1 }], "style": "none" }),
    );
    exec(
        &s,
        "object.set_cut_options",
        json!({ "ids": [none], "mode": "merged_outline" }),
    );
    exec(&s, "steps.add", json!({ "ids": [other] }));
    exec(&s, "object.select", json!({ "ids": [] }));
    h.run_plan();
    open_from_app_bar(&mut h);
    assert_eq!(shown_layers(&h), ExportLayers::Objects);
    click_export(&mut h);
    assert_eq!(written_layers(&svg), ExportLayers::Objects);
}

/// A save dialog in which time passes: an agent hides an object before
/// the person answers.
struct SlowPicker {
    s: SharedSession,
    hides: u64,
    answer: PathBuf,
}

impl FilePicker for SlowPicker {
    fn pick_file(&mut self, _: &FileRequest) -> Option<PathBuf> {
        None
    }

    fn pick_files(&mut self, _: &FileRequest) -> Vec<PathBuf> {
        Vec::new()
    }

    fn save_file(&mut self, _: &FileRequest) -> Option<PathBuf> {
        exec(
            &self.s,
            "object.set_visible",
            json!({ "ids": [self.hides], "visible": false }),
        );
        Some(self.answer.clone())
    }

    fn pick_folder(&mut self, _: &FileRequest) -> Option<PathBuf> {
        None
    }
}

#[test]
fn what_was_shown_at_the_click_is_written() {
    let out = tempfile::tempdir().unwrap();
    let svg = out.path().join("x.svg");
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    put_square(&s, 20, 10.0);
    let two = put_square(&s, 20, 100.0);
    exec(&s, "steps.add", json!({ "ids": [two] }));
    exec(&s, "object.select", json!({ "ids": [] }));
    let picker = SlowPicker {
        s: s.clone(),
        hides: two,
        answer: svg.clone(),
    };
    let mut h = harness_with(&dir, s, move |app| app.with_file_picker(picker));
    to_layout(&mut h);
    h.run_plan();
    open_from_app_bar(&mut h);
    assert_eq!(shown_layers(&h), ExportLayers::Steps);
    click_export(&mut h);
    // One step is left, and it is written the way the window said.
    let text = std::fs::read_to_string(&svg).unwrap();
    assert_eq!(text.matches("<g ").count(), 1, "{text}");
    assert_eq!(written_layers(&svg), ExportLayers::Steps);
}

/// A save dialog during which an agent selects other objects.
struct SelectingPicker {
    s: SharedSession,
    selects: u64,
    answer: PathBuf,
}

impl FilePicker for SelectingPicker {
    fn pick_file(&mut self, _: &FileRequest) -> Option<PathBuf> {
        None
    }

    fn pick_files(&mut self, _: &FileRequest) -> Vec<PathBuf> {
        Vec::new()
    }

    fn save_file(&mut self, _: &FileRequest) -> Option<PathBuf> {
        exec(&self.s, "object.select", json!({ "ids": [self.selects] }));
        Some(self.answer.clone())
    }

    fn pick_folder(&mut self, _: &FileRequest) -> Option<PathBuf> {
        None
    }
}

#[test]
fn the_objects_selected_at_the_click_are_written() {
    let out = tempfile::tempdir().unwrap();
    let (svg, expected) = (out.path().join("x.svg"), out.path().join("e.svg"));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let one = put_square(&s, 20, 10.0);
    let two = put_square(&s, 30, 100.0);
    exec(&s, "object.select", json!({ "ids": [one] }));
    let params =
        json!({ "path": expected, "format": "svg", "scope": "selected", "layers": "objects" });
    exec(&s, "document.export", params);
    let picker = SelectingPicker {
        s: s.clone(),
        selects: two,
        answer: svg.clone(),
    };
    let mut h = harness_with(&dir, s, move |app| app.with_file_picker(picker));
    to_layout(&mut h);
    h.run_plan();
    open_from_app_bar(&mut h);
    click_export(&mut h);
    let read = |p: &PathBuf| std::fs::read_to_string(p).unwrap();
    assert_eq!(read(&svg), read(&expected));
}

/// The card of "One per object" is true for each format.
#[test]
fn the_card_of_one_per_object_names_every_format() {
    let card = export_dialog::layers_hint(ExportLayers::Objects);
    for part in [
        "In a DXF every object gets a layer of its own",
        "in an SVG a group of its own",
        "A PDF has neither",
    ] {
        assert!(card.contains(part), "{part}: {card}");
    }
}

#[test]
fn the_layers_have_cards() {
    let (_d, _s, mut h, _p, _) = rig(1, vec![]);
    open_from_app_bar(&mut h);
    for l in [ExportLayers::Steps, ExportLayers::Objects] {
        let label = export_dialog::layers_label(l);
        let at = h
            .get_by_role_and_label(Role::RadioButton, label)
            .rect()
            .center();
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
        h.hover_at(at);
        for _ in 0..6 {
            h.run_plan();
        }
        assert!(
            h.query_by_label(&flatcraft::ui::groups::full(export_dialog::layers_hint(l)))
                .is_some()
        );
    }
}

// ---------------------------------------------------------------- menus

fn model(h: &mut AppHarness, workspace: Workspace) -> MenuModel {
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(h), &ctx);
    let a = app(h);
    MenuModel::build(&MenuInput {
        workspace,
        snap: (workspace != Workspace::Home).then_some(&snap),
        prepare: &a.ui.prepare,
        can_undo: false,
        can_redo: false,
        text_focused: false,
        send_ready: false,
        selected_ready: false,
        file_ready: false,
        recent: &[],
        modal: false,
    })
}

fn export_enabled(m: &MenuModel) -> bool {
    m.leaves()
        .into_iter()
        .find(|l| l.cmd == Cmd::Export)
        .expect("File > Export...")
        .enabled
}

#[test]
fn the_menu_bar_has_file_export() {
    let (_d, s, mut h, _p, ids) = rig(1, vec![]);
    let m = model(&mut h, Workspace::Layout);
    let leaf = m
        .leaves()
        .into_iter()
        .find(|l| l.cmd == Cmd::Export)
        .unwrap();
    assert_eq!(leaf.title, "Export...");
    assert!(leaf.enabled);
    assert_eq!(Cmd::parse(&Cmd::Export.id()), Some(Cmd::Export));
    let doc = doc_id(&s);
    assert_eq!(
        Cmd::Export.action(doc, &[]),
        Some(Action::ExportDialog { doc_id: doc })
    );
    assert!(export_enabled(&model(&mut h, Workspace::Prepare)));
    assert!(!export_enabled(&model(&mut h, Workspace::Home)));
    // Only hidden objects: nothing to export.
    exec(
        &s,
        "object.set_visible",
        json!({ "ids": [ids[0]], "visible": false }),
    );
    h.run_plan();
    assert!(!export_enabled(&model(&mut h, Workspace::Layout)));
    // A skipped object can still be exported with the box.
    exec(
        &s,
        "object.set_visible",
        json!({ "ids": [ids[0]], "visible": true }),
    );
    exec(
        &s,
        "object.set_cut",
        json!({ "ids": [ids[0]], "cut": false }),
    );
    h.run_plan();
    assert!(export_enabled(&model(&mut h, Workspace::Layout)));
}

#[test]
fn the_menu_bar_item_opens_the_dialog() {
    let (_d, s, mut h, _p, _) = rig(1, vec![]);
    let doc = doc_id(&s);
    let action = Cmd::Export.action(doc, &[]).unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![action]);
    h.run_plan();
    assert!(dialog_open(&h));
}

#[test]
fn the_app_bar_export_is_dimmed_without_objects_and_on_home() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.run_plan();
    h.get_by_label("File").click();
    h.run_plan();
    assert!(disabled(&h, flatcraft::ui::menu_model::EXPORT_TITLE));
    // From Home, the action says what to do instead of opening.
    app_mut(&mut h).ui.workspace = Workspace::Home;
    let doc = doc_id(&s);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::ExportDialog { doc_id: doc }]);
    assert!(app(&h).ui.export.is_none());
    assert_eq!(
        last_toast(&h).unwrap().text,
        export_dialog::NO_DOCUMENT.to_string()
    );
}

#[test]
fn export_selected_opens_on_the_selection() {
    let (_d, s, mut h, _p, ids) = rig(2, vec![]);
    exec(&s, "object.select", json!({ "ids": [ids[1]] }));
    h.run_plan();
    let doc = doc_id(&s);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::ExportDialog { doc_id: doc }]);
    h.run_plan();
    assert_eq!(
        app(&h).ui.export.as_ref().unwrap().scope,
        ExportScope::Selected
    );
    assert!(!disabled(&h, export_dialog::SELECTED));
}

// ---------------------------------------------------------------- cards

fn hover_button(h: &mut AppHarness, label: &str) {
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let at = h.get_by_role_and_label(Role::Button, label).rect().center();
    h.hover_at(at);
    for _ in 0..6 {
        h.run_plan();
    }
}

#[test]
fn a_dimmed_export_says_why_on_hover() {
    let (_d, s, mut h, _p, ids) = rig(1, vec![]);
    exec(
        &s,
        "object.set_cut",
        json!({ "ids": [ids[0]], "cut": false }),
    );
    h.run_plan();
    open_from_app_bar(&mut h);
    assert!(disabled(&h, export_dialog::EXPORT));
    // The warning line under the controls says it once; the card again.
    assert_eq!(h.query_all_by_label(export_dialog::ALL_SKIPPED).count(), 1);
    assert!(h.query_by_label(export_dialog::EXPORT_HINT).is_none());
    hover_button(&mut h, export_dialog::EXPORT);
    assert_eq!(h.query_all_by_label(export_dialog::ALL_SKIPPED).count(), 2);
    assert!(h.query_by_label(export_dialog::EXPORT_HINT).is_some());
}

#[test]
fn cancel_has_a_card() {
    let (_d, _s, mut h, _p, _) = rig(1, vec![]);
    open_from_app_bar(&mut h);
    hover_button(&mut h, "Cancel");
    assert!(h.query_by_label(export_dialog::CANCEL_HINT).is_some());
    assert!(dialog_open(&h));
}
