//! "Pick what stays" (Task 59): the keep picker on the Prepare canvas shows
//! what a click would keep and sets the keep mode with one click on the
//! part that stays.

use crate::common;
use common::RunPlan;

use common::{
    AppHarness, app, app_mut, harness, painted, session, to_layout, undo_len, wait_for_workers,
    wait_until,
};
use egui::{Event, Modifiers, PointerButton, Pos2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::context_menu::Item;
use flatcraft::ui::help::Os;
use flatcraft::ui::keep_pick::{self, KeepPick};
use flatcraft::ui::kept::Mask;
use flatcraft_core::document::{KeepMode, ObjectId};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

fn keep(s: &SharedSession, id: u64) -> KeepMode {
    s.lock()
        .unwrap()
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .keep
}

/// A 40 x 50 mm O with a 20 x 30 mm middle at (`x`, 20) on the page.
fn letter_o(s: &SharedSession, x: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path fill-rule="evenodd" d="M{x} 20 h40 v50 h-40 Z M{} 30 h20 v30 h-20 Z"/></svg>"#,
        x + 10.0
    );
    run(s, "object.import_svg", json!({ "svg": svg, "name": "O" }))["id"]
        .as_u64()
        .unwrap()
}

/// A 30 mm square at (`x`, 20) on the page.
fn square(s: &SharedSession, x: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="{x}" y="20" width="30" height="30"/></svg>"#
    );
    run(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "square" }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// The bounds of `id` in mat mm.
fn bounds(s: &SharedSession, id: u64) -> kurbo::Rect {
    let state = run(s, "document.state", json!({}));
    let o = state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .unwrap()
        .clone();
    let b = &o["bounds_mm"];
    let v = |k: &str| b[k].as_f64().unwrap();
    kurbo::Rect::new(v("x0"), v("y0"), v("x1"), v("y1"))
}

/// The points of an O: on its stroke, in its middle, and on the sheet.
struct OPoints {
    stroke: kurbo::Point,
    middle: kurbo::Point,
    sheet: kurbo::Point,
}

fn o_points(b: kurbo::Rect) -> OPoints {
    OPoints {
        stroke: kurbo::Point::new(b.x0 + 5.0, b.center().y),
        middle: b.center(),
        // Below the O: copies of it go to its right.
        sheet: kurbo::Point::new(b.center().x, b.y1 + 15.0),
    }
}

fn screen(h: &AppHarness, p: kurbo::Point) -> Pos2 {
    app(h).ui.prepare.view.mm_to_screen(p)
}

fn pick(h: &AppHarness) -> &KeepPick {
    app(h).ui.prepare.keep_pick.as_ref().expect("picking")
}

/// Runs frames until the picker's masks are built.
fn wait_for_masks(h: &mut AppHarness) {
    wait_until(h, |a| {
        a.ui.prepare
            .keep_pick
            .as_ref()
            .is_some_and(KeepPick::pending)
            || a.ui.cut.kept.pending()
            || a.ui.cut.planning()
    });
}

fn hover(h: &mut AppHarness, p: kurbo::Point) {
    hover_with(h, p, Modifiers::NONE);
}

/// The pointer at `p` (mat mm) with the keys `m` held; they stay held
/// until the next hover or click.
fn hover_with(h: &mut AppHarness, p: kurbo::Point, m: Modifiers) {
    let at = screen(h, p);
    h.event(Event::ModifiersChanged(m));
    h.event(Event::PointerMoved(at));
    wait_for_masks(h);
}

/// A left click at `p` (mat mm), one frame for the press and one for the
/// release.
fn click(h: &mut AppHarness, p: kurbo::Point) {
    click_with(h, p, Modifiers::NONE);
}

/// A left click at `p` (mat mm) with the keys `m` held, then let go.
fn click_with(h: &mut AppHarness, p: kurbo::Point, m: Modifiers) {
    let at = screen(h, p);
    h.event(Event::ModifiersChanged(m));
    h.event(Event::PointerMoved(at));
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: m,
        });
        h.step();
    }
    h.event(Event::ModifiersChanged(Modifiers::NONE));
    h.run_plan();
    wait_for_workers(h);
    wait_for_masks(h);
}

