//! Import, drag-and-drop and the Trace dialog, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{
    AppHarness, FakePicker, app, harness, harness_with, import_square, session, to_layout,
    undo_len, wait_for_source_check,
};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft_core::document::{ObjectId, Source, TraceSettings};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

/// A black ring (outer radius 80 px, hole 40 px) on white, 200 x 200 px.
pub(crate) fn write_ring(path: &Path) {
    let mut px = tiny_skia::Pixmap::new(200, 200).unwrap();
    px.fill(tiny_skia::Color::WHITE);
    let mut paint = tiny_skia::Paint::default();
    for (r, colour) in [
        (80.0, tiny_skia::Color::BLACK),
        (40.0, tiny_skia::Color::WHITE),
    ] {
        paint.set_color(colour);
        let circle = tiny_skia::PathBuilder::from_circle(100.0, 100.0, r).unwrap();
        px.fill_path(
            &circle,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }
    px.save_png(path).unwrap();
}

/// Imports a ring PNG (selected afterwards) and returns its id.
fn import_ring(dir: &tempfile::TempDir, s: &SharedSession) -> u64 {
    let png = dir.path().join("ring.png");
    write_ring(&png);
    s.lock()
        .unwrap()
        .execute("object.import", json!({ "path": png }), Origin::User)
        .unwrap()["id"]
        .as_u64()
        .unwrap()
}

/// The object's placed paths as SVG path data, to compare geometry.
fn geometry(s: &SharedSession, id: u64) -> Vec<String> {
    s.lock()
        .unwrap()
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .placed_paths()
        .iter()
        .map(|p| p.path.to_svg())
        .collect()
}

fn stored_settings(s: &SharedSession, id: u64) -> TraceSettings {
    match &s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .source
    {
        Source::Raster { trace, .. } => trace.clone(),
        _ => panic!("not a raster"),
    }
}

/// Clicks Trace. The preview worker repaints the window when it is done,
/// so this steps a fixed number of frames instead of `run`.
fn click_trace(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Trace").click();
    h.run_steps(3); // run: fixed frames, the preview worker keeps repainting
    assert!(app(h).ui.trace.is_some(), "the Trace dialog did not open");
}

/// Clicks Trace and waits for the first preview.
fn open_trace(h: &mut AppHarness) {
    click_trace(h);
    step_until(h, "first preview", has_preview);
}

/// Steps the window until `done` holds, at most 10 s of real time.
fn step_until(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out: {what}"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    h.run_plan();
}

fn has_preview(h: &AppHarness) -> bool {
    app(h)
        .ui
        .trace
        .as_ref()
        .is_some_and(|d| d.preview.is_some() && !d.busy())
}

/// The card of Auto names the size the trace really leaves out on this
/// plotter.
#[test]
fn the_auto_card_names_the_size_of_this_plotter() {
    for (offset, want) in [
        ("0.25", "cuts cleanly, 1.5 mm here."),
        ("0.5", "cuts cleanly, 3 mm here."),
        ("0.0", "no shape is too small for it."),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let plotters = dir.path().join("profiles").join("plotters");
        std::fs::create_dir_all(&plotters).unwrap();
        std::fs::write(
            plotters.join("mine.toml"),
            format!("id = \"mine\"\nname = \"mine\"\ninherits = \"file-output-hpgl\"\nknife_compensation = \"None\"\nblade_offset_mm = {offset}\n"),
        )
        .unwrap();
        let s = session(&dir);
        s.lock()
            .unwrap()
            .execute("job.set_plotter", json!({ "id": "mine" }), Origin::User)
            .unwrap();
        import_ring(&dir, &s);
        let mut h = harness(&dir, s, false);
        h.ctx
            .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
        to_layout(&mut h);
        open_trace(&mut h);
        let at = h.get_by_label("Automatic minimum feature").rect().center();
        h.hover_at(at);
        for _ in 0..10 {
            h.run_plan();
        }
        assert!(h.query_by_label_contains(want).is_some(), "{offset}");
    }
}

#[test]
fn trace_dialog_apply_retraces() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_ring(&dir, &s);
    // A stored dpi must survive the dialog, which has no field for it.
    s.lock()
        .unwrap()
        .execute(
            "object.retrace",
            json!({ "id": id, "settings": { "dpi_override": 150.0 } }),
            Origin::User,
        )
        .unwrap();
    let before = geometry(&s, id);
    let undo = undo_len(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    h.get_by_label("Invert").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_plan();
    assert!(app(&h).ui.toasts.is_empty(), "{:?}", app(&h).ui.toasts);
    assert!(app(&h).ui.trace.is_none(), "Apply closes the dialog");
    assert_eq!(undo_len(&s), undo + 1);
    assert_ne!(geometry(&s, id), before);
    let t = stored_settings(&s, id);
    assert!(t.invert);
    assert_eq!(t.dpi_override, Some(150.0));
    assert_eq!(
        t.min_feature_mm, None,
        "Auto minimum feature stays automatic"
    );
}

#[test]
fn trace_dialog_cancel_keeps_geometry() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_ring(&dir, &s);
    let before = geometry(&s, id);
    let undo = undo_len(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    h.get_by_label("Invert").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_plan();
    assert!(app(&h).ui.trace.is_none());
    assert_eq!(undo_len(&s), undo);
    assert_eq!(geometry(&s, id), before);
    assert!(!stored_settings(&s, id).invert);
}

#[test]
fn trace_dialog_escape_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_ring(&dir, &s);
    let before = geometry(&s, id);
    let undo = undo_len(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    h.get_by_label("Invert").click();
    h.run_plan();
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.trace.is_none());
    assert_eq!(undo_len(&s), undo);
    assert_eq!(geometry(&s, id), before);
    // Escape closed the dialog and did not also clear the selection.
    assert!(s.lock().unwrap().doc().selection.contains(&ObjectId(id)));
}

