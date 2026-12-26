//! The window keeps drawing while an agent's long command computes: the
//! command holds the session lock only for its snapshot and its store
//! (`flatcraft_engine::unlocked`), and a result built on a document the
//! window changed meanwhile is not stored.

use crate::common;

use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use flatcraft_engine::session::{Origin, UnlockedHook};
use flatcraft_engine::unlocked;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

use common::WORKER_TIMEOUT;

/// A black square on white, 300 x 300 px.
fn write_square(path: &Path) {
    let mut px = tiny_skia::Pixmap::new(300, 300).unwrap();
    px.fill(tiny_skia::Color::WHITE);
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(tiny_skia::Color::BLACK);
    px.fill_rect(
        tiny_skia::Rect::from_xywh(50.0, 50.0, 200.0, 200.0).unwrap(),
        &paint,
        tiny_skia::Transform::identity(),
        None,
    );
    px.save_png(path).unwrap();
}

/// Holds every unlocked command in its compute step until the test lets
/// it go: `entered` gets the command id, `release` lets it go on.
struct Gate {
    entered: Receiver<String>,
    release: Sender<()>,
}

fn gate(s: &SharedSession) -> Gate {
    let (entered_tx, entered) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |id: &str| {
        entered_tx.lock().unwrap().send(id.to_string()).unwrap();
        // Never hangs the test: after the timeout the command goes on.
        let _ = release_rx.lock().unwrap().recv_timeout(WORKER_TIMEOUT);
    })));
    Gate { entered, release }
}

/// Starts the agent's command on its own thread, as the MCP server does.
fn agent(
    s: &SharedSession,
    id: &'static str,
    params: Value,
) -> std::thread::JoinHandle<Result<Value, flatcraft_engine::CommandError>> {
    let s = s.clone();
    std::thread::spawn(move || unlocked::execute(&s, id, params, Origin::Agent))
}

#[test]
fn the_window_draws_while_an_agent_imports_traces_and_previews() {
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    let png = dir.path().join("square.png");
    write_square(&png);
    let g = gate(&s);
    for (id, params) in [
        ("object.import", json!({ "path": png })),
        (
            "object.retrace",
            json!({ "id": 1, "settings": { "threshold": 90 } }),
        ),
        (
            "document.preview",
            json!({ "kind": "canvas", "max_px": 256 }),
        ),
    ] {
        let run = agent(&s, id, params);
        assert_eq!(
            g.entered.recv_timeout(WORKER_TIMEOUT).unwrap(),
            id,
            "the agent's command reached its compute step"
        );
        // The window draws frames, each takes the session lock, while
        // the agent still computes.
        for _ in 0..3 {
            h.step();
        }
        assert!(s.try_lock().is_ok(), "{id}: the session lock is free");
        assert!(!run.is_finished(), "{id}: the frames ran while it computed");
        g.release.send(()).unwrap();
        let r = run.join().unwrap();
        assert!(r.is_ok(), "{id}: {r:?}");
        common::settle(&mut h);
    }
    let st = s.lock().unwrap();
    assert_eq!(st.doc().document.objects.len(), 1);
    assert_eq!(st.doc().undo.undo_len(), 2, "one undo step per command");
}

#[test]
fn an_import_lands_once_while_the_person_moves_another_object_every_frame() {
    use flatcraft::ui::Action;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let png = dir.path().join("square.png");
    write_square(&png);
    let picker = common::FakePicker::answering([png.clone(), png]);
    let mut h = common::harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    let mine = s
        .lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect x="10" y="10" width="20" height="20"/></svg>"#, "name": "mine" }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    common::app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Layout;
    common::settle(&mut h);
    let g = gate(&s);
    let ctx = h.ctx.clone();
    for (who, start) in ["window", "agent"].into_iter().zip([0usize, 1]) {
        let doc_id = s.lock().unwrap().doc().id();
        let before = s.lock().unwrap().doc().undo.undo_len();
        let run = (who == "agent").then(|| {
            agent(
                &s,
                "object.import",
                json!({ "path": dir.path().join("square.png") }),
            )
        });
        if who == "window" {
            common::app_mut(&mut h).apply(&ctx, vec![Action::Import { doc_id }]);
        }
        assert_eq!(
            g.entered.recv_timeout(WORKER_TIMEOUT).unwrap(),
            "object.import"
        );
        // The person nudges their object in every frame while it traces.
        for _ in 0..4 {
            s.lock()
                .unwrap()
                .execute(
                    "object.move",
                    json!({ "ids": [mine], "dx_mm": 1.0 }),
                    Origin::User,
                )
                .unwrap();
            h.step();
        }
        g.release.send(()).unwrap();
        if let Some(run) = run {
            assert!(run.join().unwrap().is_ok(), "{who}");
        }
        common::settle(&mut h);
        // Traced once and applied to the document as it is now.
        assert!(g.entered.try_recv().is_err(), "{who}: no second try");
        let st = s.lock().unwrap();
        let doc = &st.doc().document;
        assert_eq!(doc.objects.len(), 2 + start, "{who}: the import landed");
        let moved = doc.get(flatcraft_core::document::ObjectId(mine)).unwrap();
        let x = 20.0 + 4.0 * (start as f64 + 1.0);
        assert!(
            (moved.transform.center_mm.x - x).abs() < 1e-4,
            "{who}: the moves are kept"
        );
        assert_eq!(
            st.doc().undo.undo_len(),
            before + 5,
            "{who}: 4 moves and one import step"
        );
    }
}

