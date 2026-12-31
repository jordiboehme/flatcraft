//! "Fit" in the window: By boxes or By shape in the card of Arrange once and
//! in the section of an Arrange group. By shape is worked out beside the
//! window; what the preview shows is what OK takes.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::arrange::{self, PanelKind};
use flatcraft::ui::fit;
use flatcraft::ui::groups::full;
use flatcraft::ui::inspector::auto_group as section;
use flatcraft::ui::offset_preview::WORKING;
use flatcraft::ui::shape_preview::{BOXES_MEANWHILE, DROPPED, Packed, TAKEN};
use flatcraft::ui::toasts::{Toast, ToastAction, UNDO};
use flatcraft::ui::{group_saving, prepare, settings, tools};
use flatcraft_core::document::ObjectId;
use flatcraft_core::transform::Transform;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, UnlockedHook};
use flatcraft_engine::unlocked::preview_arrange;
use flatcraft_mcp::SharedSession;
use kurbo::{Affine, Rect};
use serde_json::{Value, json};

use crate::common;
use common::earlier_jobs as jobs;
use common::prepare::{document_bytes, press, select, type_into, values};
use common::{
    AppHarness, RunPlan, app, app_mut, harness, session, to_layout, undo_len, wait_for_workers,
    wait_until,
};

const BOXES: &str = "Fit: By boxes";
const SHAPES: &str = "Fit: By shape";

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    let done = s.lock().unwrap().execute(id, params, Origin::User);
    done.unwrap_or_else(|e| panic!("{id}: {e}"))
}

/// An object of the path `d` (in mm), `w` x `h`, with its corner at `x`, `y`.
fn shape(s: &SharedSession, [x, y]: [f64; 2], [w, h]: [f64; 2], d: &str) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="{d}"/></svg>"#
    );
    let id = run(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "piece" }),
    )["id"]
        .clone();
    let b = common::prepare::bounds(s, id.as_u64().unwrap());
    let by = |k: &str, to: f64| to - b[k].as_f64().unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "dx_mm": by("x0", x), "dy_mm": by("y0", y) }),
    );
    id.as_u64().unwrap()
}

/// Five "C"s with something for the bay of each.
fn bays(s: &SharedSession) -> Vec<u64> {
    let c = "M0 0H80V8H8V52H80V60H0Z";
    let mut all = Vec::new();
    for n in 0..5 {
        let x = 6.0 + 50.0 * f64::from(n);
        all.push(shape(s, [x, 6.0], [80.0, 60.0], c));
        all.push(shape(s, [x, 120.0], [60.0, 30.0], "M0 0H60V30H0Z"));
    }
    all
}

fn window(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    let mut h = harness(dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    wait_for_workers(&mut h);
    h
}

fn snap(h: &mut AppHarness) -> prepare::Snapshot {
    let ctx = h.ctx.clone();
    prepare::snapshot(app_mut(h), &ctx)
}

fn open(h: &mut AppHarness) {
    let sn = snap(h);
    arrange::open(&mut app_mut(h).ui.prepare, &sn, PanelKind::ArrangeOnce);
    h.run_plan();
}

fn pick(h: &mut AppHarness, name: &str) {
    h.get_by_label(name).click();
    for _ in 0..3 {
        h.step();
    }
}

/// The card of Arrange once with By shape picked, on all of `ids`.
fn card(dir: &tempfile::TempDir, s: &SharedSession, ids: &[u64]) -> AppHarness {
    let mut h = window(dir, s);
    select(s, ids);
    h.run_plan();
    open(&mut h);
    pick(&mut h, SHAPES);
    h
}

fn says(h: &AppHarness, text: &str) -> bool {
    h.query_by_label_contains(text).is_some()
}

fn lies(s: &SharedSession) -> BTreeMap<u64, Transform> {
    let s = s.lock().unwrap();
    let objects = s.doc().document.objects.iter();
    objects.map(|o| (o.id.0, o.transform)).collect()
}

fn toasts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

/// A gate for the worker: closed until somebody opens it.
#[derive(Default)]
struct Gate(Mutex<bool>, Condvar);

impl Gate {
    fn open(&self) {
        *self.0.lock().unwrap() = true;
        self.1.notify_all();
    }

    fn wait(&self) {
        let closed = self.0.lock().unwrap();
        drop(self.1.wait_while(closed, |open| !*open).unwrap());
    }
}

/// Opens the gate also when the test panics, so no worker stays.
struct Opens(Arc<Gate>);

impl Drop for Opens {
    fn drop(&mut self) {
        self.0.open();
    }
}

/// Lets the worker wait at a gate, and counts the ones that were stopped.
fn hold(h: &mut AppHarness) -> (Opens, Arc<AtomicUsize>) {
    let (gate, stopped) = (Arc::new(Gate::default()), Arc::new(AtomicUsize::new(0)));
    let (at, count) = (Arc::clone(&gate), Arc::clone(&stopped));
    let preview = &mut app_mut(h).ui.prepare.shape_preview;
    preview.set_packer(move |session, ask, pace| {
        at.wait();
        if pace.is_stopped() {
            count.fetch_add(1, Ordering::SeqCst);
        }
        preview_arrange(session, ask.doc_id, ask.params.clone(), pace)
    });
    (Opens(gate), stopped)
}

/// A window with a held worker and the card open by shape.
fn held(
    dir: &tempfile::TempDir,
    s: &SharedSession,
    ids: &[u64],
) -> (AppHarness, Opens, Arc<AtomicUsize>) {
    let mut h = window(dir, s);
    let (gate, stopped) = hold(&mut h);
    select(s, ids);
    h.run_plan();
    open(&mut h);
    pick(&mut h, SHAPES);
    (h, gate, stopped)
}

// ----------------------------------------------------------------- the preview

#[test]
fn ok_takes_what_the_preview_showed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let mut h = window(&dir, &s);
    select(&s, &ids);
    h.run_plan();
    open(&mut h);
    // By boxes at first, and nothing is worked out.
    assert!(
        h.get_by_label(BOXES).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    );
    assert_eq!(app(&h).ui.prepare.shape_preview.started, 0);
    let (was, steps) = (document_bytes(&s), undo_len(&s));
    let before = lies(&s);
    pick(&mut h, SHAPES);
    wait_for_workers(&mut h);
    assert!(says(&h, "% shorter than by boxes."));
    assert!(!says(&h, WORKING) && !says(&h, BOXES_MEANWHILE));
    assert_eq!(document_bytes(&s), was, "nothing moved yet");
    assert_eq!(app(&h).ui.prepare.shape_preview.started, 1);

    let ghosts = {
        let shown = app(&h).ui.prepare.shape_preview.shown().unwrap();
        assert_eq!(shown.reply()["fit_used"], "shapes");
        shown.ghosts().to_vec()
    };
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert!(app(&h).ui.prepare.panel.is_none());
    let mut moved = 0;
    for (id, t) in lies(&s) {
        let was = before[&id];
        let turn = (t.rotation_deg - was.rotation_deg).to_radians();
        let there = Affine::translate(t.center_mm.to_vec2()) * Affine::rotate(turn);
        match ghosts.iter().find(|(g, _)| *g == id) {
            Some((_, ghost)) => {
                assert_eq!(*ghost, there, "{id}");
                moved += 1;
            }
            None => assert_eq!(t, was, "{id}"),
        }
    }
    assert!(moved > 5);
    // Its values are the ones it opens with next.
    let stored = Preferences::load(&app(&h).config_dir).tool_cards;
    assert_eq!(stored["arrange.auto fit"], "\"shapes\"");
    // One step back.
    run(&s, "edit.undo", json!({}));
    assert_eq!(document_bytes(&s).0, was.0);
}

