//! Keep mode in the window (Task 29): the Keep combo in the Settings
//! panel, and the kept and waste overlay (always on in Cut, a View toggle
//! in Prepare).

use crate::common;
use common::RunPlan;

use common::{
    AppHarness, app, app_mut, harness, import_square, painted, session, to_layout, undo_len,
    wait_for_workers, wait_until,
};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;
use flatcraft::ui::menu_model::Cmd;
use flatcraft::ui::tools::Setting;
use flatcraft_core::document::{KeepMode, ObjectId};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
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

/// True when the text was painted last frame.
fn drawn(h: &AppHarness, text: &str) -> bool {
    painted(h).iter().any(|s| match s {
        egui::Shape::Text(t) => t.galley.text() == text,
        _ => false,
    })
}

/// Runs frames until the mask worker is done.
fn wait_for_mask(h: &mut AppHarness) {
    wait_until(h, |a| a.ui.cut.kept.pending());
}

/// True when the overlay's texture was painted last frame.
fn overlay_drawn(h: &AppHarness) -> bool {
    let Some(id) = app(h).ui.cut.kept.texture_id() else {
        return false;
    };
    painted(h).iter().any(|s| match s {
        egui::Shape::Mesh(m) => m.texture_id == id,
        _ => false,
    })
}

#[test]
fn the_keep_combo_sets_the_selection_in_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    run(&s, "object.select", json!({ "ids": [a] }));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    assert_eq!(h.query_all_by_label("Keep").count(), 1);
    let before = undo_len(&s);
    h.get_by_role_and_label(Role::ComboBox, "Keep").click();
    h.run_plan();
    h.get_by_label("Stencil").click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(keep(&s, a), KeepMode::Stencil);
    assert_eq!(keep(&s, b), KeepMode::Pieces);
    assert!(drawn(&h, "Stencil"), "the combo shows the new mode");
}

#[test]
fn a_mixed_selection_shows_mixed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    run(&s, "object.set_keep", json!({ "ids": [b], "keep": "both" }));
    run(&s, "object.select", json!({ "ids": [a, b] }));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    assert!(drawn(&h, "Mixed"));
    run(&s, "object.select", json!({ "ids": [b] }));
    h.run_plan();
    assert!(!drawn(&h, "Mixed") && drawn(&h, "Both"));
}

#[test]
fn the_keep_card_explains_the_modes_in_plain_words() {
    let card = Setting::Keep.card();
    for word in ["Pieces", "stickers", "Stencil", "stencil", "Both", "waste"] {
        assert!(card.contains(word), "{word}: {card}");
    }
    assert!(!card.contains('\u{2014}'));
    for k in [KeepMode::Pieces, KeepMode::Stencil, KeepMode::Both] {
        let hint = flatcraft::ui::settings::keep_hint(k);
        assert!(!hint.is_empty() && !hint.contains('\u{2014}'));
    }
}

#[test]
fn prepare_shows_kept_and_waste_only_when_switched_on() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.run_plan();
    assert!(!app(&h).ui.prepare.show_kept_waste, "off by default");
    assert!(!overlay_drawn(&h));
    let ctx = h.ctx.clone();
    let doc = s.lock().unwrap().doc().id();
    let toggle = Cmd::Tool("view.kept").action(doc, &[]).unwrap();
    app_mut(&mut h).apply(&ctx, vec![toggle.clone()]);
    h.run_plan();
    wait_for_mask(&mut h);
    assert!(app(&h).ui.prepare.show_kept_waste);
    assert!(overlay_drawn(&h), "the overlay is drawn");
    assert_eq!(
        app(&h).ui.cut.kept.built_on.as_deref(),
        Some(flatcraft::ui::kept::WORKER),
        "the frame never builds the mask"
    );
    let made = app(&h).ui.cut.kept.made;
    for _ in 0..3 {
        h.step();
    }
    assert_eq!(app(&h).ui.cut.kept.made, made, "made once per plan");
    // A new plan makes a new mask.
    run(&s, "object.set_keep", json!({ "keep": "stencil" }));
    h.run_plan();
    wait_for_mask(&mut h);
    assert_eq!(app(&h).ui.cut.kept.made, made + 1);
    app_mut(&mut h).apply(&ctx, vec![toggle]);
    h.run_plan();
    assert!(!overlay_drawn(&h), "switched off again");
}