/// Holds every Cut plan the window builds until the test lets it go, and
/// counts them.
struct PlanGate {
    entered: Receiver<()>,
    release: Sender<()>,
}

fn plan_gate(app: &mut flatcraft::ui::FlatCraftApp) -> PlanGate {
    let (entered_tx, entered) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let entered_tx = Mutex::new(entered_tx);
    let release_rx = Mutex::new(release_rx);
    app.ui.cut.set_builder(move |input| {
        entered_tx.lock().unwrap().send(()).unwrap();
        let _ = release_rx.lock().unwrap().recv_timeout(WORKER_TIMEOUT);
        flatcraft_engine::job::build_classified(input)
    });
    PlanGate { entered, release }
}

/// The texts painted last frame.
fn texts(h: &common::AppHarness) -> Vec<String> {
    common::painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_cut_plan_builds_on_a_worker_and_a_stale_plan_is_never_shown() {
    use flatcraft::ui::cut::PLANNING;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let id = common::import_square(&s);
    let mut h = common::harness(&dir, s.clone(), false);
    common::app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    common::settle(&mut h);
    let gate = plan_gate(common::app_mut(&mut h));
    let built = common::app(&h).ui.cut.plans_built();
    // A change gives a new input A.
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [id], "dx_mm": 3.0 }),
            Origin::User,
        )
        .unwrap();
    h.step();
    gate.entered.recv_timeout(WORKER_TIMEOUT).unwrap();
    // The plan of A builds; the window keeps drawing frames meanwhile.
    for _ in 0..3 {
        h.step();
    }
    let cut = &common::app(&h).ui.cut;
    assert!(cut.planning() && cut.plan.is_none(), "{:?}", cut.plan);
    assert!(
        cut.previous.is_some(),
        "the plan before is kept to draw faded"
    );
    assert!(texts(&h).iter().any(|t| t == PLANNING), "the note shows");
    // The person moves the square while A builds: A is stale now.
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [id], "dx_mm": 7.0 }),
            Origin::User,
        )
        .unwrap();
    h.step();
    gate.release.send(()).unwrap();
    // B starts in the frame that takes A; A is dropped, never shown.
    let start = std::time::Instant::now();
    while gate.entered.try_recv().is_err() {
        assert!(start.elapsed() < WORKER_TIMEOUT, "B did not start");
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    for _ in 0..3 {
        h.step();
    }
    let cut = &common::app(&h).ui.cut;
    assert_eq!(cut.plans_built(), built + 1, "A was built");
    assert!(cut.plan.is_none(), "A is not shown");
    assert!(cut.planning());
    gate.release.send(()).unwrap();
    common::settle(&mut h);
    let cut = &common::app(&h).ui.cut;
    assert_eq!(cut.plans_built(), built + 2);
    let shown = cut.job().expect("the plan of B");
    let now = flatcraft_engine::job::build(&s.lock().unwrap()).unwrap();
    assert_eq!(
        shown.job.bytes, now.job.bytes,
        "the plan of the moved square"
    );
    assert!(!texts(&h).iter().any(|t| t == PLANNING), "the note is gone");
}

#[test]
fn the_window_draws_while_its_own_import_runs() {
    use flatcraft::ui::{Action, long, tools};
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let png = dir.path().join("square.png");
    write_square(&png);
    let picker = common::FakePicker::answering([png]);
    let mut h = common::harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
    common::app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Layout;
    common::settle(&mut h);
    let g = gate(&s);
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(&ctx, vec![Action::Import { doc_id }]);
    assert_eq!(
        g.entered.recv_timeout(WORKER_TIMEOUT).unwrap(),
        "object.import"
    );
    // The import traces on its worker; the window draws and the lock is
    // free.
    for _ in 0..3 {
        h.step();
    }
    assert!(s.try_lock().is_ok(), "the session lock is free");
    assert!(common::app(&h).long.busy());
    assert!(
        texts(&h).iter().any(|t| t == "Importing..."),
        "the busy note"
    );
    // An Open asked for now (Cmd+O, the menu) waits its turn, and the note
    // says so.
    let project = dir.path().join("p.flatcraft");
    s.lock()
        .unwrap()
        .execute("project.save", json!({ "path": project }), Origin::User)
        .unwrap();
    common::app_mut(&mut h).apply(&ctx, vec![Action::Open(project)]);
    h.step();
    assert!(
        texts(&h).iter().any(|t| t == "Importing... (opening next)"),
        "{:?}",
        texts(&h)
    );
    let snap = flatcraft::ui::prepare::snapshot(common::app_mut(&mut h), &ctx);
    assert_eq!(
        tools::by_id("import").unwrap().blocked(&snap),
        Some(long::BUSY_CARD),
        "Import is dimmed and says why"
    );
    assert_eq!(s.lock().unwrap().doc().document.objects.len(), 0);
    // One release for the import, one for the open after it.
    g.release.send(()).unwrap();
    g.release.send(()).unwrap();
    common::settle(&mut h);
    assert!(!common::app(&h).long.busy());
    let st = s.lock().unwrap();
    // The import landed in the first document, and the project opened
    // next to it after it.
    assert_eq!(st.docs.len(), 2);
    assert_eq!(st.docs[0].document.objects.len(), 1);
    assert_eq!(st.docs[0].undo.undo_len(), 1, "one undo step");
    drop(st);
    assert!(!texts(&h).iter().any(|t| t.starts_with("Importing...")));
}