#[test]
fn an_ok_while_it_works_waits_for_the_shapes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let (mut h, gate, _) = held(&dir, &s, &ids);
    let (was, steps) = (document_bytes(&s), undo_len(&s));
    assert!(says(&h, WORKING));
    assert!(says(&h, BOXES_MEANWHILE));
    h.get_by_role_and_label(Role::Button, "OK").click();
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(document_bytes(&s), was, "the boxes are not taken");
    assert!(says(&h, TAKEN));
    assert!(common::prepare::disabled(&h, "OK"));
    gate.0.open();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert!(app(&h).ui.prepare.panel.is_none());
    let there = lies(&s);
    run(&s, "edit.undo", json!({}));
    let p = json!({ "ids": ids, "fit": "shapes", "spacing_mm": 5.0 });
    assert_eq!(run(&s, "arrange.auto", p)["fit_used"], "shapes");
    assert_eq!(lies(&s), there);
}

/// The design is saved, and still the OK would be lost.
#[test]
fn a_close_names_an_ok_that_waits() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    run(
        &s,
        "project.save",
        json!({ "path": dir.path().join("Bays.flatcraft") }),
    );
    let (mut h, gate, _) = held(&dir, &s, &ids);
    let close = |h: &mut AppHarness| {
        let root = h.input_mut().viewports.entry(egui::ViewportId::ROOT);
        root.or_default().events.push(egui::ViewportEvent::Close);
        let got = common::capture(h, |h| h.step());
        h.step();
        got.viewport.contains(&egui::ViewportCommand::CancelClose)
    };
    assert!(!close(&mut h), "a preview alone is no work to lose");
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.step();
    assert!(close(&mut h));
    assert!(says(&h, "FlatCraft is still at it: Arranging by shape..."));
    gate.0.open();
    wait_for_workers(&mut h);
    h.run_plan();
    assert!(says(&h, "Save changes to"), "the places are there now");
}

/// Any change stops the work, and what it was for is never shown or stored.
#[test]
fn a_change_stops_the_work() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let (mut h, gate, stopped) = held(&dir, &s, &ids);
    let started = |h: &AppHarness| app(h).ui.prepare.shape_preview.started;
    assert_eq!(started(&h), 1);
    // The spacing.
    values(&mut h).set("arrange.auto", "spacing_mm", 2.0);
    h.step();
    h.step();
    assert_eq!(started(&h), 1, "one at a time");
    gate.0.open();
    wait_for_workers(&mut h);
    assert_eq!((started(&h), stopped.load(Ordering::SeqCst)), (2, 1));
    let first = {
        let shown = app(&h).ui.prepare.shape_preview.shown().unwrap();
        shown.reply()["shorter_mm"].as_f64().unwrap()
    };
    assert!(says(&h, "% shorter than by boxes."));

    // The design, by somebody else: the old result is gone at once.
    let by = json!({ "ids": [ids[0]], "factor": 0.5 });
    run(&s, "object.scale", by);
    let was = document_bytes(&s);
    h.step();
    assert!(app(&h).ui.prepare.shape_preview.shown().is_none());
    wait_for_workers(&mut h);
    let shown = app(&h).ui.prepare.shape_preview.shown().unwrap();
    assert_ne!(shown.reply()["shorter_mm"].as_f64().unwrap(), first);
    assert_eq!(document_bytes(&s), was);

    // Turning.
    h.get_by_label("Allow turning").click();
    h.step();
    wait_for_workers(&mut h);
    assert_eq!(started(&h), 4);

    // The selection closes the card, as ever.
    select(&s, &ids[..3]);
    h.run_plan();
    wait_for_workers(&mut h);
    assert!(app(&h).ui.prepare.panel.is_none());
    assert!(app(&h).ui.prepare.shape_preview.shown().is_none());
    assert_eq!(document_bytes(&s).0, was.0);
}

