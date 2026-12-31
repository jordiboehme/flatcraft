//! The context menu of the canvas and of the Objects panel, driven through
//! egui_kittest.

use crate::common;
use common::RunPlan;

use std::path::{Path, PathBuf};

use common::{
    AppHarness, FakePicker, app, app_mut, harness, harness_with, import_square, session, to_layout,
    undo_len, wait_for_workers,
};
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::canvas::CanvasView;
use flatcraft::ui::context_menu::Item;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn exec(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

fn state(s: &SharedSession) -> Value {
    exec(s, "document.state", json!({}))
}

fn object(s: &SharedSession, id: u64) -> Value {
    state(s)["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

fn selection(s: &SharedSession) -> Vec<u64> {
    state(s)["selection"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect()
}

fn select(s: &SharedSession, ids: &[u64]) {
    exec(s, "object.select", json!({ "ids": ids }));
}

fn object_count(s: &SharedSession) -> usize {
    state(s)["objects"].as_array().unwrap().len()
}

/// A square of `side` mm in a file; the page is 200 mm.
fn write_square(path: &Path, side: f64) {
    std::fs::write(
        path,
        format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="{side}" height="{side}"/></svg>"#
        ),
    )
    .unwrap();
}

fn import_file(s: &SharedSession, path: &Path) -> u64 {
    exec(s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap()
}

/// A black ring on white, to import as a picture.
fn write_ring(path: &Path) {
    let mut px = tiny_skia::Pixmap::new(200, 200).unwrap();
    px.fill(tiny_skia::Color::WHITE);
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(tiny_skia::Color::BLACK);
    let circle = tiny_skia::PathBuilder::from_circle(100.0, 100.0, 80.0).unwrap();
    px.fill_path(
        &circle,
        &paint,
        tiny_skia::FillRule::Winding,
        tiny_skia::Transform::identity(),
        None,
    );
    px.save_png(path).unwrap();
}

/// `n` squares, 100 mm apart from the first at 45,45 mm.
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

/// A view where 1 mm is 2 points and 145,45 mm (the second square) sits at
/// the canvas centre.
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

fn at_mm(view: &CanvasView, x: f64, y: f64) -> Pos2 {
    view.mm_to_screen(kurbo::Point::new(x, y))
}

fn press(h: &mut AppHarness, p: Pos2, button: PointerButton) {
    // The hit test reads the shapes the worker builds.
    wait_for_workers(h);
    h.event(Event::PointerMoved(p));
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: p,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
    h.run_plan();
}

fn right_click(h: &mut AppHarness, p: Pos2) {
    press(h, p, PointerButton::Secondary);
}

fn left_click(h: &mut AppHarness, p: Pos2) {
    press(h, p, PointerButton::Primary);
}

fn menu_open(h: &AppHarness) -> bool {
    h.query_by_role(Role::Menu).is_some()
}

/// The accessible name of an item, with its key hint.
fn name(item: Item) -> String {
    match item.hint() {
        Some(hint) => format!("{} {hint}", item.label()),
        None => item.label().to_string(),
    }
}

const ALL: [Item; 56] = [
    Item::Duplicate,
    Item::Copies,
    Item::Offset,
    Item::EditShapes,
    Item::BreakApart,
    Item::SplitByColour,
    Item::ConvertToPaths,
    Item::LinkCopies,
    Item::UnlinkCopies,
    Item::Transform,
    Item::RotateLeft,
    Item::RotateRight,
    Item::MirrorHorizontal,
    Item::MirrorVertical,
    Item::Align,
    Item::Distribute,
    Item::Group,
    Item::Ungroup,
    Item::AutoArrangeGroup,
    Item::AutoCopyGroup,
    Item::MakePlainGroup,
    Item::Order,
    Item::Step,
    Item::BringToFront,
    Item::BringForward,
    Item::SendBackward,
    Item::SendToBack,
    Item::Hide,
    Item::Show,
    Item::SkipCutting,
    Item::CutAgain,
    Item::PickKeep,
    Item::LineStyle,
    Item::MoveLines,
    Item::Rename,
    Item::TraceAgain,
    Item::SourceFile,
    Item::Reload,
    Item::Reconnect,
    Item::RevealSource,
    Item::CopySourcePath,
    Item::UnlinkFile,
    Item::PutOnCutList,
    Item::ExportSelected,
    Item::CutToClipboard,
    Item::CopyToClipboard,
    Item::Paste,
    Item::PasteInPlace,
    Item::PasteHere,
    Item::PasteAs,
    Item::PasteSpecial,
    Item::Delete,
    Item::Import,
    Item::SelectAll,
    Item::ArrangeOnce,
    Item::ZoomToFit,
];

/// The items the open menu shows, in order.
fn shown(h: &AppHarness) -> Vec<Item> {
    let menu = h.get_by_role(Role::Menu);
    let labels: Vec<String> = menu
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .collect();
    // The exact name first, else the longest label the entry starts with
    // ("Paste in place" is no "Paste", "Include again" no "Cut").
    labels
        .iter()
        .map(|l| {
            ALL.iter()
                .find(|i| &name(**i) == l)
                .or_else(|| {
                    ALL.iter()
                        .filter(|i| l.starts_with(&format!("{} ", i.label())))
                        .max_by_key(|i| i.label().len())
                })
                .copied()
                .unwrap_or_else(|| panic!("unknown menu entry {l:?}"))
        })
        .collect()
}

/// Whether the open menu shows `item` dimmed.
fn dimmed(h: &AppHarness, item: Item) -> bool {
    h.get_by_role(Role::Menu)
        .get_by_label(&name(item))
        .accesskit_node()
        .is_disabled()
}

/// The dimmed items of the open menu, in order.
fn dimmed_items(h: &AppHarness) -> Vec<Item> {
    shown(h).into_iter().filter(|i| dimmed(h, *i)).collect()
}

fn click_item(h: &mut AppHarness, item: Item) {
    h.get_by_role(Role::Menu).get_by_label(&name(item)).click();
    h.run_plan();
}

/// Clicks `item` in the open submenu of `parent` (the menu without the
/// `parent` row).
fn click_in_sub(h: &mut AppHarness, parent: Item, item: Item) {
    h.query_all_by_role(Role::Menu)
        .find(|m| m.query_by_label(&name(parent)).is_none())
        .expect("the submenu is open")
        .get_by_label(&name(item))
        .click();
    h.run_plan();
}

/// Items with a submenu: opens it and clicks `entry`.
fn click_sub(h: &mut AppHarness, item: Item, entry: &str) {
    click_item(h, item);
    let sub = h
        .query_all_by_role(Role::Menu)
        .find(|m| m.query_by_label(entry).is_some())
        .expect("the submenu is open");
    sub.get_by_label(entry).click();
    h.run_plan();
}

struct Rig {
    _dir: tempfile::TempDir,
    s: SharedSession,
    h: AppHarness,
    ids: Vec<u64>,
    view: CanvasView,
}

/// `n` squares in Prepare with the known view.
fn rig(n: usize) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = squares(&s, n);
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

impl Rig {
    /// Right-clicks the centre of object `i` (selection untouched).
    fn right_click_object(&mut self, i: usize) {
        let p = at_mm(&self.view, 45.0 + 100.0 * i as f64, 45.0);
        right_click(&mut self.h, p);
    }

    fn items(&self) -> Vec<Item> {
        shown(&self.h)
    }
}

// ------------------------------------------------------------ selection

#[test]
fn right_click_selects_an_object_outside_the_selection() {
    let mut r = rig(2);
    select(&r.s, &[r.ids[0]]);
    r.h.run_plan();
    r.right_click_object(1);
    assert!(menu_open(&r.h));
    assert_eq!(selection(&r.s), vec![r.ids[1]]);
}

#[test]
fn right_click_inside_the_selection_keeps_it() {
    let mut r = rig(3);
    select(&r.s, &[r.ids[0], r.ids[1]]);
    r.h.run_plan();
    r.right_click_object(1);
    assert!(menu_open(&r.h));
    assert_eq!(selection(&r.s), vec![r.ids[0], r.ids[1]]);
    // The menu is the one of two objects.
    assert!(r.items().contains(&Item::Align));
}

#[test]
fn right_click_on_the_empty_mat_clears_the_selection() {
    let mut r = rig(1);
    select(&r.s, &[r.ids[0]]);
    r.h.run_plan();
    right_click(&mut r.h, at_mm(&r.view, 200.0, 200.0));
    assert!(menu_open(&r.h));
    assert!(selection(&r.s).is_empty());
}

#[test]
fn right_click_uses_the_hit_test_of_the_left_click() {
    // A point 2 mm outside the object (3 points of slack at 2 points per
    // mm still reach it): both clicks find the object.
    let mut r = rig(1);
    let near = at_mm(&r.view, 45.0 + 25.0 + 1.0, 45.0);
    left_click(&mut r.h, near);
    assert_eq!(selection(&r.s), vec![r.ids[0]]);
    select(&r.s, &[]);
    r.h.run_plan();
    right_click(&mut r.h, near);
    assert_eq!(selection(&r.s), vec![r.ids[0]]);
    // Far off: neither finds it.
    let far = at_mm(&r.view, 45.0 + 25.0 + 10.0, 45.0);
    select(&r.s, &[]);
    r.h.run_plan();
    left_click(&mut r.h, far);
    assert!(selection(&r.s).is_empty());
    right_click(&mut r.h, far);
    assert!(selection(&r.s).is_empty());
}

#[test]
fn objects_panel_rows_use_the_same_rule() {
    let mut r = rig(2);
    select(&r.s, &[r.ids[0]]);
    r.h.run_plan();
    // Two rows named "square": the second is the second object.
    let row =
        r.h.query_all_by_role_and_label(Role::Button, "square")
            .nth(1)
            .unwrap();
    row.click_secondary();
    r.h.run_plan();
    r.h.run_plan();
    assert!(menu_open(&r.h));
    assert_eq!(selection(&r.s), vec![r.ids[1]]);
    assert!(r.items().contains(&Item::Rename));
}

// ------------------------------------------------------------- item sets

use Item::*;

#[test]
fn the_menu_of_one_object() {
    let mut r = rig(1);
    r.right_click_object(0);
    assert_eq!(
        r.items(),
        vec![
            Duplicate,
            Copies,
            Offset,
            EditShapes,
            BreakApart,
            SplitByColour,
            ConvertToPaths,
            LinkCopies,
            Transform,
            Align,
            Distribute,
            Group,
            Ungroup,
            AutoArrangeGroup,
            AutoCopyGroup,
            MakePlainGroup,
            Order,
            Step,
            Hide,
            SkipCutting,
            PickKeep,
            LineStyle,
            Rename,
            PutOnCutList,
            ExportSelected,
            CutToClipboard,
            CopyToClipboard,
            Paste,
            PasteSpecial,
            Delete
        ]
    );
    // Not now: shown dimmed, with the reason on hover.
    assert_eq!(
        dimmed_items(&r.h),
        vec![
            BreakApart,
            SplitByColour,
            ConvertToPaths,
            LinkCopies,
            Distribute,
            Group,
            Ungroup,
            MakePlainGroup,
            Order,
            Paste,
            PasteSpecial
        ]
    );
}

#[test]
fn trace_again_with_several_objects_is_dimmed_and_link_follows_the_design() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let png = dir.path().join("ring.png");
    write_ring(&png);
    let pic = import_file(&s, &png);
    let square = import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let st = &app(&h).ui.prepare;
    let flat = |ids: &[u64]| -> Vec<Item> {
        flatcraft::ui::context_menu::items(&snap, st, ids)
            .into_iter()
            .flatten()
            .collect()
    };
    // A picture with another object: Trace again is listed, dimmed.
    let both = [pic, square];
    assert!(flat(&both).contains(&TraceAgain));
    assert_eq!(
        TraceAgain.why(&snap, st, &both),
        Some("Select only one picture to trace it again.")
    );
    assert_eq!(TraceAgain.why(&snap, st, &[pic]), None);
    // Only vectors: it can never apply, so it is left out.
    assert!(!flat(&[square]).contains(&TraceAgain));
    // Link copies: one object says why; different designs can never be
    // linked, so it is left out.
    assert!(flat(&[square]).contains(&LinkCopies));
    assert!(LinkCopies.why(&snap, st, &[square]).is_some());
    assert!(!flat(&both).contains(&LinkCopies));
}

#[test]
fn the_menu_of_two_objects() {
    let mut r = rig(2);
    select(&r.s, &r.ids.clone());
    r.h.run_plan();
    r.right_click_object(0);
    // Two imports of one file: the same bytes, so they can be linked.
    assert_eq!(
        r.items(),
        vec![
            Duplicate,
            Copies,
            Offset,
            EditShapes,
            BreakApart,
            SplitByColour,
            ConvertToPaths,
            LinkCopies,
            Transform,
            Align,
            Distribute,
            Group,
            Ungroup,
            AutoArrangeGroup,
            AutoCopyGroup,
            MakePlainGroup,
            Order,
            Step,
            Hide,
            SkipCutting,
            PickKeep,
            LineStyle,
            Rename,
            PutOnCutList,
            ExportSelected,
            CutToClipboard,
            CopyToClipboard,
            Paste,
            PasteSpecial,
            Delete
        ]
    );
    assert_eq!(
        dimmed_items(&r.h),
        vec![
            Copies,
            EditShapes,
            BreakApart,
            SplitByColour,
            ConvertToPaths,
            Distribute,
            Ungroup,
            AutoCopyGroup,
            MakePlainGroup,
            Order,
            Rename,
            Paste,
            PasteSpecial
        ]
    );
}

#[test]
fn the_menu_of_three_objects_adds_distribute() {
    let mut r = rig(3);
    select(&r.s, &r.ids.clone());
    r.h.run_plan();
    r.right_click_object(1);
    let items = r.items();
    assert!(
        items.contains(&Align) && items.contains(&Distribute),
        "{items:?}"
    );
    // Rename and Copies are for one object: dimmed, not gone. With every
    // object picked there is nothing to pass in the stacking order.
    assert_eq!(
        dimmed_items(&r.h),
        vec![
            Copies,
            EditShapes,
            BreakApart,
            SplitByColour,
            ConvertToPaths,
            Ungroup,
            AutoCopyGroup,
            MakePlainGroup,
            Order,
            Rename,
            Paste,
            PasteSpecial
        ]
    );
}

#[test]
fn the_menu_of_a_picture_offers_trace_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let png = dir.path().join("ring.png");
    write_ring(&png);
    let id = import_file(&s, &png);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let rect = app(&h).ui.prepare.canvas_rect;
    let bounds = object(&s, id)["bounds_mm"].clone();
    let cx = (bounds["x0"].as_f64().unwrap() + bounds["x1"].as_f64().unwrap()) / 2.0;
    let cy = (bounds["y0"].as_f64().unwrap() + bounds["y1"].as_f64().unwrap()) / 2.0;
    let view = CanvasView {
        offset: rect.center().to_vec2() - Vec2::new(cx as f32, cy as f32) * 2.0,
        px_per_mm: 2.0,
    };
    app_mut(&mut h).ui.prepare.view = view;
    app_mut(&mut h).ui.prepare.fit_pending = false;
    h.run_plan();
    // The ring has a hole: click on its band.
    let x1 = bounds["x1"].as_f64().unwrap();
    right_click(&mut h, at_mm(&view, x1 - 2.0, cy));
    let items = shown(&h);
    assert!(items.contains(&TraceAgain), "{items:?}");
    // The Trace dialog keeps repainting while its preview builds.
    h.get_by_role(Role::Menu)
        .get_by_label(&name(TraceAgain))
        .click();
    h.step();
    h.step();
    assert!(app(&h).ui.trace.is_some());
}

#[test]
fn the_menu_of_a_linked_copy_offers_unlink_and_link() {
    let mut r = rig(1);
    let copies = exec(
        &r.s,
        "object.copies",
        json!({ "id": r.ids[0], "count": 2, "linked": true }),
    );
    let copy = copies["ids"][0].as_u64().unwrap();
    r.h.run_plan();
    let view = r.view;
    // The copies sit to the right of the original, 55 mm apart.
    let b = object(&r.s, copy)["bounds_mm"].clone();
    let cx = (b["x0"].as_f64().unwrap() + b["x1"].as_f64().unwrap()) / 2.0;
    right_click(&mut r.h, at_mm(&view, cx, 45.0));
    let items = r.items();
    assert!(items.contains(&UnlinkCopies), "{items:?}");
    assert!(!items.contains(&LinkCopies), "{items:?}");
    click_item(&mut r.h, UnlinkCopies);
    assert!(object(&r.s, copy)["id"].is_u64());
    // Unlinked: the copy is on its own again.
    let st = r.s.lock().unwrap();
    assert!(
        st.doc()
            .document
            .get(flatcraft_core::document::ObjectId(copy))
            .unwrap()
            .link_group
            .is_none()
    );
}

#[test]
fn link_copies_is_offered_for_copies_of_one_source() {
    let mut r = rig(1);
    let d = exec(&r.s, "object.duplicate", json!({ "ids": [r.ids[0]] }));
    let dup = d["ids"][0].as_u64().unwrap();
    select(&r.s, &[r.ids[0], dup]);
    r.h.run_plan();
    r.right_click_object(0);
    assert!(r.items().contains(&LinkCopies), "{:?}", r.items());
    click_item(&mut r.h, LinkCopies);
    let group = |id: u64| {
        r.s.lock()
            .unwrap()
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap()
            .link_group
    };
    assert!(group(dup).is_some());
    assert_eq!(group(dup), group(r.ids[0]));
}

#[test]
fn the_menu_of_the_empty_mat() {
    let mut r = rig(2);
    right_click(&mut r.h, at_mm(&r.view, 200.0, 120.0));
    let pastes = [Paste, PasteHere, PasteAs, PasteInPlace];
    let rest = [Import, SelectAll, ArrangeOnce, ZoomToFit];
    assert_eq!(r.items(), [&pastes[..], &rest[..]].concat());
    // Nothing copied yet: the Pastes wait.
    assert_eq!(dimmed_items(&r.h), pastes.to_vec());
    // No objects: nothing to select or arrange, so those are dimmed.
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness(&dir, session(&dir), false);
    to_layout(&mut h);
    let rect = app(&h).ui.prepare.canvas_rect;
    right_click(&mut h, rect.center());
    assert_eq!(shown(&h), [&pastes[..], &rest[..]].concat());
    assert_eq!(
        dimmed_items(&h),
        vec![
            Paste,
            PasteHere,
            PasteAs,
            PasteInPlace,
            SelectAll,
            ArrangeOnce
        ]
    );
}

#[test]
fn a_dimmed_item_says_why_and_does_nothing() {
    let mut r = rig(2);
    select(&r.s, &r.ids.clone());
    r.h.run_plan();
    r.h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    r.right_click_object(0);
    assert!(dimmed(&r.h, Distribute));
    // Its card: the reason first, then what it does.
    let at =
        r.h.get_by_role(Role::Menu)
            .get_by_label(&name(Distribute))
            .rect()
            .center();
    r.h.hover_at(egui::pos2(at.x, at.y));
    r.h.run_plan();
    r.h.run_plan();
    r.h.get_by_label("Select 3 or more objects first.");
    r.h.get_by_label(Distribute.description());
    let undo = undo_len(&r.s);
    r.h.get_by_role(Role::Menu)
        .get_by_role_and_label(Role::Button, &name(Distribute))
        .click();
    r.h.run_plan();
    assert_eq!(undo_len(&r.s), undo, "nothing ran");
    // The titles of ribbon actions come from the table.
    for item in [
        Duplicate,
        Copies,
        RotateLeft,
        MirrorVertical,
        Delete,
        ArrangeOnce,
    ] {
        assert_eq!(Some(item.label()), item.tool().map(|t| t.title));
    }
}

#[test]
fn a_hidden_object_offers_show_and_a_skipped_one_cut_again() {
    let mut r = rig(1);
    exec(
        &r.s,
        "object.set_cut",
        json!({ "ids": [r.ids[0]], "cut": false }),
    );
    r.h.run_plan();
    r.right_click_object(0);
    let items = r.items();
    assert!(items.contains(&CutAgain) && !items.contains(&SkipCutting));
    click_item(&mut r.h, CutAgain);
    assert_eq!(object(&r.s, r.ids[0])["cut_enabled"], true);
    // Hidden objects are reached through the Objects panel.
    exec(
        &r.s,
        "object.set_visible",
        json!({ "ids": [r.ids[0]], "visible": false }),
    );
    r.h.run_plan();
    r.h.get_by_role_and_label(Role::Button, "square")
        .click_secondary();
    r.h.run_plan();
    r.h.run_plan();
    let items = r.items();
    assert!(items.contains(&Show) && !items.contains(&Hide), "{items:?}");
}

// ----------------------------------------------------------- the commands

#[test]
fn duplicate_and_delete_run_the_ribbon_commands() {
    let mut r = rig(1);
    r.right_click_object(0);
    click_item(&mut r.h, Duplicate);
    assert_eq!(object_count(&r.s), 2);
    // The copy is the selection; delete it from its own menu.
    let copy = selection(&r.s)[0];
    assert_ne!(copy, r.ids[0]);
    let b = object(&r.s, copy)["bounds_mm"].clone();
    let p = at_mm(
        &r.view,
        (b["x0"].as_f64().unwrap() + b["x1"].as_f64().unwrap()) / 2.0,
        (b["y0"].as_f64().unwrap() + b["y1"].as_f64().unwrap()) / 2.0,
    );
    right_click(&mut r.h, p);
    click_item(&mut r.h, Delete);
    assert_eq!(object_count(&r.s), 1);
}

#[test]
fn copies_opens_the_rectangular_pattern_panel() {
    let mut r = rig(1);
    r.right_click_object(0);
    click_item(&mut r.h, Copies);
    let p = app(&r.h).ui.prepare.panel.as_ref().unwrap();
    assert_eq!(
        p.kind,
        flatcraft::ui::arrange::PanelKind::RectangularPattern
    );
    r.h.get_by_role_and_label(egui::accesskit::Role::Button, "OK");
}

#[test]
fn rotate_and_mirror_run_the_ribbon_commands() {
    let mut r = rig(1);
    let rotation = |r: &Rig| {
        object(&r.s, r.ids[0])["transform"]["rotation_deg"]
            .as_f64()
            .unwrap()
    };
    r.right_click_object(0);
    click_item(&mut r.h, Transform);
    click_in_sub(&mut r.h, Transform, RotateRight);
    assert!((rotation(&r) - 90.0).abs() < 1e-6, "{}", rotation(&r));
    r.right_click_object(0);
    click_item(&mut r.h, Transform);
    click_in_sub(&mut r.h, Transform, RotateLeft);
    assert!(rotation(&r).abs() < 1e-6);
    r.right_click_object(0);
    click_item(&mut r.h, Transform);
    click_in_sub(&mut r.h, Transform, MirrorHorizontal);
    let mirrored = object(&r.s, r.ids[0])["transform"]["mirror"].clone();
    assert_ne!(mirrored, json!(null));
    assert!(!matches!(mirrored.as_str(), Some("none")), "{mirrored}");
    let undo = undo_len(&r.s);
    r.right_click_object(0);
    click_item(&mut r.h, Transform);
    click_in_sub(&mut r.h, Transform, MirrorVertical);
    assert!(undo_len(&r.s) > undo);
}

#[test]
fn align_and_distribute_run_the_ribbon_commands() {
    let mut r = rig(3);
    // Stagger the middle one, then align the three to the top.
    exec(
        &r.s,
        "object.move",
        json!({ "ids": [r.ids[1]], "dx_mm": 0.0, "dy_mm": 30.0 }),
    );
    select(&r.s, &r.ids.clone());
    r.h.run_plan();
    let top = |r: &Rig, i: usize| object(&r.s, r.ids[i])["bounds_mm"]["y0"].as_f64().unwrap();
    assert!((top(&r, 1) - top(&r, 0)).abs() > 1.0);
    r.right_click_object(0);
    click_sub(&mut r.h, Align, "Align top");
    assert!((top(&r, 1) - top(&r, 0)).abs() < 1e-6);
    assert!(!menu_open(&r.h));
    // Distribute: move the middle one sideways; the gaps become equal.
    exec(
        &r.s,
        "object.move",
        json!({ "ids": [r.ids[1]], "dx_mm": 30.0, "dy_mm": 0.0 }),
    );
    r.h.run_plan();
    let left = |r: &Rig, i: usize| object(&r.s, r.ids[i])["bounds_mm"]["x0"].as_f64().unwrap();
    let uneven = (left(&r, 1) - left(&r, 0)) - (left(&r, 2) - left(&r, 1));
    assert!(uneven.abs() > 1.0);
    r.right_click_object(0);
    click_sub(&mut r.h, Distribute, "Distribute horizontally");
    let even = (left(&r, 1) - left(&r, 0)) - (left(&r, 2) - left(&r, 1));
    assert!(even.abs() < 1e-6, "{even}");
}

#[test]
fn hide_and_skip_cutting_run_the_panel_commands() {
    let mut r = rig(2);
    select(&r.s, &r.ids.clone());
    r.h.run_plan();
    r.right_click_object(0);
    click_item(&mut r.h, SkipCutting);
    // The whole selection takes the new state, as the scissors do.
    for id in &r.ids {
        assert_eq!(object(&r.s, *id)["cut_enabled"], false);
    }
    r.right_click_object(0);
    click_item(&mut r.h, Hide);
    for id in &r.ids {
        assert_eq!(object(&r.s, *id)["visible"], false);
    }
}

#[test]
fn rename_asks_for_a_name_and_runs_the_command() {
    let mut r = rig(1);
    r.right_click_object(0);
    click_item(&mut r.h, Rename);
    assert!(app(&r.h).ui.prepare.rename.is_some());
    r.h.run_plan();
    r.h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    r.h.run_plan();
    r.h.get_by_label("Name").type_text("Lid");
    r.h.run_plan();
    r.h.key_press(Key::Enter);
    r.h.run_plan();
    assert_eq!(object(&r.s, r.ids[0])["name"], "Lid");
    assert!(app(&r.h).ui.prepare.rename.is_none());
    // Undoable.
    exec(&r.s, "edit.undo", json!({}));
    assert_eq!(object(&r.s, r.ids[0])["name"], "square");
}

#[test]
fn rename_cancel_changes_nothing() {
    let mut r = rig(1);
    r.right_click_object(0);
    click_item(&mut r.h, Rename);
    r.h.get_by_role_and_label(Role::Button, "Cancel").click();
    r.h.run_plan();
    assert!(app(&r.h).ui.prepare.rename.is_none());
    assert_eq!(object(&r.s, r.ids[0])["name"], "square");
}

#[test]
fn reload_and_reconnect_follow_the_linked_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let file = dir.path().join("a.svg");
    write_square(&file, 50.0);
    let id = import_file(&s, &file);
    let picker = FakePicker::default();
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |app| app.with_file_picker(p));
    to_layout(&mut h);
    let rect = app(&h).ui.prepare.canvas_rect;
    let b = object(&s, id)["bounds_mm"].clone();
    let (cx, cy) = (
        (b["x0"].as_f64().unwrap() + b["x1"].as_f64().unwrap()) / 2.0,
        (b["y0"].as_f64().unwrap() + b["y1"].as_f64().unwrap()) / 2.0,
    );
    let view = CanvasView {
        offset: rect.center().to_vec2() - Vec2::new(cx as f32, cy as f32) * 2.0,
        px_per_mm: 2.0,
    };
    app_mut(&mut h).ui.prepare.view = view;
    app_mut(&mut h).ui.prepare.fit_pending = false;
    h.run_plan();
    let width = |s: &SharedSession| {
        let b = object(s, id)["bounds_mm"].clone();
        b["x1"].as_f64().unwrap() - b["x0"].as_f64().unwrap()
    };
    assert!((width(&s) - 50.0).abs() < 1e-3, "{}", width(&s));
    // The file grows; Reload reads it.
    write_square(&file, 80.0);
    right_click(&mut h, at_mm(&view, cx, cy));
    let items = shown(&h);
    assert!(items.contains(&SourceFile), "{items:?}");
    click_item(&mut h, SourceFile);
    assert!(
        h.query_by_label(&name(Reload)).is_some() && h.query_by_label(&name(Reconnect)).is_none()
    );
    h.get_by_label(&name(Reload)).click();
    h.run_plan();
    assert!((width(&s) - 80.0).abs() < 1e-3, "{}", width(&s));
    // The file goes away: Reconnect asks where it went.
    let moved: PathBuf = dir.path().join("moved.svg");
    std::fs::rename(&file, &moved).unwrap();
    h.event(Event::WindowFocused(false));
    h.run_plan();
    h.event(Event::WindowFocused(true));
    wait_for_workers(&mut h);
    let b = object(&s, id)["bounds_mm"].clone();
    let (cx, cy) = (
        (b["x0"].as_f64().unwrap() + b["x1"].as_f64().unwrap()) / 2.0,
        (b["y0"].as_f64().unwrap() + b["y1"].as_f64().unwrap()) / 2.0,
    );
    picker.answers.lock().unwrap().push(moved.clone());
    right_click(&mut h, at_mm(&view, cx, cy));
    let items = shown(&h);
    assert!(items.contains(&SourceFile), "{items:?}");
    click_item(&mut h, SourceFile);
    assert!(
        h.query_by_label(&name(Reconnect)).is_some() && h.query_by_label(&name(Reload)).is_none()
    );
    h.get_by_label(&name(Reconnect)).click();
    h.run_plan();
    assert_eq!(picker.requests.lock().unwrap().len(), 1);
    let link = s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap()
        .link
        .clone()
        .unwrap();
    assert_eq!(link.path, moved);
}