/// A window import of `png` held by the gate in the document active now:
/// returns that document's id once the import is in its compute step.
fn held_import(h: &mut common::AppHarness, s: &SharedSession, g: &Gate) -> u64 {
    use flatcraft::ui::Action;
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    common::app_mut(h).apply(&ctx, vec![Action::Import { doc_id }]);
    assert_eq!(
        g.entered.recv_timeout(WORKER_TIMEOUT).unwrap(),
        "object.import"
    );
    doc_id
}

/// A harness whose file picker answers `square.png` (written to `dir`)
/// `n` times.
fn import_harness(dir: &tempfile::TempDir, s: &SharedSession, n: usize) -> common::AppHarness {
    let png = dir.path().join("square.png");
    write_square(&png);
    let picker = common::FakePicker::answering(std::iter::repeat_n(png, n));
    let mut h = common::harness_with(dir, s.clone(), move |a| a.with_file_picker(picker));
    common::app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Layout;
    common::settle(&mut h);
    h
}

#[test]
fn a_tab_switch_never_drops_the_windows_import() {
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = import_harness(&dir, &s, 1);
    let g = gate(&s);
    let a = held_import(&mut h, &s, &g);
    // The person opens a new tab while the import traces.
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    for _ in 0..3 {
        h.step();
    }
    let b = s.lock().unwrap().doc().id();
    assert_ne!(a, b);
    g.release.send(()).unwrap();
    common::settle(&mut h);
    let st = s.lock().unwrap();
    assert_eq!(st.doc().id(), b, "the new tab stays active");
    let ia = st.doc_index(a).unwrap();
    assert_eq!(st.docs[ia].document.objects.len(), 1, "it landed in a");
    assert_eq!(st.docs[ia].undo.undo_len(), 1, "one undo step there");
    assert!(st.doc().document.objects.is_empty(), "b is untouched");
}

#[test]
fn closing_the_document_drops_the_import_with_a_plain_toast() {
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    let mut h = import_harness(&dir, &s, 1);
    let g = gate(&s);
    let b = held_import(&mut h, &s, &g);
    s.lock()
        .unwrap()
        .execute("document.close", json!({ "doc_id": b }), Origin::User)
        .unwrap();
    h.step();
    g.release.send(()).unwrap();
    common::settle(&mut h);
    let texts: Vec<String> = common::app(&h)
        .ui
        .toasts
        .iter()
        .map(|t| t.text.clone())
        .collect();
    assert!(
        texts
            .iter()
            .any(|t| t == "The import was not added: its document was closed."),
        "{texts:?}"
    );
    let st = s.lock().unwrap();
    assert_eq!(st.docs.len(), 1);
    assert!(st.doc().document.objects.is_empty());
}

#[test]
fn quitting_while_an_import_runs_asks_and_then_waits_for_it() {
    use egui_kittest::kittest::Queryable as _;
    use flatcraft::ui::{Action, Unsaved};
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = import_harness(&dir, &s, 1);
    let g = gate(&s);
    held_import(&mut h, &s, &g);
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(&ctx, vec![Action::Quit]);
    h.step();
    assert_eq!(
        common::app(&h).ui.unsaved,
        Some(Unsaved::Busy {
            answered: Vec::new()
        })
    );
    h.step();
    assert!(
        h.query_by_label_contains("Quit while FlatCraft is still working?")
            .is_some(),
        "the dialog asks"
    );
    assert!(!common::app(&h).ui.closing);
    g.release.send(()).unwrap();
    // Once the import is done the quit goes on: the document has the
    // import now, so it asks about the unsaved change first.
    let start = std::time::Instant::now();
    while common::app(&h).long.busy()
        || matches!(common::app(&h).ui.unsaved, Some(Unsaved::Busy { .. }))
    {
        assert!(start.elapsed() < WORKER_TIMEOUT);
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert!(matches!(
        common::app(&h).ui.unsaved,
        Some(Unsaved::Quit { .. })
    ));
}

#[test]
fn a_dropped_import_that_lands_in_another_tab_leaves_the_active_one_alone() {
    use flatcraft::ui::Action;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = import_harness(&dir, &s, 0);
    let png = dir.path().join("square.png");
    let g = gate(&s);
    let a = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(&ctx, vec![Action::Dropped(vec![png])]);
    assert_eq!(
        g.entered.recv_timeout(WORKER_TIMEOUT).unwrap(),
        "object.import"
    );
    // The person opens tab B and draws on it while A's import traces.
    let b = s
        .lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    let b = b["doc_id"]
        .as_u64()
        .unwrap_or_else(|| s.lock().unwrap().doc().id());
    let mine = s
        .lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect x="10" y="10" width="20" height="20"/></svg>"#, "name": "mine" }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": [] }), Origin::User)
        .unwrap();
    h.step();
    let undo_b = s.lock().unwrap().doc().undo.undo_len();
    let selection_b = s.lock().unwrap().doc().selection.clone();
    g.release.send(()).unwrap();
    common::settle(&mut h);
    let app = common::app(&h);
    // No card of A's objects on B, and B's state is untouched.
    assert!(
        app.ui.prepare.report.as_ref().is_none_or(|c| c.doc_id != b),
        "{:?}",
        app.ui.prepare.report.as_ref().map(|c| c.doc_id)
    );
    let toasts: Vec<String> = app.ui.toasts.iter().map(|t| t.text.clone()).collect();
    let name = app.doc_name(a);
    assert!(
        toasts.contains(&format!("Imported into {name}.")),
        "{toasts:?}"
    );
    let st = s.lock().unwrap();
    assert_eq!(st.doc().id(), b);
    assert_eq!(st.doc().document.objects.len(), 1, "only b's own object");
    assert!(
        st.doc()
            .document
            .get(flatcraft_core::document::ObjectId(mine))
            .is_some()
    );
    assert_eq!(st.doc().undo.undo_len(), undo_b);
    assert_eq!(st.doc().selection, selection_b);
    let ia = st.doc_index(a).unwrap();
    assert_eq!(st.docs[ia].document.objects.len(), 1, "A got the import");
    assert_eq!(st.docs[ia].undo.undo_len(), 1);
}

