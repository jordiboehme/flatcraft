//! Shape editing in the window: going inside an object (double-click,
//! Enter), leaving it (Escape, another selection, document or workspace,
//! Import, the object gone), Select all inside, the shape counts and the
//! ring of each drawn line.

mod common;
use common::RunPlan;
use common::prepare::*;
use common::*;

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::context_menu::Item;
use flatcraft::ui::inside;
use flatcraft::ui::menu_model::Cmd;
use flatcraft::ui::prepare::{self, ShapeCounts, Snapshot};
use flatcraft::ui::{Action, Workspace};
use flatcraft_core::document::{Object, ObjectId};
use flatcraft_core::geometry::{CutPath, Paint};
use flatcraft_core::shapes::ShapeRef;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

fn agent(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(id, params, Origin::Agent)
        .unwrap()
}

fn snap(h: &mut AppHarness) -> Snapshot {
    let ctx = h.ctx.clone();
    prepare::snapshot(app_mut(h), &ctx)
}

fn doc_id(s: &SharedSession) -> u64 {
    s.lock().unwrap().doc().id()
}

/// The object the window is inside, if any.
fn inside_id(h: &AppHarness) -> Option<u64> {
    app(h).ui.prepare.inside.as_ref().map(|i| i.id)
}

/// The picked shapes, as the snapshot finds them again.
fn picked(h: &mut AppHarness) -> Vec<ShapeRef> {
    snap(h).inside.map(|v| v.picked).unwrap_or_default()
}

fn shape(n: usize) -> ShapeRef {
    ShapeRef {
        shape: n,
        hole: None,
    }
}

/// Prepare on the Layout tab, 1 mm = 2 points, the donkey's middle at
/// the canvas centre.
fn rig(dir: &tempfile::TempDir, s: &SharedSession, donkey: u64) -> AppHarness {
    let mut h = harness(dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    known_view(&mut h, on_mat(s, donkey, 40.0, 25.0));
    h
}

/// The screen point of the donkey's own point `x`, `y`.
fn at(h: &AppHarness, s: &SharedSession, id: u64, x: f64, y: f64) -> Pos2 {
    app(h).ui.prepare.view.mm_to_screen(on_mat(s, id, x, y))
}

/// The body's fill, away from its holes.
const BODY: (f64, f64) = (60.0, 30.0);
/// The island in the eye.
const ISLAND: (f64, f64) = (15.0, 15.0);

/// A real double-click at `p`: two clicks 20 ms apart by the input clock,
/// one frame per press and release, well after any click before it, so
/// egui sees a double-click (not a triple) whatever the step time.
fn double_click(h: &mut AppHarness, p: Pos2) {
    h.event(Event::PointerMoved(p));
    h.run_plan();
    let mut t = h.ctx.input(|i| i.time) + 2.0;
    for _ in 0..2 {
        for pressed in [true, false] {
            t += 0.02;
            h.input_mut().time = Some(t);
            h.event(Event::PointerButton {
                pos: p,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            });
            h.step();
        }
    }
    h.run_plan();
}

/// One click at `p` with `modifiers` held.
fn click_with(h: &mut AppHarness, p: Pos2, modifiers: Modifiers) {
    h.event(Event::ModifiersChanged(modifiers));
    h.event(Event::PointerMoved(p));
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers,
        });
        h.step();
    }
    h.run_plan();
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_plan();
}

/// A donkey and a square, both on their own, the square well away.
fn donkey_and_square(dir: &tempfile::TempDir) -> (SharedSession, u64, u64) {
    let s = session(dir);
    let donkey = import_donkey(&s);
    let square = square_at(&s, 150.0);
    select(&s, &[]);
    (s, donkey, square)
}

#[test]
fn double_click_goes_one_level_deeper() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, square) = donkey_and_square(&dir);
    let g = run(&s, "object.group", json!({ "ids": [donkey, square] }))["group_id"]
        .as_u64()
        .unwrap();
    select(&s, &[]);
    let mut h = rig(&dir, &s, donkey);
    let body = at(&h, &s, donkey, BODY.0, BODY.1);
    let doc = doc_id(&s);

    // A Cmd-click picks the donkey alone and goes into its group, never
    // inside the donkey; a second one neither.
    for _ in 0..2 {
        click_with(&mut h, body, Modifiers::COMMAND);
        assert_eq!(selection(&s), vec![donkey]);
        assert_eq!(app(&h).ui.prepare.entered, Some((doc, g)));
        assert_eq!(inside_id(&h), None);
    }
    h.key_press(Key::Escape);
    h.run_plan();
    select(&s, &[]);
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.entered, None);

    // In a group not entered: the donkey alone, the group entered.
    double_click(&mut h, body);
    assert_eq!(selection(&s), vec![donkey]);
    assert_eq!(app(&h).ui.prepare.entered, Some((doc, g)));
    assert_eq!(inside_id(&h), None);
    // Its group entered: inside, with the shape under the pointer.
    double_click(&mut h, body);
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(selection(&s), vec![donkey]);
    assert_eq!(app(&h).ui.prepare.entered, Some((doc, g)));
    assert_eq!(picked(&mut h), vec![shape(1)]);

    // A donkey in no group: the first double-click goes inside.
    let plain = import_donkey(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [plain], "dx_mm": 0.0, "dy_mm": 120.0 }),
    );
    select(&s, &[]);
    h.run_plan();
    let island = at(&h, &s, plain, ISLAND.0, ISLAND.1);
    double_click(&mut h, island);
    assert_eq!(inside_id(&h), Some(plain));
    assert_eq!(selection(&s), vec![plain]);
    assert_eq!(picked(&mut h), vec![shape(2)]);
}

#[test]
fn escape_leaves_at_once_and_keeps_the_object_selected() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, square) = donkey_and_square(&dir);
    let g = run(&s, "object.group", json!({ "ids": [donkey, square] }))["group_id"]
        .as_u64()
        .unwrap();
    select(&s, &[]);
    let mut h = rig(&dir, &s, donkey);
    let body = at(&h, &s, donkey, BODY.0, BODY.1);
    double_click(&mut h, body);
    double_click(&mut h, body);
    assert_eq!(inside_id(&h), Some(donkey));
    let sn = snap(&mut h);
    let group = sn.tree.group(ObjectId(g)).unwrap().name.clone();
    let shown = sn.inside.unwrap();
    assert_eq!(shown.breadcrumb, format!("{group} > donkey"));
    assert_eq!((shown.hidden, shown.linked), (0, false));

    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    assert_eq!(selection(&s), vec![donkey]);
    assert_eq!(app(&h).ui.prepare.entered, Some((doc_id(&s), g)));

    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.entered, None);
    assert_eq!(selection(&s), vec![donkey, square]);
}

#[test]
fn another_selection_document_or_import_leaves() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    let doc = doc_id(&s);
    // A document switch fits the view again: the point is read each time.
    let go_in = |h: &mut AppHarness| {
        let body = at(h, &s, donkey, BODY.0, BODY.1);
        double_click(h, body);
    };

    // An agent selects another object.
    go_in(&mut h);
    assert_eq!(inside_id(&h), Some(donkey));
    agent(&s, "object.select", json!({ "ids": [square] }));
    h.run_plan();
    assert_eq!(inside_id(&h), None);

    // Another document.
    go_in(&mut h);
    assert_eq!(inside_id(&h), Some(donkey));
    run(&s, "document.new", json!({}));
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    run(&s, "document.switch", json!({ "doc_id": doc }));
    h.run_plan();
    known_view(&mut h, on_mat(&s, donkey, 40.0, 25.0));

    // Another workspace.
    go_in(&mut h);
    assert_eq!(inside_id(&h), Some(donkey));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    to_layout(&mut h);

    // Import, also when the file dialog is cancelled.
    go_in(&mut h);
    assert_eq!(inside_id(&h), Some(donkey));
    press(&mut h, Modifiers::COMMAND, Key::I);
    assert_eq!(inside_id(&h), None);

    // The object deleted.
    go_in(&mut h);
    assert_eq!(inside_id(&h), Some(donkey));
    run(&s, "object.delete", json!({ "ids": [donkey] }));
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    run(&s, "edit.undo", json!({}));
    h.run_plan();

    // Right after going in, before its own selection landed, the mode
    // stays: the selection is checked once it named the object.
    select(&s, &[square]);
    h.run_plan();
    inside::enter(&mut app_mut(&mut h).ui.prepare, doc, donkey, Vec::new());
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert!(!app(&h).ui.prepare.inside.as_ref().unwrap().confirmed);
    // An agent selects that same object: still inside, now confirmed.
    agent(&s, "object.select", json!({ "ids": [donkey] }));
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert!(app(&h).ui.prepare.inside.as_ref().unwrap().confirmed);
    // Then another one: it leaves.
    agent(&s, "object.select", json!({ "ids": [square] }));
    h.run_plan();
    assert_eq!(inside_id(&h), None);
}

#[test]
fn a_click_on_the_empty_mat_inside_only_clears_the_pick() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    let p = at(&h, &s, donkey, BODY.0, BODY.1);
    double_click(&mut h, p);
    assert_eq!(picked(&mut h), vec![shape(1)]);

    let empty = at(&h, &s, donkey, 40.0, 100.0);
    click_with(&mut h, empty, Modifiers::NONE);
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), Vec::<ShapeRef>::new());
    assert_eq!(selection(&s), vec![donkey]);

    double_click(&mut h, empty);
    assert_eq!(inside_id(&h), None);
    assert_eq!(selection(&s), vec![donkey]);
}

#[test]
fn undo_inside_drops_a_pick_that_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dir.path().join("donkey.svg");
    std::fs::write(&file, DONKEY).unwrap();
    let donkey = import_file(&s, &file);
    run(
        &s,
        "shape.move",
        json!({ "id": donkey, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    );
    select(&s, &[]);
    let mut h = rig(&dir, &s, donkey);
    let p = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
    double_click(&mut h, p);
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), vec![shape(2)]);

    // Undo and redo of the move: the island is found again by its key.
    run(&s, "edit.undo", json!({}));
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), vec![shape(2)]);
    run(&s, "edit.redo", json!({}));
    h.run_plan();
    assert_eq!(picked(&mut h), vec![shape(2)]);

    // The file without the island: the pick goes, the mode stays.
    let other = dir.path().join("no-island.svg");
    std::fs::write(
        &other,
        DONKEY.replace(r##"<path d="M10 10H20V20H10Z" fill="#000"/>"##, ""),
    )
    .unwrap();
    run(&s, "object.relink", json!({ "id": donkey, "path": other }));
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), Vec::<ShapeRef>::new());
    assert!(
        app(&h)
            .ui
            .prepare
            .inside
            .as_ref()
            .unwrap()
            .picked
            .is_empty()
    );

    // Undo brings the island back, and it can be picked again.
    run(&s, "edit.undo", json!({}));
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    let p = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
    double_click(&mut h, p);
    assert_eq!(picked(&mut h), vec![shape(2)]);
}

/// A halftone-like design: `n` x `n` squares 3 mm wide, 4 mm apart, each
/// with a square hole: `n * n` shapes, twice as many rings.
fn dense_squares(n: usize) -> String {
    let mut svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{w}mm" viewBox="0 0 {w} {w}">"#,
        w = n * 4
    );
    for i in 0..n {
        for j in 0..n {
            let (x, y) = (i * 4, j * 4);
            svg.push_str(&format!(
                r##"<path fill="#000" fill-rule="evenodd" d="M{x} {y}h3v3h-3Z M{a} {b}h1v1h-1Z"/>"##,
                a = x + 1,
                b = y + 1
            ));
        }
    }
    svg.push_str("</svg>");
    svg
}

/// Cmd+A inside a design of 5,625 shapes (11,250 rings), then a nudge: every shape
/// gets an edit. Returns the time of the nudge the arrow key sends (with its end
/// pass) and the next snapshot (the view built again, the picks found again, the
/// counts): 14 ms in a debug build, 1.1 s before the edits were looked up per pass.
/// Drawing the rings is not timed, it does not depend on the edits.
fn nudge_every_shape_of_a_dense_design() -> std::time::Duration {
    // Timed: the nudge the arrow key sends (with
    // its end pass) and the next snapshot (the view built again, the picks
    // found again, the counts): 14 ms in a debug build, 1.1 s before
    // the edits were looked up per pass. Drawing the rings is
    // not timed, it does not depend on the edits.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = run(
        &s,
        "object.import_svg",
        json!({ "svg": dense_squares(75), "name": "dots" }),
    )["id"]
        .as_u64()
        .unwrap();
    let mut h = rig(&dir, &s, id);
    select(&s, &[id]);
    // A big design's shapes are read off the window's thread.
    step_until(&mut h, "the shapes read", |h| {
        app(h).ui.prepare.cache.building() == 0
    });
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(inside_id(&h), Some(id));
    press(&mut h, Modifiers::COMMAND, Key::A);
    let picks = picked(&mut h);
    assert_eq!(picks.len(), 5625);
    let edits = |s: &SharedSession| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(id))
            .unwrap()
            .shapes
            .as_ref()
            .map_or(0, |e| e.edits.len())
    };

    let refs: Vec<Value> = picks.iter().map(|r| json!({ "shape": r.shape })).collect();
    let t = std::time::Instant::now();
    run(
        &s,
        "shape.move",
        json!({ "id": id, "shapes": refs, "dx_mm": 0.1 }),
    );
    let after = picked(&mut h);
    let took = t.elapsed();
    assert_eq!(after, picks);
    assert_eq!(edits(&s), picks.len());

    // The arrow key moves them all too, and keeps them picked.
    let steps = undo_len(&s);
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(picked(&mut h), picks);
    assert_eq!(edits(&s), picks.len());
    took
}

#[test]
fn a_nudge_of_every_shape_of_a_dense_design_edits_every_shape() {
    nudge_every_shape_of_a_dense_design();
}

#[test]
#[ignore = "speed test, run by hand: cargo test -p flatcraft --test shapes -- --ignored"]
fn a_nudge_of_every_shape_of_a_dense_design_is_quick() {
    let limit = if cfg!(debug_assertions) { 200 } else { 40 };
    let took = nudge_every_shape_of_a_dense_design();
    assert!(took.as_millis() <= limit, "{took:?}");
}

