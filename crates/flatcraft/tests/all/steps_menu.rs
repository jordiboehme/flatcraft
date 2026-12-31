//! The Step submenu of the object menu and of the menu bar: move objects
//! into another step, project them into it, or into a new step that
//! becomes active. And the toast when projections became plain objects.

use crate::common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui::{Event, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Action;
use flatcraft::ui::canvas::CanvasView;
use flatcraft::ui::context_menu::{self as cm, Item};
use flatcraft::ui::menu_model::{Cmd, Entry, MenuInput, MenuModel, Sub};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn exec(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

fn state(s: &SharedSession) -> Value {
    exec(s, "document.state", json!({}))
}

fn objects(s: &SharedSession) -> Vec<Value> {
    state(s)["objects"].as_array().unwrap().clone()
}

fn step_of(s: &SharedSession, id: u64) -> u32 {
    objects(s).iter().find(|o| o["id"] == id).unwrap()["step"]
        .as_u64()
        .unwrap() as u32
}

fn active_step(s: &SharedSession) -> u32 {
    s.lock().unwrap().doc().document.active_step().0
}

fn step_ids(s: &SharedSession) -> Vec<u32> {
    s.lock()
        .unwrap()
        .doc()
        .document
        .job
        .steps
        .iter()
        .map(|st| st.id.0)
        .collect()
}

/// The projections of `source`, with their steps.
fn projections_of(s: &SharedSession, source: u64) -> Vec<(u64, u32)> {
    objects(s)
        .iter()
        .filter(|o| o["projection"] == source)
        .map(|o| {
            (
                o["id"].as_u64().unwrap(),
                o["step"].as_u64().unwrap() as u32,
            )
        })
        .collect()
}

/// `n` squares 100 mm apart, the first at 20,20.
fn squares(s: &SharedSession, n: usize) -> Vec<u64> {
    (0..n)
        .map(|i| {
            let id = import_square(s);
            exec(
                s,
                "object.move",
                json!({ "ids": [id], "dx_mm": 100.0 * i as f64, "dy_mm": 0.0 }),
            );
            id
        })
        .collect()
}

/// A view where 1 mm is 2 points and 145,45 mm sits at the canvas centre.
fn known_view(h: &mut AppHarness) -> CanvasView {
    let rect = app(h).ui.prepare.canvas_rect;
    let view = CanvasView {
        offset: rect.center().to_vec2() - Vec2::new(145.0, 45.0) * 2.0,
        px_per_mm: 2.0,
    };
    let p = &mut app_mut(h).ui.prepare;
    p.view = view;
    p.fit_pending = false;
    wait_for_workers(h);
    view
}

fn right_click(h: &mut AppHarness, p: Pos2) {
    wait_for_workers(h);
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

/// Right-clicks the centre of square `i` of [`squares`].
fn right_click_square(h: &mut AppHarness, view: &CanvasView, i: usize) {
    let p = view.mm_to_screen(kurbo::Point::new(45.0 + 100.0 * i as f64, 45.0));
    right_click(h, p);
}

/// The rect of the entry `label` in the innermost open menu that shows
/// it (a submenu sits inside its parent menu).
fn entry(h: &AppHarness, label: &str) -> Option<egui::Rect> {
    h.query_all_by_role(Role::Menu)
        .filter_map(|m| {
            m.query_by_role_and_label(Role::Button, label)
                .map(|n| n.rect())
        })
        .next_back()
}

/// The labels of the buttons of the innermost open menu.
fn innermost_rows(h: &AppHarness) -> Vec<String> {
    let menu = h.query_all_by_role(Role::Menu).last().expect("a menu");
    menu.children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .collect()
}

/// Clicks the entry `label` in whichever open menu shows it.
fn click_in_menus(h: &mut AppHarness, label: &str) {
    let at = entry(h, label)
        .unwrap_or_else(|| panic!("no open menu shows {label:?}"))
        .center();
    h.hover_at(at);
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
}

/// Right-click square `i`, then Step > `sub` > `row`.
fn step_menu(h: &mut AppHarness, view: &CanvasView, i: usize, sub: &str, row: &str) {
    right_click_square(h, view, i);
    click_in_menus(h, cm::STEP);
    click_in_menus(h, sub);
    click_in_menus(h, row);
}

/// The accessible name of an item, with its key hint.
fn name(item: Item) -> String {
    match item.hint() {
        Some(hint) => format!("{} {hint}", item.label()),
        None => item.label().to_string(),
    }
}

struct Rig {
    _dir: tempfile::TempDir,
    s: SharedSession,
    h: AppHarness,
    ids: Vec<u64>,
    view: CanvasView,
}

/// Three squares in step 1 and an empty "Step 2"; step 1 active.
fn rig() -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = squares(&s, 3);
    exec(&s, "steps.add", json!({}));
    exec(&s, "object.select", json!({ "ids": [] }));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let view = known_view(&mut h);
    Rig {
        _dir: dir,
        s,
        h,
        ids,
        view,
    }
}

#[test]
fn step_submenu_moves_and_projects() {
    let mut r = rig();
    assert_eq!(step_ids(&r.s), [1, 2]);
    // Move to step: the square goes into Step 2, one undo step.
    let undo = undo_len(&r.s);
    step_menu(&mut r.h, &r.view, 0, cm::MOVE_TO_STEP, "Step 2");
    assert_eq!(step_of(&r.s, r.ids[0]), 2);
    assert_eq!(undo_len(&r.s), undo + 1);
    // Project into step: a live copy of the square in Step 2.
    step_menu(&mut r.h, &r.view, 1, cm::PROJECT_INTO_STEP, "Step 2");
    assert_eq!(step_of(&r.s, r.ids[1]), 1);
    let p = projections_of(&r.s, r.ids[1]);
    assert_eq!(p.len(), 1, "{p:?}");
    assert_eq!(p[0].1, 2);
    // New step: a third step after the active one, made active, with the
    // square in it.
    assert_eq!(active_step(&r.s), 1);
    let undo = undo_len(&r.s);
    step_menu(&mut r.h, &r.view, 2, cm::MOVE_TO_STEP, cm::NEW_STEP);
    assert_eq!(undo_len(&r.s), undo + 1, "one undo step");
    let steps = step_ids(&r.s);
    assert_eq!(steps.len(), 3, "{steps:?}");
    let new = *steps.iter().find(|id| ![1, 2].contains(*id)).unwrap();
    assert_eq!(steps[1], new, "after the active step");
    assert_eq!(active_step(&r.s), new);
    assert_eq!(step_of(&r.s, r.ids[2]), new);
    // Project into a new step: the original stays, its projection goes
    // into a fourth step, which becomes active.
    exec(&r.s, "steps.show", json!({ "id": 1, "active": true }));
    r.h.run_plan();
    step_menu(&mut r.h, &r.view, 1, cm::PROJECT_INTO_STEP, cm::NEW_STEP);
    let steps = step_ids(&r.s);
    assert_eq!(steps.len(), 4, "{steps:?}");
    let fourth = *steps.iter().find(|id| ![1, 2, new].contains(*id)).unwrap();
    assert_eq!(active_step(&r.s), fourth);
    assert_eq!(step_of(&r.s, r.ids[1]), 1);
    assert!(
        projections_of(&r.s, r.ids[1])
            .iter()
            .any(|(_, st)| *st == fourth)
    );
}

#[test]
fn a_group_is_projected_as_one_projected_group() {
    let mut r = rig();
    let g = exec(&r.s, "object.group", json!({ "ids": [r.ids[0], r.ids[1]] }))["group_id"]
        .as_u64()
        .unwrap();
    exec(&r.s, "object.select", json!({ "ids": [] }));
    r.h.run_plan();
    step_menu(&mut r.h, &r.view, 0, cm::PROJECT_INTO_STEP, "Step 2");
    let g = flatcraft_core::document::ObjectId(g);
    let st = r.s.lock().unwrap();
    let doc = &st.doc().document;
    let projected: Vec<_> = doc
        .groups
        .iter()
        .filter(|n| n.projection.map(|p| p.source) == Some(g))
        .collect();
    assert_eq!(projected.len(), 1, "one projected group");
}

#[test]
fn step_rows_list_the_other_steps_with_cards() {
    let mut r = rig();
    exec(&r.s, "steps.add", json!({ "name": "Pen lines" }));
    r.h.run_plan();
    right_click_square(&mut r.h, &r.view, 0);
    click_in_menus(&mut r.h, cm::STEP);
    click_in_menus(&mut r.h, cm::MOVE_TO_STEP);
    // The other steps by name in cut order (the new one went after the
    // active step), then New step; never the object's own.
    assert_eq!(innermost_rows(&r.h), ["Pen lines", "Step 2", cm::NEW_STEP]);
    // Every entry says what it does, in plain words without an em-dash.
    for card in [
        cm::STEP_CARD,
        cm::MOVE_TO_STEP_CARD,
        cm::PROJECT_INTO_STEP_CARD,
        cm::NEW_STEP_MOVE_CARD,
        cm::NEW_STEP_PROJECT_CARD,
    ] {
        assert!(!card.contains('\u{2014}'), "{card}");
    }
    r.h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    let at = entry(&r.h, cm::NEW_STEP).unwrap().center();
    r.h.hover_at(at);
    r.h.run_plan();
    r.h.run_plan();
    r.h.get_by_label(&flatcraft::ui::groups::full(cm::NEW_STEP_MOVE_CARD));
}

#[test]
fn new_step_is_dimmed_at_nine_steps() {
    let mut r = rig();
    for _ in 0..7 {
        exec(&r.s, "steps.add", json!({}));
    }
    r.h.run_plan();
    right_click_square(&mut r.h, &r.view, 0);
    click_in_menus(&mut r.h, cm::STEP);
    click_in_menus(&mut r.h, cm::MOVE_TO_STEP);
    let node =
        r.h.query_all_by_role(Role::Menu)
            .filter_map(|m| m.query_by_role_and_label(Role::Button, cm::NEW_STEP))
            .next_back()
            .unwrap();
    assert!(node.accesskit_node().is_disabled());
}

#[test]
fn object_menu_fits_900pt_with_steps() {
    // The longest menu: a picture imported from a file (Trace again and
    // Source file), now with the Step row, in a project of nine steps.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("dot.png");
    std::fs::write(
        &path,
        include_bytes!("../../../flatcraft-import/tests/fixtures/dot_no_dpi.png"),
    )
    .unwrap();
    let id = exec(&s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    for _ in 0..8 {
        exec(&s, "steps.add", json!({}));
    }
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let b = objects(&s).into_iter().find(|o| o["id"] == id).unwrap()["bounds_mm"].clone();
    let mid = Vec2::new(
        ((b["x0"].as_f64().unwrap() + b["x1"].as_f64().unwrap()) / 2.0) as f32,
        ((b["y0"].as_f64().unwrap() + b["y1"].as_f64().unwrap()) / 2.0) as f32,
    );
    let rect = app(&h).ui.prepare.canvas_rect;
    let p = &mut app_mut(&mut h).ui.prepare;
    p.view = CanvasView {
        offset: rect.center().to_vec2() - mid * 2.0,
        px_per_mm: 2.0,
    };
    p.fit_pending = false;
    wait_for_workers(&mut h);
    let window = h.ctx.content_rect();
    assert_eq!(window.height(), 900.0);
    right_click(&mut h, rect.center());
    let menu = h.get_by_role(Role::Menu);
    menu.get_by_label(cm::STEP);
    menu.get_by_label(&name(Item::TraceAgain));
    let first = menu.get_by_label(&name(Item::Duplicate)).rect();
    let delete = menu.get_by_label(&name(Item::Delete)).rect();
    let row = delete.height() + 6.0;
    assert!(window.contains_rect(delete), "{delete:?} in {window:?}");
    let height = delete.bottom() - first.top();
    assert!(
        height + row <= window.height() - 20.0,
        "the menu is {height} pt tall: no row to spare in {window:?}"
    );
    // The step rows of a project of nine steps fit too.
    click_in_menus(&mut h, cm::STEP);
    click_in_menus(&mut h, cm::MOVE_TO_STEP);
    assert_eq!(innermost_rows(&h).len(), 9, "8 other steps and New step");
    for label in innermost_rows(&h) {
        let at = entry(&h, &label).unwrap();
        assert!(window.contains_rect(at), "{label}: {at:?} in {window:?}");
    }
}

#[test]
fn became_plain_toast_counts() {
    assert_eq!(
        flatcraft_engine::projection::became_plain_text(1),
        "1 projection became a plain object"
    );
    assert_eq!(
        flatcraft_engine::projection::became_plain_text(2),
        "2 projections became plain objects"
    );
    let mut r = rig();
    let made = exec(
        &r.s,
        "object.project",
        json!({ "ids": [r.ids[0], r.ids[1]], "step": 2 }),
    );
    assert_eq!(made["projections"].as_array().unwrap().len(), 2);
    exec(&r.s, "steps.show", json!({ "id": 1, "active": true }));
    exec(
        &r.s,
        "object.select",
        json!({ "ids": [r.ids[0], r.ids[1]] }),
    );
    r.h.run_plan();
    // Deleting both originals from the window: their projections stay as
    // plain objects, and a toast says so with an Undo.
    let ctx = r.h.ctx.clone();
    let doc_id = s_doc(&r.s);
    app_mut(&mut r.h).apply(
        &ctx,
        vec![Action::run(
            doc_id,
            "object.delete",
            json!({ "ids": [r.ids[0], r.ids[1]] }),
        )],
    );
    r.h.run_plan();
    let text = "2 projections became plain objects";
    assert!(
        app(&r.h).ui.toasts.iter().any(|t| t.text == text),
        "{:?}",
        app(&r.h)
            .ui
            .toasts
            .iter()
            .map(|t| &t.text)
            .collect::<Vec<_>>()
    );
    assert!(objects(&r.s).iter().all(|o| o["projection"].is_null()));
    // The notice's Undo: the lowest one (the app bar's sits at the top).
    let at =
        r.h.query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
            .map(|n| n.rect())
            .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
            .unwrap()
            .center();
    r.h.hover_at(at);
    r.h.run_plan();
    for pressed in [true, false] {
        r.h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    r.h.run_plan();
    // Undo brings the originals back, and the projections with them.
    assert_eq!(projections_of(&r.s, r.ids[0]).len(), 1);
    assert_eq!(projections_of(&r.s, r.ids[1]).len(), 1);
    // One projection: the singular text.
    exec(&r.s, "object.select", json!({ "ids": [r.ids[0]] }));
    app_mut(&mut r.h).apply(
        &ctx,
        vec![Action::run(
            doc_id,
            "object.delete",
            json!({ "ids": [r.ids[0]] }),
        )],
    );
    r.h.run_plan();
    assert!(
        app(&r.h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == "1 projection became a plain object")
    );
}

fn s_doc(s: &SharedSession) -> u64 {
    s.lock().unwrap().doc().id()
}

// ------------------------------------------------------------- menu bar

fn model_of(h: &mut AppHarness) -> MenuModel {
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(h), &ctx);
    let a = app(h);
    MenuModel::build(&MenuInput {
        workspace: a.ui.workspace,
        snap: Some(&snap),
        prepare: &a.ui.prepare,
        can_undo: true,
        can_redo: false,
        text_focused: false,
        send_ready: false,
        selected_ready: false,
        file_ready: false,
        recent: &[],
        modal: false,
    })
}

fn sub_of<'a>(entries: &'a [Entry], id: &str) -> &'a Sub {
    entries
        .iter()
        .find_map(|e| match e {
            Entry::Sub(s) if s.id == id => Some(s),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {id} submenu"))
}

#[test]
fn the_menu_bar_has_the_two_step_entries() {
    let mut r = rig();
    exec(&r.s, "object.select", json!({ "ids": [r.ids[0]] }));
    r.h.run_plan();
    let m = model_of(&mut r.h);
    let object = m.menus.iter().find(|s| s.id == "object").unwrap();
    let move_to = sub_of(&object.entries, "step-move");
    let project = sub_of(&object.entries, "step-project");
    assert_eq!(move_to.title, cm::MOVE_TO_STEP);
    assert_eq!(project.title, cm::PROJECT_INTO_STEP);
    let leaves = |s: &Sub| -> Vec<(Cmd, String, bool)> {
        s.entries
            .iter()
            .filter_map(|e| match e {
                Entry::Item(l) => Some((l.cmd.clone(), l.title.clone(), l.enabled)),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        leaves(move_to),
        [
            (Cmd::MoveToStep(2), "Step 2".to_string(), true),
            (Cmd::MoveToNewStep, cm::NEW_STEP.to_string(), true),
        ]
    );
    assert_eq!(
        leaves(project),
        [
            (Cmd::ProjectIntoStep(2), "Step 2".to_string(), true),
            (Cmd::ProjectIntoNewStep, cm::NEW_STEP.to_string(), true),
        ]
    );
    for cmd in [
        Cmd::MoveToStep(2),
        Cmd::ProjectIntoStep(2),
        Cmd::MoveToNewStep,
        Cmd::ProjectIntoNewStep,
    ] {
        assert_eq!(Cmd::parse(&cmd.id()), Some(cmd.clone()));
    }
    // A click runs it like the context menu.
    let ctx = r.h.ctx.clone();
    app_mut(&mut r.h).apply(&ctx, vec![Action::Menu(Cmd::MoveToStep(2))]);
    r.h.run_plan();
    assert_eq!(step_of(&r.s, r.ids[0]), 2);
    // Nothing selected: dimmed.
    exec(&r.s, "object.select", json!({ "ids": [] }));
    r.h.run_plan();
    let m = model_of(&mut r.h);
    let object = m.menus.iter().find(|s| s.id == "object").unwrap();
    assert!(!sub_of(&object.entries, "step-move").enabled);
    assert!(!sub_of(&object.entries, "step-project").enabled);
}

/// An Auto-arrange group cannot be projected: Project into step and its
/// New step are dimmed with the reason; Move to step stays.
#[test]
fn project_into_is_dimmed_for_an_arranged_group() {
    let mut r = rig();
    exec(
        &r.s,
        "group.auto_arrange",
        json!({ "ids": [r.ids[0], r.ids[1]] }),
    );
    r.h.run_plan();
    // Both members picked on the mat: the group goes as one.
    let g = [r.ids[0], r.ids[1]];
    let ctx = r.h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut r.h), &ctx);
    let st = &app(&r.h).ui.prepare;
    let why = flatcraft_engine::projection::ARRANGED;
    assert_eq!(Item::ProjectInto(2).why(&snap, st, &g), Some(why));
    assert_eq!(Item::ProjectIntoNewStep.why(&snap, st, &g), Some(why));
    assert_eq!(Item::MoveTo(2).why(&snap, st, &g), None);
    // A plain object still can.
    assert_eq!(Item::ProjectInto(2).why(&snap, st, &[r.ids[2]]), None);
}

/// A New step the engine refuses adds no step and keeps the active step:
/// one object of a group cannot go on its own.
#[test]
fn a_refused_new_step_adds_no_step() {
    let mut r = rig();
    exec(&r.s, "object.group", json!({ "ids": [r.ids[0], r.ids[1]] }));
    r.h.run_plan();
    let doc_id = r.s.lock().unwrap().doc().id();
    let undo = undo_len(&r.s);
    let ctx = r.h.ctx.clone();
    app_mut(&mut r.h).apply(
        &ctx,
        vec![Action::NewStepWith {
            doc_id,
            after: 1,
            ids: vec![r.ids[0]],
            project: false,
        }],
    );
    r.h.run_plan();
    assert_eq!(step_ids(&r.s), [1, 2]);
    assert_eq!(active_step(&r.s), 1);
    assert_eq!(undo_len(&r.s), undo);
}

#[test]
fn detach_makes_a_projection_plain() {
    let mut r = rig();
    let p = exec(
        &r.s,
        "object.project",
        json!({ "ids": [r.ids[1]], "step": 2 }),
    )["projections"][0]
        .as_u64()
        .unwrap();
    exec(&r.s, "object.select", json!({ "ids": [] }));
    r.h.run_plan();
    // A plain object: the row is there, dimmed.
    right_click_square(&mut r.h, &r.view, 0);
    click_in_menus(&mut r.h, cm::STEP);
    let rows = innermost_rows(&r.h);
    assert!(rows.iter().any(|l| l == cm::DETACH_PROJECTION), "{rows:?}");
    let menu = r.h.query_all_by_role(Role::Menu).last().unwrap();
    assert!(
        menu.get_by_label(cm::DETACH_PROJECTION)
            .accesskit_node()
            .is_disabled(),
        "dimmed without a projection"
    );
    r.h.event(Event::Key {
        key: egui::Key::Escape,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    r.h.run_plan();
    // The menu bar's row follows the selection.
    let detach_on = |h: &mut AppHarness| {
        let m = model_of(h);
        let object = m.menus.iter().find(|s| s.id == "object").unwrap();
        object
            .entries
            .iter()
            .find_map(|e| match e {
                Entry::Item(l) if l.cmd == Cmd::DetachProjection => Some(l.enabled),
                _ => None,
            })
            .expect("Object > Detach from original")
    };
    exec(&r.s, "object.select", json!({ "ids": [r.ids[0]] }));
    r.h.run_plan();
    assert!(!detach_on(&mut r.h));
    exec(&r.s, "object.select", json!({ "ids": [p] }));
    r.h.run_plan();
    assert!(detach_on(&mut r.h));
    assert_eq!(
        Cmd::parse(&Cmd::DetachProjection.id()),
        Some(Cmd::DetachProjection)
    );
    // The projection in step 2: Step > Detach from original makes it a
    // plain object in its step, in one undo step.
    exec(&r.s, "object.select", json!({ "ids": [] }));
    exec(&r.s, "steps.show", json!({ "id": 2, "active": true }));
    r.h.run_plan();
    let undo = undo_len(&r.s);
    right_click_square(&mut r.h, &r.view, 1);
    click_in_menus(&mut r.h, cm::STEP);
    click_in_menus(&mut r.h, cm::DETACH_PROJECTION);
    assert_eq!(undo_len(&r.s), undo + 1, "one undo step");
    assert!(projections_of(&r.s, r.ids[1]).is_empty());
    assert_eq!(step_of(&r.s, p), 2);
    assert_eq!(step_of(&r.s, r.ids[1]), 1);
}