#[test]
fn quitting_with_unsaved_changes_still_asks_about_the_running_import() {
    use flatcraft::ui::{Action, Unsaved, UnsavedChoice};
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    s.lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect x="10" y="10" width="20" height="20"/></svg>"#, "name": "mine" }),
            Origin::User,
        )
        .unwrap();
    let mut h = import_harness(&dir, &s, 1);
    let g = gate(&s);
    let a = held_import(&mut h, &s, &g);
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(&ctx, vec![Action::Quit]);
    let asked = common::app(&h).ui.unsaved.clone().expect("asks");
    assert!(
        matches!(asked, Unsaved::Quit { asking, .. } if asking == a),
        "{asked:?}"
    );
    // Don't Save: the import still runs, so it asks about that next
    // instead of quitting.
    common::app_mut(&mut h).apply(&ctx, vec![Action::Unsaved(asked, UnsavedChoice::Discard)]);
    h.step();
    assert!(
        matches!(common::app(&h).ui.unsaved, Some(Unsaved::Busy { .. })),
        "{:?}",
        common::app(&h).ui.unsaved
    );
    assert!(!common::app(&h).ui.closing);
    g.release.send(()).unwrap();
    let start = std::time::Instant::now();
    while common::app(&h).long.busy()
        || matches!(common::app(&h).ui.unsaved, Some(Unsaved::Busy { .. }))
    {
        assert!(start.elapsed() < WORKER_TIMEOUT);
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // The import changed the document after its answer: it asks again.
    assert!(
        matches!(common::app(&h).ui.unsaved, Some(Unsaved::Quit { asking, .. }) if asking == a),
        "{:?}",
        common::app(&h).ui.unsaved
    );
    assert!(!common::app(&h).ui.closing);
}

#[test]
fn a_drop_that_lands_in_another_tab_says_what_failed_and_keeps_its_report() {
    use flatcraft::ui::Action;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = import_harness(&dir, &s, 0);
    let png = dir.path().join("square.png");
    let svg = dir.path().join("shape.svg");
    std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect x="10" y="10" width="20" height="20"/><path d="M 35 35 L 45 45" fill="none" stroke="black" stroke-width="0.5"/></svg>"#).unwrap();
    // The open line above gives the report something to say.
    let broken = dir.path().join("broken.svg");
    std::fs::write(&broken, "not an svg").unwrap();
    let g = gate(&s);
    let a = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(&ctx, vec![Action::Dropped(vec![png, svg, broken])]);
    assert_eq!(
        g.entered.recv_timeout(WORKER_TIMEOUT).unwrap(),
        "object.import"
    );
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    h.step();
    g.release.send(()).unwrap();
    common::settle(&mut h);
    let name = common::app(&h).doc_name(a);
    let toasts: Vec<String> = common::app(&h)
        .ui
        .toasts
        .iter()
        .map(|t| t.text.clone())
        .collect();
    assert!(
        toasts.iter().any(|t| t.starts_with(&format!(
            "Imported 2 files into {name}. 1 file could not be imported: broken.svg."
        ))),
        "{toasts:?}"
    );
    assert!(common::app(&h).ui.prepare.report.is_none(), "no card on b");
    // The same notice takes back a's arranging.
    assert!(
        common::app(&h).ui.toasts.iter().any(|t| matches!(
            t.action,
            Some(flatcraft::ui::toasts::ToastAction::OwnPlaces { doc_id, .. }) if doc_id == a
        )),
        "{toasts:?}"
    );
    // Opening a's tab shows its report.
    s.lock()
        .unwrap()
        .execute("document.switch", json!({ "doc_id": a }), Origin::User)
        .unwrap();
    common::settle(&mut h);
    let card = common::app(&h)
        .ui
        .prepare
        .report
        .as_ref()
        .expect("a's report");
    assert_eq!(card.doc_id, a);
    assert!(common::app(&h).ui.prepare.waiting_reports.is_empty());
}