fn selection(s: &SharedSession) -> Vec<u64> {
    s.lock()
        .unwrap()
        .doc()
        .selection
        .iter()
        .map(|i| i.0)
        .collect()
}

fn set_keep(s: &SharedSession, ids: &[u64], mode: &str) {
    run(s, "object.set_keep", json!({ "ids": ids, "keep": mode }));
}

/// True when the text was painted last frame.
fn drawn(h: &AppHarness, text: &str) -> bool {
    painted(h).iter().any(|s| match s {
        egui::Shape::Text(t) => t.galley.text() == text,
        _ => false,
    })
}

/// The texture ids painted last frame.
fn textures(h: &AppHarness) -> Vec<egui::TextureId> {
    painted(h)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Mesh(m) => Some(m.texture_id),
            _ => None,
        })
        .collect()
}

/// Prepare with the objects `ids` selected, picking started from the
/// button next to the Keep combo, masks built.
fn picking(dir: &tempfile::TempDir, s: &SharedSession, ids: &[u64]) -> AppHarness {
    run(s, "object.select", json!({ "ids": ids }));
    let mut h = harness(dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    h.get_by_label(keep_pick::BUTTON).click();
    wait_for_masks(&mut h);
    assert!(app(&h).ui.prepare.keep_pick.is_some(), "picking started");
    h
}

#[test]
fn a_click_on_the_shape_sets_pieces_and_ends_picking_in_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    set_keep(&s, &[o], "stencil");
    let p = o_points(bounds(&s, o));
    let mut h = picking(&dir, &s, &[o]);
    // Off every part the bar says what to do.
    assert!(drawn(&h, keep_pick::POINT_AND_CLICK));
    // Hovering sets nothing.
    hover(&mut h, p.stroke);
    assert_eq!(keep(&s, o), KeepMode::Stencil);
    let before = undo_len(&s);
    click(&mut h, p.stroke);
    assert!(
        app(&h).ui.prepare.keep_pick.is_none(),
        "one click ends picking"
    );
    assert_eq!(keep(&s, o), KeepMode::Pieces);
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    assert_eq!(selection(&s), vec![o]);
    run(&s, "edit.undo", json!({}));
    assert_eq!(keep(&s, o), KeepMode::Stencil);
}

#[test]
fn a_click_on_the_sheet_or_the_middle_of_a_letter_sets_stencil() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    let p = o_points(bounds(&s, o));
    let mut h = picking(&dir, &s, &[o]);
    let before = undo_len(&s);
    click(&mut h, p.sheet);
    assert!(app(&h).ui.prepare.keep_pick.is_none());
    assert_eq!((keep(&s, o), undo_len(&s)), (KeepMode::Stencil, before + 1));
    // The middle of the O counts as sheet.
    set_keep(&s, &[o], "pieces");
    h.run_plan();
    h.get_by_label(keep_pick::BUTTON).click();
    wait_for_masks(&mut h);
    click(&mut h, p.middle);
    assert!(app(&h).ui.prepare.keep_pick.is_none());
    assert_eq!(keep(&s, o), KeepMode::Stencil);
}

#[test]
fn a_shift_click_or_a_command_click_on_either_part_sets_both() {
    for m in [Modifiers::SHIFT, Modifiers::COMMAND] {
        for part in 0..3 {
            let dir = tempfile::tempdir().unwrap();
            let s = session(&dir);
            let o = letter_o(&s, 20.0);
            let p = o_points(bounds(&s, o));
            let at = [p.stroke, p.sheet, p.middle][part];
            let mut h = picking(&dir, &s, &[o]);
            let before = undo_len(&s);
            click_with(&mut h, at, m);
            assert!(app(&h).ui.prepare.keep_pick.is_none(), "{m:?} at {at:?}");
            assert_eq!(
                (keep(&s, o), undo_len(&s)),
                (KeepMode::Both, before + 1),
                "{m:?} at {at:?}"
            );
        }
    }
}