/// After an OK that waits, a change of the design is packed again and stored;
/// other values take the OK back, and another selection drops it and says so.
#[test]
fn a_change_after_ok_never_stores_the_old_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let (mut h, gate, _) = held(&dir, &s, &ids);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.step();
    h.step();
    let steps = undo_len(&s);
    let by = json!({ "ids": [ids[0]], "factor": 0.5 });
    run(&s, "object.scale", by);
    gate.0.open();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 2);
    let there = lies(&s);
    assert_eq!(
        there[&ids[0]].scale_x.abs() * 2.0,
        there[&ids[2]].scale_x.abs()
    );
    run(&s, "edit.undo", json!({}));
    let p = json!({ "ids": ids, "fit": "shapes", "spacing_mm": 5.0 });
    run(&s, "arrange.auto", p);
    assert_eq!(lies(&s), there);

    // Other values: OK is asked for again.
    let (gate, _) = hold(&mut h);
    let sn = snap(&mut h);
    arrange::open(&mut app_mut(&mut h).ui.prepare, &sn, PanelKind::ArrangeOnce);
    for _ in 0..4 {
        h.step();
    }
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.step();
    h.step();
    assert!(says(&h, TAKEN));
    values(&mut h).set("arrange.auto", "spacing_mm", 1.0);
    h.step();
    h.step();
    assert!(!says(&h, TAKEN) && says(&h, WORKING));
    let was = document_bytes(&s);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.step();
    h.step();
    // Something else is picked.
    select(&s, &ids[..2]);
    for _ in 0..3 {
        h.step();
    }
    assert!(
        toasts(&h).contains(&DROPPED.to_string()),
        "{:?}",
        toasts(&h)
    );
    gate.0.open();
    wait_for_workers(&mut h);
    assert_eq!(document_bytes(&s).0, was.0);
}

#[test]
fn cancel_and_escape_leave_the_design_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let (mut h, gate, stopped) = held(&dir, &s, &ids);
    let (was, steps) = (document_bytes(&s), undo_len(&s));
    for escape in [false, true] {
        // Also after an OK that waits.
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.step();
        h.step();
        match escape {
            false => h.get_by_label(&common::prepare::cancel_name()).click(),
            true => press(&mut h, Modifiers::NONE, Key::Escape),
        }
        for _ in 0..3 {
            h.step();
        }
        assert!(app(&h).ui.prepare.panel.is_none());
        assert!(!app(&h).ui.prepare.shape_preview.busy());
        assert_eq!(toasts(&h), [] as [String; 0]);
        if !escape {
            open(&mut h);
            pick(&mut h, SHAPES);
        }
    }
    gate.0.open();
    wait_for_workers(&mut h);
    let end = std::time::Instant::now() + common::WORKER_TIMEOUT;
    while stopped.load(Ordering::SeqCst) == 0 && std::time::Instant::now() < end {
        std::thread::yield_now();
    }
    h.run_plan();
    assert_eq!((document_bytes(&s), undo_len(&s)), (was, steps));
    let stored = Preferences::load(&app(&h).config_dir).tool_cards;
    assert!(!stored.contains_key("arrange.auto fit"));
}

/// An OK that waits is taken back by Undo, Redo and a one-click Arrange once.
/// The card stays, and nothing moves later.
#[test]
fn the_person_takes_an_ok_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let by = json!({ "ids": [ids[0]], "dx_mm": 1.0, "dy_mm": 0.0 });
    for step in ["undo", "redo", "one click"] {
        run(&s, "object.move", by.clone());
        if step == "redo" {
            run(&s, "edit.undo", json!({}));
        }
        let (mut h, gate, _) = held(&dir, &s, &ids);
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.step();
        h.step();
        assert!(says(&h, TAKEN), "{step}");
        let doc_id = s.lock().unwrap().doc().id();
        let was = lies(&s);
        let action = match step {
            "undo" => flatcraft::ui::Action::Undo(doc_id),
            "redo" => flatcraft::ui::Action::Redo(doc_id),
            _ => {
                let mut sn = snap(&mut h);
                sn.auto_fit = flatcraft_core::auto_arrange::Fit::Boxes;
                tools::arrange_once_action(&sn)
            }
        };
        let ctx = h.ctx.clone();
        app_mut(&mut h).apply(&ctx, vec![action]);
        let now = lies(&s);
        // Undo takes back the OK itself, and no step before it.
        assert_eq!(now == was, step == "undo", "{step}");
        for _ in 0..3 {
            h.step();
        }
        assert!(!says(&h, TAKEN), "{step}");
        gate.0.open();
        wait_for_workers(&mut h);
        assert_eq!(lies(&s), now, "{step}");
        assert!(app(&h).ui.prepare.panel.is_some(), "{step}");
    }
}

/// The Undo of a notice takes back an OK that waits, as Undo does. The step it
/// names comes with the next click.
#[test]
fn the_undo_of_a_notice_takes_an_ok_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let start = lies(&s);
    let by = json!({ "ids": [ids[0]], "dx_mm": 1.0, "dy_mm": 0.0 });
    run(&s, "object.move", by);
    let (mut h, gate, _) = held(&dir, &s, &ids);
    let was = lies(&s);
    let (doc_id, revision) = {
        let s = s.lock().unwrap();
        (s.doc().id(), s.doc().revision())
    };
    let card = "Puts it back.";
    let undo = ToastAction::Undo {
        doc_id,
        revision,
        card,
    };
    app_mut(&mut h).toast(Toast::info("Moved.").with_action(undo));
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.step();
    h.step();
    assert!(says(&h, TAKEN));
    // The lowest one: the app bar has its own at the top.
    let click = |h: &mut AppHarness| {
        let all = h.query_all_by_role_and_label(Role::Button, UNDO);
        let y = |n: &egui_kittest::Node| n.rect().top();
        all.max_by(|a, b| y(a).total_cmp(&y(b))).unwrap().click();
        for _ in 0..3 {
            h.step();
        }
    };
    click(&mut h);
    assert_eq!(lies(&s), was, "only the OK");
    assert!(!says(&h, TAKEN));
    gate.0.open();
    wait_for_workers(&mut h);
    assert_eq!(lies(&s), was, "and nothing moves later");
    click(&mut h);
    assert_eq!(lies(&s), start);
}