#[test]
fn trace_dialog_starts_from_the_stored_settings() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_ring(&dir, &s);
    s.lock()
        .unwrap()
        .execute(
            "object.retrace",
            json!({ "id": id, "settings": { "threshold": 90, "smoothing": 2, "min_feature_mm": 0.5 } }),
            Origin::User,
        )
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    let d = app(&h).ui.trace.as_ref().unwrap();
    assert_eq!(d.settings.threshold, Some(90));
    assert_eq!(d.settings.smoothing, 2);
    assert_eq!(d.settings.min_feature_mm, Some(0.5));
}

#[test]
fn trace_preview_shows_threshold_and_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_ring(&dir, &s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    let d = app(&h).ui.trace.as_ref().unwrap();
    let p = d.preview.as_ref().unwrap();
    // The ring: an outline and a hole.
    assert_eq!(p.lines.len(), 2, "{:?}", p.lines.len());
    let status = d.status();
    assert!(status.contains("(Otsu)"), "{status}");
    assert!(status.contains(&p.threshold_used.to_string()), "{status}");
    assert!(
        status.contains("0 specks removed, 0 small shapes dropped"),
        "{status}"
    );
    h.get_by_label(&status);
}

#[test]
fn trace_preview_runs_off_the_lock() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_ring(&dir, &s);
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let started_tx = Mutex::new(started_tx);
    let release_rx = Mutex::new(release_rx);
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_tracer(move |bytes, settings, blade| {
            let _ = started_tx.lock().unwrap().send(());
            let _ = release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10));
            flatcraft_import::trace::trace(bytes, settings, blade)
        })
    });
    to_layout(&mut h);
    click_trace(&mut h);
    started_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the preview trace did not start");
    // The trace is running: the session is free and the window keeps drawing.
    assert!(s.try_lock().is_ok(), "the session is locked during a trace");
    h.run_plan();
    assert!(app(&h).ui.trace.as_ref().unwrap().busy());
    release_tx.send(()).unwrap();
    step_until(&mut h, "preview after release", has_preview);
}

#[test]
fn trace_preview_drops_stale_results() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_ring(&dir, &s);
    let (started_tx, started_rx) = mpsc::channel::<bool>();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let started_tx = Mutex::new(started_tx);
    let release_rx = Mutex::new(release_rx);
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_tracer(move |bytes, settings, blade| {
            let _ = started_tx.lock().unwrap().send(settings.invert);
            let _ = release_rx
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(10));
            flatcraft_import::trace::trace(bytes, settings, blade)
        })
    });
    to_layout(&mut h);
    click_trace(&mut h);
    assert_eq!(started_rx.recv_timeout(Duration::from_secs(10)), Ok(false));
    // A change while the first trace runs.
    h.get_by_label("Invert").click();
    h.run_plan();
    h.step(); // past the 200 ms debounce
    release_tx.send(()).unwrap();
    assert_eq!(started_rx.recv_timeout(Duration::from_secs(10)), Ok(true));
    // The first result is stale and is never shown.
    h.run_plan();
    assert!(app(&h).ui.trace.as_ref().unwrap().preview.is_none());
    release_tx.send(()).unwrap();
    step_until(&mut h, "fresh preview", has_preview);
    let d = app(&h).ui.trace.as_ref().unwrap();
    assert_eq!(d.preview.as_ref().unwrap().generation, d.generation());
}