#[test]
fn a_click_on_a_part_with_that_mode_already_adds_no_undo_step_and_ends_picking() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    let p = o_points(bounds(&s, o));
    assert_eq!(keep(&s, o), KeepMode::Pieces);
    let mut h = picking(&dir, &s, &[o]);
    let before = undo_len(&s);
    click(&mut h, p.stroke);
    assert!(app(&h).ui.prepare.keep_pick.is_none());
    assert_eq!((keep(&s, o), undo_len(&s)), (KeepMode::Pieces, before));
}

#[test]
fn cancel_and_escape_change_nothing_and_keep_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    let p = o_points(bounds(&s, o));
    let mut h = picking(&dir, &s, &[o]);
    hover(&mut h, p.sheet);
    let before = undo_len(&s);
    h.get_by_label_contains("Cancel").click();
    h.run_plan();
    assert!(app(&h).ui.prepare.keep_pick.is_none());
    assert_eq!((keep(&s, o), undo_len(&s)), (KeepMode::Pieces, before));

    // Escape cancels too, and keeps the selection.
    h.get_by_label(keep_pick::BUTTON).click();
    wait_for_masks(&mut h);
    hover_with(&mut h, p.sheet, Modifiers::SHIFT);
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.keep_pick.is_none());
    assert_eq!((keep(&s, o), undo_len(&s)), (KeepMode::Pieces, before));
    assert_eq!(selection(&s), vec![o]);
}

#[test]
fn another_selection_or_workspace_cancels_and_clicks_select_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    let other = square(&s, 120.0);
    let p = o_points(bounds(&s, o));
    let mut h = picking(&dir, &s, &[o]);
    // A click on the other object is the sheet and selects nothing.
    click(&mut h, bounds(&s, other).center());
    assert_eq!(keep(&s, o), KeepMode::Stencil);
    assert_eq!(keep(&s, other), KeepMode::Pieces);
    assert_eq!(selection(&s), vec![o]);
    // A click on the bar itself sets nothing and keeps picking.
    h.get_by_label(keep_pick::BUTTON).click();
    wait_for_masks(&mut h);
    let before = undo_len(&s);
    let bar = h.get_by_label(keep_pick::TITLE).rect();
    h.event(Event::PointerMoved(bar.center()));
    h.run_plan();
    assert!(pick(&h).hover.is_none(), "the bar hides the canvas");
    h.get_by_label(keep_pick::TITLE).click();
    h.run_plan();
    assert!(app(&h).ui.prepare.keep_pick.is_some(), "still picking");
    assert_eq!((keep(&s, o), undo_len(&s)), (KeepMode::Stencil, before));
    // Another selection (an agent) cancels.
    run(&s, "object.select", json!({ "ids": [other] }));
    h.run_plan();
    assert!(app(&h).ui.prepare.keep_pick.is_none());
    // Leaving the workspace cancels.
    run(&s, "object.select", json!({ "ids": [o] }));
    h.run_plan();
    h.get_by_label(keep_pick::BUTTON).click();
    wait_for_masks(&mut h);
    hover(&mut h, p.stroke);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(app(&h).ui.prepare.keep_pick.is_none());
    assert_eq!((keep(&s, o), undo_len(&s)), (KeepMode::Stencil, before));
}