#[test]
fn select_all_inside_picks_every_shape() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    let all = vec![shape(1), shape(2), shape(3)];
    let go_inside = |h: &mut AppHarness| {
        select(&s, &[donkey]);
        h.run_plan();
        press(h, Modifiers::NONE, Key::Enter);
        assert_eq!(inside_id(h), Some(donkey));
        assert_eq!(picked(h), Vec::<ShapeRef>::new());
    };

    // The key.
    go_inside(&mut h);
    let steps = undo_len(&s);
    press(&mut h, Modifiers::COMMAND, Key::A);
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), all);
    assert_eq!(selection(&s), vec![donkey]);
    assert_eq!(undo_len(&s), steps);
    // Outside it selects every object.
    h.key_press(Key::Escape);
    h.run_plan();
    press(&mut h, Modifiers::COMMAND, Key::A);
    assert_eq!(selection(&s), vec![donkey, square]);

    // The context menu of the empty mat: it stays inside.
    go_inside(&mut h);
    let empty = at(&h, &s, donkey, 40.0, 100.0);
    h.event(Event::PointerMoved(empty));
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: empty,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    let sn = snap(&mut h);
    assert_eq!(
        Item::SelectAll.card_text(&sn, &[]),
        "Inside an object: pick every shape."
    );
    let name = format!(
        "{} {}",
        Item::SelectAll.label(),
        Item::SelectAll.hint().unwrap()
    );
    h.get_by_role(Role::Menu).get_by_label(&name).click();
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), all);
    assert_eq!(selection(&s), vec![donkey]);
    h.key_press(Key::Escape);
    h.run_plan();
    h.key_press(Key::Escape);
    h.run_plan();

    // The menu bar.
    go_inside(&mut h);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Menu(Cmd::SelectAll)]);
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), all);
    assert_eq!(selection(&s), vec![donkey]);
}

#[test]
fn enter_goes_inside_the_selected_object() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    select(&s, &[donkey]);
    h.run_plan();
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), Vec::<ShapeRef>::new());
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    assert_eq!(selection(&s), vec![donkey]);

    // With the X field focused, Enter only commits the field.
    h.get_by_label("X (mm)").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    for c in "33".chars() {
        h.event(Event::Text(c.to_string()));
    }
    h.run_plan();
    press(&mut h, Modifiers::NONE, Key::Enter);
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    assert!((bounds(&s, donkey)["x0"].as_f64().unwrap() - 33.0).abs() < 1e-6);

    // Two objects: nothing.
    select(&s, &[donkey, square]);
    h.run_plan();
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(inside_id(&h), None);
}

/// The shape counts of many objects survive a rescale of all of them:
/// their rings are not read again, however many objects there are.
#[test]
fn a_rescale_of_many_objects_reads_no_rings_again() {
    use flatcraft_engine::shapes::index::computed_here;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids: Vec<u64> = (0..20).map(|_| import_donkey(&s)).collect();
    let mut h = rig(&dir, &s, ids[0]);
    h.run_plan();
    for id in &ids {
        assert_eq!(snap(&mut h).object(*id).unwrap().shapes.unwrap().count, 3);
    }
    run(&s, "object.scale", json!({ "ids": ids, "factor": 1.1 }));
    let before = computed_here();
    h.run_plan();
    let sn = snap(&mut h);
    for id in &ids {
        let o = sn.object(*id).unwrap();
        assert!(!o.shapes_pending);
        assert_eq!(o.shapes.unwrap().count, 3);
    }
    assert_eq!(computed_here(), before);
}

#[test]
fn objects_know_their_shape_counts() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    let counts = |h: &mut AppHarness, id: u64| snap(h).object(id).unwrap().shapes;
    let c = |count, shown, edited, hidden| {
        Some(ShapeCounts {
            count,
            shown,
            edited,
            hidden,
        })
    };
    assert_eq!(counts(&mut h, donkey), c(3, 3, 0, 0));
    assert_eq!(counts(&mut h, square), c(1, 1, 0, 0));
    run(
        &s,
        "shape.move",
        json!({ "id": donkey, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    );
    run(
        &s,
        "shape.hide",
        json!({ "id": donkey, "shapes": [{ "shape": 3 }] }),
    );
    h.run_plan();
    assert_eq!(counts(&mut h, donkey), c(3, 2, 1, 1));
    // The island hidden with the hole that holds it counts once, and it
    // is no longer shown.
    run(
        &s,
        "shape.hide",
        json!({ "id": donkey, "shapes": [{ "shape": 1, "hole": 1 }] }),
    );
    h.run_plan();
    assert_eq!(counts(&mut h, donkey), c(3, 1, 1, 2));
    // Each drawn line knows its base ring: the map has one per subpath.
    let sn = snap(&mut h);
    let o = sn.object(square).unwrap();
    assert_eq!(o.shape.ring_map.as_deref(), Some(&vec![vec![0]]));
    // With the eye, its island and the line hidden, the edited geometry
    // draws the body and the belly: its lines name those base rings.
    let index = {
        let g = s.lock().unwrap();
        let o = g.doc().document.get(ObjectId(donkey)).unwrap();
        flatcraft_engine::shapes::view::index_now(o)
    };
    let ring_at = |x: f64, y: f64| {
        index
            .rings
            .iter()
            .position(|r| r.bounds.contains(kurbo::Point::new(x, y)) && r.bounds.width() < 30.0)
            .unwrap()
    };
    let belly = ring_at(40.0, 43.0);
    let body = (0..index.rings.len())
        .max_by(|a, b| {
            let w = |r: &usize| index.rings[*r].bounds.width();
            w(a).total_cmp(&w(b))
        })
        .unwrap();
    let o = sn.object(donkey).unwrap();
    let map = o.shape.ring_map.clone().unwrap();
    let mut drawn: Vec<usize> = o.shape.lines.iter().map(|l| map[l.path][l.ring]).collect();
    drawn.sort_unstable();
    let mut want = vec![body, belly];
    want.sort_unstable();
    assert_eq!(drawn, want);
}

/// The lines of one path, with the ring each says it is.
fn rings_of(d: &str) -> Vec<usize> {
    let path = kurbo::BezPath::from_svg(d).unwrap();
    let geometry = vec![CutPath {
        path,
        color: None,
        label: None,
        paint: Paint::default(),
    }];
    let bounds = flatcraft_core::geometry::bounds(&geometry).unwrap();
    let o = Object::shape_only(
        Arc::new(geometry),
        bounds,
        Default::default(),
        Default::default(),
    );
    let input = prepare::ShapeInput::of(&o, Default::default());
    prepare::build_shape(&input)
        .lines
        .iter()
        .map(|l| l.ring)
        .collect()
}

#[test]
fn build_shape_lines_know_their_ring() {
    assert_eq!(rings_of("M0 0L10 0L10 10Z L5 20"), vec![0, 1]);
    // A lone MoveTo is no subpath.
    assert_eq!(rings_of("M0 0 M5 5L10 5"), vec![0]);
    // A zero-length subpath draws nothing and keeps its number.
    assert_eq!(rings_of("M0 0L0 0 M5 5L10 5"), vec![1]);
}

/// How many times the window built the shapes view of the object inside
/// from its rings and edits.
fn view_builds(h: &AppHarness) -> usize {
    app(h)
        .ui
        .prepare
        .inside_view
        .as_ref()
        .map_or(0, |c| c.builds())
}

#[test]
fn moving_the_object_inside_only_places_its_view_again() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    select(&s, &[donkey]);
    h.run_plan();
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(inside_id(&h), Some(donkey));
    let before = snap(&mut h).inside.unwrap().view;
    let builds = view_builds(&h);
    assert!(builds >= 1);

    // An agent nudges it ten times: the rings follow, nothing is built
    // from the rings again.
    for _ in 0..10 {
        agent(
            &s,
            "object.move",
            json!({ "ids": [donkey], "dx_mm": 0.5, "dy_mm": 0.0 }),
        );
        h.run_plan();
    }
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(view_builds(&h), builds);
    let after = snap(&mut h).inside.unwrap().view;
    for (a, b) in before.rings.iter().zip(&after.rings) {
        for (p, q) in a.points.iter().zip(&b.points) {
            assert!((q.x - p.x - 5.0).abs() < 1e-9 && (q.y - p.y).abs() < 1e-9);
        }
    }
    let island = on_mat(&s, donkey, ISLAND.0, ISLAND.1);
    assert_eq!(after.pick_at(island, 0.5), Some(shape(2)));

    // A shape edit builds it again.
    run(
        &s,
        "shape.hide",
        json!({ "id": donkey, "shapes": [{ "shape": 3 }] }),
    );
    h.run_plan();
    assert_eq!(view_builds(&h), builds + 1);
}

#[test]
fn going_inside_waits_for_the_object_to_be_selected_alone() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    let doc = doc_id(&s);
    let go_inside = Action::GoInside {
        doc_id: doc,
        id: donkey,
        at_mm: on_mat(&s, donkey, BODY.0, BODY.1),
        reach_mm: 1.0,
    };
    let ctx = h.ctx.clone();

    // An agent picked another object between the double-click and going
    // in: the window stays outside.
    select(&s, &[square]);
    app_mut(&mut h).apply(&ctx, vec![go_inside.clone()]);
    assert_eq!(inside_id(&h), None);
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    assert_eq!(selection(&s), vec![square]);

    // The object alone: inside at once, and the selection is checked from
    // then on.
    select(&s, &[donkey]);
    app_mut(&mut h).apply(&ctx, vec![go_inside]);
    let i = app(&h).ui.prepare.inside.clone().unwrap();
    assert_eq!((i.id, i.confirmed), (donkey, true));
    assert_eq!(picked(&mut h), vec![shape(1)]);
}

// ------------------------------------------------- picking and drawing inside

fn hole(shape: usize, hole: usize) -> ShapeRef {
    ShapeRef {
        shape,
        hole: Some(hole),
    }
}

/// Puts the donkey's own point `x`, `y` at the canvas centre, at `px` points
/// per mm.
fn view_at(h: &mut AppHarness, s: &SharedSession, id: u64, x: f64, y: f64, px: f32) {
    let mm = on_mat(s, id, x, y);
    let rect = app(h).ui.prepare.canvas_rect;
    let p = &mut app_mut(h).ui.prepare;
    p.view = flatcraft::ui::canvas::CanvasView {
        offset: rect.center().to_vec2() - egui::vec2(mm.x as f32, mm.y as f32) * px,
        px_per_mm: px,
    };
    p.fit_pending = false;
    h.run_plan();
}

/// Selects `id` alone and goes inside it with Enter, nothing picked.
fn go_inside(h: &mut AppHarness, s: &SharedSession, id: u64) {
    select(s, &[id]);
    h.run_plan();
    press(h, Modifiers::NONE, Key::Enter);
    assert_eq!(inside_id(h), Some(id));
}

/// What `object.shapes {at_mm}` gives at the object's own point `x`, `y`:
/// each shape with its listed holes.
fn command_pick(s: &SharedSession, id: u64, x: f64, y: f64) -> Vec<(u64, Vec<u64>)> {
    let p = on_mat(s, id, x, y);
    let reply = run(s, "object.shapes", json!({ "id": id, "at_mm": [p.x, p.y] }));
    reply["shapes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|sh| {
            let holes = sh["holes"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| h["hole"].as_u64().unwrap())
                .collect();
            (sh["shape"].as_u64().unwrap(), holes)
        })
        .collect()
}

/// The square, moved to sit 10 mm right of the donkey, top aligned.
fn square_beside(s: &SharedSession, donkey: u64) -> u64 {
    let square = import_square(s);
    let d = bounds(s, donkey);
    let q = bounds(s, square);
    run(
        s,
        "object.move",
        json!({
            "ids": [square],
            "dx_mm": d["x1"].as_f64().unwrap() + 10.0 - q["x0"].as_f64().unwrap(),
            "dy_mm": d["y0"].as_f64().unwrap() - q["y0"].as_f64().unwrap(),
        }),
    );
    select(s, &[]);
    square
}

/// The texts painted inside the banner, in the order they were painted.
fn banner_texts(h: &AppHarness) -> Vec<String> {
    let banner = app(h).ui.prepare.banner_rect.expect("a banner");
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if banner.contains(t.pos) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect()
}

/// The painted lines (paths and dashes) that lie within `area` (screen).
fn lines_within(h: &AppHarness, area: egui::Rect) -> Vec<(egui::Rect, egui::Color32, f32)> {
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Path(p) => {
                let colour = match p.stroke.color {
                    egui::epaint::ColorMode::Solid(c) => c,
                    _ => egui::Color32::TRANSPARENT,
                };
                Some((egui::Rect::from_points(&p.points), colour, p.stroke.width))
            }
            egui::Shape::LineSegment { points, stroke } => {
                Some((egui::Rect::from_points(&points), stroke.color, stroke.width))
            }
            _ => None,
        })
        .filter(|(r, ..)| area.contains_rect(*r))
        .collect()
}

/// The screen box of the donkey's own box `x0`, `y0` .. `x1`, `y1`.
fn screen_box(
    h: &AppHarness,
    s: &SharedSession,
    id: u64,
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
) -> egui::Rect {
    egui::Rect::from_two_pos(at(h, s, id, x0, y0), at(h, s, id, x1, y1))
}