#[test]
fn trace_dialog_closes_when_the_document_changes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_ring(&dir, &s);
    let undo = undo_len(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::Agent)
        .unwrap();
    wait_for_source_check(&mut h);
    assert!(app(&h).ui.trace.is_none());
    let first = s.lock().unwrap().docs[0].undo.undo_len();
    assert_eq!(first, undo);
}

#[test]
fn trace_needs_exactly_one_image() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "Trace").click();
    h.run_plan();
    assert!(app(&h).ui.trace.is_none(), "an SVG cannot be traced");
}

// ---------------------------------------------------------------- import and drop

#[test]
fn import_uses_the_file_picker() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let svg = dir.path().join("square.svg");
    std::fs::write(&svg, common::SQUARE_SVG).unwrap();
    let picker = FakePicker::answering([svg]);
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker.clone()));
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Button, "Import").click();
    h.run_plan();
    assert_eq!(s.lock().unwrap().doc().document.objects.len(), 1);
    let reqs = picker.requests.lock().unwrap();
    let names: Vec<&str> = reqs[0].filters.iter().map(|f| f.0.as_str()).collect();
    for name in ["SVG", "PNG", "JPEG", "WebP", "GIF"] {
        assert!(names.contains(&name), "{name} missing in {names:?}");
    }
    let svg = reqs[0].filters.iter().find(|f| f.0 == "SVG").unwrap();
    assert_eq!(svg.1, vec!["svg".to_string(), "svgz".to_string()]);
}

#[test]
fn the_import_filter_takes_pdf() {
    let filters = flatcraft::ui::import_dialog::import_request().filters;
    let pdf = filters.iter().find(|f| f.0 == "PDF").expect("a PDF filter");
    assert_eq!(pdf.1, vec!["pdf".to_string()]);
    let ai = filters.iter().find(|f| f.0 == "Illustrator").unwrap();
    assert_eq!(ai.1, ["ai"]);
    assert!(filters[0].1.contains(&"ai".to_string()), "{filters:?}");
    let dxf = filters.iter().find(|f| f.0 == "DXF").unwrap();
    assert_eq!(dxf.1, ["dxf"]);
    assert_eq!(filters[0].0, "SVG, PDF, DXF or image");
    assert!(filters[0].1.contains(&"dxf".to_string()), "{filters:?}");
    assert!(filters[0].1.contains(&"pdf".to_string()), "{filters:?}");
    assert!(flatcraft_engine::commands::sources::is_importable(
        Path::new("a.PDF")
    ));
    assert_eq!(
        flatcraft::ui::import_dialog::drop_kind(Path::new("/a/b.pdf")),
        flatcraft::ui::import_dialog::DropKind::Import
    );
}

#[derive(Debug)]
pub(crate) struct Dropped(pub(crate) PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

pub(crate) fn drop_files(h: &mut AppHarness, paths: &[PathBuf]) {
    for p in paths {
        h.input_mut()
            .dropped_files
            .push(Arc::new(Dropped(p.clone())));
    }
    // A dropped project opens and starts a source check.
    wait_for_source_check(h);
}

#[test]
fn dropped_svg_is_imported() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = dir.path().join("a.svg");
    let b = dir.path().join("b.png");
    std::fs::write(&a, common::SQUARE_SVG).unwrap();
    write_ring(&b);
    let mut h = harness(&dir, s.clone(), false);
    let undo = undo_len(&s);
    drop_files(&mut h, &[a, b]);
    assert_eq!(toast_texts(&h), ["2 files imported side by side"]);
    let names: Vec<String> = s
        .lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .map(|o| o.name.clone())
        .collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(undo_len(&s), undo + 2, "the import, then the arranging");
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
}