#[test]
fn hovering_tells_the_shape_from_the_sheet_and_a_letter_with_a_hole_explains_its_middle() {
    for (material, backing) in [("adhesive-vinyl-permanent", true), ("copy-paper", false)] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        run(&s, "job.set_material", json!({ "id": material }));
        let o = letter_o(&s, 20.0);
        let p = o_points(bounds(&s, o));
        let mut h = picking(&dir, &s, &[o]);
        hover(&mut h, p.sheet);
        let hit = pick(&h).hover.expect("the sheet");
        assert_eq!(
            (hit.region, hit.hole),
            (flatcraft_path::Region::Sheet, false)
        );
        assert!(!pick(&h).hole_seen);
        assert!(drawn(
            &h,
            &keep_pick::hover_text(Some(hit), false, Os::CURRENT)
        ));
        hover(&mut h, p.middle);
        let hit = pick(&h).hover.expect("the middle");
        assert_eq!(
            (hit.region, hit.hole),
            (flatcraft_path::Region::Sheet, true)
        );
        assert!(pick(&h).hole_seen, "the bar explains the middle");
        assert!(drawn(
            &h,
            &keep_pick::hover_text(Some(hit), false, Os::CURRENT)
        ));
        // The text follows the mode a click there gives.
        for (at, m, mode) in [
            (p.middle, Modifiers::NONE, KeepMode::Stencil),
            (p.stroke, Modifiers::NONE, KeepMode::Pieces),
            (p.stroke, Modifiers::SHIFT, KeepMode::Both),
        ] {
            hover_with(&mut h, at, m);
            assert_eq!(pick(&h).result(), Some(mode));
            assert!(
                drawn(&h, keep_pick::hole_text(Some(mode), backing)),
                "{material} {mode:?}"
            );
        }
        let hit = pick(&h).hover.expect("the shape");
        assert_eq!(hit.region, flatcraft_path::Region::Shape);
        assert!(drawn(
            &h,
            &keep_pick::hover_text(Some(hit), true, Os::CURRENT)
        ));
        // Off every part: the general line.
        h.event(Event::ModifiersChanged(Modifiers::NONE));
        h.event(Event::PointerGone);
        wait_for_masks(&mut h);
        assert_eq!(pick(&h).result(), None);
        assert!(drawn(&h, keep_pick::hole_text(None, backing)), "{material}");
        assert!(drawn(&h, keep_pick::POINT_AND_CLICK));
        // On paper the stencil hint is the report's.
        if !backing {
            assert_eq!(
                keep_pick::hole_text(Some(KeepMode::Stencil), false),
                flatcraft_engine::report::FLOATING_ISLANDS_HINT
            );
        }
    }
    // A square has no hole: nothing to explain.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let q = square(&s, 20.0);
    let mut h = picking(&dir, &s, &[q]);
    hover(&mut h, bounds(&s, q).center());
    assert!(!pick(&h).hole_seen);
}

