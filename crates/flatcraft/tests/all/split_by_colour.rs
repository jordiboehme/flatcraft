//! Split by colour in the window: where the action is, what a click does,
//! why it waits, and that a big design is split on the worker.

use crate::common;
use common::RunPlan;
use common::*;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use egui::Key;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::context_menu::{self, Item};
use flatcraft::ui::inside::{
    self, SPLIT_BY_COLOUR, SPLIT_BY_COLOUR_CARD, SPLIT_INSIDE, SPLIT_SELECT, split_notice,
};
use flatcraft::ui::prepare::{self, Snapshot};
use flatcraft::ui::toasts::{ToastAction, UNDO_SPLIT_CARD};
use flatcraft::ui::tools::{self, Act, GroupId};
use flatcraft::ui::{Action, long};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::colours::{
    FOLLOWED, IN_GROUP, NO_COLOURS, ONE_COLOUR, ONLY_MIXED, SEVERAL_STEPS, TOO_MANY_COLOURS,
};
use flatcraft_engine::session::{CommandError, Origin};
use flatcraft_engine::unlocked;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

const ROW: &str = "Split by colour (Edit)";

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

fn import(s: &SharedSession, name: &str, body: &str) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="60mm" viewBox="0 0 200 60">{body}</svg>"#
    );
    run(s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"]
        .as_u64()
        .unwrap()
}

/// 10 mm squares side by side, one per fill, `y` mm down.
fn squares(fills: &[&str], y: u32) -> String {
    fills
        .iter()
        .enumerate()
        .map(|(k, fill)| {
            let x = k % 16 * 12;
            let y = y + k as u32 / 16 * 12;
            format!(r#"<path d="M{x} {y}h10v10h-10Z" fill="{fill}"/>"#)
        })
        .collect()
}

const FLOWER: [&str; 3] = ["#FFFF00", "#FF0000", "#0000FF"];

fn flower(s: &SharedSession) -> u64 {
    import(s, "flower", &squares(&FLOWER, 0))
}

fn select(s: &SharedSession, ids: &[u64]) {
    run(s, "object.select", json!({ "ids": ids }));
}

fn selection(s: &SharedSession) -> Vec<u64> {
    let g = s.lock().unwrap();
    g.doc().selection.iter().map(|i| i.0).collect()
}

/// How many objects and steps the document has.
fn size(s: &SharedSession) -> (usize, usize) {
    let g = s.lock().unwrap();
    let d = &g.doc().document;
    (d.objects.len(), d.job.steps.len())
}

fn doc_id(s: &SharedSession) -> u64 {
    s.lock().unwrap().doc().id()
}

fn rig(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    let mut h = harness(dir, s.clone(), false);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    h
}

fn snap(h: &mut AppHarness) -> Snapshot {
    let ctx = h.ctx.clone();
    prepare::snapshot(app_mut(h), &ctx)
}

fn open_edit(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Edit").click();
    h.run_plan();
}

fn toasts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

/// What the row in the Edit list says with the pointer on it: whether it
/// is dimmed, and whether its card has `text`.
fn row_says(h: &mut AppHarness, text: &str) -> (bool, bool) {
    let text = &flatcraft::ui::groups::full(text);
    open_edit(h);
    let node = h.get_by_label(ROW);
    let dimmed = node.accesskit_node().is_disabled();
    node.hover();
    h.run_plan();
    h.run_plan();
    let found = h.query_all_by_label_contains(text).next().is_some();
    h.key_press(Key::Escape);
    h.run_plan();
    (dimmed, found)
}

fn split(doc_id: u64, ids: &[u64]) -> Action {
    tools::split_by_colour_action(doc_id, ids)
}

fn apply(h: &mut AppHarness, actions: Vec<Action>) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, actions);
}

#[test]
fn split_by_colour_sits_in_the_edit_list_and_the_menus() {
    let ids: Vec<&str> = GroupId::Edit.tools().map(|t| t.id).collect();
    let at = |id: &str| ids.iter().position(|i| *i == id).unwrap();
    assert_eq!(at("split_by_colour"), at("convert_to_paths") + 1);
    let pins = flatcraft_engine::prefs::default_ribbon_pins();
    assert!(!pins.iter().any(|p| p == "split_by_colour"));
    let tool = tools::by_act(Act::SplitByColour);
    assert_eq!(tool.title, SPLIT_BY_COLOUR);
    assert_eq!(tool.description, SPLIT_BY_COLOUR_CARD);

    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = flower(&s);
    let mut h = rig(&dir, &s);
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    let menu: Vec<Item> = context_menu::items(&sn, st, &[id]).concat();
    let at = menu.iter().position(|i| *i == Item::BreakApart).unwrap();
    assert_eq!(menu.get(at + 1), Some(&Item::SplitByColour));
    assert_eq!(Item::SplitByColour.label(), SPLIT_BY_COLOUR);
    assert_eq!(Item::SplitByColour.why(&sn, st, &[id]), None);
    assert_eq!(row_says(&mut h, SPLIT_BY_COLOUR_CARD), (false, true));
}