/// "Send to Simulator" waits behind an import; meanwhile the plotter
/// changes to a real one. The queued send only ever simulates: it is
/// refused and nothing is written, logged or cut.
#[test]
fn a_queued_simulator_send_never_becomes_a_real_send() {
    use flatcraft::ui::Action;
    for real in ["file-output-gpgl-cameo2", "silhouette-cameo-2"] {
        let dir = tempfile::tempdir().unwrap();
        let s = common::session(&dir);
        let png = dir.path().join("square.png");
        write_square(&png);
        let picker = common::FakePicker::answering([png]);
        let mut h = common::harness_with(&dir, s.clone(), move |a| a.with_file_picker(picker));
        common::import_square(&s);
        s.lock()
            .unwrap()
            .execute(
                "job.set_plotter",
                json!({ "id": "simulator:silhouette-cameo-2" }),
                Origin::User,
            )
            .unwrap();
        common::settle(&mut h);
        let doc_id = s.lock().unwrap().doc().id();
        let g = gate(&s);
        let ctx = h.ctx.clone();
        common::app_mut(&mut h).apply(&ctx, vec![Action::Import { doc_id }]);
        assert_eq!(
            g.entered.recv_timeout(WORKER_TIMEOUT).unwrap(),
            "object.import"
        );
        // The send queues behind the import.
        common::app_mut(&mut h).apply(
            &ctx,
            vec![Action::Send {
                doc_id,
                plotter_id: "simulator:silhouette-cameo-2".into(),
            }],
        );
        // An agent picks a real plotter meanwhile.
        s.lock()
            .unwrap()
            .execute("job.set_plotter", json!({ "id": real }), Origin::Agent)
            .unwrap();
        g.release.send(()).unwrap();
        g.release.send(()).unwrap();
        common::settle(&mut h);
        let texts: Vec<String> = common::app(&h)
            .ui
            .toasts
            .iter()
            .map(|t| t.text.clone())
            .collect();
        assert!(
            texts.iter().any(|t| t == unlocked::PLOTTER_CHANGED),
            "{real}: {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t.starts_with("Sent")),
            "{real}: {texts:?}"
        );
        let out = dir.path().join("output");
        let written: Vec<_> = std::fs::read_dir(&out)
            .map(|r| r.flatten().collect())
            .unwrap_or_default();
        assert!(written.is_empty(), "{real}: {written:?}");
        let st = s.lock().unwrap();
        assert!(st.cut_log().entries.is_empty(), "{real}");
        assert!(st.doc().last_sent().is_none(), "{real}");
    }
}

/// A send to the simulator that finishes while another tab is active
/// says so with the simulator toast, naming its document.
#[test]
fn a_simulator_send_that_lands_in_another_tab_names_it() {
    use flatcraft::ui::Action;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    common::import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            json!({ "id": "simulator:silhouette-cameo-2" }),
            Origin::User,
        )
        .unwrap();
    common::settle(&mut h);
    let doc_id = s.lock().unwrap().doc().id();
    let name = common::app(&h).doc_name(doc_id);
    let g = gate(&s);
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(
        &ctx,
        vec![Action::Send {
            doc_id,
            plotter_id: "simulator:silhouette-cameo-2".into(),
        }],
    );
    assert_eq!(g.entered.recv_timeout(WORKER_TIMEOUT).unwrap(), "job.send");
    // Another tab becomes active while it simulates.
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    g.release.send(()).unwrap();
    common::settle(&mut h);
    let texts: Vec<String> = common::app(&h)
        .ui
        .toasts
        .iter()
        .map(|t| t.text.clone())
        .collect();
    assert!(
        texts
            .iter()
            .any(|t| *t == flatcraft::ui::simulated_in(&name)),
        "{texts:?}"
    );
    // Its toast comes at once: nothing plays in the tab that is active.
    let app = common::app(&h);
    assert!(!app.ui.cut.sim_view);
    assert!(!app.ui.jobs.sim.clock.sending());
    // Its "Show in Jobs" shows the job, with the run it played.
    let notice = app
        .ui
        .toasts
        .iter()
        .find(|t| t.text == flatcraft::ui::simulated_in(&name))
        .unwrap();
    let Some(flatcraft::ui::toasts::ToastAction::ShowJob(id)) = notice.action else {
        panic!("{:?}", notice.action);
    };
    assert!(app.ui.jobs.sent_runs.contains_key(&id));
}