#[test]
fn the_overlay_shows_what_the_hovered_click_keeps_from_masks_the_worker_built() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    // A linked copy outside the selection changes with it.
    let copy = run(
        &s,
        "object.copies",
        json!({ "id": o, "count": 1, "linked": true }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    let p = o_points(bounds(&s, o));
    let mut h = picking(&dir, &s, &[o]);
    // Off every part: the plan's own overlay.
    h.event(Event::PointerGone);
    wait_for_masks(&mut h);
    h.run_plan();
    assert_eq!(pick(&h).result(), None);
    let own = app(&h)
        .ui
        .cut
        .kept
        .texture_id()
        .expect("the plan's overlay");
    assert!(textures(&h).contains(&own));
    for (at, m, mode) in [
        (p.stroke, Modifiers::NONE, KeepMode::Pieces),
        (p.sheet, Modifiers::NONE, KeepMode::Stencil),
        (p.middle, Modifiers::NONE, KeepMode::Stencil),
        // Holding the key previews Both, on either part.
        (p.stroke, Modifiers::SHIFT, KeepMode::Both),
        (p.sheet, Modifiers::COMMAND, KeepMode::Both),
        // Letting go shows the plain click again.
        (p.sheet, Modifiers::NONE, KeepMode::Stencil),
    ] {
        hover_with(&mut h, at, m);
        h.run_plan();
        let pk = pick(&h);
        assert_eq!(pk.result(), Some(mode), "{m:?} at {at:?}");
        assert!(drawn(&h, keep_pick::result_text(Some(mode))), "{mode:?}");
        let cache = pk.preview(mode);
        assert_eq!(cache.built_on.as_deref(), Some(flatcraft::ui::kept::WORKER));
        let tex = cache.texture_id().expect("drawn");
        assert!(
            textures(&h).contains(&tex),
            "{mode:?}: its overlay is drawn"
        );
    }
    // Every mask was built once: moving the pointer reuses them.
    let made: Vec<usize> = pick(&h).previews.iter().map(|c| c.made).collect();
    assert_eq!(made, vec![1, 1, 1]);
    // The preview equals the plan's own overlay after the click.
    let ctx = h.ctx.clone();
    let job = app(&h).ui.cut.job().unwrap();
    let area = job.plan.kept.sheet();
    let v = pick(&h).variant(KeepMode::Stencil);
    let preview = app_mut(&mut h)
        .ui
        .prepare
        .keep_pick
        .as_mut()
        .unwrap()
        .previews[1]
        .mask_of(&ctx, &job, area, &v)
        .unwrap();
    click(&mut h, p.sheet);
    assert_eq!(
        (keep(&s, o), keep(&s, copy)),
        (KeepMode::Stencil, KeepMode::Stencil)
    );
    let after = app(&h).ui.cut.job().unwrap();
    assert!(!std::sync::Arc::ptr_eq(&job, &after), "a new plan");
    let done = Mask::of(&after.plan.kept, area, flatcraft::ui::kept::MAX_TEXELS).unwrap();
    assert_eq!(*preview, done, "the preview was what the click keeps");
}

#[test]
fn the_window_and_an_agent_pick_the_same_mode_for_the_same_points() {
    // A click, with or without the Both key, and the points an agent
    // gives for it.
    let cases = |p: &OPoints| {
        [
            (p.stroke, Modifiers::NONE, vec![p.stroke]),
            (p.middle, Modifiers::NONE, vec![p.middle]),
            (p.sheet, Modifiers::NONE, vec![p.sheet]),
            (p.stroke, Modifiers::SHIFT, vec![p.stroke, p.sheet]),
            (p.middle, Modifiers::COMMAND, vec![p.middle, p.stroke]),
        ]
    };
    for k in 0..5 {
        // The window.
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let o = letter_o(&s, 20.0);
        let p = o_points(bounds(&s, o));
        let (at, m, points) = cases(&p)[k].clone();
        let mut h = picking(&dir, &s, &[o]);
        click_with(&mut h, at, m);
        assert!(app(&h).ui.prepare.keep_pick.is_none());
        let window = keep(&s, o);
        // An agent, on a fresh copy of the document.
        let dir2 = tempfile::tempdir().unwrap();
        let s2 = session(&dir2);
        let o2 = letter_o(&s2, 20.0);
        let pts: Vec<Value> = points
            .iter()
            .map(|q| json!({ "x_mm": q.x, "y_mm": q.y }))
            .collect();
        let r = s2
            .lock()
            .unwrap()
            .execute(
                "object.keep_at",
                json!({ "ids": [o2], "points": pts }),
                Origin::Agent,
            )
            .unwrap();
        assert_eq!(r["keep"], json!(window.key()), "points {points:?}");
        assert_eq!(keep(&s2, o2), window);
    }
}

#[test]
fn a_group_picks_its_members_and_the_context_menu_starts_picking() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = square(&s, 20.0);
    let b = square(&s, 70.0);
    let g = run(&s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    set_keep(&s, &[a, b], "stencil");
    run(&s, "object.select", json!({ "ids": [g] }));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    // Right-click on a member: the menu offers the picker.
    let at = screen(&h, bounds(&s, b).center());
    h.event(Event::PointerMoved(at));
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: at,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
    h.run_plan();
    h.get_by_label(Item::PickKeep.label()).click();
    wait_for_masks(&mut h);
    let ids: Vec<u64> = pick(&h).ids.iter().copied().collect();
    assert_eq!(ids, vec![a, b]);
    // Inside a is the shape of the group too.
    hover(&mut h, bounds(&s, a).center());
    assert_eq!(pick(&h).result(), Some(KeepMode::Pieces));
    // One click inside b sets every member.
    let before = undo_len(&s);
    click(&mut h, bounds(&s, b).center());
    assert!(app(&h).ui.prepare.keep_pick.is_none());
    assert_eq!(
        (keep(&s, a), keep(&s, b), undo_len(&s)),
        (KeepMode::Pieces, KeepMode::Pieces, before + 1)
    );
}

#[test]
fn the_button_is_dimmed_with_a_reason_and_the_cards_say_what_it_does() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    run(&s, "object.select", json!({ "ids": [] }));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    // Nothing selected: the inspector shows the Job panel, without the
    // selection's cut options and their picker button.
    assert!(
        h.query_by_label(keep_pick::BUTTON).is_none(),
        "nothing selected"
    );
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(
        keep_pick::why_not(&snap, &[]),
        Some(keep_pick::NOTHING_SELECTED)
    );
    run(&s, "object.set_cut", json!({ "ids": [o], "cut": false }));
    run(&s, "object.select", json!({ "ids": [o] }));
    h.run_plan();
    assert!(
        h.get_by_label(keep_pick::BUTTON)
            .accesskit_node()
            .is_disabled(),
        "skipped"
    );
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(keep_pick::why_not(&snap, &[o]), Some(keep_pick::NOT_CUT));
    run(&s, "object.set_cut", json!({ "ids": [o], "cut": true }));
    h.run_plan();
    assert!(
        !h.get_by_label(keep_pick::BUTTON)
            .accesskit_node()
            .is_disabled()
    );
    // The Settings panel keeps its width with the button in it.
    let canvas = app(&h).ui.prepare.canvas_rect;
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(app(&h).ui.prepare.canvas_rect, canvas);
    // Plain words, no em-dash, and the Keep card points to the picker.
    let mut texts = vec![
        keep_pick::HINT.to_string(),
        keep_pick::NOT_CUT.to_string(),
        keep_pick::NO_PLAN.to_string(),
        keep_pick::CANCEL_HINT.to_string(),
    ];
    use flatcraft_path::{Region, RegionHit};
    let hits = [
        None,
        Some(RegionHit {
            region: Region::Shape,
            object: Some(ObjectId(o)),
            hole: false,
        }),
        Some(RegionHit {
            region: Region::Sheet,
            object: None,
            hole: false,
        }),
        Some(RegionHit {
            region: Region::Sheet,
            object: Some(ObjectId(o)),
            hole: true,
        }),
    ];
    for os in Os::ALL {
        let key = if os == Os::MacOs {
            "Cmd-click"
        } else {
            "Ctrl-click"
        };
        for hit in hits {
            for both in [false, true] {
                let text = keep_pick::hover_text(hit, both, os);
                if hit.is_none() || !both {
                    assert!(text.contains(key) && text.contains("Shift-click"), "{text}");
                }
                texts.push(text);
            }
        }
    }
    // The button's card names this system's key.
    let key = if cfg!(target_os = "macos") {
        "Cmd-click"
    } else {
        "Ctrl-click"
    };
    assert!(keep_pick::HINT.contains(key) && keep_pick::HINT.contains("Shift-click"));
    assert!(keep_pick::HINT.contains("One click"));
    for m in [
        None,
        Some(KeepMode::Pieces),
        Some(KeepMode::Stencil),
        Some(KeepMode::Both),
    ] {
        texts.push(keep_pick::result_text(m).to_string());
        for backing in [true, false] {
            texts.push(keep_pick::hole_text(m, backing).to_string());
        }
    }
    for t in &texts {
        assert!(!t.contains('\u{2014}'), "{t}");
    }
    assert!(keep_pick::result_text(Some(KeepMode::Pieces)).contains("stickers"));
    let card = flatcraft::ui::tools::Setting::Keep.card();
    assert!(card.contains("pipette") && card.contains("click the part that stays"));
    assert_eq!(Item::PickKeep.description(), keep_pick::HINT);
}