#[test]
fn split_by_colour_makes_the_steps_and_shows_them_all() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    flower(&s);
    let mut h = rig(&dir, &s);
    let undo = undo_len(&s);
    app_mut(&mut h).ui.prepare.all_steps_flipped_by = Some((doc_id(&s), 1));
    open_edit(&mut h);
    h.get_by_label(ROW).click();
    h.run_plan();
    assert_eq!(size(&s), (3, 3));
    assert_eq!(undo_len(&s), undo + 1);
    let parts = selection(&s);
    assert_eq!(parts.len(), 3);
    let p = &app(&h).ui.prepare;
    assert!(p.all_steps_shown);
    assert_eq!(p.all_steps_flipped_by, None);
    assert_eq!(toasts(&h), ["3 colours, 3 steps. Assemble the team!"]);
    let toast = &app(&h).ui.toasts[0];
    assert!(
        matches!(
            toast.action,
            Some(ToastAction::Undo { card, .. }) if card == UNDO_SPLIT_CARD
        ),
        "{toast:?}"
    );
    // The notice's own Undo, not the one of the app bar.
    let undo_button = h
        .query_all_by_role_and_label(Role::Button, "Undo")
        .find(|n| n.rect().top() > 200.0)
        .expect("the notice has an Undo");
    undo_button.click();
    h.run_plan();
    assert_eq!(size(&s), (1, 1));
}

/// A picture has no colours from a file: its long menu leaves the action
/// out, the Edit list says why.
#[test]
fn a_picture_leaves_split_by_colour_out_of_its_menu() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let path = dir.path().join("dot.png");
    std::fs::write(
        &path,
        include_bytes!("../../../flatcraft-import/tests/fixtures/dot_no_dpi.png"),
    )
    .unwrap();
    let picture = run(&s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    let design = flower(&s);
    select(&s, &[picture]);
    let mut h = rig(&dir, &s);
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    let listed = |ids: &[u64]| {
        context_menu::items(&sn, st, ids)
            .concat()
            .contains(&Item::SplitByColour)
    };
    assert!(!listed(&[picture]));
    assert!(listed(&[picture, design]));
    assert_eq!(row_says(&mut h, NO_COLOURS), (true, true));
}

/// A step can be hidden from before: a part that lands in it shows.
#[test]
fn a_part_never_lands_in_a_step_nobody_sees() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let first = flower(&s);
    run(&s, "object.split_by_colour", json!({ "ids": [first] }));
    let again = flower(&s);
    run(&s, "steps.show", json!({ "id": 1, "hidden": true }));
    run(&s, "steps.show", json!({ "id": 2, "hidden": true }));
    let mut h = rig(&dir, &s);
    apply(&mut h, vec![split(doc_id(&s), &[again])]);
    h.run_plan();
    assert_eq!(size(&s), (6, 3));
    let sn = snap(&mut h);
    for id in selection(&s) {
        assert!(sn.object(id).unwrap().shown(), "{id}");
    }
    // Showing the steps is no change of the document: Undo is still there.
    assert!(matches!(
        app(&h).ui.toasts[0].action,
        Some(ToastAction::Undo { .. })
    ));
}

fn gradient() -> &'static str {
    r##"<defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs><rect width="20" height="20" fill="url(#g)"/>"##
}