#[test]
fn the_window_and_object_shapes_pick_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    view_at(&mut h, &s, donkey, 40.0, 25.0, 4.0);
    go_inside(&mut h, &s, donkey);
    // Every point is at least 2 mm from every line. (15,7) lies in the
    // eye, a filled path of its own: hole 1 alone.
    let cases = [
        ((50.0, 20.0), vec![shape(1)], vec![(1, vec![1, 2])]),
        ((15.0, 7.0), vec![hole(1, 1)], vec![(1, vec![1])]),
        ((15.0, 15.0), vec![shape(2)], vec![(2, vec![])]),
        ((40.0, 43.0), vec![hole(1, 2)], vec![(1, vec![2])]),
    ];
    for ((x, y), window, command) in cases {
        let p = at(&h, &s, donkey, x, y);
        click_with(&mut h, p, Modifiers::NONE);
        assert_eq!(picked(&mut h), window, "window at {x},{y}");
        assert_eq!(
            command_pick(&s, donkey, x, y),
            command,
            "command at {x},{y}"
        );
        assert_eq!(inside_id(&h), Some(donkey));
        assert_eq!(selection(&s), vec![donkey]);
    }
    // Shift adds and removes.
    let p = at(&h, &s, donkey, 15.0, 15.0);
    click_with(&mut h, p, Modifiers::SHIFT);
    assert_eq!(picked(&mut h), vec![hole(1, 2), shape(2)]);
    click_with(&mut h, p, Modifiers::SHIFT);
    assert_eq!(picked(&mut h), vec![hole(1, 2)]);

    // Two squares sharing a line, the first hidden: on the shared line
    // the shown one is picked, by the window and by the command.
    let twins = s
        .lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "name": "twins", "svg": r##"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10"><path d="M0 0H10V10H0Z" fill="#000"/><path d="M10 0H20V10H10Z" fill="#000"/></svg>"## }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "shape.hide",
        json!({ "id": twins, "shapes": [{ "shape": 1 }] }),
    );
    view_at(&mut h, &s, twins, 10.0, 5.0, 4.0);
    go_inside(&mut h, &s, twins);
    let p = at(&h, &s, twins, 10.0, 5.0);
    click_with(&mut h, p, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![shape(2)]);
    assert_eq!(command_pick(&s, twins, 10.0, 5.0), vec![(2, vec![])]);
}

#[test]
fn a_click_on_another_object_leaves_and_selects_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let donkey = import_donkey(&s);
    let square = square_beside(&s, donkey);
    let mut h = rig(&dir, &s, donkey);
    view_at(&mut h, &s, donkey, 60.0, 25.0, 2.0);
    let square_box = screen_bounds(&h, &s, square);
    let on_square = square_box.center();
    assert!(app(&h).ui.prepare.canvas_rect.contains(on_square));
    // Outside, the square is drawn as one solid line.
    let dashes = |h: &AppHarness| {
        lines_within(h, square_box.expand(2.0))
            .into_iter()
            .filter(|(r, c, _)| r.width().max(r.height()) < square_box.width() / 2.0 && c.a() < 255)
            .count()
    };
    assert_eq!(dashes(&h), 0);

    // Inside the donkey: the square waits, faint and dashed, its row
    // dimmed with the reason; a drag over it from the empty mat picks
    // nothing.
    go_inside(&mut h, &s, donkey);
    assert!(dashes(&h) > 4);
    h.get_by_role_and_label(Role::Button, "square").hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(&flatcraft::ui::objects::waits_why("donkey"))
            .next()
            .is_some()
    );
    let empty = at(&h, &s, donkey, 40.0, 100.0);
    drag(&mut h, empty, on_square + egui::vec2(40.0, 40.0));
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(selection(&s), vec![donkey]);
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(inside_id(&h), None);

    for mods in [Modifiers::NONE, Modifiers::SHIFT] {
        go_inside(&mut h, &s, donkey);
        h.hover_at(on_square);
        h.run_plan();
        assert!(
            banner_texts(&h).contains(&"Click: leave and pick 'square'".to_string()),
            "{:?}",
            banner_texts(&h)
        );
        click_with(&mut h, on_square, mods);
        assert_eq!(inside_id(&h), None, "{mods:?}");
        assert_eq!(selection(&s), vec![square], "{mods:?}");
    }
}

#[test]
fn hover_outlines_what_a_click_picks() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    go_inside(&mut h, &s, donkey);
    let accent = app(&h).tokens.accent_layout;
    let eye = screen_box(&h, &s, donkey, 5.0, 5.0, 25.0, 25.0);
    let hovered = |h: &AppHarness| {
        lines_within(h, eye.expand(2.0))
            .into_iter()
            .any(|(r, c, w)| {
                c == accent
                    && w == 1.5
                    && (r.min - eye.min).length() < 2.0
                    && (r.max - eye.max).length() < 2.0
            })
    };
    assert!(!hovered(&h));

    h.hover_at(at(&h, &s, donkey, 15.0, 7.0));
    h.run_plan();
    assert!(banner_texts(&h).contains(&"Click: hole 1 of shape 1".to_string()));
    assert!(hovered(&h));

    h.hover_at(at(&h, &s, donkey, 40.0, 100.0));
    h.run_plan();
    assert!(banner_texts(&h).contains(&"Click: clear the pick".to_string()));
    assert!(!hovered(&h));

    h.hover_at(at(&h, &s, donkey, 15.0, 15.0));
    h.run_plan();
    assert!(banner_texts(&h).contains(&"Click: shape 2".to_string()));
}

/// The donkey and the square in "Group 1", nothing selected.
fn grouped_donkey(dir: &tempfile::TempDir) -> (SharedSession, u64, u64) {
    let s = session(dir);
    let donkey = import_donkey(&s);
    let square = square_beside(&s, donkey);
    run(&s, "object.group", json!({ "ids": [donkey, square] }));
    select(&s, &[]);
    (s, donkey, square)
}

#[test]
fn breadcrumb_segments_and_the_ghost() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, square) = grouped_donkey(&dir);
    let mut h = rig(&dir, &s, donkey);
    go_inside(&mut h, &s, donkey);
    let belly = at(&h, &s, donkey, 40.0, 43.0);
    click_with(&mut h, belly, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![hole(1, 2)]);

    // The object's name clears the pick and stays inside.
    h.get_by_role_and_label(Role::Button, "donkey").click();
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), Vec::<ShapeRef>::new());

    // The group's name leaves and picks the whole group.
    h.get_by_role_and_label(Role::Button, "Group 1").click();
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    assert_eq!(selection(&s), vec![donkey, square]);

    // A moved hole shows where it was traced; Reset takes the ghost away.
    go_inside(&mut h, &s, donkey);
    assert!(snap(&mut h).inside.unwrap().ghosts.is_empty());
    run(
        &s,
        "shape.move",
        json!({ "id": donkey, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    );
    h.run_plan();
    let ghosts = snap(&mut h).inside.unwrap().ghosts;
    assert_eq!(ghosts.len(), 1);
    let traced = kurbo::Rect::from_points(
        on_mat(&s, donkey, 30.0, 40.0),
        on_mat(&s, donkey, 50.0, 46.0),
    );
    for p in ghosts[0].iter() {
        assert!(
            traced.inflate(1e-3, 1e-3).contains(*p),
            "{p:?} off {traced:?}"
        );
    }
    // Drawn dashed in the traced place.
    let place = screen_box(&h, &s, donkey, 30.0, 40.0, 50.0, 46.0);
    assert!(
        lines_within(&h, place.expand(1.0))
            .iter()
            .filter(|(r, ..)| r.width().max(r.height()) < place.width() / 2.0)
            .count()
            > 4
    );
    run(
        &s,
        "shape.reset",
        json!({ "id": donkey, "shapes": [{ "shape": 1, "hole": 2 }] }),
    );
    h.run_plan();
    assert!(snap(&mut h).inside.unwrap().ghosts.is_empty());
}

#[test]
fn the_banner_shows_the_path_and_done_leaves() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _) = grouped_donkey(&dir);
    let mut h = rig(&dir, &s, donkey);
    assert!(app(&h).ui.prepare.banner_rect.is_none());
    go_inside(&mut h, &s, donkey);
    let belly = at(&h, &s, donkey, 40.0, 43.0);
    click_with(&mut h, belly, Modifiers::NONE);
    // The segments are painted one by one, left to right.
    let texts = banner_texts(&h).join(" ");
    assert!(
        texts.contains("Group 1 > donkey > Hole 2 of shape 1"),
        "{texts}"
    );
    // Centred at the top of the canvas.
    let banner = app(&h).ui.prepare.banner_rect.unwrap();
    let canvas = app(&h).ui.prepare.canvas_rect;
    assert!((banner.center().x - canvas.center().x).abs() < 1.0);
    assert!(banner.top() >= canvas.top() && banner.top() < canvas.top() + 40.0);
    assert!(banner.width() < canvas.width() * 0.9);

    h.get_by_role_and_label(Role::Button, "Done").hover();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(inside::DONE_CARD)
            .next()
            .is_some()
    );
    h.get_by_role_and_label(Role::Button, "Done").click();
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    assert_eq!(selection(&s), vec![donkey]);
    assert!(app(&h).ui.prepare.banner_rect.is_none());
}

#[test]
fn hidden_shapes_show_only_inside_and_can_be_shown_again() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _) = donkey_and_square(&dir);
    run(
        &s,
        "shape.hide",
        json!({ "id": donkey, "shapes": [{ "shape": 2 }] }),
    );
    let mut h = rig(&dir, &s, donkey);
    let island = screen_box(&h, &s, donkey, 10.0, 10.0, 20.0, 20.0);
    // Lines of the island's size or less, in its box.
    let island_lines = |h: &AppHarness| lines_within(h, island.expand(2.0));

    // Outside: not drawn; its row says it.
    assert!(island_lines(&h).is_empty(), "{:?}", island_lines(&h));
    assert!(h.query_by_label_contains("1 hidden").is_some());

    // Inside: faint and dashed, and it can be picked.
    go_inside(&mut h, &s, donkey);
    assert!(h.query_by_label_contains("editing shapes").is_some());
    h.hover_at(at(&h, &s, donkey, 40.0, 100.0));
    h.run_plan();
    let lines = island_lines(&h);
    assert!(lines.len() > 4, "{lines:?}");
    assert!(lines.iter().all(|(_, c, _)| c.a() < 255));
    let centre = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
    h.hover_at(centre);
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(inside::HIDDEN_HOVER)
            .next()
            .is_some()
    );
    click_with(&mut h, centre, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![shape(2)]);
    assert!(banner_texts(&h).iter().any(|t| t.contains("Hidden: 1")));
    assert!(h.query_by_label_contains("1 hidden").is_none());

    h.get_by_role_and_label(Role::Button, "Show all").click();
    h.run_plan();
    assert_eq!(
        snap(&mut h).object(donkey).unwrap().shapes.unwrap().hidden,
        0
    );
    assert_eq!(inside_id(&h), Some(donkey));
}

#[test]
fn going_inside_without_moving_the_pointer_takes_the_handles_away() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    select(&s, &[donkey]);
    h.run_plan();
    // The pointer rests on the top left handle, then Enter goes inside.
    let corner = screen_bounds(&h, &s, donkey).left_top();
    h.hover_at(corner);
    h.run_plan();
    press(&mut h, Modifiers::NONE, Key::Enter);
    assert_eq!(inside_id(&h), Some(donkey));
    // The object's handle is gone: a drag there takes the body's line, so
    // it picks the body and moves it at its size; nothing is resized.
    let before = shape_box(&s, donkey, 1, None);
    drag(&mut h, corner, corner - egui::vec2(20.0, 20.0));
    let after = shape_box(&s, donkey, 1, None);
    assert!((after.width() - before.width()).abs() < 1e-6, "{after:?}");
    assert!((after.height() - before.height()).abs() < 1e-6, "{after:?}");
    assert_eq!(picked(&mut h), vec![shape(1)]);
}

#[test]
fn the_banner_keeps_its_width_while_the_pointer_rests_on_it() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    go_inside(&mut h, &s, donkey);
    // A wide hover line first, then the pointer on the banner.
    h.hover_at(at(&h, &s, donkey, 40.0, 43.0));
    h.run_plan();
    let banner = app(&h).ui.prepare.banner_rect.unwrap();
    h.hover_at(banner.left_center() + egui::vec2(2.0, 0.0));
    h.run_plan();
    let width = app(&h).ui.prepare.banner_rect.unwrap().width();
    for _ in 0..10 {
        h.step();
    }
    h.run_plan();
    let now = app(&h).ui.prepare.banner_rect.unwrap().width();
    assert!((now - width).abs() < 0.5, "{width} became {now}");
}

// ------------------------------------------------- handles, drags, fields, keys

/// `object.shapes` of the object: every shape with its holes.
fn shapes_reply(s: &SharedSession, id: u64) -> Value {
    run(s, "object.shapes", json!({ "id": id }))
}

/// The box `object.shapes` gives for shape `n`, or for its hole `hole`.
fn shape_box(s: &SharedSession, id: u64, n: usize, hole: Option<usize>) -> kurbo::Rect {
    let reply = shapes_reply(s, id);
    let sh = &reply["shapes"][n - 1];
    let b = match hole {
        Some(h) => &sh["holes"][h - 1]["bounds_mm"],
        None => &sh["bounds_mm"],
    };
    let f = |k: &str| b[k].as_f64().unwrap();
    kurbo::Rect::new(f("x0"), f("y0"), f("x1"), f("y1"))
}

/// Which shapes and holes have an edit of their own, in the reply's order:
/// (shape, hole, edited).
fn edited(s: &SharedSession, id: u64) -> Vec<(u64, Option<u64>, bool)> {
    let reply = shapes_reply(s, id);
    let mut out = Vec::new();
    for sh in reply["shapes"].as_array().unwrap() {
        let n = sh["shape"].as_u64().unwrap();
        out.push((n, None, sh["edited"].as_bool().unwrap()));
        for h in sh["holes"].as_array().unwrap() {
            out.push((n, h["hole"].as_u64(), h["edited"].as_bool().unwrap()));
        }
    }
    out
}

fn close(a: kurbo::Rect, b: kurbo::Rect, tol: f64) -> bool {
    (a.x0 - b.x0).abs() < tol
        && (a.y0 - b.y0).abs() < tol
        && (a.x1 - b.x1).abs() < tol
        && (a.y1 - b.y1).abs() < tol
}

/// The donkey inside, 4 points per mm, its belly at the canvas centre.
fn inside_rig(dir: &tempfile::TempDir) -> (SharedSession, u64, AppHarness) {
    let (s, donkey, _) = donkey_and_square(dir);
    let mut h = rig(dir, &s, donkey);
    view_at(&mut h, &s, donkey, 40.0, 30.0, 4.0);
    go_inside(&mut h, &s, donkey);
    (s, donkey, h)
}