/// The files would go into the design behind the dialog.
#[test]
fn files_dropped_on_a_dialog_are_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = dir.path().join("a.svg");
    std::fs::write(&a, common::SQUARE_SVG).unwrap();
    let mut h = harness(&dir, s.clone(), false);
    let undo = undo_len(&s);
    common::app_mut(&mut h).ui.show_settings = true;
    h.run_plan();
    drop_files(&mut h, std::slice::from_ref(&a));
    let why = "Close the open window first, then drop the files again.";
    assert_eq!(toast_texts(&h), [why]);
    assert_eq!(undo_len(&s), undo);
    assert!(s.lock().unwrap().doc().document.objects.is_empty());
    common::app_mut(&mut h).ui.show_settings = false;
    h.run_plan();
    drop_files(&mut h, &[a]);
    assert_eq!(s.lock().unwrap().doc().document.objects.len(), 1);
}

#[test]
fn dropped_files_that_fail_are_listed_in_one_toast() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ok = dir.path().join("ok.svg");
    let bad = dir.path().join("bad.svg");
    let worse = dir.path().join("worse.svg");
    std::fs::write(&ok, common::SQUARE_SVG).unwrap();
    std::fs::write(&bad, "<svg").unwrap();
    std::fs::write(&worse, "not svg").unwrap();
    let mut h = harness(&dir, s.clone(), false);
    drop_files(&mut h, &[ok, bad, worse]);
    let toasts = &app(&h).ui.toasts;
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    assert!(
        toasts[0].text.contains("bad.svg") && toasts[0].text.contains("worse.svg"),
        "{}",
        toasts[0].text
    );
    assert_eq!(s.lock().unwrap().doc().document.objects.len(), 1);
}

fn toast_texts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

/// The names of the objects, in the order they were added.
fn names(s: &SharedSession) -> Vec<String> {
    let st = s.lock().unwrap();
    let objects = &st.doc().document.objects;
    objects.iter().map(|o| o.name.clone()).collect()
}

/// A window whose file dialog answers with `picker`, in Layout.
fn with_picker(dir: &tempfile::TempDir, s: &SharedSession, picker: &FakePicker) -> AppHarness {
    let picker = picker.clone();
    let mut h = harness_with(dir, s.clone(), |a| a.with_file_picker(picker));
    to_layout(&mut h);
    h
}

fn squares(dir: &tempfile::TempDir, files: &[&str]) -> Vec<PathBuf> {
    files
        .iter()
        .map(|f| {
            let path = dir.path().join(f);
            std::fs::write(&path, common::SQUARE_SVG).unwrap();
            path
        })
        .collect()
}

fn click_import(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Import").click();
    h.run_plan();
    common::wait_for_long(h);
}

/// Several chosen files come in as a drop of them does: the import and the
/// arranging are one undo step each, in
/// the order of their names, numbers counted as numbers.
#[test]
fn several_chosen_files_are_imported_in_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let files = squares(&dir, &["part10.svg", "part2.svg", "Lid.svg"]);
    let picker = FakePicker::choosing(files);
    let mut h = with_picker(&dir, &s, &picker);
    let undo = undo_len(&s);
    click_import(&mut h);
    assert_eq!(names(&s), ["Lid", "part2", "part10"]);
    assert_eq!(undo_len(&s), undo + 2, "the import, then the arranging");
    assert_eq!(toast_texts(&h), ["3 files imported side by side"]);
    assert_eq!(*picker.kinds.lock().unwrap(), ["pick_files"]);
}

#[test]
fn the_import_shortcut_takes_several_files() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let picker = FakePicker::choosing(squares(&dir, &["a.svg", "b.svg"]));
    let mut h = with_picker(&dir, &s, &picker);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::I);
    h.run_plan();
    common::wait_for_long(&mut h);
    assert_eq!(names(&s), ["a", "b"]);
}

/// One chosen picture is one import, traced, and Trace opens its dialog.
#[test]
fn one_chosen_picture_is_imported_and_traced_as_before() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let png = dir.path().join("ring.png");
    write_ring(&png);
    let picker = FakePicker::choosing([png]);
    let mut h = with_picker(&dir, &s, &picker);
    click_import(&mut h);
    assert_eq!(names(&s), ["ring"]);
    open_trace(&mut h);
}