/// Every case in which the action waits, with what is selected for it.
fn cases(s: &SharedSession) -> Vec<(&'static str, Vec<u64>, String)> {
    let red = import(s, "red", &squares(&["#FF0000", "#FF0000"], 0));
    let mixed = import(s, "mixed", gradient());
    let mut many = Vec::new();
    for r in 0..5 {
        for g in 0..5 {
            for b in 0..5 {
                many.push(format!("#{:02X}{:02X}{:02X}", r * 63, g * 63, b * 63));
            }
        }
    }
    let many: Vec<&str> = many.iter().map(String::as_str).collect();
    let photo = import(s, "photo", &squares(&many, 0));
    let star = run(
        s,
        "object.add_basic_shape",
        json!({ "kind": "star", "center_mm": [150.0, 150.0] }),
    )["id"]
        .as_u64()
        .unwrap();
    let grouped = flower(s);
    let mate = import_square(s);
    let group = run(s, "object.group", json!({ "ids": [grouped, mate] }))["group_id"]
        .as_u64()
        .unwrap();
    let outlined = flower(s);
    run(
        s,
        "object.offset",
        json!({ "ids": [outlined], "distance_mm": 3.0 }),
    );
    let here = flower(s);
    let there = flower(s);
    let step = run(s, "steps.add", json!({}))["id"].as_u64().unwrap();
    run(
        s,
        "object.set_step",
        json!({ "ids": [there], "step": step }),
    );
    vec![
        ("one colour", vec![red], ONE_COLOUR.into()),
        ("gradients only", vec![mixed], ONLY_MIXED.into()),
        ("a photo", vec![photo], TOO_MANY_COLOURS.into()),
        ("a star", vec![star], NO_COLOURS.into()),
        ("in a group", vec![grouped], IN_GROUP.into()),
        ("a group", vec![grouped, mate], IN_GROUP.into()),
        ("the group's id", vec![group], IN_GROUP.into()),
        ("with an outline", vec![outlined], FOLLOWED.into()),
        ("in two steps", vec![here, there], SEVERAL_STEPS.into()),
    ]
}

#[test]
fn split_by_colour_says_why_it_is_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cases = cases(&s);
    let one = flower(&s);
    select(&s, &[]);
    let mut h = rig(&dir, &s);
    assert_eq!(row_says(&mut h, SPLIT_SELECT), (true, true), "nothing");
    for (what, ids, why) in &cases {
        // A group is selected by its objects.
        if *what == "the group's id" {
            continue;
        }
        select(&s, ids);
        h.run_plan();
        assert_eq!(row_says(&mut h, why), (true, true), "{what}");
    }
    // One that can be split takes the others along.
    select(&s, &[one, cases[3].1[0]]);
    h.run_plan();
    assert!(!row_says(&mut h, SPLIT_BY_COLOUR_CARD).0);
    // Inside an object.
    select(&s, &[one]);
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    assert!(app(&h).ui.prepare.inside.is_some());
    assert_eq!(row_says(&mut h, SPLIT_INSIDE), (true, true), "inside");
}

/// A text has no colours from a file either.
#[test]
fn a_text_says_why_it_has_no_colours() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let text = run(
        &s,
        "object.text",
        json!({ "text": "Hi", "at": { "x": 50.0, "y": 40.0 } }),
    )["id"]
        .as_u64()
        .unwrap();
    select(&s, &[text]);
    let mut h = rig(&dir, &s);
    assert_eq!(row_says(&mut h, NO_COLOURS), (true, true));
}

#[test]
fn the_window_and_the_engine_agree() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cases = cases(&s);
    let ok = flower(&s);
    let mut h = rig(&dir, &s);
    let sn = snap(&mut h);
    for (what, ids, why) in &cases {
        assert_eq!(
            inside::split_by_colour_why(&sn, ids).as_ref(),
            Some(why),
            "{what}"
        );
        let refused = s.lock().unwrap().execute(
            "object.split_by_colour",
            json!({ "ids": ids }),
            Origin::User,
        );
        assert_eq!(refused, Err(CommandError::Refused(why.clone())), "{what}");
    }
    assert_eq!(inside::split_by_colour_why(&sn, &[ok]), None);
}

/// Two reds that look the same are one colour, but a shade between two
/// objects can be a second one: the window leaves that to the engine and
/// never dims what would work.
#[test]
fn near_colours_of_two_objects_are_left_to_the_engine() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import(&s, "a", &squares(&["#FF0000"], 0));
    let b = import(&s, "b", &squares(&["#ED1C24"], 20));
    let c = import(&s, "c", &squares(&["#FF0000"], 40));
    let mut h = rig(&dir, &s);
    let sn = snap(&mut h);
    assert_eq!(inside::split_by_colour_why(&sn, &[a, b]), None);
    assert_eq!(
        inside::split_by_colour_why(&sn, &[a, c]).as_deref(),
        Some(ONE_COLOUR)
    );
}

#[test]
fn the_search_finds_split_by_colour() {
    use flatcraft::ui::ribbon::{Hit, search};
    for q in ["color", "colour", "layers", "separate", "split by colour"] {
        let ids: Vec<&str> = search(q, 1)
            .iter()
            .filter_map(|h| match h {
                Hit::Tool(t) => Some(t.id),
                Hit::Command { .. } => None,
            })
            .collect();
        assert!(ids.contains(&"split_by_colour"), "{q}: {ids:?}");
    }
}