#[test]
fn dragging_the_belly_hole_up_2_mm_is_one_step_and_moves_only_the_hole() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    let belly = shape_box(&s, donkey, 1, Some(2));
    let body = shape_box(&s, donkey, 1, None);
    let centre = object_centre(&s, donkey);
    let steps = undo_len(&s);
    let from = at(&h, &s, donkey, 40.0, 43.0);
    drag(&mut h, from, from - egui::vec2(0.0, 8.0));

    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), vec![hole(1, 2)]);
    let changed: Vec<_> = edited(&s, donkey)
        .into_iter()
        .filter(|(.., e)| *e)
        .collect();
    assert_eq!(changed, vec![(1, Some(2), true)]);
    let moved = shape_box(&s, donkey, 1, Some(2));
    assert!(
        close(moved, belly + kurbo::Vec2::new(0.0, -2.0), 1e-3),
        "{moved:?}"
    );
    // The object itself stays where it was.
    assert!(close(shape_box(&s, donkey, 1, None), body, 1e-9));
    assert_eq!(object_centre(&s, donkey), centre);
}

#[test]
fn the_handles_of_the_picked_shape_resize_and_turn_it() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    let body = shape_box(&s, donkey, 1, None);
    let centre = object_centre(&s, donkey);
    {
        let p = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
        click_with(&mut h, p, Modifiers::NONE);
    }
    assert_eq!(picked(&mut h), vec![shape(2)]);
    // The picked box is the selection box, with handles.
    let island = shape_box(&s, donkey, 2, None);
    assert_eq!(
        flatcraft::ui::canvas::selection_box(&snap(&mut h)),
        snap(&mut h).inside.unwrap().view.box_of(&[shape(2)])
    );

    // The bottom-right corner 5 mm out: Keep aspect keeps it square.
    let corner = at(&h, &s, donkey, 20.0, 20.0);
    let steps = undo_len(&s);
    drag(&mut h, corner, corner + egui::vec2(20.0, 20.0));
    assert_eq!(undo_len(&s), steps + 1);
    let grown = shape_box(&s, donkey, 2, None);
    assert!(
        close(
            grown,
            kurbo::Rect::new(island.x0, island.y0, island.x1 + 5.0, island.y1 + 5.0),
            1e-2
        ),
        "{grown:?}"
    );
    assert!(close(shape_box(&s, donkey, 1, None), body, 1e-9));
    assert_eq!(object_centre(&s, donkey), centre);

    // The rotate zone outside the top-left corner, a quarter turn
    // clockwise about the island's centre.
    let b = grown;
    let c = b.center();
    let view = app(&h).ui.prepare.view;
    let out = |p: kurbo::Point| view.mm_to_screen(c + (p - c) * 1.3);
    let from = out(kurbo::Point::new(b.x0, b.y0));
    let to = out(kurbo::Point::new(b.x1, b.y0));
    let steps = undo_len(&s);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    // Round the corner, so the turn is never read across 180 degrees.
    for t in [0.25, 0.5, 0.75, 1.0] {
        let a = -135.0_f64.to_radians() + t * 90.0_f64.to_radians();
        let r = (from - view.mm_to_screen(c)).length();
        h.hover_at(view.mm_to_screen(c) + egui::vec2(a.cos() as f32, a.sin() as f32) * r);
        h.run_plan();
    }
    h.drop_at(to);
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 1);
    let v = snap(&mut h).inside.unwrap().view;
    let angle = v.angle_of(&[shape(2)]).unwrap();
    assert!((angle - 90.0).abs() < 1.0, "{angle}");
    assert!(close(shape_box(&s, donkey, 1, None), body, 1e-9));
    assert_eq!(object_centre(&s, donkey), centre);
}

#[test]
fn a_shape_drag_does_not_rebuild_the_objects_lines_per_frame() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    let builds = Arc::new(AtomicUsize::new(0));
    let n = builds.clone();
    app_mut(&mut h).ui.prepare.cache.set_builder(move |input| {
        n.fetch_add(1, Ordering::SeqCst);
        prepare::build_shape(input)
    });
    // The cache builds again after a new builder: let it settle.
    for _ in 0..20 {
        h.run_plan();
        if app(&h).ui.prepare.cache.building() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.run_plan();
    builds.store(0, Ordering::SeqCst);

    let belly = screen_box(&h, &s, donkey, 30.0, 40.0, 50.0, 46.0);
    let from = at(&h, &s, donkey, 40.0, 43.0);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    let mut previewed = 0;
    for i in 1..=10 {
        let dy = 4.0 * i as f32;
        h.hover_at(from - egui::vec2(0.0, dy));
        h.run_plan();
        assert_eq!(builds.load(Ordering::SeqCst), 0, "frame {i}");
        if app(&h).ui.prepare.drag.is_none() {
            continue;
        }
        previewed += 1;
        let moved = belly.translate(egui::vec2(0.0, -dy));
        let lines = object_paths(&h, moved);
        assert!(
            lines.iter().any(|p| p.stroke.width == 1.25),
            "frame {i}: the belly's line moved with the pointer"
        );
    }
    assert!(previewed >= 8, "{previewed}");
    h.drop_at(from - egui::vec2(0.0, 40.0));
    h.run_plan();
    assert_eq!(edited(&s, donkey).iter().filter(|(.., e)| *e).count(), 1);
}

/// The text a field of the ribbon shows.
fn field_text(h: &AppHarness, f: fn(&flatcraft::ui::prepare::Fields) -> &String) -> String {
    f(&app(h).ui.prepare.fields).clone()
}

/// Whether a hover card holding `text` shows over the node named `label`.
/// The inspector's Shapes line shares its name with the chevron of the
/// ribbon's Shapes button: a line, not a button, is the one meant then.
fn card_says(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let nodes: Vec<_> = h.query_all_by_label(label).collect();
    let node = if nodes.len() > 1 {
        nodes
            .into_iter()
            .find(|n| n.accesskit_node().role() != Role::Button)
            .expect("one node that is not a button")
    } else {
        h.get_by_label(label)
    };
    node.hover();
    h.run_plan();
    h.run_plan();
    let found = h.query_all_by_label_contains(text).next().is_some();
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    found
}

#[test]
fn the_fields_show_and_set_the_picked_shape() {
    use flatcraft_engine::commands::shapes::TURNED;
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    let body = shape_box(&s, donkey, 1, None);
    let island = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
    click_with(&mut h, island, Modifiers::NONE);
    assert_eq!(field_text(&h, |f| &f.width), "10.00");
    assert_eq!(field_text(&h, |f| &f.height), "10.00");
    assert_eq!(field_text(&h, |f| &f.angle), "0.00");

    // A typed Angle turns the island alone, in one step.
    let steps = undo_len(&s);
    type_into(&mut h, "Angle (degrees)", "30");
    assert_eq!(undo_len(&s), steps + 1);
    let v = snap(&mut h).inside.unwrap().view;
    assert!((v.angle_of(&[shape(2)]).unwrap() - 30.0).abs() < 1e-6);
    assert!(v.angle_of(&[shape(1)]).unwrap().abs() < 1e-6);
    assert!(close(shape_box(&s, donkey, 1, None), body, 1e-9));
    assert_eq!(field_text(&h, |f| &f.angle), "30.00");
    // Rotate +90 turns the picked shape too.
    h.get_by_role_and_label(Role::Button, "Rotate +90").click();
    h.run_plan();
    let v = snap(&mut h).inside.unwrap().view;
    assert!((v.angle_of(&[shape(2)]).unwrap() - 120.0).abs() < 1e-6);
    assert!(v.angle_of(&[shape(1)]).unwrap().abs() < 1e-6);
    type_into(&mut h, "Angle (degrees)", "30");

    // Turned: it keeps its proportions, and Keep aspect says why.
    assert!(card_says(&mut h, "Keep aspect", TURNED));
    app_mut(&mut h).ui.prepare.fields.keep_aspect = false;
    let w = shape_box(&s, donkey, 2, None).width();
    type_into(&mut h, "Width (mm)", &format!("{:.3}", w * 2.0));
    let b = shape_box(&s, donkey, 2, None);
    assert!((b.width() - 2.0 * w).abs() < 1e-2, "{b:?}");
    assert!((b.height() - 2.0 * w).abs() < 1e-2, "{b:?}");

    // Typed while it was straight, turned by an agent before Enter: the
    // engine refuses width alone, and the person reads why.
    type_into(&mut h, "Angle (degrees)", "0");
    app_mut(&mut h).ui.toasts.clear();
    h.get_by_label("Width (mm)").click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.get_by_label("Width (mm)").type_text("12");
    h.run_plan();
    agent(
        &s,
        "shape.rotate",
        json!({ "id": donkey, "shapes": [{ "shape": 2 }], "degrees": 30.0 }),
    );
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    let toasts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(toasts.iter().any(|t| t == TURNED), "{toasts:?}");
    app_mut(&mut h).ui.prepare.fields.keep_aspect = true;

    // The flat line has no height to set.
    let line = at(&h, &s, donkey, 67.5, 10.0);
    click_with(&mut h, line, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![shape(3)]);
    assert!(disabled(&h, "Height (mm)"));
    assert!(!disabled(&h, "Width (mm)"));
    assert!(card_says(
        &mut h,
        "Height (mm)",
        "This shape is a flat line, so it has no height to set."
    ));

    // A prune (an agent picks the square) during a drag: the release
    // still moves the hole picked when the drag began.
    let square = selection_square(&s);
    let belly = shape_box(&s, donkey, 1, Some(2));
    let from = at(&h, &s, donkey, 40.0, 43.0);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for t in [0.25, 0.5] {
        h.hover_at(from - egui::vec2(0.0, 40.0 * t));
        h.run_plan();
    }
    agent(&s, "object.select", json!({ "ids": [square] }));
    h.hover_at(from - egui::vec2(0.0, 40.0));
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    h.drop_at(from - egui::vec2(0.0, 40.0));
    h.run_plan();
    let moved = shape_box(&s, donkey, 1, Some(2));
    assert!(
        close(moved, belly + kurbo::Vec2::new(0.0, -10.0), 1e-3),
        "{moved:?}"
    );
    assert!(close(shape_box(&s, donkey, 1, None), body, 1e-9));
}

/// The square of [`donkey_and_square`]: the object that is not the donkey.
fn selection_square(s: &SharedSession) -> u64 {
    let st = state(s);
    st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] != "donkey")
        .unwrap()["id"]
        .as_u64()
        .unwrap()
}

#[test]
fn arrow_nudges_share_a_step_and_delete_hides() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    let centre = object_centre(&s, donkey);
    let line = shape_box(&s, donkey, 3, None);
    // Nothing picked: the keys do nothing.
    let steps = undo_len(&s);
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(inside_id(&h), Some(donkey));
    // The Delete button says why it waits.
    let delete = flatcraft::ui::tools::by_act(flatcraft::ui::tools::Act::Delete);
    assert_eq!(
        delete.blocked(&snap(&mut h)),
        Some(inside::DELETE_PICK_FIRST)
    );

    {
        let p = at(&h, &s, donkey, 67.5, 10.0);
        click_with(&mut h, p, Modifiers::NONE);
    }
    assert_eq!(picked(&mut h), vec![shape(3)]);
    assert_eq!(delete.blocked(&snap(&mut h)), None);
    for _ in 0..3 {
        press(&mut h, Modifiers::NONE, Key::ArrowRight);
    }
    assert_eq!(undo_len(&s), steps + 1);
    let moved = shape_box(&s, donkey, 3, None);
    assert!(
        close(moved, line + kurbo::Vec2::new(3.0, 0.0), 1e-6),
        "{moved:?}"
    );
    assert_eq!(object_centre(&s, donkey), centre);

    press(&mut h, Modifiers::NONE, Key::Delete);
    assert_eq!(undo_len(&s), steps + 2);
    let reply = shapes_reply(&s, donkey);
    assert_eq!(reply["shapes"][2]["hidden"], true);
    assert_eq!(reply["shapes"][0]["hidden"], false);
    assert!(
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(donkey))
            .is_some()
    );
    assert_eq!(inside_id(&h), Some(donkey));

    // The last shown shape: the engine's text, nothing hidden.
    run(
        &s,
        "shape.hide",
        json!({ "id": donkey, "shapes": [{ "shape": 2 }] }),
    );
    h.run_plan();
    {
        let p = at(&h, &s, donkey, BODY.0, BODY.1);
        click_with(&mut h, p, Modifiers::NONE);
    }
    assert_eq!(picked(&mut h), vec![shape(1)]);
    app_mut(&mut h).ui.toasts.clear();
    let steps = undo_len(&s);
    press(&mut h, Modifiers::NONE, Key::Backspace);
    assert_eq!(undo_len(&s), steps);
    let toasts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert!(
        toasts.contains(
            &"That is the last shape of 'donkey'. Delete the object instead.".to_string()
        ),
        "{toasts:?}"
    );
}

#[test]
fn select_all_then_a_nudge_moves_every_shape_once() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    let before: Vec<kurbo::Rect> = [(1, None), (1, Some(1)), (1, Some(2)), (2, None), (3, None)]
        .iter()
        .map(|(n, hl)| shape_box(&s, donkey, *n, *hl))
        .collect();
    let steps = undo_len(&s);
    press(&mut h, Modifiers::COMMAND, Key::A);
    assert_eq!(picked(&mut h).len(), 3);
    press(&mut h, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(undo_len(&s), steps + 1);
    let after: Vec<kurbo::Rect> = [(1, None), (1, Some(1)), (1, Some(2)), (2, None), (3, None)]
        .iter()
        .map(|(n, hl)| shape_box(&s, donkey, *n, *hl))
        .collect();
    for (a, b) in before.iter().zip(&after) {
        assert!(
            close(*b, *a + kurbo::Vec2::new(0.0, 1.0), 1e-6),
            "{a:?} -> {b:?}"
        );
    }
}

