//! Cut selected only in the window: the Send button's menu, its dimmed
//! reasons, the File menu item, and the card that puts a test cut on its
//! own back into the job.

mod common;
use common::RunPlan;

use std::collections::BTreeSet;

use common::{AppHarness, app, app_mut, harness, harness_sized, session, wait_until};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::cut::{
    CUT_SELECTED, NOTHING_SELECTED, NOTHING_SELECTED_CUT, SEND_MENU, SIMULATOR_WHOLE,
    cut_selected_card, selected_gate,
};
use flatcraft::ui::materials::{LEFT_OUT_BUTTON, LEFT_OUT_TITLE};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

/// A 20 mm square named `name` with its top-left at `x`, 10.
fn square_at(s: &SharedSession, name: &str, x: f64) -> u64 {
    let id = run(
        s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": name }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": 10.0 }),
    );
    id
}

fn select(s: &SharedSession, ids: &[u64]) {
    run(s, "object.select", json!({ "ids": ids }));
}

fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Cut;
    h.run_plan();
}

fn cut_flags(s: &SharedSession) -> Vec<(ObjectId, bool)> {
    s.lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .map(|o| (o.id, o.cut_enabled))
        .collect()
}

fn cut_alone(s: &SharedSession, id: u64) -> bool {
    s.lock()
        .unwrap()
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .cut_alone
}

/// The object ids the readable listings in `dir` name.
fn listed_in(dir: &std::path::Path) -> BTreeSet<u64> {
    let mut out = BTreeSet::new();
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.extension().is_some_and(|x| x == "txt") {
            let text = std::fs::read_to_string(&p).unwrap();
            out.extend(
                text.lines()
                    .filter_map(|l| l.split("object ").nth(1))
                    .filter_map(|n| n.split(' ').next())
                    .filter_map(|n| n.parse::<u64>().ok()),
            );
        }
    }
    out
}

/// Opens the Send menu.
fn open_menu(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, SEND_MENU).click();
    h.run_plan();
}

fn item_disabled(h: &AppHarness) -> bool {
    h.get_by_role_and_label(Role::Button, CUT_SELECTED)
        .accesskit_node()
        .is_disabled()
}

/// The reason the menu item shows now, from the gate it is dimmed with.
fn reason(h: &mut AppHarness) -> Result<(), &'static str> {
    let snap = snapshot(h);
    selected_gate(&app(h).ui.cut, &snap)
}

fn snapshot(h: &mut AppHarness) -> flatcraft::ui::prepare::Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot(app_mut(h), &ctx)
}

#[test]
fn the_send_menu_cuts_only_the_selection() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = square_at(&s, "a", 10.0);
    let b = square_at(&s, "b", 50.0);
    select(&s, &[a]);
    let flags = cut_flags(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    open_menu(&mut h);
    assert!(!item_disabled(&h));
    h.get_by_role_and_label(Role::Button, CUT_SELECTED).click();
    h.run_plan();
    let out = dir.path().join("output");
    wait_until(&mut h, |a| a.sends.busy() || listed_in(&out).is_empty());
    assert_eq!(listed_in(&out), BTreeSet::from([a]), "only a is cut");
    assert_eq!(cut_flags(&s), flags, "no Skip cutting changed");
    assert!(
        s.lock().unwrap().doc().document.get(ObjectId(b)).is_some(),
        "b stays on the mat"
    );
}

#[test]
fn cut_selected_only_says_why_it_is_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = square_at(&s, "a", 10.0);
    let b = square_at(&s, "b", 50.0);
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [b], "visible": false }),
    );
    select(&s, &[]);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    open_menu(&mut h);
    assert!(item_disabled(&h));
    assert_eq!(reason(&mut h), Err(NOTHING_SELECTED));
    // Only a hidden object.
    select(&s, &[b]);
    h.run_plan();
    assert_eq!(reason(&mut h), Err(NOTHING_SELECTED_CUT));
    // Set to Skip cutting is the same.
    run(&s, "object.set_cut", json!({ "ids": [a], "cut": false }));
    select(&s, &[a]);
    h.run_plan();
    assert_eq!(reason(&mut h), Err(NOTHING_SELECTED_CUT));
    run(&s, "object.set_cut", json!({ "ids": [a], "cut": true }));
    h.run_plan();
    assert_eq!(reason(&mut h), Ok(()));
    // The simulator plays the whole job.
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "simulator:silhouette-cameo-2" }),
    );
    h.run_plan();
    assert_eq!(reason(&mut h), Err(SIMULATOR_WHOLE));
}