#[test]
fn cut_shows_kept_and_waste_until_its_switch_hides_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    assert!(!app(&h).ui.prepare.show_kept_waste);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    wait_for_mask(&mut h);
    assert!(overlay_drawn(&h));
    assert_eq!(
        app(&h).ui.cut.kept.built_on.as_deref(),
        Some(flatcraft::ui::kept::WORKER)
    );
    // The legend says what it is, in Details (open by default).
    assert!(overlay_drawn(&h));
    h.get_by_label(flatcraft::ui::cut::LEGEND_KEPT.0);
    h.get_by_label(flatcraft::ui::cut::LEGEND_WASTE.0);
    // The Cut bar's Show switch hides it, and shows it again.
    h.get_by_role_and_label(Role::CheckBox, "Kept and waste")
        .click();
    h.run_plan();
    assert!(!overlay_drawn(&h));
    h.get_by_role_and_label(Role::CheckBox, "Kept and waste")
        .click();
    h.run_plan();
    assert!(overlay_drawn(&h));
}

#[test]
fn the_toggle_is_dimmed_with_a_reason_when_nothing_can_be_planned() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let ctx = h.ctx.clone();
    let tool = flatcraft::ui::tools::by_id("view.kept").unwrap();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let why = tool.blocked(&snap).expect("dimmed on an empty mat");
    assert!(why.contains("import something"), "{why}");
    let id = import_square(&s);
    run(&s, "object.set_cut", json!({ "ids": [id], "cut": false }));
    h.run_plan();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert!(tool.blocked(&snap).unwrap().contains("hidden or skipped"));
    run(&s, "object.set_cut", json!({ "ids": [id], "cut": true }));
    h.run_plan();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(tool.blocked(&snap), None);
}

#[test]
fn a_paper_stencil_shows_its_hint_once_per_object() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path fill-rule="evenodd" d="M20 20 H60 V70 H20 Z M30 30 H50 V60 H30 Z"/></svg>"#;
    let o = run(&s, "object.import_svg", json!({ "svg": svg, "name": "O" }))["id"]
        .as_u64()
        .unwrap();
    run(&s, "object.select", json!({ "ids": [o] }));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let pick = |h: &mut AppHarness, mode: &str| {
        h.get_by_role_and_label(Role::ComboBox, "Keep").click();
        h.run_plan();
        h.get_by_label(mode).click();
        h.run_plan();
        wait_for_workers(h);
    };
    assert!(app(&h).ui.prepare.report.is_none());
    pick(&mut h, "Stencil");
    let card = app(&h).ui.prepare.report.as_ref().expect("the hint card");
    assert_eq!(card.header, "Parts that fall out", "not an import report");
    assert!(
        card.all()
            .iter()
            .any(|i| i.code == flatcraft_engine::report::Code::FloatingIslands)
    );
    // Closed, then Stencil again: it was said already.
    app_mut(&mut h).ui.prepare.report = None;
    pick(&mut h, "Pieces");
    pick(&mut h, "Stencil");
    assert!(app(&h).ui.prepare.report.is_none(), "once per object");
    // Nothing is blocked: the job still plans.
    assert!(flatcraft_engine::job::build(&s.lock().unwrap()).is_ok());
}

/// The "Add bridges" fix of the stencil hint card, once the card is
/// shown.
fn add_bridges_label(h: &AppHarness) -> Option<String> {
    let card = app(h).ui.prepare.report.as_ref()?;
    card.all()
        .into_iter()
        .find(|i| i.code == flatcraft_engine::report::Code::FloatingIslands)
        .and_then(|i| i.fixes.first())
        .map(|f| f.label.clone())
}