#[test]
fn mat_items_import_select_all_arrange_and_fit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids = squares(&s, 2);
    let picker = FakePicker::default();
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |app| app.with_file_picker(p));
    to_layout(&mut h);
    let view = known_view(&mut h);
    let empty = at_mm(&view, 200.0, 120.0);
    // Select all.
    right_click(&mut h, empty);
    click_item(&mut h, SelectAll);
    assert_eq!(selection(&s), ids);
    // Arrange once.
    let undo = undo_len(&s);
    right_click(&mut h, empty);
    click_item(&mut h, ArrangeOnce);
    assert!(undo_len(&s) > undo);
    // Zoom to fit changes the view.
    let view = known_view(&mut h);
    right_click(&mut h, at_mm(&view, 200.0, 120.0));
    click_item(&mut h, ZoomToFit);
    h.run_plan();
    assert_ne!(app(&h).ui.prepare.view, view);
    // Import asks the picker.
    let view = app(&h).ui.prepare.view;
    right_click(&mut h, at_mm(&view, 300.0, 300.0));
    click_item(&mut h, Import);
    assert_eq!(picker.requests.lock().unwrap().len(), 1);
}

// ------------------------------------------------------ closing and keys

#[test]
fn escape_closes_the_menu_and_keeps_the_selection() {
    let mut r = rig(1);
    r.right_click_object(0);
    assert!(menu_open(&r.h));
    r.h.key_press(Key::Escape);
    r.h.run_plan();
    assert!(!menu_open(&r.h));
    assert_eq!(selection(&r.s), vec![r.ids[0]]);
}