#[test]
fn a_greyed_original_and_a_test_cut_alone_can_still_be_sent_alone() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = square_at(&s, "a", 10.0);
    let p = run(
        &s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    )["id"]
        .as_u64()
        .unwrap();
    let r = run(&s, "job.send", json!({ "ids": [p] }));
    assert_eq!(r["state"], "done", "{r}");
    assert!(cut_alone(&s, p));
    select(&s, &[p]);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    // A test cut on its own before is cut again when it is picked.
    assert_eq!(reason(&mut h), Ok(()));
    // An original greyed by its outline brings the outline along.
    run(
        &s,
        "object.offset",
        json!({ "ids": [a], "distance_mm": 2.0 }),
    );
    select(&s, &[a]);
    h.run_plan();
    let snap = snapshot(&mut h);
    assert!(
        snap.object(a).unwrap().greyed_by.is_some(),
        "a is greyed by its outline"
    );
    assert_eq!(reason(&mut h), Ok(()));
}

#[test]
fn the_menu_item_card_names_the_selection() {
    let names = |n: usize| -> Vec<String> { (1..=n).map(|i| format!("Tag {i}")).collect() };
    assert!(cut_selected_card(&names(1)).contains("once: 1 object (Tag 1)."));
    assert!(cut_selected_card(&names(2)).contains("once: 2 objects (Tag 1 and Tag 2)."));
    assert!(cut_selected_card(&names(3)).contains("once: 3 objects (Tag 1, Tag 2 and Tag 3)."));
    let mut six = vec!["Rocket".to_string()];
    six.extend(names(5));
    assert_eq!(
        cut_selected_card(&six),
        "Cuts only what you selected in Prepare, once: 6 objects (Rocket, Tag 1, Tag 2 and 3 more). Skip cutting stays as it is on every object. A test pattern cut this way is left out of your next full Send."
    );
}

#[test]
fn the_compact_send_has_the_menu_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = square_at(&s, "a", 10.0);
    select(&s, &[a]);
    let mut h = harness_sized(&dir, s, flatcraft::ui::MIN_WINDOW, 8, |a| a);
    to_cut(&mut h);
    let block = h.get_by_label(flatcraft::ui::cut::COMPACT_SEND).rect();
    let chevron = h.get_by_role_and_label(Role::Button, SEND_MENU).rect();
    assert!(block.contains_rect(chevron), "{chevron:?} in {block:?}");
    open_menu(&mut h);
    assert!(!item_disabled(&h));
}

#[test]
fn the_left_out_card_puts_the_test_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    square_at(&s, "a", 10.0);
    let p = run(
        &s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(&s, "job.send", json!({ "ids": [p] }));
    assert!(cut_alone(&s, p));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_label(LEFT_OUT_TITLE);
    // The plan's own warning is not said twice.
    let texts = common::painted_texts(&h);
    assert!(
        !texts
            .iter()
            .any(|t| t.contains("was cut on its own already")),
        "{texts:?}"
    );
    h.get_by_role_and_label(Role::Button, LEFT_OUT_BUTTON)
        .click();
    h.run_plan();
    assert!(!cut_alone(&s, p));
    assert!(h.query_by_label(LEFT_OUT_TITLE).is_none());
}

#[test]
fn a_test_alone_on_the_mat_shows_one_card_to_put_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let p = run(
        &s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(&s, "job.send", json!({ "ids": [p] }));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    // Nothing else is cut: the plan's card says it, once.
    let buttons = h
        .query_all_by_role_and_label(Role::Button, LEFT_OUT_BUTTON)
        .count();
    assert_eq!(buttons, 1);
    h.get_by_role_and_label(Role::Button, LEFT_OUT_BUTTON)
        .click();
    h.run_plan();
    assert!(!cut_alone(&s, p));
}

#[test]
fn the_canvas_draws_a_test_cut_alone_as_not_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let p = run(
        &s,
        "tools.test_patterns",
        json!({ "preset": "peel_test", "place": "free_spot" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(&s, "job.send", json!({ "ids": [p] }));
    let mut h = harness(&dir, s.clone(), false);
    let snap = snapshot(&mut h);
    let o = snap.object(p).unwrap();
    assert!(o.cut_alone && !o.is_cut() && o.cut_when_selected());
}

#[test]
fn the_file_menu_item_sends_the_selection_only_in_cut() {
    use flatcraft::ui::Action;
    use flatcraft::ui::menu_model::Cmd;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = square_at(&s, "a", 10.0);
    square_at(&s, "b", 50.0);
    select(&s, &[a]);
    let mut h = harness(&dir, s.clone(), false);
    let out = dir.path().join("output");
    // A late click outside Cut does nothing.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Menu(Cmd::SendSelected)]);
    h.run_plan();
    assert!(listed_in(&out).is_empty());
    to_cut(&mut h);
    app_mut(&mut h).apply(&ctx, vec![Action::Menu(Cmd::SendSelected)]);
    h.run_plan();
    wait_until(&mut h, |a| a.sends.busy() || listed_in(&out).is_empty());
    assert_eq!(listed_in(&out), BTreeSet::from([a]));
}