/// "Use their own places" does so at the first click. An OK that waits was for
/// the places before: it is taken back, and the card shows the new ones.
#[test]
fn own_places_come_at_once_and_an_ok_goes() {
    // As a step of its own, and in one step with the import.
    for one_step in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let ids = bays(&s);
        let start = lies(&s);
        let by = json!({ "ids": [ids[0]], "dx_mm": 1.0, "dy_mm": 0.0 });
        run(&s, "object.move", by);
        let (mut h, gate, _) = held(&dir, &s, &ids);
        let (doc_id, revision) = {
            let s = s.lock().unwrap();
            (s.doc().id(), s.doc().revision())
        };
        let back = if one_step {
            vec![(ids[0], -1.0, 0.0)]
        } else {
            Vec::new()
        };
        let own = ToastAction::OwnPlaces {
            doc_id,
            revision,
            after: None,
            asked: None,
            split: None,
            back,
            came: flatcraft::ui::import_ask::said::kinds(&json!({})),
        };
        app_mut(&mut h).toast(Toast::info("Side by side.").sticky().with_action(own));
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.step();
        h.step();
        assert!(says(&h, TAKEN));
        h.get_by_role_and_label(Role::Button, "Use their own places")
            .click();
        for _ in 0..3 {
            h.step();
        }
        let own = lies(&s);
        let off = (own[&ids[0]].center_mm - start[&ids[0]].center_mm).hypot();
        assert!(off < 1e-9, "one step: {one_step}");
        assert!(!says(&h, TAKEN), "one step: {one_step}");
        gate.0.open();
        wait_for_workers(&mut h);
        assert_eq!(lies(&s), own, "nothing moves later");
        assert!(app(&h).ui.prepare.panel.is_some());
        // It is shown for the new places, and the next OK takes it.
        assert!(app(&h).ui.prepare.shape_preview.shown().is_some());
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_plan();
        wait_for_workers(&mut h);
        assert_ne!(lies(&s), own);
    }
}

/// How the objects of the open project `doc_id` lie.
fn lies_in(s: &SharedSession, doc_id: u64) -> BTreeMap<u64, Transform> {
    let s = s.lock().unwrap();
    let objects = s.docs[s.doc_index(doc_id).unwrap()].document.objects.iter();
    objects.map(|o| (o.id.0, o.transform)).collect()
}

/// An OK that waits is for its own project, whichever is active when it is done.
#[test]
fn an_ok_that_waits_stays_with_its_project() {
    for closed in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let ids = bays(&s);
        let first = s.lock().unwrap().doc().id();
        let (mut h, gate, _) = held(&dir, &s, &ids);
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.step();
        h.step();
        app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Prepare;
        h.step();
        run(&s, "document.new", json!({}));
        let second = s.lock().unwrap().doc().id();
        bays(&s);
        let (was, other) = (lies_in(&s, first), lies_in(&s, second));
        if closed {
            let p = json!({ "doc_id": first, "discard_changes": true });
            run(&s, "document.close", p);
        }
        for _ in 0..3 {
            h.step();
        }
        gate.0.open();
        wait_for_workers(&mut h);
        assert_eq!(lies_in(&s, second), other);
        assert!(app(&h).ui.prepare.panel.is_none(), "closed: {closed}");
        if closed {
            let all = &app(&h).ui.toasts;
            let why = flatcraft_engine::unlocked::closed("arrange.auto");
            let why = flatcraft::ui::person_text(&why);
            let said: Vec<_> = all.iter().filter(|t| t.text == why).collect();
            assert_eq!(said.len(), 1, "{:?}", toasts(&h));
            assert_eq!(said[0].kind, flatcraft::ui::toasts::ToastKind::Warning);
        } else {
            assert_ne!(lies_in(&s, first), was);
        }
    }
}

/// The window goes on while 300 pieces are packed: frames are counted, and the
/// design is free for others.
#[test]
fn the_window_draws_while_300_pieces_are_packed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let first = shape(&s, [6.0, 6.0], [14.0, 14.0], "M0 0H4V10H14V14H0Z");
    let params = json!({
        "id": first, "count": 299, "layout": { "grid": { "columns": 20 } },
        "gap_x_mm": 0.0, "gap_y_mm": 0.0,
    });
    run(&s, "object.copies", params);
    let ids: Vec<u64> = lies(&s).into_keys().collect();
    assert_eq!(ids.len(), 300);
    let mut h = window(&dir, &s);
    // The real way, held where it packs.
    let gate = Opens(Arc::default());
    let (at, there) = (Arc::clone(&gate.0), Arc::new(AtomicBool::new(false)));
    let arrived = Arc::clone(&there);
    let hook = move |id: &str| {
        if id == "arrange.auto" {
            arrived.store(true, Ordering::SeqCst);
            at.wait();
        }
    };
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(hook)));
    select(&s, &ids);
    h.run_plan();
    wait_for_workers(&mut h);
    open(&mut h);
    pick(&mut h, SHAPES);
    let end = std::time::Instant::now() + common::WORKER_TIMEOUT;
    while !there.load(Ordering::SeqCst) {
        assert!(std::time::Instant::now() < end, "it never packs");
        h.step();
    }
    let was = document_bytes(&s);
    let frames = h.ctx.cumulative_pass_nr();
    for _ in 0..50 {
        assert!(s.try_lock().is_ok(), "the design is free");
        h.step();
    }
    assert!(h.ctx.cumulative_pass_nr() >= frames + 50);
    assert!(says(&h, WORKING));
    assert_eq!(app(&h).ui.prepare.shape_preview.started, 1);
    press(&mut h, Modifiers::NONE, Key::Escape);
    gate.0.open();
    wait_for_workers(&mut h);
    assert_eq!(document_bytes(&s), was);
}