#[test]
fn a_click_outside_closes_the_menu() {
    let mut r = rig(1);
    r.right_click_object(0);
    assert!(menu_open(&r.h));
    left_click(&mut r.h, at_mm(&r.view, 200.0, 120.0));
    assert!(!menu_open(&r.h));
}

#[test]
fn delete_key_waits_while_the_menu_is_open() {
    let mut r = rig(1);
    r.right_click_object(0);
    assert!(menu_open(&r.h));
    r.h.key_press(Key::Delete);
    r.h.run_plan();
    assert_eq!(object_count(&r.s), 1);
}

#[test]
fn cmd_d_duplicates_and_cmd_i_imports() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let picker = FakePicker::default();
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |app| app.with_file_picker(p));
    to_layout(&mut h);
    select(&s, &[id]);
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::D);
    h.run_plan();
    assert_eq!(object_count(&s), 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::I);
    h.run_plan();
    assert_eq!(picker.requests.lock().unwrap().len(), 1);
}

#[test]
fn menu_hints_come_from_the_shortcut_table() {
    for (item, what) in [
        (Duplicate, "Duplicate the selection"),
        (Delete, "Delete the selection"),
        (Import, "Import a design"),
        (SelectAll, "Select all objects"),
    ] {
        let row = flatcraft::ui::help::SHORTCUTS
            .iter()
            .find(|s| s.what == what)
            .unwrap();
        // Delete has two rows; a Mac shows the Backspace one.
        let want = if item == Delete && cfg!(target_os = "macos") {
            "Backspace".to_string()
        } else {
            row.keys()
        };
        assert_eq!(item.hint().as_deref(), Some(want.as_str()), "{item:?}");
    }
    assert_eq!(Rename.hint(), None);
}