#[test]
fn the_menu_bar_offers_the_picker_with_the_same_rules() {
    use flatcraft::ui::menu_model::{Cmd, object_item};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    run(&s, "object.select", json!({ "ids": [] }));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let ctx = h.ctx.clone();
    let offered = |h: &mut AppHarness, ids: &[u64]| {
        let snap = flatcraft::ui::prepare::snapshot(app_mut(h), &ctx);
        object_item(&Cmd::PickKeep, &snap, &app(h).ui.prepare, ids)
    };
    assert_eq!(offered(&mut h, &[]), None, "nothing selected");
    assert_eq!(offered(&mut h, &[o]), Some(Item::PickKeep));
    run(&s, "object.set_cut", json!({ "ids": [o], "cut": false }));
    h.run_plan();
    assert_eq!(offered(&mut h, &[o]), None, "skipped");
    // A click on the menu item starts picking on the selection.
    run(&s, "object.set_cut", json!({ "ids": [o], "cut": true }));
    run(&s, "object.select", json!({ "ids": [o] }));
    h.run_plan();
    let doc = s.lock().unwrap().doc().id();
    let action = Cmd::PickKeep.action(doc, &[]).unwrap();
    app_mut(&mut h).apply(&ctx, vec![action]);
    wait_for_masks(&mut h);
    let ids: Vec<u64> = pick(&h).ids.iter().copied().collect();
    assert_eq!(ids, vec![o]);
}