/// The one-click Arrange once goes by what the card used last, beside the
/// window too.
#[test]
fn one_click_goes_by_shape_when_the_card_did() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let mut h = window(&dir, &s);
    let fit_of = |h: &mut AppHarness| {
        let sn = snap(h);
        match tools::arrange_once_action(&sn) {
            flatcraft::ui::Action::Run { params, .. } => params["fit"].clone(),
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(fit_of(&mut h), "boxes");
    let remember = |p: &mut Preferences| {
        let fit = "\"shapes\"".to_string();
        p.tool_cards.insert("arrange.auto fit".into(), fit);
    };
    s.lock().unwrap().update_prefs(remember).unwrap();
    select(&s, &ids);
    h.run_plan();
    assert_eq!(fit_of(&mut h), "shapes");
    let gate = Opens(Arc::default());
    let at = Arc::clone(&gate.0);
    let hook = move |id: &str| {
        if id == "arrange.auto" {
            at.wait();
        }
    };
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(hook)));
    let steps = undo_len(&s);
    let sn = snap(&mut h);
    let ctx = h.ctx.clone();
    let click = || vec![tools::arrange_once_action(&sn)];
    app_mut(&mut h).apply(&ctx, click());
    h.step();
    assert!(s.try_lock().is_ok());
    assert!(says(&h, "Arranging..."));
    // A second click while it runs is the same wish.
    app_mut(&mut h).apply(&ctx, click());
    assert_eq!(app(&h).long.queued(), 1);
    gate.0.open();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
}

// ------------------------------------------------------------ what the card says

#[test]
fn the_choice_has_its_place_and_its_cards() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let mut h = window(&dir, &s);
    select(&s, &ids);
    h.run_plan();
    open(&mut h);
    let y = |h: &AppHarness, label: &str| h.get_by_label(label).rect().center().y;
    assert!(y(&h, "Spacing") < y(&h, BOXES) && y(&h, BOXES) < y(&h, "Allow turning"));
    assert_eq!(y(&h, BOXES), y(&h, SHAPES));
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    for (name, card) in [(BOXES, fit::BOXES_CARD), (SHAPES, fit::SHAPES_CARD)] {
        h.get_by_label(name).hover();
        h.run_plan();
        h.run_plan();
        assert!(says(&h, &full(card)), "{name}");
        assert!(!says(&h, "What counts when"), "one card at a time");
        assert!(!card.contains('\u{2014}'));
    }
}

#[test]
fn squares_save_nothing_and_that_is_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids: Vec<u64> = (0..4)
        .map(|n| common::prepare::square_at(&s, 45.0 * f64::from(n)))
        .collect();
    let (mut h, gate, _) = held(&dir, &s, &ids);
    let ok = |h: &AppHarness| h.get_by_role_and_label(Role::Button, "OK").rect();
    let while_it_works = ok(&h);
    gate.0.open();
    wait_for_workers(&mut h);
    assert!(says(&h, "By shape saves nothing here."));
    // The card is as high as it was while it worked.
    assert_eq!(ok(&h), while_it_works);
    let was = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), was + 1);
}

const BOTH_SIDES: &str = "keeps room for both sides";

/// The question is open: that costs material, and the card says so.
#[test]
fn an_open_mirror_question_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    run(
        &s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl" }),
    );
    let (mut h, gate, _) = held(&dir, &s, &ids);
    assert!(says(&h, BOTH_SIDES));
    gate.0.open();
    wait_for_workers(&mut h);
    assert!(says(&h, BOTH_SIDES));
    pick(&mut h, BOXES);
    assert!(!says(&h, BOTH_SIDES), "a box is the same from both sides");
    pick(&mut h, SHAPES);
    run(&s, "job.set_mirror", json!({ "mirror": "layout" }));
    h.run_plan();
    wait_for_workers(&mut h);
    assert!(!says(&h, BOTH_SIDES));
}

/// The choice fits into the card, so nothing is cut off at the window's edge.
#[test]
fn the_card_is_as_wide_as_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let mut h = window(&dir, &s);
    select(&s, &ids);
    h.run_plan();
    let mut edge = |kind| {
        let sn = snap(&mut h);
        arrange::open(&mut app_mut(&mut h).ui.prepare, &sn, kind);
        h.run_plan();
        // A section below, which goes as wide as the widest of the panel.
        let below = h.get_by_role_and_label(Role::Button, "Position and size");
        below.rect().right()
    };
    assert_eq!(edge(PanelKind::ArrangeOnce), edge(PanelKind::Rotate));
}

/// The buttons stay where they are when the work ends.
#[test]
fn nothing_jumps_when_it_is_done() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let (mut h, gate, _) = held(&dir, &s, &ids);
    let ok = |h: &AppHarness| h.get_by_role_and_label(Role::Button, "OK").rect();
    let was = ok(&h);
    gate.0.open();
    wait_for_workers(&mut h);
    assert!(says(&h, "% shorter than by boxes."));
    assert_eq!(ok(&h), was);
}

#[test]
fn a_test_pattern_alone_has_no_shape_to_gain_by() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let peel = json!({ "tests": ["peel"] });
    let id = run(&s, "tools.test_patterns", peel)["id"].as_u64().unwrap();
    let mut h = window(&dir, &s);
    let remember = |p: &mut Preferences| {
        let fit = "\"shapes\"".to_string();
        p.tool_cards.insert("arrange.auto fit".into(), fit);
    };
    s.lock().unwrap().update_prefs(remember).unwrap();
    select(&s, &[id]);
    h.run_plan();
    open(&mut h);
    values(&mut h).set("arrange.auto", "fit", "shapes");
    h.run_plan();
    assert!(common::prepare::disabled(&h, SHAPES));
    assert_eq!(app(&h).ui.prepare.shape_preview.started, 0);
    let sn = snap(&mut h);
    let p = app(&h).ui.prepare.panel.clone().unwrap();
    assert_eq!(p.params(&sn).1["fit"], "boxes");
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.get_by_label(SHAPES).hover();
    h.run_plan();
    h.run_plan();
    assert!(says(&h, fit::PATTERN_ONLY));
}