#[test]
fn a_cancelled_import_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let picker = FakePicker::default();
    let mut h = with_picker(&dir, &s, &picker);
    let undo = undo_len(&s);
    click_import(&mut h);
    assert_eq!(picker.requests.lock().unwrap().len(), 1);
    assert!(names(&s).is_empty());
    assert_eq!(undo_len(&s), undo);
    assert!(app(&h).ui.toasts.is_empty(), "{:?}", app(&h).ui.toasts);
}

#[test]
fn a_bad_file_among_the_chosen_ones_is_named_in_one_toast() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut files = squares(&dir, &["a.svg", "c.svg"]);
    let bad = dir.path().join("b.svg");
    std::fs::write(&bad, "<svg").unwrap();
    files.push(bad);
    let picker = FakePicker::choosing(files);
    let mut h = with_picker(&dir, &s, &picker);
    click_import(&mut h);
    assert_eq!(names(&s), ["a", "c"]);
    let toasts = &app(&h).ui.toasts;
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    assert!(toasts[0].text.contains("b.svg"), "{}", toasts[0].text);
}

/// Reconnect finds one file again, so its dialog takes one.
#[test]
fn reconnect_still_asks_for_one_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_ring(&dir, &s);
    let doc_id = s.lock().unwrap().doc().id();
    let picker = FakePicker::default();
    let mut h = with_picker(&dir, &s, &picker);
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Reconnect { doc_id, id }]);
    assert_eq!(*picker.kinds.lock().unwrap(), ["pick_file"]);
    assert_eq!(picker.requests.lock().unwrap()[0].title, "Reconnect file");
}

/// A picker during which an agent brings another tab to the front.
struct OtherTab(SharedSession, Vec<PathBuf>);

impl flatcraft::ui::files::FilePicker for OtherTab {
    fn pick_file(&mut self, _: &flatcraft::ui::files::FileRequest) -> Option<PathBuf> {
        None
    }
    fn pick_files(&mut self, _: &flatcraft::ui::files::FileRequest) -> Vec<PathBuf> {
        let mut s = self.0.lock().unwrap();
        s.execute("document.new", json!({}), Origin::User).unwrap();
        self.1.clone()
    }
    fn save_file(&mut self, _: &flatcraft::ui::files::FileRequest) -> Option<PathBuf> {
        None
    }
    fn pick_folder(&mut self, _: &flatcraft::ui::files::FileRequest) -> Option<PathBuf> {
        None
    }
}

/// The files go to the design whose Import was clicked or nowhere, never
/// into another tab.
#[test]
fn chosen_files_never_land_in_another_tab() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let files = squares(&dir, &["a.svg", "b.svg"]);
    let picker = OtherTab(s.clone(), files);
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker));
    to_layout(&mut h);
    click_import(&mut h);
    assert!(names(&s).is_empty(), "{:?}", names(&s));
    assert_eq!(app(&h).ui.toasts.len(), 1, "{:?}", app(&h).ui.toasts);
}

#[test]
fn dropped_project_opens() {
    let dir = tempfile::tempdir().unwrap();
    let other = tempfile::tempdir().unwrap();
    let project = dir.path().join("saved.flatcraft");
    {
        let s2 = session(&other);
        import_square(&s2);
        s2.lock()
            .unwrap()
            .execute("project.save", json!({ "path": project }), Origin::User)
            .unwrap();
    }
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    drop_files(&mut h, std::slice::from_ref(&project));
    assert!(app(&h).ui.toasts.is_empty(), "{:?}", app(&h).ui.toasts);
    let st = s.lock().unwrap();
    assert_eq!(st.doc().path.as_deref(), Some(project.as_path()));
    assert_eq!(st.doc().document.objects.len(), 1);
    drop(st);
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
}

#[test]
fn dropped_unsupported_file_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let txt = dir.path().join("notes.txt");
    let svg = dir.path().join("ok.svg");
    std::fs::write(&txt, "hello").unwrap();
    std::fs::write(&svg, common::SQUARE_SVG).unwrap();
    let mut h = harness(&dir, s.clone(), false);
    drop_files(&mut h, &[txt, svg]);
    let toasts = &app(&h).ui.toasts;
    assert_eq!(toasts.len(), 1, "{toasts:?}");
    assert!(toasts[0].text.contains("notes.txt"), "{}", toasts[0].text);
    assert!(!toasts[0].text.contains('\u{2014}'));
    assert_eq!(s.lock().unwrap().doc().document.objects.len(), 1);
}