#[test]
fn no_em_dash_in_the_menu() {
    for item in ALL {
        assert!(!item.label().contains('\u{2014}'));
        assert!(!item.description().contains('\u{2014}'), "{item:?}");
        assert!(!item.description().trim().is_empty(), "{item:?}");
    }
}

#[test]
fn shifted_keys_are_not_duplicate_or_import() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let picker = FakePicker::default();
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |app| app.with_file_picker(p));
    to_layout(&mut h);
    select(&s, &[id]);
    h.run_plan();
    for key in [Key::D, Key::I, Key::A] {
        h.key_press_modifiers(Modifiers::COMMAND | Modifiers::SHIFT, key);
        h.run_plan();
    }
    assert_eq!(object_count(&s), 1);
    assert!(picker.requests.lock().unwrap().is_empty());
}

#[test]
fn cmd_d_and_cmd_i_wait_while_a_text_field_has_the_keys() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let picker = FakePicker::default();
    let p = picker.clone();
    let mut h = harness_with(&dir, s.clone(), move |app| app.with_file_picker(p));
    to_layout(&mut h);
    select(&s, &[id]);
    h.run_plan();
    h.get_by_label("Search commands").click();
    h.run_plan();
    for key in [Key::D, Key::I] {
        h.key_press_modifiers(Modifiers::COMMAND, key);
        h.run_plan();
    }
    assert_eq!(object_count(&s), 1);
    assert!(picker.requests.lock().unwrap().is_empty());
}