#[test]
fn the_notice_counts_colours_steps_and_what_stays() {
    let reply = |colours: usize, steps: usize, skipped: usize| {
        split_notice(&json!({
            "steps": vec![json!({}); steps],
            "colours_found": colours,
            "skipped": vec![json!({}); skipped],
        }))
    };
    assert_eq!(reply(3, 3, 0), "3 colours, 3 steps. Assemble the team!");
    assert_eq!(
        reply(14, 9, 0),
        "14 colours, 9 steps. The closest colours share one."
    );
    assert_eq!(
        reply(3, 3, 1),
        "3 colours, 3 steps. Assemble the team! 1 could not be split and stays as it is."
    );
    assert_eq!(
        reply(3, 3, 2),
        "3 colours, 3 steps. Assemble the team! 2 could not be split and stay as they are."
    );
    let hidden = |n: usize| {
        let steps = vec![json!({}); 3];
        split_notice(&json!({ "steps": steps, "colours_found": 3, "dropped_hidden": n }))
    };
    assert_eq!(hidden(0), "3 colours, 3 steps. Assemble the team!");
    assert_eq!(
        hidden(1),
        "3 colours, 3 steps. Assemble the team! 1 hidden shape was left out."
    );
    assert_eq!(
        hidden(2),
        "3 colours, 3 steps. Assemble the team! 2 hidden shapes were left out."
    );
}

/// A hint in the reply is the second line of the notice, and it stays
/// until it is closed, also when something else changed.
#[test]
fn a_hint_of_the_split_stays_until_it_is_closed() {
    const HINT: &str = "Mirror is set to Each group in place, so every colour flips on its own. Pick Whole layout to keep them together.";
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = flower(&s);
    let mut h = rig(&dir, &s);
    app_mut(&mut h).long.set_runner(|session, work| {
        let mut reply = long::run(session, work)?;
        reply["note"] = json!(HINT);
        Ok(reply)
    });
    apply(&mut h, vec![split(doc_id(&s), &[id])]);
    h.run_plan();
    assert!(h.query_by_label(HINT).is_some());
    let toast = |h: &AppHarness| app(h).ui.toasts[0].clone();
    assert_eq!(toast(&h).text, "3 colours, 3 steps. Assemble the team!");
    assert_eq!(toast(&h).detail.as_deref(), Some(HINT));
    let part = selection(&s)[0];
    run(&s, "object.move", json!({ "ids": [part], "dx_mm": 5.0 }));
    h.run_plan();
    assert_eq!(toast(&h).action, None, "its Undo is gone");
    assert_eq!(toast(&h).lifetime(), None, "the hint is not");
}

/// Holds every long command of the window until the test lets it go, and
/// counts them.
struct Held {
    entered: mpsc::Receiver<()>,
    go: Arc<AtomicBool>,
    runs: Arc<AtomicUsize>,
}

fn hold(h: &mut AppHarness) -> Held {
    let (tx, entered) = mpsc::channel();
    let go = Arc::new(AtomicBool::new(false));
    let runs = Arc::new(AtomicUsize::new(0));
    let (g, n) = (go.clone(), runs.clone());
    app_mut(h).long.set_runner(move |session, work| {
        n.fetch_add(1, Ordering::SeqCst);
        let _ = tx.send(());
        let end = std::time::Instant::now() + WORKER_TIMEOUT;
        while !g.load(Ordering::SeqCst) && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        long::run(session, work)
    });
    Held { entered, go, runs }
}

/// The window draws while a big design is split, says so, and a second
/// click splits nothing.
#[test]
fn a_split_runs_in_the_background_and_only_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = flower(&s);
    let mut h = rig(&dir, &s);
    let undo = undo_len(&s);
    let held = hold(&mut h);
    let doc = doc_id(&s);
    apply(&mut h, vec![split(doc, &[id])]);
    held.entered.recv_timeout(WORKER_TIMEOUT).unwrap();
    // Two more clicks while it runs.
    apply(&mut h, vec![split(doc, &[id]), split(doc, &[id])]);
    for _ in 0..3 {
        h.step();
    }
    assert_eq!(size(&s), (1, 1), "it still runs");
    assert_eq!(
        app(&h).long.note().as_deref(),
        Some("Splitting by colour...")
    );
    assert_eq!(
        tools::by_act(Act::SplitByColour).blocked(&snap(&mut h)),
        Some(long::BUSY_CARD)
    );
    held.go.store(true, Ordering::SeqCst);
    h.run_plan();
    assert_eq!(size(&s), (3, 3));
    assert_eq!(undo_len(&s), undo + 1);
    assert_eq!(held.runs.load(Ordering::SeqCst), 1);
    assert_eq!(toasts(&h), ["3 colours, 3 steps. Assemble the team!"]);
}