#[test]
fn trace_dialog_is_accessible() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_ring(&dir, &s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    h.check_accessibility();
}

/// The ring with `n` black 2 x 2 px dots along the top edge.
fn write_ring_with_specks(path: &Path, n: u32) {
    write_ring(path);
    let mut px = tiny_skia::Pixmap::load_png(path).unwrap();
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(tiny_skia::Color::BLACK);
    for i in 0..n {
        let r = tiny_skia::Rect::from_xywh(10.0 + i as f32 * 30.0, 4.0, 2.0, 2.0).unwrap();
        px.fill_rect(r, &paint, tiny_skia::Transform::identity(), None);
    }
    px.save_png(path).unwrap();
}

#[test]
fn trace_status_counts_removed_specks() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let png = dir.path().join("specks.png");
    write_ring_with_specks(&png, 3);
    s.lock()
        .unwrap()
        .execute("object.import", json!({ "path": png }), Origin::User)
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    let status = app(&h).ui.trace.as_ref().unwrap().status();
    assert!(status.contains(", 3 specks removed,"), "{status}");
}

#[test]
fn unchecking_auto_starts_from_the_otsu_threshold() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_ring(&dir, &s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    let used = {
        let d = app(&h).ui.trace.as_ref().unwrap();
        assert_eq!(d.settings.threshold, None);
        d.preview.as_ref().unwrap().threshold_used
    };
    assert_eq!(app(&h).ui.trace.as_ref().unwrap().manual_threshold, used);
    h.get_by_label("Automatic threshold").click();
    h.run_plan();
    assert_eq!(
        app(&h).ui.trace.as_ref().unwrap().settings.threshold,
        Some(used)
    );
}

#[test]
fn trace_status_says_when_a_newer_preview_is_coming() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_ring(&dir, &s);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let release_rx = Mutex::new(release_rx);
    let calls = Arc::new(Mutex::new(0usize));
    let counter = calls.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_tracer(move |bytes, settings, blade| {
            let n = {
                let mut c = counter.lock().unwrap();
                *c += 1;
                *c
            };
            if n > 1 {
                let _ = release_rx
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(10));
            }
            flatcraft_import::trace::trace(bytes, settings, blade)
        })
    });
    to_layout(&mut h);
    open_trace(&mut h);
    h.get_by_label("Invert").click();
    h.run_plan();
    h.step(); // past the 200 ms debounce
    let status = app(&h).ui.trace.as_ref().unwrap().status();
    assert!(status.ends_with(" (updating...)"), "{status}");
    release_tx.send(()).unwrap();
    step_until(&mut h, "second preview", has_preview);
    let status = app(&h).ui.trace.as_ref().unwrap().status();
    assert!(!status.contains("updating"), "{status}");
}

#[test]
fn trace_dialog_closes_when_the_image_changes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_ring(&dir, &s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    // An agent retraces the image while the dialog is open.
    s.lock()
        .unwrap()
        .execute(
            "object.retrace",
            json!({ "id": id, "settings": { "smoothing": 1 } }),
            Origin::Agent,
        )
        .unwrap();
    let undo = undo_len(&s);
    h.run_plan();
    assert!(app(&h).ui.trace.is_none());
    let toasts: Vec<&str> = app(&h).ui.toasts.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(toasts, ["The image changed, open Trace again."]);
    assert_eq!(undo_len(&s), undo);
}

#[test]
fn trace_dialog_says_it_retraces_every_linked_copy() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_ring(&dir, &s);
    let copy = s
        .lock()
        .unwrap()
        .execute(
            "object.copies",
            json!({ "id": id, "count": 1, "linked": true }),
            Origin::User,
        )
        .unwrap()["ids"][0]
        .as_u64()
        .unwrap();
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": [id] }), Origin::User)
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    h.get_by_label("Retraces all 2 linked copies");
    h.get_by_label("Invert").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_plan();
    assert!(stored_settings(&s, id).invert);
    assert!(stored_settings(&s, copy).invert, "the linked copy follows");
}