#[test]
fn snap_is_dimmed_inside_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    view_at(&mut h, &s, donkey, 40.0, 30.0, 4.0);
    h.get_by_role_and_label(Role::CheckBox, "Snap").click();
    h.run_plan();
    assert!(app(&h).ui.prepare.snapping.on);
    go_inside(&mut h, &s, donkey);
    let node = h.get_by_role_and_label(Role::CheckBox, "Snap");
    assert!(egui_kittest::kittest::NodeT::accesskit_node(&node).is_disabled());
    assert!(card_says(&mut h, "Snap", inside::DIM_SNAP));

    // A drag of a shape snaps to nothing.
    let from = at(&h, &s, donkey, 40.0, 43.0);
    h.hover_at(from);
    h.run_plan();
    h.drag_at(from);
    h.run_plan();
    for t in [0.25, 0.5, 0.75, 1.0] {
        h.hover_at(from + egui::vec2(37.0, 23.0) * t);
        h.run_plan();
        assert!(app(&h).ui.prepare.snap_matches.is_empty());
    }
    h.drop_at(from + egui::vec2(37.0, 23.0));
    h.run_plan();

    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    let node = h.get_by_role_and_label(Role::CheckBox, "Snap");
    assert!(!egui_kittest::kittest::NodeT::accesskit_node(&node).is_disabled());
}

#[test]
fn with_nothing_picked_the_shape_controls_wait_and_say_why() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    let fields = [
        "X (mm)",
        "Y (mm)",
        "Width (mm)",
        "Height (mm)",
        "Scale (%)",
        "Angle (degrees)",
    ];
    let buttons = ["Rotate -90", "Rotate +90"];
    for label in fields {
        assert!(disabled(&h, label), "{label}");
        assert!(card_says(&mut h, label, inside::PICK_FIRST), "{label}");
    }
    let lock = h.get_by_role_and_label(Role::CheckBox, "Keep aspect");
    assert!(egui_kittest::kittest::NodeT::accesskit_node(&lock).is_disabled());
    assert!(card_says(&mut h, "Keep aspect", inside::PICK_FIRST));
    let steps = undo_len(&s);
    for label in buttons {
        assert!(disabled(&h, label), "{label}");
        assert!(card_says(&mut h, label, inside::PICK_FIRST), "{label}");
        h.get_by_role_and_label(Role::Button, label).click();
        h.run_plan();
    }
    assert_eq!(undo_len(&s), steps);
    assert!(
        snap(&mut h)
            .inside
            .unwrap()
            .view
            .angle_of(&[shape(1)])
            .unwrap()
            .abs()
            < 1e-9
    );

    // A pick: they work, and their cards say what they do inside.
    {
        let p = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
        click_with(&mut h, p, Modifiers::NONE);
    }
    for label in fields.into_iter().chain(buttons) {
        assert!(!disabled(&h, label), "{label}");
    }
    assert!(card_says(&mut h, "Rotate +90", inside::ROTATE_RIGHT_INSIDE));
    assert!(card_says(&mut h, "Rotate -90", inside::ROTATE_LEFT_INSIDE));
    assert!(card_says(&mut h, "Delete", inside::DELETE_INSIDE));
}

#[test]
fn the_delete_button_inside_hides_the_picked_shape() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    {
        let p = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
        click_with(&mut h, p, Modifiers::NONE);
    }
    let steps = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Delete").click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 1);
    let reply = shapes_reply(&s, donkey);
    assert_eq!(reply["shapes"][1]["hidden"], true);
    assert_eq!(reply["shapes"][0]["hidden"], false);
    assert_eq!(inside_id(&h), Some(donkey));
}

#[test]
fn snap_to_is_dimmed_inside_too() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, _donkey, mut h) = inside_rig(&dir);
    let chevron = h.get_by_role_and_label(Role::Button, "Snap to");
    assert!(egui_kittest::kittest::NodeT::accesskit_node(&chevron).is_disabled());
    assert!(card_says(&mut h, "Snap to", inside::DIM_SNAP));
}

#[test]
fn each_object_and_the_rotate_card_follow_the_picks_inside() {
    use flatcraft::ui::tools::{Act, by_act};
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    // Nothing picked: both wait.
    assert!(disabled(&h, "Each object"));
    assert!(card_says(&mut h, "Each object", inside::PICK_FIRST));
    assert_eq!(
        by_act(Act::Rotate).blocked(&snap(&mut h)),
        Some(inside::ROTATE_CARD_INSIDE)
    );
    // One shape: it always turns about its own centre.
    {
        let p = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
        click_with(&mut h, p, Modifiers::NONE);
    }
    assert!(disabled(&h, "Each object"));
    assert!(card_says(&mut h, "Each object", inside::EACH_ONE_SHAPE));
    assert_eq!(
        by_act(Act::Rotate).blocked(&snap(&mut h)),
        Some(inside::ROTATE_CARD_INSIDE)
    );
    // Two shapes: Each object applies, and Rotate +90 turns each alone.
    {
        let p = at(&h, &s, donkey, 67.5, 10.0);
        click_with(&mut h, p, Modifiers::SHIFT);
    }
    assert_eq!(picked(&mut h).len(), 2);
    assert!(!disabled(&h, "Each object"));
    let island = shape_box(&s, donkey, 2, None);
    h.get_by_label("Each object").click();
    h.run_plan();
    assert!(app(&h).ui.prepare.fields.each);
    h.get_by_role_and_label(Role::Button, "Rotate +90").click();
    h.run_plan();
    // About its own centre: the square island stays where it was.
    assert!(close(shape_box(&s, donkey, 2, None), island, 1e-6));
    let v = snap(&mut h).inside.unwrap().view;
    assert!((v.angle_of(&[shape(2)]).unwrap() - 90.0).abs() < 1e-6);
}

// --------------------------------------------- Break apart, the menus, dimmed

/// One shape, a ring with its hole.
const LETTER_O: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20">
<path d="M0 0H20V20H0Z M5 5V15H15V5Z" fill="#000" fill-rule="evenodd"/>
</svg>"##;

/// Imports [`LETTER_O`] as `name`, moved `dx` mm right and 150 mm down.
fn import_o(s: &SharedSession, name: &str, dx: f64) -> u64 {
    let id = run(
        s,
        "object.import_svg",
        json!({ "svg": LETTER_O, "name": name }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "dx_mm": dx, "dy_mm": 150.0 }),
    );
    id
}

fn open_list(h: &mut AppHarness, group: &str) {
    h.get_by_role_and_label(Role::Button, group).click();
    h.run_plan();
}

fn parent_of(s: &SharedSession, id: u64) -> Option<u64> {
    let g = s.lock().unwrap();
    g.doc()
        .document
        .get(ObjectId(id))
        .and_then(|o| o.parent.map(|p| p.0))
}

fn group_name(s: &SharedSession, group: u64) -> String {
    let g = s.lock().unwrap();
    let tree = g.doc().document.tree();
    tree.group(ObjectId(group)).unwrap().name.clone()
}

fn toasts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

/// The reason Break apart shows for the selection.
fn break_why(h: &mut AppHarness, s: &SharedSession) -> Option<String> {
    let sn = snap(h);
    inside::break_apart_why(&sn, &selection(s))
}

#[test]
fn break_apart_sits_in_the_edit_list_and_selects_the_parts() {
    use flatcraft::ui::tools::GroupId;
    let ids: Vec<&str> = GroupId::Edit.tools().map(|t| t.id).collect();
    let at = |id: &str| ids.iter().position(|i| *i == id).unwrap();
    assert_eq!(
        ids[at("offset")..at("break_apart") + 1],
        ["offset", "edit_shapes", "break_apart"]
    );
    assert_eq!(ids.last(), Some(&"delete"));
    let pins = flatcraft_engine::prefs::default_ribbon_pins();
    assert!(
        !pins
            .iter()
            .any(|p| p == "edit_shapes" || p == "break_apart")
    );

    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    let doc = doc_id(&s);
    select(&s, &[donkey]);
    h.run_plan();
    let steps = undo_len(&s);
    open_list(&mut h, "Edit");
    h.get_by_label("Break apart (Edit)").click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 1);
    let parts = selection(&s);
    assert_eq!(parts.len(), 3);
    let g = parent_of(&s, parts[0]).expect("a new group");
    assert!(parts.iter().all(|p| parent_of(&s, *p) == Some(g)));
    assert_eq!(group_name(&s, g), "donkey");
    // Its group is entered: a click picks one part.
    assert_eq!(app(&h).ui.prepare.entered, Some((doc, g)));
    assert!(
        toasts(&h).contains(
            &"Split into 3 parts, kept together in the group 'donkey'. Click a part to move it alone."
                .to_string()
        ),
        "{:?}",
        toasts(&h)
    );

    // Two donkeys: both groups selected, none entered.
    let a = import_donkey(&s);
    let b = import_donkey(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [b], "dx_mm": 0.0, "dy_mm": 120.0 }),
    );
    select(&s, &[a, b]);
    h.run_plan();
    app_mut(&mut h).ui.toasts.clear();
    let steps = undo_len(&s);
    open_list(&mut h, "Edit");
    h.get_by_label("Break apart (Edit)").click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 1);
    let parts = selection(&s);
    assert_eq!(parts.len(), 6);
    let mut groups: Vec<u64> = parts.iter().filter_map(|p| parent_of(&s, *p)).collect();
    groups.dedup();
    assert_eq!(groups.len(), 2, "{groups:?}");
    assert_eq!(app(&h).ui.prepare.entered, None);
    assert!(
        toasts(&h).contains(
            &"Split 2 objects into 6 parts, each kept together in a group named after it. Click a part to move it alone."
                .to_string()
        ),
        "{:?}",
        toasts(&h)
    );
}

#[test]
fn search_finds_the_tools_by_other_words() {
    use flatcraft::ui::ribbon::{Hit, search};
    let ids = |q: &str| -> Vec<&'static str> {
        search(q, 1)
            .iter()
            .filter_map(|h| match h {
                Hit::Tool(t) => Some(t.id),
                Hit::Command { .. } => None,
            })
            .collect()
    };
    let contour = ids("contour");
    assert!(contour.contains(&"edit_shapes"), "{contour:?}");
    assert!(contour.contains(&"break_apart"), "{contour:?}");
    for q in ["hole", "isolate"] {
        assert!(ids(q).contains(&"edit_shapes"), "{q}: {:?}", ids(q));
    }
    for q in ["release", "separate", "split"] {
        assert!(ids(q).contains(&"break_apart"), "{q}: {:?}", ids(q));
    }
    let ungroup = ids("ungroup");
    assert_eq!(ungroup[0], "ungroup", "{ungroup:?}");
    assert!(ungroup.contains(&"break_apart"), "{ungroup:?}");
    // The titles still find them first.
    assert_eq!(ids("edit shapes")[0], "edit_shapes");
    assert_eq!(ids("break apart")[0], "break_apart");
}

#[test]
fn ungroup_on_one_shapely_object_says_what_to_do() {
    use flatcraft::ui::tools::{Act, by_act};
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    select(&s, &[donkey]);
    h.run_plan();
    assert_eq!(
        by_act(Act::Ungroup).blocked(&snap(&mut h)),
        Some(inside::UNGROUP_SHAPES)
    );
    open_list(&mut h, "Arrange");
    assert!(disabled(&h, "Ungroup (Arrange)"));
    assert!(card_says(
        &mut h,
        "Ungroup (Arrange)",
        inside::UNGROUP_SHAPES
    ));
    // One shape: the usual reason.
    select(&s, &[square]);
    h.run_plan();
    assert_eq!(
        by_act(Act::Ungroup).blocked(&snap(&mut h)),
        Some(flatcraft_engine::commands::group::UNGROUP_REFUSAL)
    );
}

#[test]
fn break_apart_is_dimmed_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _square) = donkey_and_square(&dir);
    let o = import_o(&s, "o", 0.0);
    let q = import_o(&s, "q", 40.0);
    let mut h = rig(&dir, &s, donkey);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    let one = "'o' has only one shape, so there is nothing to break apart.";
    select(&s, &[o]);
    h.run_plan();
    assert_eq!(break_why(&mut h, &s).as_deref(), Some(one));
    open_list(&mut h, "Edit");
    assert!(disabled(&h, "Break apart (Edit)"));
    assert!(card_says(&mut h, "Break apart (Edit)", one));
    h.key_press(Key::Escape);
    h.run_plan();
    // Two of them: the first one's reason.
    select(&s, &[o, q]);
    h.run_plan();
    assert_eq!(break_why(&mut h, &s).as_deref(), Some(one));
    // A test pattern: its own reason.
    run(&s, "tools.test_patterns", json!({}));
    let pattern = *selection(&s).first().unwrap();
    select(&s, &[pattern]);
    h.run_plan();
    assert_eq!(
        break_why(&mut h, &s).as_deref(),
        Some(flatcraft_engine::commands::shapes::PATTERN)
    );
    // The donkey and an o: the donkey can break, the o is skipped.
    select(&s, &[donkey, o]);
    h.run_plan();
    assert_eq!(break_why(&mut h, &s), None);
    open_list(&mut h, "Edit");
    assert!(!disabled(&h, "Break apart (Edit)"));
    h.get_by_label("Break apart (Edit)").click();
    h.run_plan();
    let parts = selection(&s);
    assert_eq!(parts.len(), 3);
    let g = parent_of(&s, parts[0]).unwrap();
    assert_eq!(app(&h).ui.prepare.entered, Some((doc_id(&s), g)));
    assert!(
        toasts(&h).contains(
            &"Split into 3 parts, kept together in the group 'donkey'. Click a part to move it alone. 1 could not be split and stays as it is."
                .to_string()
        ),
        "{:?}",
        toasts(&h)
    );
}

/// Whether the open context menu shows the item named `label` dimmed, with
/// `text` on its card.
fn menu_item_says(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let node = h.get_by_role(Role::Menu).get_by_label(label);
    let dim = egui_kittest::kittest::NodeT::accesskit_node(&node).is_disabled();
    let at = node.rect().center();
    h.hover_at(egui::pos2(at.x, at.y));
    h.run_plan();
    h.run_plan();
    dim && h.query_all_by_label_contains(text).next().is_some()
}

fn right_click_at(h: &mut AppHarness, p: Pos2) {
    h.event(Event::PointerMoved(p));
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: p,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
    h.run_plan();
}