fn save_and_reopen(dir: &tempfile::TempDir, s: &SharedSession) -> SharedSession {
    let path = dir.path().join("p.flatcraft");
    exec(s, "project.save", json!({ "path": path }));
    let fresh = session(dir);
    exec(&fresh, "project.open", json!({ "path": path }));
    fresh
}

#[test]
fn link_copies_is_offered_after_a_reopen_and_for_two_imports_of_one_file() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let d = exec(&s, "object.duplicate", json!({ "ids": [a] }));
    let dup = d["ids"][0].as_u64().unwrap();
    exec(
        &s,
        "object.move",
        json!({ "ids": [dup], "dx_mm": 100.0, "dy_mm": 0.0 }),
    );
    // Two imports of one file.
    let file = dir.path().join("a.svg");
    write_square(&file, 50.0);
    let f1 = import_file(&s, &file);
    let f2 = import_file(&s, &file);
    exec(
        &s,
        "object.move",
        json!({ "ids": [f1], "dx_mm": 0.0, "dy_mm": 100.0 }),
    );
    exec(
        &s,
        "object.move",
        json!({ "ids": [f2], "dx_mm": 100.0, "dy_mm": 100.0 }),
    );
    for (sess, pair) in [(s.clone(), [f1, f2]), (save_and_reopen(&dir, &s), [a, dup])] {
        select(&sess, &pair);
        let mut h = harness(&dir, sess.clone(), false);
        to_layout(&mut h);
        let rect = app(&h).ui.prepare.canvas_rect;
        let b = object(&sess, pair[0])["bounds_mm"].clone();
        let view = CanvasView {
            offset: rect.center().to_vec2() - Vec2::new(45.0, 45.0) * 2.0,
            px_per_mm: 2.0,
        };
        app_mut(&mut h).ui.prepare.view = view;
        app_mut(&mut h).ui.prepare.fit_pending = false;
        wait_for_workers(&mut h);
        select(&sess, &pair);
        let cx = (b["x0"].as_f64().unwrap() + b["x1"].as_f64().unwrap()) / 2.0;
        let cy = (b["y0"].as_f64().unwrap() + b["y1"].as_f64().unwrap()) / 2.0;
        right_click(&mut h, at_mm(&view, cx, cy));
        let items = shown(&h);
        assert!(items.contains(&LinkCopies), "{pair:?}: {items:?}");
    }
}