// --------------------------------------------------------------------- a group

fn group(s: &SharedSession, ids: &[u64], frame: Rect, more: Value) -> u64 {
    let mut p = json!({ "ids": ids, "spacing_mm": 2.0,
        "frame": { "x": frame.x0, "y": frame.y0, "w": frame.width(), "h": frame.height() } });
    for (key, value) in more.as_object().unwrap() {
        p[key] = value.clone();
    }
    run(s, "group.auto_arrange", p)["group_id"]
        .as_u64()
        .unwrap()
}

fn fit_of(s: &SharedSession, g: u64) -> flatcraft_core::auto_arrange::Fit {
    let s = s.lock().unwrap();
    let node = s.doc().document.group_node(ObjectId(g)).unwrap();
    node.auto_arrange.as_ref().unwrap().fit
}

const FRAME: Rect = Rect::new(10.0, 10.0, 290.0, 290.0);

#[test]
fn a_group_goes_by_shape_in_its_section() {
    use flatcraft_core::auto_arrange::Fit;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let g = group(&s, &ids, FRAME, json!({}));
    select(&s, &ids);
    let mut h = window(&dir, &s);
    assert_eq!(fit_of(&s, g), Fit::Boxes, "a new group starts by boxes");
    let (was, steps) = (lies(&s), undo_len(&s));
    assert!(!says(&h, "shorter than by boxes."));
    h.get_by_label(SHAPES).click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!((fit_of(&s, g), undo_len(&s)), (Fit::Shapes, steps + 1));
    assert_ne!(lies(&s), was);
    assert!(says(&h, "% shorter than by boxes."));
    // The same again sends nothing.
    h.get_by_label(SHAPES).click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 1);
    run(&s, "edit.undo", json!({}));
    assert_eq!(lies(&s), was);
    h.run_plan();
    assert!(!says(&h, "shorter than by boxes."));

    // Rows go by boxes.
    let grid = json!({ "group_id": g, "layout": "grid" });
    run(&s, "group.set_auto_arrange", grid);
    h.run_plan();
    assert!(common::prepare::disabled(&h, SHAPES));
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.get_by_label(SHAPES).hover();
    h.run_plan();
    h.run_plan();
    assert!(says(&h, section::GRID_BY_BOXES));
}

/// The groups what they save is worked out for, and how often that was started.
fn saving(h: &mut AppHarness) -> (Option<u64>, u64) {
    let of = snap(h).group_saved.map(|(g, _)| g);
    (of, app(h).ui.prepare.group_saving.started)
}

/// With 300 members too it is worked out beside the window, once per change.
#[test]
fn what_a_large_group_saves_is_worked_out_beside_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let first = shape(&s, [6.0, 6.0], [10.0, 10.0], "M0 0H3V7H10V10H0Z");
    let params = json!({
        "id": first, "count": 299, "layout": { "grid": { "columns": 20 } },
        "gap_x_mm": 0.0, "gap_y_mm": 0.0,
    });
    run(&s, "object.copies", params);
    let ids: Vec<u64> = lies(&s).into_keys().collect();
    let mut h = window(&dir, &s);
    let gate = Opens(Arc::default());
    let at = Arc::clone(&gate.0);
    let saving_of = &mut app_mut(&mut h).ui.prepare.group_saving;
    saving_of.set_work(move |session, doc_id, group| {
        at.wait();
        group_saving::work_out(session, doc_id, group)
    });
    let more = json!({ "fit": "shapes" });
    let g = group(&s, &ids, FRAME, more);
    let node = |s: &SharedSession| {
        let s = s.lock().unwrap();
        let node = s.doc().document.group_node(ObjectId(g)).unwrap();
        node.auto_arrange.clone().unwrap()
    };
    assert_eq!(node(&s).why_boxes, None, "it is by shape");
    select(&s, &ids);
    let frames = h.ctx.cumulative_pass_nr();
    for _ in 0..30 {
        h.step();
        assert!(s.try_lock().is_ok(), "the design is free");
    }
    assert!(h.ctx.cumulative_pass_nr() >= frames + 30);
    assert_eq!(saving(&mut h), (Some(g), 1));
    assert!(says(&h, WORKING));
    gate.0.open();
    wait_for_workers(&mut h);
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(saving(&mut h), (Some(g), 1), "once");
    assert!(says(&h, "by boxes.") && !says(&h, WORKING));
    // A change works it out again.
    run(
        &s,
        "group.set_auto_arrange",
        json!({ "group_id": g, "spacing_mm": 3.0 }),
    );
    h.step();
    wait_for_workers(&mut h);
    assert_eq!(saving(&mut h).1, 2);
}

/// A worker that failed is not started again in every frame, only once
/// something changed.
#[test]
fn a_saving_that_failed_is_not_worked_out_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let g = group(&s, &ids, FRAME, json!({ "fit": "shapes" }));
    let mut h = window(&dir, &s);
    for panics in [true, false] {
        let saving_of = &mut app_mut(&mut h).ui.prepare.group_saving;
        saving_of.set_work(move |_, _, _| match panics {
            true => std::panic::resume_unwind(Box::new("it broke")),
            false => None,
        });
        let before = saving_of.started;
        select(&s, &ids);
        run(
            &s,
            "object.move",
            json!({ "ids": ids, "dx_mm": 1.0, "dy_mm": 0.0 }),
        );
        h.step();
        wait_for_workers(&mut h);
        for _ in 0..10 {
            h.step();
        }
        assert_eq!(saving(&mut h), (Some(g), before + 1), "panics: {panics}");
        assert!(!says(&h, WORKING), "the line goes");
    }
    let saving_of = &mut app_mut(&mut h).ui.prepare.group_saving;
    saving_of.set_work(group_saving::work_out);
    run(
        &s,
        "object.move",
        json!({ "ids": ids, "dx_mm": 1.0, "dy_mm": 0.0 }),
    );
    h.step();
    wait_for_workers(&mut h);
    assert!(matches!(snap(&mut h).group_saved, Some((_, Some(Some(_))))));
}