/// The person switches the tab while it runs: the split lands in its own
/// document, the notice names it, and the tab they look at stays.
#[test]
fn a_split_lands_in_its_own_tab() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = flower(&s);
    let mut h = rig(&dir, &s);
    let held = hold(&mut h);
    let doc = doc_id(&s);
    apply(&mut h, vec![split(doc, &[id])]);
    held.entered.recv_timeout(WORKER_TIMEOUT).unwrap();
    run(&s, "document.new", json!({}));
    held.go.store(true, Ordering::SeqCst);
    h.run_plan();
    assert_ne!(doc_id(&s), doc);
    assert_eq!(size(&s), (0, 1));
    assert!(!app(&h).ui.prepare.all_steps_shown);
    let toast = app(&h).ui.toasts[0].clone();
    assert!(
        toast
            .text
            .ends_with(": 3 colours, 3 steps. Assemble the team!"),
        "{toast:?}"
    );
    assert_eq!((toast.detail, toast.action), (None, None));
    let g = s.lock().unwrap();
    let other = &g.docs[g.doc_index(doc).unwrap()].document;
    assert_eq!(other.objects.len(), 3);
}

/// The design is deleted while it is split: nothing is split, and the
/// person reads why.
#[test]
fn a_design_that_goes_meanwhile_is_not_split() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = flower(&s);
    let mut h = rig(&dir, &s);
    // Between the look at the design and the store of the result.
    let weak = Arc::downgrade(&s);
    s.lock().unwrap().unlocked_hook = Some(flatcraft_engine::session::UnlockedHook(Arc::new(
        move |command: &str| {
            if command == "object.split_by_colour"
                && let Some(s) = weak.upgrade()
                && s.lock().unwrap().doc().document.get(ObjectId(id)).is_some()
            {
                run(&s, "object.delete", json!({ "ids": [id] }));
            }
        },
    )));
    apply(&mut h, vec![split(doc_id(&s), &[id])]);
    h.run_plan();
    assert_eq!(size(&s), (0, 1));
    let CommandError::Refused(why) = unlocked::design_changed() else {
        panic!("a refusal");
    };
    assert_eq!(toasts(&h), [why]);
}

/// The menu bar asks for the reason on every frame: with many objects
/// picked it looks at each a few times, not at all of them for each.
#[test]
fn the_reason_is_cheap_with_many_objects() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let first = flower(&s);
    let ids = |s: &SharedSession| -> Vec<u64> {
        let g = s.lock().unwrap();
        g.doc().document.objects.iter().map(|o| o.id.0).collect()
    };
    run(&s, "object.duplicate", json!({ "ids": [first] }));
    while ids(&s).len() < 200 {
        run(&s, "object.duplicate", json!({ "ids": ids(&s) }));
    }
    let mut h = rig(&dir, &s);
    let sn = snap(&mut h);
    let ids = ids(&s);
    let before = inside::looked_here();
    assert_eq!(inside::split_by_colour_why(&sn, &ids), None);
    let looked = inside::looked_here() - before;
    let n = ids.len() as u64;
    assert!(
        (n..=5 * n).contains(&looked),
        "{looked} looks at {n} objects"
    );
}

/// The Undo of the notice is for the split alone: an edit of an agent that
/// came after it is never undone in its place.
#[test]
fn an_edit_after_the_split_takes_the_undo_of_its_notice_away() {
    for hidden in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let first = flower(&s);
        run(&s, "object.split_by_colour", json!({ "ids": [first] }));
        let id = flower(&s);
        if hidden {
            run(&s, "steps.show", json!({ "id": 2, "hidden": true }));
        }
        let mut h = rig(&dir, &s);
        app_mut(&mut h).long.set_runner(|session, work| {
            let reply = long::run(session, work)?;
            session
                .lock()
                .unwrap()
                .execute(
                    "object.add_basic_shape",
                    json!({ "kind": "star", "center_mm": [150.0, 150.0] }),
                    Origin::Agent,
                )
                .unwrap();
            Ok(reply)
        });
        apply(&mut h, vec![split(doc_id(&s), &[id])]);
        h.run_plan();
        assert_eq!(toasts(&h), ["3 colours, 3 steps. Assemble the team!"]);
        assert_eq!(app(&h).ui.toasts[0].action, None, "hidden {hidden}");
        assert_eq!(size(&s), (7, 3), "the parts and the star");
    }
}