#[test]
fn the_bar_says_when_another_object_keeps_the_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    let p = o_points(bounds(&s, o));
    // Without a stencil on the mat: no note.
    let mut h = picking(&dir, &s, &[o]);
    hover(&mut h, p.stroke);
    assert_eq!(pick(&h).result(), Some(KeepMode::Pieces));
    assert!(!drawn(&h, keep_pick::SHEET_KEPT_ELSEWHERE));
    drop(h);
    // A stencil square elsewhere keeps the sheet: the bar says so.
    let frame = square(&s, 140.0);
    set_keep(&s, &[frame], "stencil");
    let mut h = picking(&dir, &s, &[o]);
    hover(&mut h, p.stroke);
    assert_eq!(pick(&h).result(), Some(KeepMode::Pieces));
    assert!(drawn(&h, keep_pick::result_text(Some(KeepMode::Pieces))));
    assert!(drawn(&h, keep_pick::SHEET_KEPT_ELSEWHERE));
    // The overlay agrees: the sheet next to the O is kept.
    let job = app(&h).ui.cut.job().unwrap();
    assert!(job.plan.kept.is_kept(p.sheet));
}

#[test]
fn a_linked_copy_of_the_selection_is_the_shape_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    let copy = run(
        &s,
        "object.copies",
        json!({ "id": o, "count": 1, "linked": true }),
    )["ids"][0]
        .as_u64()
        .unwrap();
    set_keep(&s, &[o], "stencil");
    let c = o_points(bounds(&s, copy));
    let mut h = picking(&dir, &s, &[o]);
    // The copy's stroke is the shape, its middle a hole.
    hover(&mut h, c.middle);
    let hit = pick(&h).hover.expect("the copy's middle");
    assert_eq!(
        (hit.region, hit.hole),
        (flatcraft_path::Region::Sheet, true)
    );
    hover(&mut h, c.stroke);
    let hit = pick(&h).hover.expect("the copy's stroke");
    assert_eq!(hit.region, flatcraft_path::Region::Shape);
    assert_eq!(hit.object, Some(ObjectId(copy)));
    click(&mut h, c.stroke);
    assert!(app(&h).ui.prepare.keep_pick.is_none());
    assert_eq!(
        (keep(&s, o), keep(&s, copy)),
        (KeepMode::Pieces, KeepMode::Pieces)
    );
}

#[test]
fn an_undo_while_picking_refreshes_the_linked_copies() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = letter_o(&s, 20.0);
    let b = run(&s, "object.copies", json!({ "id": a, "count": 1 }))["ids"][0]
        .as_u64()
        .unwrap();
    run(&s, "object.link", json!({ "ids": [a, b] }));
    let mut h = picking(&dir, &s, &[a]);
    let both: Vec<ObjectId> = vec![ObjectId(a), ObjectId(b)];
    assert_eq!(pick(&h).reach().iter().copied().collect::<Vec<_>>(), both);
    // Undo "Link copies": the selection stays, the picker stays and only
    // a is reached now.
    run(&s, "edit.undo", json!({}));
    h.step();
    wait_for_masks(&mut h);
    assert!(app(&h).ui.prepare.keep_pick.is_some(), "still picking");
    assert_eq!(
        pick(&h).reach().iter().copied().collect::<Vec<_>>(),
        vec![ObjectId(a)]
    );
    // b is no longer the shape: a click on it is the sheet, and b stays
    // as it was.
    click(&mut h, o_points(bounds(&s, b)).stroke);
    assert_eq!(
        (keep(&s, a), keep(&s, b)),
        (KeepMode::Stencil, KeepMode::Pieces)
    );
}