#[test]
fn every_dimmed_action_inside_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    // The context menu on a shape.
    let p = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
    right_click_at(&mut h, p);
    assert_eq!(inside_id(&h), Some(donkey));
    let hint = |item: Item| match item.hint() {
        Some(k) => format!("{} {k}", item.label()),
        None => item.label().to_string(),
    };
    for (item, text) in [
        (Item::Duplicate, inside::COPIES_INSIDE),
        (Item::Copies, inside::COPIES_INSIDE),
        (Item::Offset, inside::OFFSET_INSIDE),
        (Item::EditShapes, inside::EDIT_INSIDE),
        (Item::BreakApart, inside::BREAK_INSIDE),
        (Item::Align, inside::ALIGN_INSIDE),
        (Item::Distribute, inside::ALIGN_INSIDE),
        (Item::Group, inside::GROUP_INSIDE),
        (Item::Ungroup, inside::GROUP_INSIDE),
        (Item::Order, inside::GROUP_INSIDE),
        (Item::PickKeep, inside::KEEP_INSIDE),
    ] {
        assert!(menu_item_says(&mut h, &hint(item), text), "{item:?}");
    }
    // In Transform, Rotate left turns the picked shape; Mirror waits.
    h.get_by_role(Role::Menu)
        .get_by_label(Item::Transform.label())
        .click();
    h.run_plan();
    let off = |h: &AppHarness, item: Item| {
        let sub = h
            .query_all_by_role(Role::Menu)
            .find(|m| m.query_by_label(Item::Transform.label()).is_none())
            .expect("the Transform submenu is open");
        egui_kittest::kittest::NodeT::accesskit_node(&sub.get_by_label(&hint(item))).is_disabled()
    };

    assert!(!off(&h, Item::RotateLeft));
    assert!(off(&h, Item::MirrorHorizontal));
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(
        Item::MirrorHorizontal.why(&snap, &app(&h).ui.prepare, &[donkey]),
        Some(inside::MIRROR_INSIDE)
    );
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));

    // The ribbon's lists.
    for (group, rows) in [
        (
            "Edit",
            vec![
                ("Duplicate (Edit)", inside::COPIES_INSIDE),
                ("Rectangular pattern... (Edit)", inside::COPIES_INSIDE),
                ("Circular pattern... (Edit)", inside::COPIES_INSIDE),
                ("Offset... (Edit)", inside::OFFSET_INSIDE),
                ("Edit shapes (Edit)", inside::EDIT_INSIDE),
                ("Break apart (Edit)", inside::BREAK_INSIDE),
            ],
        ),
        (
            "Arrange",
            vec![
                ("Align left (Arrange)", inside::ALIGN_INSIDE),
                ("Arrange once (Arrange)", inside::ALIGN_INSIDE),
            ],
        ),
        (
            "Transform",
            vec![
                ("Move / Copy... (Transform)", inside::MOVE_COPY_INSIDE),
                ("Mirror horizontally (Transform)", inside::MIRROR_INSIDE),
            ],
        ),
    ] {
        for (row, text) in rows {
            open_list(&mut h, group);
            assert!(disabled(&h, row), "{row}");
            assert!(card_says(&mut h, row, text), "{row}");
            h.key_press(Key::Escape);
            h.run_plan();
        }
    }
    assert_eq!(inside_id(&h), Some(donkey));

    // The keys of whole objects do nothing inside.
    let objects = || s.lock().unwrap().doc().document.objects.len();
    let (n, steps) = (objects(), undo_len(&s));
    for (m, k) in [
        (Modifiers::COMMAND, Key::D),
        (Modifiers::COMMAND, Key::G),
        (
            Modifiers {
                command: true,
                shift: true,
                ..Modifiers::NONE
            },
            Key::CloseBracket,
        ),
    ] {
        press(&mut h, m, k);
    }
    assert_eq!(objects(), n);
    assert_eq!(undo_len(&s), steps);
    assert_eq!(inside_id(&h), Some(donkey));
}

#[test]
fn edit_shapes_goes_inside_from_the_context_menu_and_the_menu_bar() {
    use flatcraft::ui::menu_model::{Entry, MenuInput, MenuModel};
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    let leave = |h: &mut AppHarness| {
        h.key_press(Key::Escape);
        h.run_plan();
        assert_eq!(inside_id(h), None);
    };

    // The context menu.
    let body = at(&h, &s, donkey, BODY.0, BODY.1);
    right_click_at(&mut h, body);
    let name = format!(
        "{} {}",
        Item::EditShapes.label(),
        Item::EditShapes.hint().unwrap()
    );
    h.get_by_role(Role::Menu).get_by_label(&name).click();
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), Vec::<ShapeRef>::new());
    leave(&mut h);

    // The menu bar's Object menu, after Offset...
    let model = |h: &mut AppHarness| {
        let sn = snap(h);
        let a = app(h);
        let m = MenuModel::build(&MenuInput {
            workspace: a.ui.workspace,
            snap: Some(&sn),
            prepare: &a.ui.prepare,
            can_undo: false,
            can_redo: false,
            text_focused: false,
            send_ready: false,
            selected_ready: false,
            recent: &[],
            modal: false,
        });
        let object = m.menus.iter().find(|s| s.id == "object").unwrap();
        object
            .entries
            .iter()
            .filter_map(|e| match e {
                Entry::Item(l) => Some((l.title.clone(), l.enabled)),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    select(&s, &[donkey]);
    h.run_plan();
    let items = model(&mut h);
    let at_title = |t: &str| items.iter().position(|(x, _)| x == t).unwrap();
    assert_eq!(at_title("Edit shapes"), at_title("Offset...") + 1);
    assert_eq!(at_title("Break apart"), at_title("Offset...") + 2);
    assert!(items[at_title("Edit shapes")].1);
    assert!(items[at_title("Break apart")].1);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Menu(Cmd::Tool("edit_shapes"))]);
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), Vec::<ShapeRef>::new());
    leave(&mut h);

    // A test pattern: neither.
    run(&s, "tools.test_patterns", json!({}));
    let pattern = *selection(&s).first().unwrap();
    select(&s, &[pattern]);
    h.run_plan();
    let items = model(&mut h);
    let enabled = |t: &str| items.iter().find(|(x, _)| x == t).unwrap().1;
    assert!(!enabled("Edit shapes"));
    assert!(!enabled("Break apart"));

    // The Edit list; inside it waits.
    select(&s, &[donkey]);
    h.run_plan();
    open_list(&mut h, "Edit");
    h.get_by_label("Edit shapes (Edit)").click();
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), Vec::<ShapeRef>::new());
    open_list(&mut h, "Edit");
    assert!(disabled(&h, "Edit shapes (Edit)"));
    assert!(card_says(&mut h, "Edit shapes (Edit)", inside::EDIT_INSIDE));
}

#[test]
fn right_click_inside_picks_the_shape_under_the_pointer_first() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    // Picks 1 and 2.
    let body = at(&h, &s, donkey, BODY.0, BODY.1);
    click_with(&mut h, body, Modifiers::NONE);
    let island = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
    click_with(&mut h, island, Modifiers::SHIFT);
    assert_eq!(picked(&mut h), vec![shape(1), shape(2)]);
    // A right-click on a picked one keeps the picks.
    right_click_at(&mut h, island);
    assert_eq!(picked(&mut h), vec![shape(1), shape(2)]);
    h.key_press(Key::Escape);
    h.run_plan();
    // On the line (shape 3): it alone, and Delete hides only it.
    let line = at(&h, &s, donkey, 67.5, 10.0);
    right_click_at(&mut h, line);
    assert_eq!(picked(&mut h), vec![shape(3)]);
    let name = format!("{} {}", Item::Delete.label(), Item::Delete.hint().unwrap());
    h.get_by_role(Role::Menu).get_by_label(&name).click();
    h.run_plan();
    let reply = shapes_reply(&s, donkey);
    assert_eq!(reply["shapes"][0]["hidden"], false);
    assert_eq!(reply["shapes"][1]["hidden"], false);
    assert_eq!(reply["shapes"][2]["hidden"], true);
    assert_eq!(inside_id(&h), Some(donkey));
}

#[test]
fn an_open_tool_card_closes_when_going_inside() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    select(&s, &[donkey]);
    h.run_plan();
    open_panel(&mut h, "Rotate...");
    assert!(app(&h).ui.prepare.panel.is_some());
    let body = at(&h, &s, donkey, BODY.0, BODY.1);
    double_click(&mut h, body);
    assert_eq!(inside_id(&h), Some(donkey));
    assert!(app(&h).ui.prepare.panel.is_none());
}

/// A design of `n` small squares in one path: more path elements than the
/// window builds in the frame.
fn big_design(n: usize) -> String {
    let mut d = String::new();
    for i in 0..n {
        let (x, y) = ((i % 100) as f64 * 2.0, (i / 100) as f64 * 2.0);
        d.push_str(&format!("M{x} {y}h1v1h-1Z"));
    }
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="40mm" viewBox="0 0 200 40"><path d="{d}" fill="#000"/></svg>"##
    )
}

#[test]
fn edit_shapes_on_a_design_still_being_read_says_so() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let go = Arc::new(AtomicBool::new(false));
    let g = go.clone();
    app_mut(&mut h).ui.prepare.cache.set_builder(move |input| {
        while !g.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        prepare::build_shape(input)
    });
    let big = run(
        &s,
        "object.import_svg",
        json!({ "svg": big_design(1200), "name": "dots" }),
    )["id"]
        .as_u64()
        .unwrap();
    select(&s, &[big]);
    h.run_plan();
    let sn = snap(&mut h);
    assert!(
        sn.object(big).unwrap().shapes_pending,
        "built on the worker"
    );
    assert_eq!(inside::can_enter(&sn, &[big]), Err(inside::EDIT_READING));
    // Break apart leaves it to the engine meanwhile.
    assert_eq!(inside::break_apart_why(&sn, &[big]), None);
    go.store(true, Ordering::SeqCst);
    for _ in 0..200 {
        h.run_plan();
        if app(&h).ui.prepare.cache.building() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.run_plan();
    let sn = snap(&mut h);
    assert!(!sn.object(big).unwrap().shapes_pending);
    assert_eq!(inside::can_enter(&sn, &[big]), Ok(big));
}

// ---------------------------------------------------------------- the inspector

/// Opens the right panel when it is folded to its rail.
fn open_inspector(h: &mut AppHarness) {
    if let Some(rail) = h.query_by_label_contains("Open the Object and Job panel") {
        rail.click();
        h.run_plan();
    }
}

/// Every text painted last frame.
fn painted_texts(h: &AppHarness) -> Vec<String> {
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect()
}

#[test]
fn the_shape_section_hides_and_resets_the_pick() {
    use flatcraft::ui::inspector::shape;
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    open_inspector(&mut h);
    let belly = shape_box(&s, donkey, 1, Some(2));
    run(
        &s,
        "shape.move",
        json!({ "id": donkey, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    );
    h.run_plan();
    // Nothing picked: no Shape section.
    assert!(h.query_by_label(shape::TITLE).is_none());
    let p = at(&h, &s, donkey, 40.0, 41.0);
    click_with(&mut h, p, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![hole(1, 2)]);
    assert!(h.query_by_label(shape::TITLE).is_some());
    assert!(card_says(&mut h, shape::TITLE, "Now: Hole 2 of shape 1."));
    assert!(card_says(
        &mut h,
        shape::TITLE,
        "The shape you picked inside 'donkey'."
    ));
    // Inside, the heading names the object and Position and size the shapes.
    assert!(h.query_by_label("Object: donkey").is_some());
    assert!(h.query_by_label("Shape position and size").is_some());
    assert!(h.query_by_label("Position and size").is_none());

    // Reset shape: one step, the hole back where it was.
    assert!(card_says(&mut h, shape::RESET, shape::RESET_CARD));
    let steps = undo_len(&s);
    h.get_by_role_and_label(Role::Button, shape::RESET).click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 1);
    assert!(close(shape_box(&s, donkey, 1, Some(2)), belly, 1e-9));
    assert!(edited(&s, donkey).iter().all(|(.., e)| !e));
    assert_eq!(picked(&mut h), vec![hole(1, 2)]);

    // Hidden: on hides the pick, off shows it again; one step each.
    assert!(card_says(&mut h, shape::HIDDEN, shape::HIDDEN_CARD));
    let node = h.get_by_role_and_label(Role::CheckBox, shape::HIDDEN);
    assert!(!egui_kittest::kittest::NodeT::accesskit_node(&node).is_disabled());
    h.get_by_label(shape::HIDDEN).click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 2);
    assert_eq!(
        snap(&mut h).object(donkey).unwrap().shapes.unwrap().hidden,
        1
    );
    assert_eq!(inside_id(&h), Some(donkey));
    h.get_by_label(shape::HIDDEN).click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 3);
    assert_eq!(
        snap(&mut h).object(donkey).unwrap().shapes.unwrap().hidden,
        0
    );
}

#[test]
fn hidden_is_dimmed_on_the_last_shown_shape() {
    use flatcraft::ui::inspector::shape;
    use flatcraft_engine::commands::shapes::last_shape;
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    open_inspector(&mut h);
    run(
        &s,
        "shape.hide",
        json!({ "id": donkey, "shapes": [{ "shape": 2 }, { "shape": 3 }] }),
    );
    h.run_plan();
    let p = at(&h, &s, donkey, BODY.0, BODY.1);
    click_with(&mut h, p, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![shape(1)]);
    assert!(disabled(&h, shape::HIDDEN));
    assert!(card_says(&mut h, shape::HIDDEN, &last_shape("donkey")));
    // A hole of it can still be hidden: a hole is no shape.
    let p = at(&h, &s, donkey, 40.0, 43.0);
    click_with(&mut h, p, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![hole(1, 2)]);
    assert!(!disabled(&h, shape::HIDDEN));
    // The island, hidden, can be shown again.
    let p = at(&h, &s, donkey, ISLAND.0, ISLAND.1);
    click_with(&mut h, p, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![shape(2)]);
    assert!(!disabled(&h, shape::HIDDEN));
}