/// A send to the simulator that lands in the active tab plays like a
/// window send: Jobs shows its job, the cut plays from 0, and the toast
/// comes at the end.
#[test]
fn a_simulator_send_that_lands_in_the_active_tab_plays() {
    use flatcraft::ui::Action;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    common::import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            json!({ "id": "simulator:silhouette-cameo-2" }),
            Origin::User,
        )
        .unwrap();
    common::settle(&mut h);
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(
        &ctx,
        vec![Action::Send {
            doc_id,
            plotter_id: "simulator:silhouette-cameo-2".into(),
        }],
    );
    let simulated = |h: &common::AppHarness| {
        common::app(h)
            .ui
            .toasts
            .iter()
            .filter(|t| t.text == flatcraft::ui::SIMULATED)
            .count()
    };
    let start = std::time::Instant::now();
    loop {
        h.step();
        let app = common::app(&h);
        if !app.long.busy() && app.ui.jobs.sim.clock.playing.is_some() {
            break;
        }
        assert!(start.elapsed() < WORKER_TIMEOUT, "it never played");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let clock = common::app(&h).ui.jobs.sim.clock;
    assert_eq!(common::app(&h).ui.workspace, flatcraft::ui::Workspace::Jobs);
    assert_eq!(clock.playing.map(|p| p.1), Some(0.0));
    assert_eq!(simulated(&h), 0);
    common::settle(&mut h);
    assert_eq!(simulated(&h), 1);
}

/// Steps until the agent's send to the simulator plays in the window.
fn until_it_plays(h: &mut common::AppHarness) {
    let start = std::time::Instant::now();
    loop {
        h.step();
        if common::app(h).ui.jobs.sim.clock.playing.is_some() {
            return;
        }
        assert!(start.elapsed() < WORKER_TIMEOUT, "it never played");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

/// How many toasts say a send to the simulator of the active tab is done.
fn simulated_toasts(h: &common::AppHarness) -> usize {
    common::app(h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.text == flatcraft::ui::SIMULATED)
        .count()
}

/// Shows Jobs, where an agent's send to the simulator plays.
fn to_jobs(h: &mut common::AppHarness) {
    common::app_mut(h).ui.workspace = flatcraft::ui::Workspace::Jobs;
    common::settle(h);
}

/// An agent's `job.send` to the simulator (through the MCP server's path)
/// plays in the window while Jobs shows: its job is picked, the cut plays
/// from 0, the toast comes at the end, once.
#[test]
fn an_agents_simulator_send_plays_in_the_active_tab() {
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    common::import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            json!({ "id": "simulator:silhouette-cameo-2" }),
            Origin::User,
        )
        .unwrap();
    to_jobs(&mut h);
    let r = agent(&s, "job.send", json!({})).join().unwrap().unwrap();
    assert_eq!(r["simulated"], json!(true), "{r}");
    until_it_plays(&mut h);
    let app = common::app(&h);
    assert_eq!(app.ui.workspace, flatcraft::ui::Workspace::Jobs);
    assert!(!app.ui.cut.sim_view);
    let id = flatcraft_engine::jobs::JobId(r["job_id"].as_u64().unwrap());
    assert_eq!(
        app.ui.jobs.picked.as_ref().map(|p| &p.key),
        Some(&flatcraft::ui::jobs::tree::RowKey::Job(id))
    );
    assert_eq!(app.ui.jobs.sim.clock.playing.map(|p| p.1), Some(0.0));
    assert_eq!(simulated_toasts(&h), 0);
    common::settle(&mut h);
    assert_eq!(simulated_toasts(&h), 1);
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(simulated_toasts(&h), 1, "once");
}

/// An agent's send to the simulator while Jobs does not show plays
/// nothing: a notice names its document, and its "Show in Jobs" picks
/// the job, whose run shows there with the playback bar.
#[test]
fn an_agents_simulator_send_outside_jobs_is_a_notice() {
    use egui_kittest::kittest::Queryable as _;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    let doc_id = simulator_doc(&s);
    common::app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
    common::settle(&mut h);
    let name = common::app(&h).doc_name(doc_id);
    let r = agent(&s, "job.send", json!({})).join().unwrap().unwrap();
    let id = flatcraft_engine::jobs::JobId(r["job_id"].as_u64().unwrap());
    common::settle(&mut h);
    let app = common::app(&h);
    assert_eq!(app.ui.workspace, flatcraft::ui::Workspace::Prepare);
    assert!(!app.ui.cut.sim_view);
    assert!(app.ui.jobs.sim.job_step().is_none());
    assert_eq!(simulated_toasts(&h), 0);
    let notice = app
        .ui
        .toasts
        .iter()
        .find(|t| t.text == flatcraft::ui::simulated_in(&name))
        .expect("the notice");
    assert_eq!(
        notice.action,
        Some(flatcraft::ui::toasts::ToastAction::ShowJob(id))
    );
    h.get_by_label(flatcraft::ui::toasts::SHOW_JOB).click();
    common::settle(&mut h);
    let app = common::app(&h);
    assert_eq!(app.ui.workspace, flatcraft::ui::Workspace::Jobs);
    assert_eq!(app.ui.jobs.sim.job_step(), Some((id, 0)));
    assert!(
        !app.ui.jobs.sim.clock.sending(),
        "it shows, it does not play"
    );
    assert!(h.query_by_label("Play").is_some());
}

/// An agent's send to the simulator whose tab is no longer active when
/// the window sees it (the agent opened another document right after)
/// says so at once, naming its document; nothing plays.
#[test]
fn an_agents_simulator_send_into_another_tab_names_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    common::import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            json!({ "id": "simulator:silhouette-cameo-2" }),
            Origin::User,
        )
        .unwrap();
    common::settle(&mut h);
    let doc_id = s.lock().unwrap().doc().id();
    let name = common::app(&h).doc_name(doc_id);
    // No frame runs between the two agent calls.
    let r = agent(&s, "job.send", json!({})).join().unwrap().unwrap();
    assert_eq!(r["simulated"], json!(true), "{r}");
    agent(&s, "document.new", json!({}))
        .join()
        .unwrap()
        .unwrap();
    assert_ne!(s.lock().unwrap().doc().id(), doc_id);
    common::settle(&mut h);
    let app = common::app(&h);
    let texts: Vec<&String> = app.ui.toasts.iter().map(|t| &t.text).collect();
    let named = flatcraft::ui::simulated_in(&name);
    assert_eq!(
        texts.iter().filter(|t| ***t == named).count(),
        1,
        "{texts:?}"
    );
    assert!(!app.ui.cut.sim_view);
    assert!(!app.ui.jobs.sim.clock.sending());
}