#[test]
fn export_selected_opens_the_export_dialog_on_the_selection() {
    let mut r = rig(2);
    r.right_click_object(1);
    assert!(r.items().contains(&ExportSelected));
    assert!(!dimmed(&r.h, ExportSelected));
    click_item(&mut r.h, ExportSelected);
    r.h.run_plan();
    let d = app(&r.h)
        .ui
        .export
        .clone()
        .expect("the Export dialog is open");
    assert_eq!(d.scope, flatcraft_engine::export::ExportScope::Selected);
    assert_eq!(selection(&r.s), vec![r.ids[1]]);
}

#[test]
fn export_selected_is_dimmed_for_hidden_objects_and_says_why() {
    let mut r = rig(1);
    exec(
        &r.s,
        "object.set_visible",
        json!({ "ids": [r.ids[0]], "visible": false }),
    );
    r.h.run_plan();
    let ctx = r.h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut r.h), &ctx);
    let st = &app(&r.h).ui.prepare;
    assert_eq!(
        ExportSelected.why(&snap, st, &[r.ids[0]]),
        Some(flatcraft::ui::export_dialog::ALL_HIDDEN)
    );
    assert!(!ExportSelected.description().is_empty());
}

#[test]
fn auto_arrange_on_the_empty_mat_is_active_from_the_first_frame() {
    // Only a hidden object is selected. The empty-mat menu clears the
    // selection, so its Arrange once packs every visible object: it must
    // never look dimmed, not even in the frame the menu opens.
    let mut r = rig(2);
    r.s.lock()
        .unwrap()
        .execute(
            "object.set_visible",
            json!({ "ids": [r.ids[0]], "visible": false }),
            Origin::User,
        )
        .unwrap();
    select(&r.s, &r.ids[..1]);
    r.h.run_plan();
    wait_for_workers(&mut r.h);
    // The item is judged by what it will do (the cleared selection), not
    // by the selection the snapshot still holds.
    let ctx = r.h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut r.h), &ctx);
    assert_eq!(snap.selection.len(), 1);
    assert_eq!(
        ArrangeOnce.why(&snap, &app(&r.h).ui.prepare, &[]),
        None,
        "dimmed while the old selection is still in the snapshot"
    );
    let p = at_mm(&r.view, 200.0, 120.0);
    r.h.event(Event::PointerMoved(p));
    r.h.run_plan();
    for pressed in [true, false] {
        r.h.event(Event::PointerButton {
            pos: p,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    // Frame by frame, up to the first one that shows the menu.
    let mut frames = 0;
    while !menu_open(&r.h) {
        r.h.step();
        frames += 1;
        assert!(frames < 10, "the menu does not open");
    }
    assert!(!dimmed(&r.h, ArrangeOnce), "dimmed in frame {frames}");
    r.h.run_plan();
    assert!(!dimmed(&r.h, ArrangeOnce));
    // It packs the visible object, the hidden one stays.
    let undo = r.s.lock().unwrap().doc().undo.undo_len();
    click_item(&mut r.h, ArrangeOnce);
    wait_for_workers(&mut r.h);
    assert_eq!(r.s.lock().unwrap().doc().undo.undo_len(), undo + 1);
}

#[test]
fn bring_to_front_in_the_menu_moves_the_object_in_one_step() {
    let mut r = rig(2);
    r.right_click_object(0);
    let before = undo_len(&r.s);
    assert!(!dimmed(&r.h, Order));
    click_item(&mut r.h, Order);
    // The submenu is open: two menus now.
    let off =
        |h: &AppHarness, item: Item| h.get_by_label(&name(item)).accesskit_node().is_disabled();
    assert!(!off(&r.h, BringToFront) && off(&r.h, SendToBack));
    // A dimmed row of the submenu keeps its card and its reason.
    let why = {
        let snap = snapshot(&mut r.h);
        SendToBack
            .why(&snap, &app(&r.h).ui.prepare, &[r.ids[0]])
            .expect("nothing is behind it")
    };
    r.h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    let at = r.h.get_by_label(&name(SendToBack)).rect().center();
    r.h.hover_at(at);
    r.h.run_plan();
    r.h.run_plan();
    r.h.get_by_label(why);
    r.h.get_by_label(&name(BringToFront)).click();
    r.h.run_plan();
    let order: Vec<u64> =
        r.s.lock()
            .unwrap()
            .doc()
            .document
            .objects
            .iter()
            .map(|o| o.id.0)
            .collect();
    assert_eq!(order, [r.ids[1], r.ids[0]]);
    assert_eq!(undo_len(&r.s), before + 1);
}

// ------------------------------------------------------------ clipboard

fn snapshot(h: &mut AppHarness) -> flatcraft::ui::prepare::Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

#[test]
fn the_object_menu_has_cut_copy_and_paste() {
    let mut r = rig(1);
    let snap = snapshot(&mut r.h);
    let groups = flatcraft::ui::context_menu::items(&snap, &app(&r.h).ui.prepare, &[r.ids[0]]);
    let at = groups
        .iter()
        .position(|g| g == &vec![CutToClipboard, CopyToClipboard, Paste, PasteSpecial])
        .expect("the clipboard group");
    assert_eq!(groups[at + 1], vec![Delete]);
    assert_eq!(at + 2, groups.len());
    // The menu says plain Cut next to Copy and Paste, as the Edit menu.
    assert_eq!(CutToClipboard.label(), "Cut");
    assert_eq!(CutToClipboard.text(&snap, &[r.ids[0]]), "Cut");
    // Paste here has no key.
    assert_eq!(PasteHere.hint(), None);
    assert!(Paste.hint().is_some());
}

/// The menu's Copy and Cut give other apps the objects too, as the keys do.
#[test]
fn right_click_copy_writes_too() {
    use flatcraft::ui::sysclip::WRITE_NAMES;
    use flatcraft_engine::paste::offer::MARKER;
    let mut r = rig(1);
    let fake = common::FakeClipboard::working();
    let worker = app(&r.h).sysclip.on(Box::new(fake.clone()));
    app_mut(&mut r.h).sysclip = worker;
    let all: Vec<String> = [MARKER, WRITE_NAMES.svg, WRITE_NAMES.pdf, WRITE_NAMES.png]
        .iter()
        .map(|n| (*n).to_string())
        .collect();
    r.right_click_object(0);
    click_item(&mut r.h, CopyToClipboard);
    common::wait_for_clipboard(&mut r.h);
    assert_eq!(fake.state().writes, vec![all.clone()]);
    assert_eq!(
        r.s.lock().unwrap().clipboard_info().map(|c| c.count),
        Some(1)
    );
    r.right_click_object(0);
    click_item(&mut r.h, CutToClipboard);
    common::wait_for_clipboard(&mut r.h);
    assert_eq!(fake.state().writes, vec![all.clone(), all]);
    assert!(state(&r.s)["objects"].as_array().unwrap().is_empty());
}

#[test]
fn the_empty_mat_menu_starts_with_the_pastes() {
    let mut r = rig(1);
    let snap = snapshot(&mut r.h);
    let groups = flatcraft::ui::context_menu::items(&snap, &app(&r.h).ui.prepare, &[]);
    assert_eq!(groups[0], vec![Paste, PasteHere, PasteAs, PasteInPlace]);
}

#[test]
fn the_empty_mat_menu_has_paste_as_after_the_pastes() {
    use flatcraft::ui::sysclip;
    let mut r = rig(1);
    let snap = snapshot(&mut r.h);
    let st = &app(&r.h).ui.prepare;
    // Under Paste and Paste here, before Paste in place, as in the Edit
    // menu; on objects right after Paste.
    let mat = flatcraft::ui::context_menu::items(&snap, st, &[]);
    assert_eq!(mat[0], vec![Paste, PasteHere, PasteAs, PasteInPlace]);
    let objs = flatcraft::ui::context_menu::items(&snap, st, &[r.ids[0]]);
    assert!(objs.contains(&vec![CutToClipboard, CopyToClipboard, Paste, PasteSpecial]));
    assert_eq!(PasteAs.label(), sysclip::PASTE_AS);
    assert_eq!(PasteAs.description(), sysclip::PASTE_AS_CARD);
    assert_eq!(PasteAs.hint(), None);
    // The harness has no clipboard: nothing can be seen on it.
    assert_eq!(
        PasteAs.why(&snap, st, &[]),
        Some(sysclip::CLIPBOARD_UNKNOWN)
    );
}

#[test]
fn the_object_menu_fits_a_900_pt_window_with_a_row_to_spare() {
    // The longest menu: a picture imported from a file, so linked (Trace
    // again, and the Source file rows).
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
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let b = object(&s, id)["bounds_mm"].clone();
    let mid = Vec2::new(
        ((b["x0"].as_f64().unwrap() + b["x1"].as_f64().unwrap()) / 2.0) as f32,
        ((b["y0"].as_f64().unwrap() + b["y1"].as_f64().unwrap()) / 2.0) as f32,
    );
    let rect = app(&h).ui.prepare.canvas_rect;
    let view = CanvasView {
        offset: rect.center().to_vec2() - mid * 2.0,
        px_per_mm: 2.0,
    };
    let p = &mut app_mut(&mut h).ui.prepare;
    p.view = view;
    p.fit_pending = false;
    wait_for_workers(&mut h);
    let window = h.ctx.content_rect();
    assert_eq!(window.height(), 900.0);
    right_click(&mut h, rect.center());
    let items = shown(&h);
    assert!(
        items.contains(&TraceAgain) && items.contains(&SourceFile),
        "{items:?}"
    );
    // Duplicate is the first row and Delete the last. egui moves a menu
    // up to keep it in the window, so its height is what counts.
    let first = h
        .get_by_role(Role::Menu)
        .get_by_label(&name(Duplicate))
        .rect();
    let delete = h.get_by_role(Role::Menu).get_by_label(&name(Delete)).rect();
    let row = delete.height() + 6.0;
    assert!(window.contains_rect(delete), "{delete:?} in {window:?}");
    let height = delete.bottom() - first.top();
    assert!(
        // The menu's frame takes a few points above and below.
        height + row <= window.height() - 20.0,
        "the menu is {height} pt tall: no row to spare in {window:?}"
    );
    // The stacking order, the file and the special pastes wait in
    // submenus, each with its card; with nothing to paste Paste special
    // is dimmed.
    use flatcraft::ui::context_menu as cm;
    assert_eq!(Order.description(), cm::ORDER_CARD);
    assert_eq!(SourceFile.description(), cm::SOURCE_FILE_CARD);
    assert_eq!(PasteSpecial.description(), cm::PASTE_SPECIAL_CARD);
    assert!(dimmed(&h, PasteSpecial));
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    let at = h.get_by_label(&name(PasteSpecial)).rect().center();
    h.hover_at(at);
    h.run_plan();
    h.run_plan();
    h.get_by_label(flatcraft::ui::clipboard::NOTHING_ANYWHERE);
    h.get_by_label(&flatcraft::ui::groups::full(cm::PASTE_SPECIAL_CARD));
    // The Source file rows keep their own cards.
    click_item(&mut h, SourceFile);
    let at = h.get_by_label(&name(Reload)).rect().center();
    h.hover_at(at);
    h.run_plan();
    h.run_plan();
    h.get_by_label(Reload.description());
}

#[test]
fn source_file_is_dimmed_with_a_reason_when_none_of_its_rows_applies() {
    use flatcraft::ui::context_menu::source_rows;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("square.svg");
    write_square(&path, 20.0);
    let id = exec(&s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let snap = snapshot(&mut h);
    let st = &app(&h).ui.prepare;
    assert_eq!(
        source_rows(&snap, st, &[id]),
        [Reload, RevealSource, CopySourcePath, UnlinkFile]
    );
    assert_eq!(SourceFile.why(&snap, st, &[id]), None);
    // Not linked: no Source file row at all.
    let sq = import_square(&s);
    let snap = snapshot(&mut h);
    let st = &app(&h).ui.prepare;
    assert!(source_rows(&snap, st, &[sq]).is_empty());
    assert!(
        !flatcraft::ui::context_menu::items(&snap, st, &[sq])
            .concat()
            .contains(&SourceFile)
    );
}

/// A drawing from a file has the longest menu of all: it still fits.
#[test]
fn the_menu_of_a_linked_drawing_fits_a_900_pt_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("square.svg");
    write_square(&path, 50.0);
    let id = import_file(&s, &path);
    exec(
        &s,
        "object.move",
        json!({ "ids": [id], "x_mm": 120.0, "y_mm": 20.0 }),
    );
    let mut h = harness(&dir, s, false);
    to_layout(&mut h);
    let view = known_view(&mut h);
    right_click(&mut h, at_mm(&view, 145.0, 45.0));
    let items = shown(&h);
    assert!(items.contains(&SourceFile), "{items:?}");
    assert!(items.contains(&ConvertToPaths), "{items:?}");
    let menu = h.get_by_role(Role::Menu);
    let window = h.ctx.content_rect();
    for item in [Duplicate, Delete] {
        let row = menu.get_by_label(&name(item)).rect();
        assert!(window.contains_rect(row), "{item:?} {row:?} in {window:?}");
    }
}

/// Two pages of one PDF are two designs: there is nothing to link.
#[test]
fn two_pages_of_one_pdf_are_not_offered_as_copies() {
    use flatcraft_core::document::{Document, JobSettings, Source};
    let mut r = rig(1);
    let pdf: std::sync::Arc<[u8]> = flatcraft_import::pdf::testing::pages_pdf(
        &[
            ("/MediaBox [0 0 200 200]", b"20 20 50 30 re S"),
            ("/MediaBox [0 0 200 200]", b"20 20 80 30 re S"),
        ],
        &[],
    )
    .into();
    let mut doc = Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"));
    for page in [0, 1, 1] {
        let source = Source::Pdf {
            name: "s.pdf".into(),
            bytes: pdf.clone(),
            page,
            real_size: false,
        };
        doc.add(format!("page {page}"), source, vec![]);
    }
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("p.flatcraft");
    flatcraft_core::project::save(&doc, &path).unwrap();
    r.s.lock()
        .unwrap()
        .execute("project.open", json!({ "path": path }), Origin::User)
        .unwrap();
    r.h.run_plan();
    let ids: Vec<u64> = doc.objects.iter().map(|o| o.id.0).collect();
    let snap = snapshot(&mut r.h);
    let offered = |ids: &[u64]| {
        flatcraft::ui::context_menu::items(&snap, &app(&r.h).ui.prepare, ids)
            .concat()
            .contains(&LinkCopies)
    };
    assert!(!offered(&ids[..2]));
    assert!(offered(&ids[1..]));
}