/// What a group inside saves is not said of the one around it.
#[test]
fn a_group_in_a_group_has_its_own_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let inner = group(&s, &ids, FRAME, json!({ "fit": "shapes" }));
    let mut h = window(&dir, &s);
    select(&s, &ids);
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(saving(&mut h), (Some(inner), 1));
    assert!(says(&h, "% shorter than by boxes."));
    let more = shape(&s, [6.0, 6.0], [10.0, 10.0], "M0 0H10V10H0Z");
    let mut all = ids.clone();
    all.push(more);
    run(&s, "object.group", json!({ "ids": all }));
    select(&s, &all);
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(saving(&mut h).0, None);
    assert!(!says(&h, "% shorter than by boxes."));
    // The one inside still says it.
    select(&s, &ids);
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(saving(&mut h).0, Some(inner));
}

/// Other earlier cuts are other places by boxes, also without a change of the
/// design.
#[test]
fn what_a_group_saves_follows_the_earlier_cuts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    jobs::bench(&s);
    let cut = jobs::job(&s, "Bar", [10.0, 200.0, 60.0, 20.0]);
    let ids = bays(&s);
    let g = group(&s, &ids, FRAME, json!({ "fit": "shapes" }));
    select(&s, &ids);
    let mut h = window(&dir, &s);
    assert_eq!(saving(&mut h), (Some(g), 1));
    let revision = s.lock().unwrap().doc().revision();
    jobs::tick(&s, &[&cut]);
    jobs::switch(&s, true);
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(s.lock().unwrap().doc().revision(), revision, "a tick only");
    assert!(saving(&mut h).1 > 1);
    let doc = s.lock().unwrap().doc().id();
    let now = group_saving::work_out(&s, doc, g).unwrap().1;
    assert_eq!(snap(&mut h).group_saved, Some((g, Some(now))));
}

#[test]
fn a_group_that_is_too_large_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let gear = |n: u32| {
        let k = 20.0 + 0.2 * f64::from(n);
        let points = (0..200).map(|i| {
            let a = f64::from(i) * std::f64::consts::TAU / 200.0;
            let r = k / 2.0 - 0.6 * f64::from(i % 2);
            format!("{:.4} {:.4}", k / 2.0 + r * a.cos(), k / 2.0 + r * a.sin())
        });
        let d = format!("M{}Z", points.collect::<Vec<_>>().join("L"));
        shape(&s, [10.0, 10.0], [k, k], &d)
    };
    let ids: Vec<u64> = (0..70).map(gear).collect();
    let far = json!({ "spacing_mm": 100.0, "fit": "shapes" });
    group(&s, &ids, FRAME, far);
    select(&s, &ids);
    let h = window(&dir, &s);
    let why = flatcraft_core::auto_arrange::WhyBoxes::TooMuchWork;
    let text = fit::why_boxes(why);
    assert_eq!(
        text,
        "Too many shapes to do this by shape. Arranged by boxes."
    );
    assert!(says(&h, text));
}

#[test]
fn copies_stay_by_boxes_and_say_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = shape(&s, [10.0, 10.0], [40.0, 30.0], "M0 0H40V4H4V26H40V30H0Z");
    let frame = json!({ "x": 10.0, "y": 10.0, "w": 200.0, "h": 200.0 });
    run(&s, "group.auto_copy", json!({ "id": id, "frame": frame }));
    select(&s, &[id]);
    let mut h = window(&dir, &s);
    if h.query_by_label(SHAPES).is_none() {
        let all: Vec<u64> = lies(&s).into_keys().collect();
        select(&s, &all);
        h.run_plan();
    }
    assert!(common::prepare::disabled(&h, SHAPES));
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.get_by_label(SHAPES).hover();
    h.run_plan();
    h.run_plan();
    assert!(says(&h, section::COPIES_BY_BOXES));
}

// --------------------------------------------------------------------- weeding

/// Whether the job cuts one weed box around two of `ids` or more. All of them
/// together away from the edge of the mat, where a box has no room.
fn shares_a_box(s: &SharedSession, ids: &[u64]) -> bool {
    let away = json!({ "ids": ids, "dx_mm": 12.0, "dy_mm": 12.0 });
    run(s, "object.move", away);
    let plan = {
        let s = s.lock().unwrap();
        flatcraft_engine::job::build(&s).unwrap().plan
    };
    let of_a_box = flatcraft_path::weed::WEED_BOX_OBJECT;
    let boxes = plan.toolpaths.iter();
    let mut boxes = boxes.filter(|t| t.source.object == of_a_box).peekable();
    assert!(boxes.peek().is_some(), "no weed box");
    let bounds: Vec<_> = (ids.iter())
        .map(|id| common::prepare::bounds(s, *id))
        .collect();
    run(s, "edit.undo", json!({}));
    boxes.any(|t| {
        let at = |x: f64, y: f64| Rect::new(x, y, x, y);
        let around = t.points.iter().map(|p| at(p.x, p.y));
        let around = around.reduce(|a, b| a.union(b)).unwrap();
        let mm = |b: &Value, k: &str| b[k].as_f64().unwrap();
        let of = |b: &Value| Rect::new(mm(b, "x0"), mm(b, "y0"), mm(b, "x1"), mm(b, "y1"));
        let inside = bounds.iter().filter(|b| around.contains(of(b).center()));
        inside.count() > 1
    })
}

/// Three "C"s with a bar for the bay of each, with room for 10 mm around it.
fn wide_bays(s: &SharedSession) -> Vec<u64> {
    let mut all = Vec::new();
    for n in 0..3 {
        let x = 6.0 + 90.0 * f64::from(n);
        all.push(shape(s, [x, 6.0], [80.0, 60.0], "M0 0H80V8H8V52H80V60H0Z"));
        all.push(shape(s, [x, 120.0], [60.0, 20.0], "M0 0H60V20H0Z"));
    }
    all
}