/// A session with a square in a simulator document; returns its id.
fn simulator_doc(s: &SharedSession) -> u64 {
    common::import_square(s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            json!({ "id": "simulator:silhouette-cameo-2" }),
            Origin::User,
        )
        .unwrap();
    s.lock().unwrap().doc().id()
}

/// A document change right after an agent's send to the simulator (before
/// the window draws again): the send's run is no longer the document's,
/// so nothing plays as the send and no toast says it is done.
#[test]
fn an_edit_right_after_an_agents_send_plays_nothing_as_the_send() {
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    simulator_doc(&s);
    to_jobs(&mut h);
    let r = agent(&s, "job.send", json!({})).join().unwrap().unwrap();
    assert_eq!(r["simulated"], json!(true), "{r}");
    let id = common::import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [id], "x_mm": 60.0, "y_mm": 60.0 }),
            Origin::User,
        )
        .unwrap();
    common::settle(&mut h);
    for _ in 0..20 {
        h.step();
    }
    let app = common::app(&h);
    assert!(!app.ui.jobs.sim.clock.sending());
    assert!(app.ui.jobs.sim.clock.playing.is_none());
    assert_eq!(simulated_toasts(&h), 0);
}

/// An agent's send of another document followed by a send of the active
/// one before the window draws again: the agent's send still says so.
#[test]
fn an_agents_send_is_not_lost_behind_a_later_send() {
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    let a = simulator_doc(&s);
    s.lock()
        .unwrap()
        .execute("document.new", json!({}), Origin::User)
        .unwrap();
    let b = simulator_doc(&s);
    common::settle(&mut h);
    let name = common::app(&h).doc_name(a);
    // No frame runs until both sends are done.
    let switch = |id: u64| {
        s.lock()
            .unwrap()
            .execute("document.switch", json!({ "doc_id": id }), Origin::User)
            .unwrap();
    };
    switch(a);
    agent(&s, "job.send", json!({})).join().unwrap().unwrap();
    switch(b);
    s.lock()
        .unwrap()
        .execute("job.send", json!({}), Origin::User)
        .unwrap();
    common::settle(&mut h);
    let named = flatcraft::ui::simulated_in(&name);
    let app = common::app(&h);
    let texts: Vec<&String> = app.ui.toasts.iter().map(|t| &t.text).collect();
    assert_eq!(
        texts.iter().filter(|t| ***t == named).count(),
        1,
        "{texts:?}"
    );
}

/// A send's playback that reaches its end in the frame before the person
/// leaves for Home still says it is done: the end was watched.
#[test]
fn a_send_that_ends_before_going_home_still_toasts() {
    use flatcraft::ui::timeline::SendPlay;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    simulator_doc(&s);
    to_jobs(&mut h);
    agent(&s, "job.send", json!({})).join().unwrap().unwrap();
    until_it_plays(&mut h);
    let start = std::time::Instant::now();
    while common::app(&h).ui.jobs.sim.clock.send != Some(SendPlay::Done) {
        assert!(start.elapsed() < WORKER_TIMEOUT, "it never ended");
        h.step();
    }
    common::app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Home;
    h.step();
    h.step();
    assert_eq!(simulated_toasts(&h), 1);
}

/// A window send to the simulator plays once and toasts once: the
/// window does not take its own send for an agent's.
#[test]
fn a_window_simulator_send_plays_once() {
    use flatcraft::ui::Action;
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    common::import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            json!({ "id": "simulator:silhouette-cameo-2" }),
            Origin::User,
        )
        .unwrap();
    common::settle(&mut h);
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    common::app_mut(&mut h).apply(
        &ctx,
        vec![Action::Send {
            doc_id,
            plotter_id: "simulator:silhouette-cameo-2".into(),
        }],
    );
    until_it_plays(&mut h);
    let started = common::app(&h).ui.jobs.sim.clock.playing;
    // Later frames never restart it.
    for _ in 0..6 {
        h.step();
        assert_eq!(common::app(&h).ui.jobs.sim.clock.playing, started);
    }
    common::settle(&mut h);
    assert_eq!(simulated_toasts(&h), 1);
}