#[test]
fn weeding_says_why_it_cuts_nothing_while_another_object_keeps_the_sheet() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    run(
        &s,
        "job.set_weeding",
        json!({ "box": true, "lines": "both" }),
    );
    // The Weeding section starts folded; open it. Nothing selected, so
    // the Job panel is all the inspector shows and the section is in view.
    run(&s, "object.select", json!({ "ids": [] }));
    s.lock()
        .unwrap()
        .prefs
        .panel_sections
        .insert("job.weeding".into(), true);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let text = flatcraft::ui::settings::SHEET_KEPT_NO_WEEDING;
    assert!(!drawn(&h, text), "Pieces only: weeding cuts");
    assert_eq!(why_now(&mut h), None);
    run(
        &s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "stencil" }),
    );
    h.run_plan();
    assert!(drawn(&h, text), "the Weeding section says why");
    assert_eq!(why_now(&mut h), Some(text));
    // The settings stay usable (the box is on: changed from the default).
    assert!(
        !h.get_by_label("Weed box (modified)")
            .accesskit_node()
            .is_disabled()
    );
    // And the plan has no weed path.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert_eq!(
        flatcraft::ui::cut::weed_count(&app(&h).ui.cut.job().unwrap()),
        0
    );
    // Weeding off says that first.
    run(
        &s,
        "job.set_weeding",
        json!({ "box": false, "lines": "off" }),
    );
    h.run_plan();
    assert_eq!(why_now(&mut h), Some(flatcraft::ui::cut::WEEDING_OFF));
}

/// Why the weed row is dimmed now, by the plan when the app has a current
/// one for the snapshot, as the window asks it.
fn why_now(h: &mut AppHarness) -> Option<&'static str> {
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot_with(app_mut(h), &ctx, true);
    // The plan is built on a worker: wait for it by the clock.
    let start = std::time::Instant::now();
    loop {
        app_mut(h).ui.cut.update(&ctx, &snap);
        if !app(h).ui.cut.planning() {
            break;
        }
        assert!(
            start.elapsed() < common::WORKER_TIMEOUT,
            "the plan did not land"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    let kept = flatcraft::ui::cut::sheet_kept_now(&app(h).ui.cut, &snap);
    flatcraft::ui::cut::weed_why(&snap, kept)
}

#[test]
fn an_open_line_stencil_does_not_stop_weeding_as_the_plan_says() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="M20 100 H90" fill="none" stroke="black" stroke-width="0.1"/></svg>"#;
    let score = run(
        &s,
        "object.import_svg",
        json!({ "svg": svg, "name": "score" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "object.set_keep",
        json!({ "ids": [score], "keep": "stencil" }),
    );
    square(&s, 20.0);
    run(
        &s,
        "job.set_weeding",
        json!({ "box": true, "lines": "both" }),
    );
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    // The score lines have no closed cut, so the plan keeps no sheet and
    // weeds around the square.
    let job = app(&h).ui.cut.job().unwrap();
    assert!(!job.plan.kept.sheet_kept_besides(|_| false));
    assert!(flatcraft::ui::cut::weed_count(&job) > 0);
    assert_eq!(why_now(&mut h), None, "the plan's rule, not the guess");
    // Without a current plan the document's guess is used.
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert!(flatcraft::ui::settings::sheet_kept(&snap));
    assert!(flatcraft::ui::cut::sheet_kept_now(&app(&h).ui.cut, &snap));
    assert!(!app(&h).ui.prepare.sheet_kept, "the window used the plan");
    assert!(!drawn(&h, flatcraft::ui::settings::SHEET_KEPT_NO_WEEDING));
}

#[test]
fn notices_leave_the_pick_bar_free() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let o = letter_o(&s, 20.0);
    let mut h = picking(&dir, &s, &[o]);
    for i in 0..12 {
        app_mut(&mut h).toast(flatcraft::ui::Toast::error(format!("error {i}")));
    }
    common::settle(&mut h);
    let stack = h
        .ctx
        .memory(|m| m.area_rect(egui::Id::unique("flatcraft-toasts")))
        .unwrap();
    let bar = app(&h)
        .ui
        .prepare
        .keep_pick
        .as_ref()
        .unwrap()
        .bar_rect()
        .unwrap();
    assert!(!stack.intersects(bar), "{stack:?} over {bar:?}");
    // The bar's Cancel still takes a click.
    h.get_by_label_contains("Cancel").click();
    common::settle(&mut h);
    assert!(app(&h).ui.prepare.keep_pick.is_none());
}