/// One weed box per object, `margin` around it.
fn weed(s: &SharedSession, margin: f64) {
    let p = json!({ "box": true, "per_object": true, "margin_mm": margin });
    run(s, "job.set_weeding", p);
}

/// Arrange once by shape through the card, `spacing` apart.
fn by_shape(h: &mut AppHarness, s: &SharedSession, ids: &[u64], spacing: f64) {
    select(s, ids);
    h.run_plan();
    open(h);
    values(h).set("arrange.auto", "spacing_mm", spacing);
    pick(h, SHAPES);
    wait_for_workers(h);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_plan();
    wait_for_workers(h);
}

fn together(h: &mut AppHarness) -> bool {
    snap(h).weed_boxes_together
}

/// The note is there when by shape is why the job cuts one weed box around
/// several objects: by boxes, at the same distance, each has its own.
#[test]
fn weed_boxes_that_run_together_are_said() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = wide_bays(&s);
    let mut h = window(&dir, &s);
    for (margin, spacing, own_by_boxes) in [(2.0, 5.0, false), (2.0, 10.0, true), (3.0, 5.0, false)]
    {
        let what = format!("margin {margin}, distance {spacing}");
        weed(&s, margin);
        let p = json!({ "ids": ids, "spacing_mm": spacing, "fit": "boxes" });
        run(&s, "arrange.auto", p);
        h.run_plan();
        assert_eq!(!shares_a_box(&s, &ids), own_by_boxes, "{what}");
        assert!(!together(&mut h), "{what}");
        by_shape(&mut h, &s, &ids, spacing);
        assert!(shares_a_box(&s, &ids), "{what}");
        assert_eq!(together(&mut h), own_by_boxes, "{what}");
    }
    // It goes by the margin of now.
    by_shape(&mut h, &s, &ids, 10.0);
    weed(&s, 2.0);
    h.run_plan();
    assert!(together(&mut h));
    common::show_job(&mut h);
    if !says(&h, settings::WEED_BOXES_TOGETHER) {
        h.get_by_role_and_label(Role::Button, "Weeding").click();
        h.run_plan();
    }
    assert!(says(&h, settings::WEED_BOXES_TOGETHER));
    weed(&s, 3.0);
    h.run_plan();
    assert!(!together(&mut h));
    // A pen weeds nothing.
    weed(&s, 2.0);
    h.run_plan();
    assert!(together(&mut h));
    run(&s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    h.run_plan();
    assert!(!together(&mut h));
}

/// It is true for the places by shape and nothing else, in its own project.
#[test]
fn the_note_on_weed_boxes_goes_with_the_places() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = wide_bays(&s);
    weed(&s, 2.0);
    let mut h = window(&dir, &s);
    by_shape(&mut h, &s, &ids, 10.0);
    assert!(together(&mut h));
    run(&s, "edit.undo", json!({}));
    h.run_plan();
    assert!(!together(&mut h), "taken back");
    run(&s, "edit.redo", json!({}));
    h.run_plan();
    assert!(together(&mut h));

    // Another project, arranged by boxes, says nothing and forgets nothing.
    let first = s.lock().unwrap().doc().id();
    run(&s, "document.new", json!({}));
    let others = wide_bays(&s);
    weed(&s, 2.0);
    h.run_plan();
    assert!(!together(&mut h));
    let p = json!({ "ids": others, "spacing_mm": 10.0 });
    run(&s, "arrange.auto", p);
    h.run_plan();
    assert!(!together(&mut h));
    run(&s, "document.switch", json!({ "doc_id": first }));
    h.run_plan();
    assert!(together(&mut h));

    // Moved by hand.
    let by = json!({ "ids": [ids[0]], "dx_mm": 0.5, "dy_mm": 0.0 });
    run(&s, "object.move", by);
    h.run_plan();
    assert!(!together(&mut h));
}

/// Objects that packed as one item lie as they would by boxes, and what did not
/// fit lies where it was: neither is due to by shape.
#[test]
fn the_note_on_weed_boxes_counts_only_what_by_shape_did() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let square = "M0 0H20V20H0Z";
    let a = shape(&s, [20.0, 20.0], [20.0, 20.0], square);
    let b = shape(&s, [43.0, 20.0], [20.0, 20.0], square);
    let far = shape(&s, [20.0, 100.0], [20.0, 20.0], square);
    let p = json!({ "ids": [far], "distance_mm": 2.0 });
    let around = run(&s, "object.offset", p)["created"][0].as_u64().unwrap();
    weed(&s, 2.0);
    let mut h = window(&dir, &s);
    let mut note = |placed: &[u64], left: &[u64]| {
        let reply = json!({ "fit_used": "shapes", "placed": placed, "did_not_fit": left });
        let doc = s.lock().unwrap().doc().document.clone();
        let packed = Packed::of(&doc, &json!({ "spacing_mm": 10.0 }), &reply).unwrap();
        let id = s.lock().unwrap().doc().id();
        let all = &mut app_mut(&mut h).ui.prepare.packed_by_shape;
        all.insert(id, packed);
        together(&mut h)
    };
    assert!(note(&[a, b], &[]));
    assert!(note(&[a], &[]), "beside one that stays");
    assert!(!note(&[a], &[b]), "one did not fit");
    assert!(!note(&[around], &[]), "an outline and its shape");
    assert!(note(&[around, a, b], &[]));
}

#[test]
fn the_values_are_typed_as_ever() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = bays(&s);
    let mut h = card(&dir, &s, &ids);
    wait_until(&mut h, |app| app.ui.prepare.shape_preview.busy());
    type_into(&mut h, "Spacing", "3");
    wait_for_workers(&mut h);
    let p = app(&h).ui.prepare.panel.clone().unwrap();
    let sn = snap(&mut h);
    let params = p.params(&sn).1;
    assert_eq!(
        (&params["spacing_mm"], &params["fit"]),
        (&json!(3.0), &json!("shapes"))
    );
}