/// The Send button names the plotter of the frame it was drawn in. When
/// an agent picks another plotter before the click is applied, nothing
/// is sent: not to the new plotter, not to a simulator.
#[test]
fn send_refuses_when_the_plotter_changed_after_the_click() {
    use flatcraft::ui::Action;
    const FILE: &str = "file-output-gpgl-cameo2";
    for other in ["file-two", "simulator:silhouette-cameo-2"] {
        let dir = tempfile::tempdir().unwrap();
        let plotters = dir.path().join("profiles").join("plotters");
        std::fs::create_dir_all(&plotters).unwrap();
        std::fs::write(
            plotters.join("file-two.toml"),
            "id = \"file-two\"\nname = \"File two\"\ninherits = \"file-output-gpgl-cameo2\"\n",
        )
        .unwrap();
        let s = common::session(&dir);
        let mut h = common::harness(&dir, s.clone(), true);
        common::import_square(&s);
        common::settle(&mut h);
        let doc_id = s.lock().unwrap().doc().id();
        assert_eq!(s.lock().unwrap().doc().document.job.plotter_id, FILE);
        // What the button showed, then the agent's switch, then the click
        // is applied.
        let click = Action::Send {
            doc_id,
            plotter_id: FILE.into(),
        };
        s.lock()
            .unwrap()
            .execute("job.set_plotter", json!({ "id": other }), Origin::Agent)
            .unwrap();
        let ctx = h.ctx.clone();
        common::app_mut(&mut h).apply(&ctx, vec![click]);
        common::settle(&mut h);
        let texts: Vec<String> = common::app(&h)
            .ui
            .toasts
            .iter()
            .map(|t| t.text.clone())
            .collect();
        assert!(
            texts.iter().any(|t| t == unlocked::PLOTTER_CHANGED),
            "{other}: {texts:?}"
        );
        assert!(
            !texts
                .iter()
                .any(|t| t.starts_with("Sent") || t.starts_with("Simulated")),
            "{other}: {texts:?}"
        );
        let out = dir.path().join("output");
        let written: Vec<_> = std::fs::read_dir(&out)
            .map(|r| r.flatten().collect())
            .unwrap_or_default();
        assert!(written.is_empty(), "{other}: {written:?}");
        let st = s.lock().unwrap();
        assert!(st.cut_log().entries.is_empty(), "{other}");
        assert!(st.doc().last_sent().is_none(), "{other}");
        assert!(st.last_sim().is_none(), "{other}");
    }
}

/// The File menu's Send item sends to the plotter its title named.
#[test]
fn the_menu_send_carries_the_plotter_of_its_title() {
    use flatcraft::ui::Action;
    use flatcraft::ui::menu_model::{Cmd, MenuModel};
    let model = MenuModel {
        menus: Vec::new(),
        recent: Vec::new(),
        send_plotter: Some("silhouette-cameo-2".into()),
    };
    assert_eq!(
        model.action(&Cmd::SendToFile, 7),
        Some(Action::Send {
            doc_id: 7,
            plotter_id: "silhouette-cameo-2".into()
        })
    );
    let home = MenuModel {
        send_plotter: None,
        ..model
    };
    assert_eq!(home.action(&Cmd::SendToFile, 7), None);
}

#[test]
fn the_window_draws_while_an_agent_writes_by_hand() {
    use flatcraft_engine::handwriting::{Handwriter, LineWriter, Strokes};
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness(&dir, s.clone(), true);
    let (entered_tx, entered) = mpsc::channel();
    let (release, release_rx) = mpsc::channel::<()>();
    let ends = Mutex::new((entered_tx, release_rx));
    let pen: LineWriter = Arc::new(move |words, _, _, _| {
        let ends = ends.lock().unwrap();
        ends.0.send(words.to_owned()).unwrap();
        let _ = ends.1.recv_timeout(WORKER_TIMEOUT);
        Ok(Strokes {
            paths: Arc::new(vec![vec![[0.0, -1.0], [2.0, 0.0]]]),
            hard_to_read: false,
        })
    });
    s.lock().unwrap().handwriter = Arc::new(Handwriter::made_up("pen", pen));
    let run = agent(
        &s,
        "object.handwriting",
        json!({ "lines": ["one", "two"], "at": { "x": 50.0, "y": 60.0 } }),
    );
    for line in ["one", "two"] {
        assert_eq!(entered.recv_timeout(WORKER_TIMEOUT).unwrap(), line);
        for _ in 0..3 {
            h.step();
        }
        let st = s.try_lock().expect("the session lock is free");
        assert!(st.doc().document.objects.is_empty(), "nothing half done");
        drop(st);
        assert!(!run.is_finished());
        release.send(()).unwrap();
    }
    let r = run.join().unwrap().unwrap();
    assert_eq!(r["written"], json!([1, 2]));
    common::settle(&mut h);
    let st = s.lock().unwrap();
    assert_eq!(st.doc().document.objects.len(), 1);
    assert_eq!(st.doc().undo.undo_len(), 1);
}