/// The card checks again in a frame without the "Add bridges" fix, which
/// reads the waste of the whole cut: a whole check on the stencil worker
/// gives the fix again.
#[test]
fn the_stencil_card_asks_the_worker_for_its_fix_after_a_change() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path fill-rule="evenodd" d="M20 20 H60 V70 H20 Z M30 30 H50 V60 H30 Z"/></svg>"#;
    let o = run(&s, "object.import_svg", json!({ "svg": svg, "name": "O" }))["id"]
        .as_u64()
        .unwrap();
    run(&s, "object.select", json!({ "ids": [o] }));
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::ComboBox, "Keep").click();
    h.run_plan();
    h.get_by_label("Stencil").click();
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(add_bridges_label(&h).as_deref(), Some("Add bridges"));
    let started = app(&h).ui.prepare.stencil_check.started;
    run(&s, "object.move", json!({ "ids": [o], "dx_mm": 5.0 }));
    h.run_plan();
    wait_for_workers(&mut h);
    assert_eq!(
        app(&h).ui.prepare.stencil_check.started,
        started + 1,
        "one whole check for the fix"
    );
    assert_eq!(
        app(&h).ui.prepare.report.as_ref().unwrap().header,
        "Parts that fall out"
    );
    assert_eq!(add_bridges_label(&h).as_deref(), Some("Add bridges"));
}

#[test]
fn switching_to_paper_shows_the_stencil_hint_once_per_object_and_material() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path fill-rule="evenodd" d="M20 20 H60 V70 H20 Z M30 30 H50 V60 H30 Z"/></svg>"#;
    let o = run(&s, "object.import_svg", json!({ "svg": svg, "name": "O" }))["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "stencil" }),
    );
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let ctx = h.ctx.clone();
    let doc = s.lock().unwrap().doc().id();
    let material = |h: &mut AppHarness, id: &str| {
        let act = flatcraft::ui::Action::run(doc, "job.set_material", json!({ "id": id }));
        app_mut(h).apply(&ctx, vec![act]);
        h.run_plan();
        wait_for_workers(h);
    };
    assert!(app(&h).ui.prepare.report.is_none(), "vinyl has a backing");
    material(&mut h, "copy-paper");
    let card = app(&h).ui.prepare.report.as_ref().expect("the hint card");
    assert_eq!(card.header, "Parts that fall out");
    assert!(
        card.all()
            .iter()
            .any(|i| i.code == flatcraft_engine::report::Code::FloatingIslands)
    );
    app_mut(&mut h).ui.prepare.report = None;
    material(&mut h, "adhesive-vinyl-permanent");
    material(&mut h, "copy-paper");
    assert!(
        app(&h).ui.prepare.report.is_none(),
        "told already for paper"
    );
    material(&mut h, "cardstock-light");
    assert!(app(&h).ui.prepare.report.is_some(), "a new material");
}

/// A stencil check of a document that changed while it ran is not shown:
/// it is asked again with the document as it is, so the card is never
/// stale and never lost.
#[test]
fn a_stencil_check_of_an_older_state_is_asked_again() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path fill-rule="evenodd" d="M20 20 H60 V70 H20 Z M30 30 H50 V60 H30 Z"/></svg>"#;
    let o = run(&s, "object.import_svg", json!({ "svg": svg, "name": "O" }))["id"]
        .as_u64()
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    let open = Arc::new(AtomicBool::new(false));
    let gate = open.clone();
    app_mut(&mut h)
        .ui
        .prepare
        .stencil_check
        .set_checker(move |input| {
            while !gate.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            flatcraft_engine::report::check(input, None)
        });
    let doc = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    let keep = flatcraft::ui::Action::run(
        doc,
        "object.set_keep",
        json!({ "ids": [o], "keep": "stencil" }),
    );
    app_mut(&mut h).apply(&ctx, vec![keep]);
    h.step();
    assert_eq!(app(&h).ui.prepare.stencil_check.started, 1);
    // The document changes while the check runs.
    run(&s, "object.move", json!({ "ids": [o], "dx_mm": 5.0 }));
    open.store(true, Ordering::SeqCst);
    wait_for_workers(&mut h);
    assert_eq!(
        app(&h).ui.prepare.stencil_check.started,
        2,
        "asked again for the new state"
    );
    let card = app(&h).ui.prepare.report.as_ref().expect("the hint card");
    assert_eq!(card.header, "Parts that fall out");
}
