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
use egui_kittest::kittest::Queryable as _;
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
    to_prepare(&mut h);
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
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    h.run_plan();
    assert_eq!(inside_id(&h), None);
    to_prepare(&mut h);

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