#[test]
fn a_slider_value_field_follows_the_click_rules() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_ring(&dir, &s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    common::check_click_rules(&mut h, "Smoothing value");
    assert!(
        app(&h).ui.trace.is_some(),
        "Esc in the field keeps the dialog"
    );
}

/// Types `text` into the Smoothing value field and clicks Apply without
/// leaving the field first.
fn apply_with_smoothing(h: &mut AppHarness, text: &str) {
    use egui::Modifiers;
    h.get_by_label("Smoothing value").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.event(egui::Event::Text(text.into()));
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Apply").click();
    for _ in 0..4 {
        h.run_plan();
    }
}

#[test]
fn apply_counts_a_typed_value_first() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_ring(&dir, &s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    apply_with_smoothing(&mut h, "2*2");
    assert!(app(&h).ui.trace.is_none(), "Apply closes the dialog");
    assert_eq!(stored_settings(&s, id).smoothing, 4);
}

#[test]
fn apply_with_a_text_it_cannot_read_keeps_the_old_value_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_ring(&dir, &s);
    let before = stored_settings(&s, id).smoothing;
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    apply_with_smoothing(&mut h, "2*");
    assert!(app(&h).ui.trace.is_none());
    assert_eq!(stored_settings(&s, id).smoothing, before);
    let toasts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(
        toasts.contains(
            &"Can't read '2*': something is missing after *. Nothing changed.".to_string()
        ),
        "{toasts:?}"
    );
}

/// A PDF object is named "PDF" in Objects (with the SVG file icon), and
/// Reconnect on it asks for a PDF or an Illustrator file, not an SVG.
#[test]
fn a_pdf_object_is_named_pdf_and_reconnects_to_a_pdf() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let pdf = dir.path().join("square.pdf");
    std::fs::write(
        &pdf,
        include_bytes!("../../../flatcraft-import/tests/fixtures/square_20mm.pdf"),
    )
    .unwrap();
    let id = s
        .lock()
        .unwrap()
        .execute("object.import", json!({ "path": pdf }), Origin::User)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let picker = FakePicker::default();
    let mut h = harness_with(&dir, s.clone(), |a| a.with_file_picker(picker.clone()));
    to_layout(&mut h);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(common::app_mut(&mut h), &ctx);
    let o = snap.objects.iter().find(|o| o.id == id).unwrap();
    assert_eq!(
        flatcraft::ui::objects::kind_of(o),
        (flatcraft::ui::icons::Icon::SvgFile, "PDF")
    );
    assert_eq!(
        h.query_all_by_role(Role::Image)
            .filter(|n| n.accesskit_node().label().as_deref() == Some("PDF"))
            .count(),
        1,
        "the Objects row shows the PDF kind"
    );
    let doc_id = s.lock().unwrap().doc().id();
    common::app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Reconnect { doc_id, id }]);
    h.run_plan();
    let reqs = picker.requests.lock().unwrap();
    assert_eq!(reqs.len(), 1);
    let names: Vec<&str> = reqs[0].filters.iter().map(|f| f.0.as_str()).collect();
    assert_eq!(names, ["PDF or Illustrator", "PDF", "Illustrator"]);
    assert_eq!(reqs[0].filters[0].1, ["pdf", "ai"]);
}

/// The Trace dialog is a window beside the document, not a dialog over
/// it: the notices keep their buttons while it is open.
#[test]
fn the_notices_stay_usable_beside_the_trace_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_ring(&dir, &s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_trace(&mut h);
    use flatcraft::ui::toasts::{PICK_FOLDER, ToastAction};
    common::app_mut(&mut h).toast(
        flatcraft::ui::Toast::info("A job waits.")
            .with_action(ToastAction::PickFolder(flatcraft_engine::jobs::JobId(99))),
    );
    h.run_steps(3); // run: fixed frames, the Trace preview worker keeps repainting
    assert!(app(&h).ui.trace.is_some());
    let button = |h: &AppHarness| {
        h.get_by_role_and_label(Role::Button, PICK_FOLDER)
            .accesskit_node()
            .is_disabled()
    };
    assert!(!button(&h), "the notice's button works");
    // The control: behind a dialog the same button takes nothing.
    common::app_mut(&mut h).ui.about.open = true;
    h.run_steps(3); // run: fixed frames, the Trace preview worker keeps repainting
    assert!(button(&h), "behind About");
}