#[test]
fn outside_the_shapes_row_says_what_changed_and_reset_all_is_one_step() {
    use flatcraft::ui::inspector::shape;
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    open_inspector(&mut h);
    select(&s, &[donkey]);
    h.run_plan();
    let texts = painted_texts(&h);
    assert!(texts.iter().any(|t| t == "3"), "{texts:?}");
    assert!(h.query_by_label(inside::EDIT_SHAPES).is_some());
    assert!(h.query_by_label(shape::RESET_ALL).is_none());
    assert!(card_says(&mut h, shape::SHAPES, &shape::shapes_card(3)));
    assert!(card_says(
        &mut h,
        inside::EDIT_SHAPES,
        inside::EDIT_SHAPES_CARD
    ));
    // A one-shape square: no row.
    select(&s, &[square]);
    h.run_plan();
    assert!(
        h.query_by_role_and_label(Role::TextInput, shape::SHAPES)
            .is_none()
    );
    assert!(h.query_by_label(inside::EDIT_SHAPES).is_none());

    run(
        &s,
        "shape.move",
        json!({ "id": donkey, "shapes": [{ "shape": 2 }], "dx_mm": 1.0 }),
    );
    run(
        &s,
        "shape.hide",
        json!({ "id": donkey, "shapes": [{ "shape": 3 }] }),
    );
    select(&s, &[donkey]);
    h.run_plan();
    let texts = painted_texts(&h);
    assert!(
        texts
            .iter()
            .any(|t| t == "3 \u{b7} 1 moved \u{b7} 1 hidden"),
        "{texts:?}"
    );
    assert!(card_says(&mut h, shape::SHAPES, shape::SHAPES_EDITED_CARD));
    assert!(card_says(&mut h, shape::RESET_ALL, shape::RESET_ALL_CARD));

    // Edit shapes goes inside, nothing picked.
    h.get_by_role_and_label(Role::Button, inside::EDIT_SHAPES)
        .click();
    h.run_plan();
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(picked(&mut h), Vec::<ShapeRef>::new());
    // Inside there is no Shapes row.
    assert!(h.query_by_label(shape::RESET_ALL).is_none());
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(inside_id(&h), None);

    // Reset all: one step, every edit gone.
    let steps = undo_len(&s);
    h.get_by_role_and_label(Role::Button, shape::RESET_ALL)
        .click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 1);
    assert!(
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(donkey))
            .unwrap()
            .shapes
            .is_none()
    );
    let texts = painted_texts(&h);
    assert!(texts.iter().any(|t| t == "3"), "{texts:?}");
}

#[test]
fn the_shapes_row_waits_while_a_big_design_is_read() {
    use flatcraft::ui::inspector::shape;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    open_inspector(&mut h);
    let go = Arc::new(AtomicBool::new(false));
    let g = go.clone();
    app_mut(&mut h).ui.prepare.cache.set_builder(move |input| {
        while !g.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        prepare::build_shape(input)
    });
    let big = run(
        &s,
        "object.import_svg",
        json!({ "svg": big_design(1200), "name": "dots" }),
    )["id"]
        .as_u64()
        .unwrap();
    select(&s, &[big]);
    h.run_plan();
    // No count yet: the row says it is reading, and Edit shapes waits.
    let texts = painted_texts(&h);
    assert!(texts.iter().any(|t| t == shape::READING), "{texts:?}");
    assert!(disabled(&h, inside::EDIT_SHAPES));
    assert!(card_says(&mut h, inside::EDIT_SHAPES, inside::EDIT_READING));
    go.store(true, Ordering::SeqCst);
    for _ in 0..200 {
        h.run_plan();
        if app(&h).ui.prepare.cache.building() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.run_plan();
    let texts = painted_texts(&h);
    assert!(texts.iter().any(|t| t == "1200"), "{texts:?}");
    assert!(!disabled(&h, inside::EDIT_SHAPES));
}

#[test]
fn reset_shape_waits_until_the_pick_was_changed() {
    use flatcraft::ui::inspector::shape;
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = inside_rig(&dir);
    open_inspector(&mut h);
    let body = at(&h, &s, donkey, BODY.0, BODY.1);
    let eye = at(&h, &s, donkey, 7.0, 7.0);
    // The body, as imported: nothing to reset.
    click_with(&mut h, body, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![shape(1)]);
    assert!(disabled(&h, shape::RESET));
    assert!(card_says(&mut h, shape::RESET, shape::RESET_NOTHING));
    // Hidden is no change Reset shape puts back.
    run(
        &s,
        "shape.hide",
        json!({ "id": donkey, "shapes": [{ "shape": 1, "hole": 1 }] }),
    );
    h.run_plan();
    assert!(disabled(&h, shape::RESET));
    run(&s, "shape.show", json!({ "id": donkey }));
    // A moved island is its own shape: the eye that holds it stays as it
    // is, and so does the body.
    run(
        &s,
        "shape.move",
        json!({ "id": donkey, "shapes": [{ "shape": 2 }], "dx_mm": 1.0 }),
    );
    h.run_plan();
    assert!(disabled(&h, shape::RESET));
    click_with(&mut h, eye, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![hole(1, 1)]);
    assert!(disabled(&h, shape::RESET));
    // A moved hole: the body brings it back, so Reset shape works.
    run(
        &s,
        "shape.move",
        json!({ "id": donkey, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -1.0 }),
    );
    click_with(&mut h, body, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![shape(1)]);
    assert!(!disabled(&h, shape::RESET));
    let steps = undo_len(&s);
    h.get_by_role_and_label(Role::Button, shape::RESET).click();
    h.run_plan();
    assert_eq!(undo_len(&s), steps + 1);
    assert_eq!(
        edited(&s, donkey)
            .into_iter()
            .filter(|(.., e)| *e)
            .collect::<Vec<_>>(),
        vec![(2, None, true)]
    );
    assert!(disabled(&h, shape::RESET));
}

// ---------------------------------------------------------------- reload and retrace

/// The donkey without its belly hole: a reload of it resets an edit of
/// the belly.
fn donkey_without_belly() -> String {
    DONKEY.replace(r##"<path d="M30 40H50V46H30Z" fill="#000"/>"##, "")
}

/// The donkey with its line 2 mm lower: a reload of it keeps every edit.
fn donkey_line_lower() -> String {
    DONKEY.replace("M60 10L75 10", "M60 12L75 12")
}

/// The donkey imported from a file in `dir`, linked to it, selected.
fn file_donkey(dir: &tempfile::TempDir, s: &SharedSession) -> (u64, std::path::PathBuf) {
    let file = dir.path().join("donkey.svg");
    std::fs::write(&file, DONKEY).unwrap();
    let id = import_file(s, &file);
    select(s, &[id]);
    (id, file)
}

/// Moves the donkey's belly hole up 2 mm.
fn move_belly(s: &SharedSession, id: u64) {
    run(
        s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "dy_mm": -2.0 }),
    );
}

/// Reload, as the ribbon, the menu bar and search run it.
fn reload_tool(h: &mut AppHarness) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::Menu(Cmd::Tool("reload"))]);
    h.run_plan();
}

fn reload_ask(h: &AppHarness) -> bool {
    app(h).ui.prepare.reload_ask.is_some()
}

/// Answers the reload question with its default, Reload, and waits for the
/// reload.
fn answer_reload(h: &mut AppHarness) {
    assert!(reload_ask(h));
    press(h, Modifiers::NONE, Key::Enter);
    wait_for_long(h);
    assert!(!reload_ask(h));
}

fn belly_edited(s: &SharedSession, id: u64) -> bool {
    edited(s, id).contains(&(1, Some(2), true))
}

#[test]
fn reload_asks_only_with_edits() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (donkey, file) = file_donkey(&dir, &s);
    let mut h = rig(&dir, &s, donkey);

    // No edits: Reload runs at once.
    std::fs::write(&file, donkey_line_lower()).unwrap();
    let steps = undo_len(&s);
    reload_tool(&mut h);
    wait_for_long(&mut h);
    assert!(!reload_ask(&h));
    assert_eq!(undo_len(&s), steps + 1);

    // With an edit: the question first.
    move_belly(&s, donkey);
    std::fs::write(&file, DONKEY).unwrap();
    h.run_plan();
    let steps = undo_len(&s);
    reload_tool(&mut h);
    assert!(reload_ask(&h));
    h.get_by_label("Reload 'donkey'?");
    h.get_by_label(prepare::RELOAD_ASK_BODY);
    // Not now changes nothing.
    h.get_by_role_and_label(Role::Button, "Not now").click();
    h.run_plan();
    wait_for_long(&mut h);
    assert!(!reload_ask(&h));
    assert_eq!(undo_len(&s), steps);

    // The context menu asks too; Reload reloads, one step, and the edit
    // stays on the belly it finds again.
    let body = at(&h, &s, donkey, BODY.0, BODY.1);
    right_click_at(&mut h, body);
    h.get_by_role(Role::Menu)
        .get_by_label(Item::SourceFile.label())
        .click();
    h.run_plan();
    h.get_by_label(Item::Reload.label()).click();
    h.run_plan();
    answer_reload(&mut h);
    assert_eq!(undo_len(&s), steps + 1);
    assert!(belly_edited(&s, donkey));

    // Nothing selected: every linked object; one has edits, so it asks.
    select(&s, &[]);
    std::fs::write(&file, donkey_line_lower()).unwrap();
    h.run_plan();
    reload_tool(&mut h);
    assert!(reload_ask(&h));
    h.get_by_role_and_label(Role::Button, "Not now").click();
    h.run_plan();

    // The status pill asks too.
    focus_window(&mut h);
    assert_eq!(app(&h).ui.prepare.sources.changed, [donkey]);
    h.get_by_label("Reload changed files").click();
    h.run_plan();
    assert!(reload_ask(&h));
    answer_reload(&mut h);
    assert_eq!(undo_len(&s), steps + 2);
    assert!(belly_edited(&s, donkey));
}

/// The reload question also comes for a file that did not change, so the
/// card of Not now must be true whether the file changed or not.
#[test]
fn the_not_now_card_is_true_for_an_unchanged_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (donkey, _file) = file_donkey(&dir, &s);
    move_belly(&s, donkey);
    let mut h = rig(&dir, &s, donkey);
    assert!(app(&h).ui.prepare.sources.changed.is_empty());
    reload_tool(&mut h);
    assert!(reload_ask(&h));
    assert_eq!(
        prepare::RELOAD_NOT_NOW_HINT,
        "Keep everything as it is. You can reload it later."
    );
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let at = h
        .get_by_role_and_label(Role::Button, "Not now")
        .rect()
        .center();
    h.hover_at(at);
    for _ in 0..6 {
        h.run_plan();
    }
    h.get_by_label(prepare::RELOAD_NOT_NOW_HINT);
}

/// After a reload that shifts a shape a little, a pick holds the key of
/// the ring it was found on, so later shifts are measured from there.
#[test]
fn a_pick_found_again_takes_the_new_key() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (donkey, file) = file_donkey(&dir, &s);
    let mut h = rig(&dir, &s, donkey);
    go_inside(&mut h, &s, donkey);
    press(&mut h, Modifiers::COMMAND, Key::A);
    let all = picked(&mut h);
    assert_eq!(all.len(), 3);

    std::fs::write(&file, DONKEY.replace("M60 10L75 10", "M60 10.1L75 10.1")).unwrap();
    reload_tool(&mut h);
    wait_for_long(&mut h);
    assert_eq!(inside_id(&h), Some(donkey));
    let view = snap(&mut h).inside.unwrap();
    assert_eq!(view.picked, all);
    let keys: Vec<_> = view
        .picked
        .iter()
        .map(|r| view.view.index.rings[view.view.index.ring_of(*r).unwrap()].key)
        .collect();
    assert_eq!(app(&h).ui.prepare.inside.as_ref().unwrap().picked, keys);
}

#[test]
fn reload_inside_keeps_the_object_inside() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (donkey, file) = file_donkey(&dir, &s);
    move_belly(&s, donkey);
    let mut h = rig(&dir, &s, donkey);
    go_inside(&mut h, &s, donkey);
    std::fs::write(&file, donkey_line_lower()).unwrap();
    reload_tool(&mut h);
    answer_reload(&mut h);
    assert_eq!(inside_id(&h), Some(donkey));
    assert!(belly_edited(&s, donkey));
}

#[test]
fn automatic_reload_passes_by_edited_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().prefs.auto_reload = true;
    let (donkey, file) = file_donkey(&dir, &s);
    let square_file = dir.path().join("square.svg");
    write_square(&square_file, 20.0);
    let square = import_file(&s, &square_file);
    move_belly(&s, donkey);
    let geometry = |s: &SharedSession| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(ObjectId(donkey))
            .unwrap()
            .geometry
            .clone()
    };
    let before = geometry(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    std::fs::write(&file, donkey_line_lower()).unwrap();
    write_square(&square_file, 33.0);
    focus_window(&mut h);
    wait_for_long(&mut h);

    assert!((width(&s, square) - 33.0).abs() < 1e-6);
    assert_eq!(app(&h).ui.prepare.sources.auto_reloaded, [square]);
    // The edited donkey keeps its "changed" status and the Reload offer.
    assert_eq!(app(&h).ui.prepare.sources.changed, [donkey]);
    h.get_by_label("1 source file changed");
    h.get_by_label("Reload changed files");
    assert!(Arc::ptr_eq(&before, &geometry(&s)));
    assert!(!reload_ask(&h));
}

/// The text of the reset notice after a reload or relink that reset `n`.
fn file_notice(n: usize) -> String {
    if n == 1 {
        return "FlatCraft could not find 1 of your changed shapes in the new file, so it is back as in the file. Undo brings it back.".into();
    }
    format!(
        "FlatCraft could not find {n} of your changed shapes in the new file, so they are back as in the file. Undo brings them back."
    )
}

/// The notices with `text`, and whether each has its Undo.
fn notices(h: &AppHarness, text: &str) -> Vec<bool> {
    app(h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.text == text)
        .map(|t| {
            assert_eq!(t.kind, flatcraft::ui::toasts::ToastKind::Warning);
            matches!(
                t.action,
                Some(flatcraft::ui::toasts::ToastAction::Undo { .. })
            )
        })
        .collect()
}

/// Clicks the Undo of the notice: the lowest "Undo" button in the window
/// (the notices sit at the bottom, the app bar's Undo at the top).
fn click_notice_undo(h: &mut AppHarness) {
    let at = h
        .query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .expect("an Undo button");
    let p = at.center();
    h.hover_at(p);
    h.run_plan();
    h.event(Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.event(Event::PointerButton {
        pos: p,
        button: PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    h.run_plan();
}

/// The donkey with its belly moved, reloaded from a file without the
/// belly: the edit was reset. A square sits beside it.
fn reset_by_reload(dir: &tempfile::TempDir) -> (SharedSession, u64, AppHarness) {
    let s = session(dir);
    import_square(&s);
    let (donkey, file) = file_donkey(dir, &s);
    move_belly(&s, donkey);
    let mut h = rig(dir, &s, donkey);
    std::fs::write(&file, donkey_without_belly()).unwrap();
    reload_tool(&mut h);
    answer_reload(&mut h);
    assert!(!belly_edited(&s, donkey));
    (s, donkey, h)
}

#[test]
fn a_reset_shows_a_notice_whose_undo_brings_the_edit_back() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = reset_by_reload(&dir);
    assert_eq!(notices(&h, &file_notice(1)), [true]);
    h.run_plan();
    let steps = undo_len(&s);
    click_notice_undo(&mut h);
    assert_eq!(undo_len(&s), steps - 1);
    assert!(belly_edited(&s, donkey));

    // Linked copies share one reset: the notice counts it once.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (donkey, file) = file_donkey(&dir, &s);
    move_belly(&s, donkey);
    let ids = linked_copies(&s, donkey, 1);
    select(&s, &ids);
    let mut h = rig(&dir, &s, donkey);
    std::fs::write(&file, donkey_without_belly()).unwrap();
    reload_tool(&mut h);
    h.get_by_label("Reload 2 objects?");
    answer_reload(&mut h);
    assert_eq!(notices(&h, &file_notice(1)), [true]);
    let noted: Vec<u64> = app(&h).ui.prepare.resets.iter().map(|n| n.id).collect();
    assert_eq!(noted, ids);
}

#[test]
fn the_notice_undo_does_nothing_after_a_later_change() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = reset_by_reload(&dir);
    assert_eq!(notices(&h, &file_notice(1)), [true]);
    run(
        &s,
        "object.move",
        json!({ "ids": [donkey], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    h.run_plan();
    // The Undo is gone, the notice stays.
    assert_eq!(notices(&h, &file_notice(1)), [false]);
    assert!(
        h.query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
            .all(|n| n.rect().min.y < 100.0),
        "an Undo button is still in a notice"
    );
    let steps = undo_len(&s);
    h.run_plan();
    assert_eq!(undo_len(&s), steps);
}

#[test]
fn the_reset_texts_have_a_singular_form() {
    assert_eq!(
        inside::reset_hint(1, true),
        "1 changed shape was not found in the new file and is back as in the file. Undo brings it back."
    );
    assert_eq!(
        inside::reset_hint(1, false),
        "1 changed shape was not found in the last trace and is back as traced. Undo brings it back."
    );
    assert_eq!(
        inside::reset_hint(2, true),
        "2 changed shapes were not found in the new file and are back as in the file. Undo brings them back."
    );
    assert_eq!(
        inside::reset_hint(3, false),
        "3 changed shapes were not found in the last trace and are back as traced. Undo brings them back."
    );
    assert_eq!(
        inside::reset_notice(1, true),
        "FlatCraft could not find 1 of your changed shapes in the new file, so it is back as in the file. Undo brings it back."
    );
    assert_eq!(
        inside::reset_notice(1, false),
        "FlatCraft could not find 1 of your changed shapes in the new trace, so it is back as traced. Undo brings it back."
    );
    assert_eq!(
        inside::reset_notice(2, true),
        "FlatCraft could not find 2 of your changed shapes in the new file, so they are back as in the file. Undo brings them back."
    );
    assert_eq!(
        inside::reset_notice(4, false),
        "FlatCraft could not find 4 of your changed shapes in the new trace, so they are back as traced. Undo brings them back."
    );
}

#[test]
fn the_reset_notice_stays_until_closed_and_hints_say_it_too() {
    use flatcraft::ui::toasts::{self, WARNING_LIFETIME};
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, mut h) = reset_by_reload(&dir);
    let square = s.lock().unwrap().doc().document.objects[0].id.0;
    assert_ne!(square, donkey);
    assert_eq!(notices(&h, &file_notice(1)), [true]);
    // A move of another object drops its Undo; it stays anyway.
    run(
        &s,
        "object.move",
        json!({ "ids": [square], "dx_mm": 5.0, "dy_mm": 0.0 }),
    );
    h.run_plan();
    assert_eq!(notices(&h, &file_notice(1)), [false]);
    let later = std::time::Instant::now() + WARNING_LIFETIME * 2;
    toasts::prune(&mut app_mut(&mut h).ui.toasts, later);
    assert_eq!(notices(&h, &file_notice(1)), [false]);

    // The donkey's Hints have the line, until an undo goes back past the
    // reset.
    open_inspector(&mut h);
    h.run_plan();
    let line = "1 changed shape was not found in the new file and is back as in the file. Undo brings it back.";
    assert!(
        painted_texts(&h).iter().any(|t| t == line),
        "{:?}",
        painted_texts(&h)
    );
    run(&s, "edit.undo", json!({}));
    h.run_plan();
    assert!(painted_texts(&h).iter().any(|t| t == line));
    run(&s, "edit.undo", json!({}));
    h.run_plan();
    assert!(belly_edited(&s, donkey));
    assert!(!painted_texts(&h).iter().any(|t| t == line));
    assert!(app(&h).ui.prepare.resets.is_empty());
}

/// Steps the window until `done` holds, at most 10 s of real time.
fn step_until(h: &mut AppHarness, what: &str, done: impl Fn(&AppHarness) -> bool) {
    let start = std::time::Instant::now();
    while !done(h) {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(10),
            "timed out: {what}"
        );
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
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

/// Opens Trace again for `id` and waits for its preview.
fn open_trace(h: &mut AppHarness, s: &SharedSession, id: u64) {
    let ctx = h.ctx.clone();
    let doc_id = doc_id(s);
    app_mut(h).apply(&ctx, vec![Action::TraceDialog { doc_id, id }]);
    h.run_steps(3); // run: fixed frames, the preview worker keeps repainting
    step_until(h, "the trace preview", has_preview);
}

/// The boxes of the preview's lines, in image mm.
fn preview_boxes(h: &AppHarness) -> Vec<kurbo::Rect> {
    let d = app(h).ui.trace.as_ref().unwrap();
    d.preview
        .as_ref()
        .unwrap()
        .lines
        .iter()
        .map(|l| {
            l.iter()
                .fold(kurbo::Rect::from_points(l[0], l[0]), |r, p| r.union_pt(*p))
        })
        .collect()
}

/// The smallest preview box that holds `p`.
fn box_at(h: &AppHarness, p: kurbo::Point) -> kurbo::Rect {
    preview_boxes(h)
        .into_iter()
        .filter(|b| b.contains(p))
        .min_by(|a, b| a.area().total_cmp(&b.area()))
        .expect("no line there")
}

fn note(h: &AppHarness) -> Option<String> {
    app(h).ui.trace.as_ref().unwrap().note()
}

#[test]
fn the_trace_preview_shows_the_edits_and_notes_only_resets() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let png = dir.path().join("donkey.png");
    picture_png(&png);
    let donkey = import_file(&s, &png);
    select(&s, &[donkey]);
    let mm = |px: f64, py: f64| kurbo::Point::new(px / PICTURE_PX_PER_MM, py / PICTURE_PX_PER_MM);
    let belly_at = mm(225.0, 240.0);
    let speck_at = mm(462.0, 62.0);
    let mut h = rig(&dir, &s, donkey);

    // As traced: the belly where the picture has it.
    open_trace(&mut h, &s, donkey);
    let belly = box_at(&h, belly_at);
    assert_eq!(note(&h), None);
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.trace.is_none());

    // The belly up 2 mm and the speck moved.
    let belly_ref = command_pick(&s, donkey, belly_at.x, belly_at.y)
        .into_iter()
        .find(|(_, holes)| !holes.is_empty())
        .unwrap();
    let speck_ref = command_pick(&s, donkey, speck_at.x, speck_at.y)[0].0;
    run(
        &s,
        "shape.move",
        json!({ "id": donkey, "shapes": [{ "shape": belly_ref.0, "hole": belly_ref.1[0] }], "dy_mm": -2.0 }),
    );
    run(
        &s,
        "shape.move",
        json!({ "id": donkey, "shapes": [{ "shape": speck_ref }], "dx_mm": 1.0 }),
    );

    // The same settings: the preview shows the belly 2 mm up, no note.
    open_trace(&mut h, &s, donkey);
    let boxes = preview_boxes(&h);
    let near = |a: kurbo::Rect, b: kurbo::Rect| close(a, b, 1e-6);
    assert!(
        boxes
            .iter()
            .any(|b| near(*b, belly + kurbo::Vec2::new(0.0, -2.0)))
    );
    assert!(!boxes.iter().any(|b| near(*b, belly)));
    assert_eq!(note(&h), None);
    assert!(
        h.query_by_label_contains("do not fit this trace").is_none()
            && h.query_by_label_contains("does not fit this trace")
                .is_none()
    );

    // A despeckle that removes the speck: its change does not fit.
    type_into(&mut h, "Despeckle (mm²)", "8");
    h.run_steps(3); // run: fixed frames, the preview worker keeps repainting
    step_until(&mut h, "the despeckled preview", |h| {
        has_preview(h)
            && app(h)
                .ui
                .trace
                .as_ref()
                .is_some_and(|d| d.preview.as_ref().unwrap().despeckled > 0)
    });
    let text = "1 of your shape changes does not fit this trace, so that shape goes back as traced. The preview shows the rest in place.";
    assert_eq!(note(&h).as_deref(), Some(text));
    h.get_by_label(text);
    let boxes = preview_boxes(&h);
    assert!(
        boxes
            .iter()
            .any(|b| near(*b, belly + kurbo::Vec2::new(0.0, -2.0)))
    );
}

#[test]
fn the_trace_note_counts_every_change_that_does_not_fit() {
    use flatcraft::ui::import_dialog::trace_note;
    assert_eq!(trace_note(0), None);
    assert_eq!(
        trace_note(3).as_deref(),
        Some(
            "3 of your shape changes do not fit this trace, so those shapes go back as traced. The preview shows the rest in place."
        )
    );
}

#[test]
fn trace_again_inside_keeps_the_object_inside_and_finds_the_picks_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let png = dir.path().join("donkey.png");
    picture_png(&png);
    let donkey = import_file(&s, &png);
    select(&s, &[donkey]);
    let mm = |px: f64, py: f64| kurbo::Point::new(px / PICTURE_PX_PER_MM, py / PICTURE_PX_PER_MM);
    let island_at = mm(100.0, 100.0);
    let mut h = rig(&dir, &s, donkey);
    go_inside(&mut h, &s, donkey);
    let island =
        |s: &SharedSession| shape(command_pick(s, donkey, island_at.x, island_at.y)[0].0 as usize);
    let p = at(&h, &s, donkey, island_at.x, island_at.y);
    click_with(&mut h, p, Modifiers::NONE);
    assert_eq!(picked(&mut h), vec![island(&s)]);
    let steps = undo_len(&s);

    // Trace again with a despeckle that removes the speck: the island
    // stays and is still picked.
    open_trace(&mut h, &s, donkey);
    type_into(&mut h, "Despeckle (mm²)", "8");
    h.run_steps(3); // run: fixed frames, the preview worker keeps repainting
    step_until(&mut h, "the despeckled preview", |h| {
        has_preview(h)
            && app(h)
                .ui
                .trace
                .as_ref()
                .is_some_and(|d| d.preview.as_ref().unwrap().despeckled > 0)
    });
    h.get_by_role_and_label(Role::Button, "Apply").click();
    h.run_plan();
    wait_for_long(&mut h);

    assert!(app(&h).ui.trace.is_none(), "Apply closes the dialog");
    assert_eq!(undo_len(&s), steps + 1, "the trace ran");
    assert_eq!(inside_id(&h), Some(donkey));
    assert_eq!(selection(&s), vec![donkey]);
    assert_eq!(picked(&mut h), vec![island(&s)]);
}

#[test]
fn the_break_notice_counts_what_could_not_be_split() {
    let reply = |skipped: usize| {
        json!({
            "broken": [{ "group": 9, "parts": [1, 2] }],
            "skipped": (0..skipped).map(|n| json!({ "id": n })).collect::<Vec<_>>(),
        })
    };
    let first =
        "Split into 2 parts, kept together in the group 'tag'. Click a part to move it alone.";
    assert_eq!(inside::break_notice(&reply(0), "tag"), first);
    assert_eq!(
        inside::break_notice(&reply(1), "tag"),
        format!("{first} 1 could not be split and stays as it is.")
    );
    assert_eq!(
        inside::break_notice(&reply(2), "tag"),
        format!("{first} 2 could not be split and stay as they are.")
    );
}

#[test]
fn break_apart_is_dimmed_for_an_object_with_a_projection() {
    let dir = tempfile::tempdir().unwrap();
    let (s, donkey, _square) = donkey_and_square(&dir);
    let mut h = rig(&dir, &s, donkey);
    let step = run(&s, "steps.add", json!({}))["id"].as_u64().unwrap();
    let projection = run(
        &s,
        "object.project",
        json!({ "ids": [donkey], "step": step }),
    )["projections"][0]
        .as_u64()
        .unwrap();
    let why = flatcraft_engine::commands::shapes::BREAK_PROJECTED;
    for id in [donkey, projection] {
        select(&s, &[id]);
        h.run_plan();
        assert_eq!(break_why(&mut h, &s).as_deref(), Some(why), "{id}");
    }
}
