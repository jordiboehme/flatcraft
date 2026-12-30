//! The import report card in Prepare and the "why nothing cuts" card in
//! Cut: the engine's issues, and buttons that run the fixes' commands.

use crate::common;
use common::RunPlan;

use common::{
    AppHarness, app, app_mut, harness, import_square, session, to_layout, wait_for_workers,
};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::report::{
    BESIDE, BESIDE_CARD, BESIDE_LEAD_ONE, ColourOffer, ImportCard, SPLIT_BUTTON, SPLIT_BUTTON_CARD,
    colour_card, colours_lead,
};
use flatcraft::ui::{Action, Workspace};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::commands::arrange::NO_ROOM;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

/// Drops `svg` (written to a file named `name.svg`) on the window, as a
/// person would, and lets the window settle.
fn drop_svg(h: &mut AppHarness, dir: &tempfile::TempDir, name: &str, svg: &str) {
    let path = dir.path().join(format!("{name}.svg"));
    std::fs::write(&path, svg).unwrap();
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::Dropped(vec![path])]);
    wait_for_workers(h);
}

fn page(body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"#
    )
}

/// A 1 mm square: below the minimum feature size, with a Scale up fix.
const TINY: &str = r#"<rect x="20" y="20" width="1" height="1"/>"#;
const TINY_TEXT: &str = "'frame': 1 shape is smaller than 1.5 mm, the smallest shape this blade cuts cleanly. They may tear or not come off.";

fn start(dir: &tempfile::TempDir) -> (SharedSession, AppHarness) {
    let s = session(dir);
    let mut h = harness(dir, s.clone(), false);
    to_layout(&mut h);
    (s, h)
}

#[test]
fn a_clean_import_shows_no_report() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut h) = start(&dir);
    drop_svg(
        &mut h,
        &dir,
        "clean",
        &page(r#"<rect x="20" y="20" width="30" height="30"/>"#),
    );
    assert!(app(&h).ui.prepare.report.is_none());
    assert!(h.query_by_label("Import report").is_none());
}

#[test]
fn the_report_card_names_the_issue_and_its_fix_resolves_it() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "frame", &page(TINY));
    assert!(h.query_by_label("Import report").is_some());
    assert!(h.query_by_label(TINY_TEXT).is_some());
    h.get_by_role_and_label(Role::Button, "Scale up").click();
    wait_for_workers(&mut h);
    // The button ran the fix's command: the square is now big enough.
    let c = run(&s, "document.check", json!({}));
    assert_eq!(c["issues"], json!([]), "{c}");
    // Fixed: the line is gone, and with it the card.
    assert!(h.query_by_label(TINY_TEXT).is_none());
    assert!(app(&h).ui.prepare.report.is_none());
    assert!(h.query_by_label("Import report").is_none());
}

#[test]
fn the_report_buttons_run_exactly_the_engine_fixes() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "frame", &page(TINY));
    // The same import as an agent: the same fix.
    let agent = run(
        &s,
        "object.import_svg",
        json!({ "svg": page(TINY), "name": "frame" }),
    );
    let fix = &agent["report"]["issues"][0]["fixes"][0];
    let card = app(&h).ui.prepare.report.clone().unwrap();
    let gui = &card.issues[0].fixes[0];
    assert_eq!(gui.label, fix["label"]);
    assert_eq!(gui.command, fix["command"]);
    // The whole args, but for the object's id.
    let gui_id = card.ids[0];
    let agent_id = agent["id"].as_u64().unwrap();
    let mut args = gui.args.clone();
    assert_eq!(args["ids"], json!([gui_id]));
    args["ids"] = json!([agent_id]);
    assert_eq!(args, fix["args"]);
}

#[test]
fn a_file_bigger_than_the_mat_scales_to_fit_from_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(
        &mut h,
        &dir,
        "banner",
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="500mm" height="100mm" viewBox="0 0 500 100"><rect width="500" height="100"/></svg>"#,
    );
    assert!(h.query_by_label("Import report").is_some());
    h.get_by_role_and_label(Role::Button, "Scale to fit the mat")
        .click();
    wait_for_workers(&mut h);
    assert!(app(&h).ui.prepare.report.is_none());
    let c = run(&s, "document.check", json!({}));
    assert_eq!(c["issues"], json!([]));
}

#[test]
fn show_me_selects_the_object_and_moves_the_view_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "frame", &page(TINY));
    run(&s, "object.select", json!({ "ids": [] }));
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Show me").click();
    wait_for_workers(&mut h);
    let id = s.lock().unwrap().doc().document.objects[0].id;
    let selection: Vec<ObjectId> = s.lock().unwrap().doc().selection.iter().copied().collect();
    assert_eq!(selection, vec![id]);
    // The object's centre is in the middle of the canvas.
    let p = &app(&h).ui.prepare;
    let b = s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(id)
        .unwrap()
        .transform
        .center_mm;
    let at = p.view.mm_to_screen(b);
    let fit = flatcraft::ui::canvas::fit_rect(p.canvas_rect);
    assert!(at.distance(fit.center()) < 2.0, "{at:?} {:?}", fit.center());
}

#[test]
fn dismiss_hides_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "frame", &page(TINY));
    h.get_by_role_and_label(Role::Button, "Dismiss").click();
    h.run_plan();
    assert!(app(&h).ui.prepare.report.is_none());
    // The card is gone; the selected object's hint stays in the object
    // inspector, right of the canvas.
    let canvas = app(&h).ui.prepare.canvas_rect;
    let hints: Vec<_> = h.query_all_by_label(TINY_TEXT).map(|n| n.rect()).collect();
    assert_eq!(hints.len(), 1, "{hints:?}");
    assert!(hints[0].left() > canvas.right(), "{hints:?} {canvas:?}");
}

#[test]
fn a_problem_that_the_file_has_stays_until_dismissed() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut h) = start(&dir);
    drop_svg(
        &mut h,
        &dir,
        "dashed",
        &page(
            r#"<path d="M10 10 H90" fill="none" stroke="black" stroke-width="0.2" stroke-dasharray="0 1"/><path d="M10 20 H90" fill="none" stroke="black" stroke-width="0.2" stroke-dasharray="0.05 1"/>"#,
        ),
    );
    let text = "'dashed': 2 dashed lines have a dash pattern FlatCraft cannot cut (a length of zero, under 0.1 mm or over 100 mm, or more than 16 lengths), so they are cut as whole lines.";
    assert!(h.query_by_label(text).is_some());
    // No automatic fix: the hint says what to do.
    assert!(
        h.query_by_label(
            "Give each dash and gap 0.1 to 100 mm, with at most 16 lengths, in your drawing app, or pick a line style here."
        )
        .is_some()
    );
    // A change to the document checks again, and the file's own issue stays.
    h.get_by_role_and_label(Role::Button, "Show me").click();
    wait_for_workers(&mut h);
    assert!(h.query_by_label(text).is_some());
}

// ---------------------------------------------------------------- Cut

fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
}

#[test]
fn cut_names_why_nothing_cuts_and_fixes_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    run(&s, "object.set_cut", json!({ "ids": [id], "cut": false }));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    assert!(h.query_by_label("Nothing to send").is_some());
    let text = "'square' is set to Skip, so the job leaves it out.";
    assert!(h.query_by_label(text).is_some());
    h.get_by_role_and_label(Role::Button, "Include it again")
        .click();
    h.run_plan();
    assert!(s.lock().unwrap().doc().document.objects[0].cut_enabled);
    assert!(matches!(app(&h).ui.cut.plan, Some(Ok(_))));
    assert!(h.query_by_label(text).is_none());
}

#[test]
fn every_reason_shows_with_its_own_fix() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [a], "visible": false }),
    );
    run(&s, "object.set_cut", json!({ "ids": [b], "cut": false }));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    let codes: Vec<&str> = app(&h)
        .ui
        .cut
        .issues
        .iter()
        .map(|i| i.code.as_str())
        .collect();
    assert_eq!(codes, ["hidden", "skipped"]);
    assert!(h.query_by_role_and_label(Role::Button, "Show it").is_some());
    assert!(
        h.query_by_role_and_label(Role::Button, "Include it again")
            .is_some()
    );
}

#[test]
fn an_empty_document_says_how_to_start() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s, false);
    to_cut(&mut h);
    assert!(
        h.query_by_label("The document is empty, so there is nothing to send.")
            .is_some()
    );
    assert!(
        h.query_by_label("Import a design in Layout, or drop a file on the window.")
            .is_some()
    );
}

#[test]
fn an_object_off_the_mat_moves_back_from_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    run(&s, "object.move", json!({ "ids": [id], "dx_mm": -200.0 }));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    assert!(h.query_by_label("Houston, we have a problem").is_some());
    h.get_by_role_and_label(Role::Button, "Move onto the mat")
        .click();
    h.run_plan();
    assert!(matches!(app(&h).ui.cut.plan, Some(Ok(_))));
}

/// A line with a round clip: the file has it, the import says so (info).
const CLIPPED: &str = r#"<clipPath id="c"><circle cx="50" cy="80" r="5"/></clipPath><path d="M10 80 H90" fill="none" stroke="black" stroke-width="0.2" clip-path="url(#c)"/>"#;
const CLIP_TEXT: &str = "1 clip path or mask was ignored; the full shape will be cut.";

#[test]
fn the_most_severe_line_comes_first() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut h) = start(&dir);
    // A clipped line (info, found in the file) and a tiny shape (warning).
    drop_svg(&mut h, &dir, "frame", &page(&format!("{CLIPPED}{TINY}")));
    let card = app(&h).ui.prepare.report.clone().unwrap();
    let order: Vec<&str> = card.all().iter().map(|i| i.code.as_str()).collect();
    assert_eq!(order, ["below_min_feature", "clip_ignored"]);
    let top = |label: &str| h.get_by_label(label).rect().min.y;
    assert!(top(TINY_TEXT) < top(CLIP_TEXT));
}

#[test]
fn a_reload_forgets_what_the_old_file_had() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "frame", &page(&format!("{CLIPPED}{TINY}")));
    assert!(h.query_by_label(CLIP_TEXT).is_some());
    // The person fixes the file in their drawing app and reloads it.
    std::fs::write(
        dir.path().join("frame.svg"),
        page(&format!(
            r#"<path d="M10 80 H90" fill="none" stroke="black" stroke-width="0.2"/>{TINY}"#
        )),
    )
    .unwrap();
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::run(doc_id, "object.reload", json!({}))]);
    wait_for_workers(&mut h);
    assert!(h.query_by_label(CLIP_TEXT).is_none());
    // The tiny shape is still there: the reload did not fix it.
    assert!(h.query_by_label(TINY_TEXT).is_some());
}

#[test]
fn a_reload_adds_what_the_new_file_has() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "frame", &page(TINY));
    assert!(h.query_by_label(CLIP_TEXT).is_none());
    std::fs::write(
        dir.path().join("frame.svg"),
        page(&format!("{CLIPPED}{TINY}")),
    )
    .unwrap();
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::run(doc_id, "object.reload", json!({}))]);
    wait_for_workers(&mut h);
    assert!(h.query_by_label(CLIP_TEXT).is_some());
    assert!(h.query_by_label(TINY_TEXT).is_some());
}

#[test]
fn an_object_a_hair_wider_than_the_mat_opens_cut_and_moves_on() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    let a = run(&s, "document.state", json!({}))["cutting_area_mm"].clone();
    let w = a["x1"].as_f64().unwrap() - a["x0"].as_f64().unwrap();
    run(
        &s,
        "object.scale",
        json!({ "ids": [id], "width_mm": w + 5e-7, "keep_aspect": false }),
    );
    run(&s, "object.move", json!({ "ids": [id], "dy_mm": 1000.0 }));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, "Move onto the mat")
        .click();
    h.run_plan();
    assert!(matches!(app(&h).ui.cut.plan, Some(Ok(_))));
}

#[test]
fn a_job_that_cuts_shows_its_issues_with_fixes_in_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "name": "lines", "svg": page(r#"<rect x="20" y="20" width="30" height="30"/><path d="M10 80 L90 80"/>"#) }),
    );
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    assert!(
        h.query_by_label(
            "'lines': 1 filled shape has no area or is thinner than 0.01 mm, so the line mode Object outlines cuts nothing of it."
        )
        .is_some()
    );
    // The old warning that says the same is gone.
    assert!(
        h.query_by_label_contains("thinner than the cut tolerance")
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, "Cut all lines")
        .click();
    h.run_plan();
    let job = app(&h).ui.cut.job().unwrap();
    assert!(job.issues.is_empty());
}

/// Six issues in a short window: the card says how many lines are below,
/// and clicking that line scrolls until none are left.
#[test]
fn hidden_lines_are_counted_and_one_click_scrolls_to_them() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = common::harness_sized(&dir, s, [1400.0, 450.0], 8, |a| a);
    to_layout(&mut h);
    let many = page(&format!(
        r#"<rect x="10" y="90" width="50" height="0.1"/><path d="M60 10 H90 V40 H60 V10.4" fill="none" stroke="black" stroke-width="0.2"/><circle cx="70" cy="70" r="0.4"/><path d="M10 80 L50 80"/>{CLIPPED}"#
    ));
    drop_svg(&mut h, &dir, "many", &many);
    let more = |h: &AppHarness| {
        h.query_all_by_label_contains("more below")
            .next()
            .and_then(|n| n.accesskit_node().value())
    };
    let first = more(&h).expect("a 'more below' line");
    let n: usize = first.split(' ').next().unwrap().parse().unwrap();
    assert!(n >= 1, "{first}");
    for _ in 0..10 {
        let Some(_) = more(&h) else { break };
        h.get_by_label_contains("more below").click();
        h.run_plan();
        h.run_plan();
    }
    assert_eq!(more(&h), None);
}

/// Two objects 0.3 mm apart: a warning (the blade may tear the strip), with Move apart
/// and Ignore. Ignoring it hides it for good, in one undo step; nothing
/// is moved on its own.
#[test]
fn a_near_touching_pair_is_a_hint_that_can_be_ignored() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": page(r#"<rect x="20" y="20" width="30" height="30"/>"#), "name": "left" }),
    );
    drop_svg(
        &mut h,
        &dir,
        "right",
        &page(r#"<rect x="50.3" y="20" width="30" height="30"/>"#),
    );
    let text = "'left' and 'right' are only 0.3 mm apart. The strip between them is too thin to cut cleanly or to weed (peel the waste away), and the blade may tear it.";
    assert!(h.query_by_label(text).is_some());
    let card = app(&h).ui.prepare.report.clone().unwrap();
    assert!(
        card.all()
            .iter()
            .all(|i| i.severity == flatcraft_engine::report::Severity::Warning)
    );
    assert!(
        h.query_by_role_and_label(Role::Button, "Move apart")
            .is_some()
    );
    let before = s.lock().unwrap().doc().document.objects[1].transform;
    let undo = common::undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Ignore for this object pair")
        .click();
    wait_for_workers(&mut h);
    assert_eq!(common::undo_len(&s), undo + 1);
    assert_eq!(
        s.lock().unwrap().doc().document.objects[1].transform,
        before
    );
    assert!(h.query_by_label(text).is_none());
    assert!(app(&h).ui.prepare.report.is_none());
    // An agent still gets it, marked.
    let c = run(&s, "document.check", json!({}));
    assert_eq!(c["issues"].as_array().unwrap().len(), 1, "{c}");
    assert_eq!(c["issues"][0]["hidden"], true, "{c}");
}

// ---------------------------------------------------------------- Place beside

/// A `w` x `h` mm rectangle the agent puts with its top-left at (x, y).
fn agent_rect(s: &SharedSession, name: &str, x: f64, y: f64, w: f64, h: f64) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><rect width="{w}" height="{h}"/></svg>"#
    );
    let id = run(s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

fn bounds_of(s: &SharedSession, id: u64) -> kurbo::Rect {
    let st = run(s, "document.state", json!({}));
    let o = st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == json!(id))
        .unwrap()
        .clone();
    let b = &o["bounds_mm"];
    let n = |k: &str| b[k].as_f64().unwrap();
    kurbo::Rect::new(n("x0"), n("y0"), n("x1"), n("y1"))
}

/// The gap between boxes `a` and `b`: the larger of the gaps on x and y.
fn gap(a: kurbo::Rect, b: kurbo::Rect) -> f64 {
    (b.x0 - a.x1)
        .max(a.x0 - b.x1)
        .max(b.y0 - a.y1)
        .max(a.y0 - b.y1)
}

#[test]
fn the_import_card_offers_place_beside_for_an_overlapping_import() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    let design = agent_rect(&s, "design", 10.0, 10.0, 60.0, 60.0);
    // A file whose shape lands on the design.
    drop_svg(
        &mut h,
        &dir,
        "sticker",
        &page(r#"<rect x="30" y="30" width="20" height="20"/>"#),
    );
    let card = app(&h).ui.prepare.report.clone().expect("a card");
    assert!(card.beside);
    assert_eq!(card.beside_blocked, None);
    assert!(
        !h.get_by_role_and_label(Role::Button, BESIDE)
            .accesskit_node()
            .is_disabled()
    );
    hover_button(&mut h, BESIDE);
    assert!(
        h.query_by_label(&flatcraft::ui::groups::full(BESIDE_CARD))
            .is_some(),
        "its hover card"
    );
    let new = card.ids[0];
    let undo = common::undo_len(&s);
    h.get_by_role_and_label(Role::Button, BESIDE).click();
    wait_for_workers(&mut h);
    // One undo step, clear of the design by the spacing, and with the
    // overlap gone the card is done.
    assert_eq!(common::undo_len(&s), undo + 1);
    let (a, b) = (bounds_of(&s, design), bounds_of(&s, new));
    assert!(gap(a, b) >= 5.0 - 1e-6, "{a:?} {b:?}");
    assert!(app(&h).ui.prepare.report.is_none());
    assert!(h.query_by_label("Import report").is_none());
}

#[test]
fn a_clean_import_on_a_frame_gets_a_card_with_place_beside() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    let ids: Vec<u64> = (0..3)
        .map(|i| agent_rect(&s, "m", 150.0 + 30.0 * f64::from(i), 150.0, 20.0, 10.0))
        .collect();
    run(
        &s,
        "group.auto_arrange",
        json!({ "ids": ids, "frame": { "x": 20.0, "y": 20.0, "w": 60.0, "h": 40.0 } }),
    );
    // On the frame: the members make room, so nothing overlaps it and the
    // report is clean, but the frame is still in the way.
    drop_svg(
        &mut h,
        &dir,
        "sticker",
        &page(r#"<rect x="25" y="25" width="10" height="10"/>"#),
    );
    let card = app(&h).ui.prepare.report.clone().expect("a card");
    assert!(card.all().is_empty(), "a clean import: {:?}", card.all());
    assert!(card.beside);
    assert!(h.query_by_label("Import report").is_some());
    let undo = common::undo_len(&s);
    h.get_by_role_and_label(Role::Button, BESIDE).click();
    wait_for_workers(&mut h);
    assert_eq!(common::undo_len(&s), undo + 1);
    let frame = kurbo::Rect::new(20.0, 20.0, 80.0, 60.0);
    let b = bounds_of(&s, card.ids[0]);
    assert!(gap(frame, b) >= 5.0 - 1e-6, "{b:?}");
    assert!(app(&h).ui.prepare.report.is_none());
}

#[test]
fn place_beside_is_dimmed_with_the_reason_when_there_is_no_room() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    let a = run(&s, "document.state", json!({}))["cutting_area_mm"].clone();
    let n = |k: &str| a[k].as_f64().unwrap();
    agent_rect(
        &s,
        "sheet",
        n("x0"),
        n("y0"),
        n("x1") - n("x0"),
        n("y1") - n("y0") - 10.0,
    );
    drop_svg(
        &mut h,
        &dir,
        "sticker",
        &page(r#"<rect x="30" y="30" width="20" height="20"/>"#),
    );
    let card = app(&h).ui.prepare.report.clone().expect("a card");
    assert!(card.beside);
    assert_eq!(card.beside_blocked, Some(NO_ROOM));
    let button = h.get_by_role_and_label(Role::Button, BESIDE);
    assert!(button.accesskit_node().is_disabled());
    // The card says why first.
    hover_button(&mut h, BESIDE);
    assert!(h.query_by_label(NO_ROOM).is_some(), "the reason");
    assert!(
        h.query_by_label(&flatcraft::ui::groups::full(BESIDE_CARD))
            .is_some()
    );
}

/// The room there has to be is that of the distance in Settings.
#[test]
fn place_beside_goes_by_the_distance_between_objects() {
    for (mm, why) in [(5.0, None), (20.0, Some(NO_ROOM))] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h) = start(&dir);
        s.lock().unwrap().prefs.object_distance_mm = mm;
        let a = run(&s, "document.state", json!({}))["cutting_area_mm"].clone();
        let n = |k: &str| a[k].as_f64().unwrap();
        let (w, h_mm) = (n("x1") - n("x0"), n("y1") - n("y0") - 30.0);
        agent_rect(&s, "sheet", n("x0"), n("y0"), w, h_mm);
        let sticker = page(r#"<rect x="30" y="30" width="20" height="20"/>"#);
        drop_svg(&mut h, &dir, "sticker", &sticker);
        let card = app(&h).ui.prepare.report.clone().expect("a card");
        assert!(card.beside);
        assert_eq!(card.beside_blocked, why, "{mm}");
    }
}

#[test]
fn a_reload_of_the_design_does_not_join_what_place_beside_moves() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    let base = r#"<rect x="10" y="10" width="60" height="60"/>"#;
    drop_svg(&mut h, &dir, "design", &page(base));
    drop_svg(
        &mut h,
        &dir,
        "sticker",
        &page(r#"<rect x="30" y="30" width="20" height="20"/>"#),
    );
    let card = app(&h).ui.prepare.report.clone().expect("a card");
    assert!(card.beside);
    let sticker = card.ids[0];
    // The design's file changes and is read again: the card now also
    // names the design, but Place beside still moves the sticker alone.
    std::fs::write(
        dir.path().join("design.svg"),
        page(r#"<rect x="10" y="10" width="62" height="60"/>"#),
    )
    .unwrap();
    let doc_id = s.lock().unwrap().doc().id();
    let design = s.lock().unwrap().doc().document.objects[0].id.0;
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::run(
            doc_id,
            "object.reload",
            json!({ "ids": [design] }),
        )],
    );
    wait_for_workers(&mut h);
    let was = bounds_of(&s, design);
    let card = app(&h).ui.prepare.report.clone().expect("a card");
    assert!(card.beside, "the overlap is still there");
    h.get_by_role_and_label(Role::Button, BESIDE).click();
    wait_for_workers(&mut h);
    assert_eq!(bounds_of(&s, design), was, "the design stays");
    assert!(gap(was, bounds_of(&s, sticker)) >= 5.0 - 1e-6);
}

/// Moves the pointer onto the button `label` and lets its card show.
fn hover_button(h: &mut AppHarness, label: &str) {
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let at = h
        .get_all_by_role_and_label(Role::Button, label)
        .last()
        .unwrap()
        .rect()
        .center();
    h.hover_at(at);
    for _ in 0..6 {
        h.run_plan();
    }
}

/// An Auto-arrange group of two objects far away, its frame over
/// (20,20)-(80,60), arranging around other objects. Returns its id.
fn frame_group(s: &SharedSession) -> u64 {
    let ids: Vec<u64> = (0..2)
        .map(|i| agent_rect(s, "m", 150.0 + 30.0 * f64::from(i), 150.0, 20.0, 10.0))
        .collect();
    run(
        s,
        "group.auto_arrange",
        json!({ "ids": ids, "frame": { "x": 20.0, "y": 20.0, "w": 60.0, "h": 40.0 } }),
    )["group_id"]
        .as_u64()
        .unwrap()
}

#[test]
fn a_new_object_that_joined_a_group_is_not_offered() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    let g = frame_group(&s);
    drop_svg(
        &mut h,
        &dir,
        "sticker",
        &page(r#"<rect x="25" y="25" width="10" height="10"/>"#),
    );
    let card = app(&h).ui.prepare.report.clone().expect("a card");
    assert!(card.beside);
    // It joins the group: the group places it now, so no button (the
    // engine would refuse to move a member alone).
    run(
        &s,
        "object.move_to_group",
        json!({ "ids": [card.ids[0]], "group_id": g }),
    );
    wait_for_workers(&mut h);
    h.run_plan();
    assert!(h.query_by_role_and_label(Role::Button, BESIDE).is_none());
    assert!(app(&h).ui.prepare.report.as_ref().is_none_or(|c| !c.beside));
}

#[test]
fn a_new_object_alone_in_a_group_moves_with_its_group() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    let design = agent_rect(&s, "design", 10.0, 10.0, 60.0, 60.0);
    drop_svg(
        &mut h,
        &dir,
        "sticker",
        &page(r#"<rect x="30" y="30" width="20" height="20"/>"#),
    );
    let new = app(&h).ui.prepare.report.clone().expect("a card").ids[0];
    let g = run(&s, "group.auto_arrange", json!({ "ids": [new] }))["group_id"]
        .as_u64()
        .unwrap();
    wait_for_workers(&mut h);
    h.run_plan();
    let card = app(&h).ui.prepare.report.clone().expect("a card");
    assert!(card.beside);
    assert_eq!(card.beside_send, vec![g], "the group's id");
    let undo = common::undo_len(&s);
    h.get_by_role_and_label(Role::Button, BESIDE).click();
    wait_for_workers(&mut h);
    assert_eq!(common::undo_len(&s), undo + 1, "not refused");
    let frame = s
        .lock()
        .unwrap()
        .doc()
        .document
        .group_node(ObjectId(g))
        .unwrap()
        .auto_arrange
        .as_ref()
        .unwrap()
        .frame;
    assert!(gap(bounds_of(&s, design), frame) >= 5.0 - 1e-6, "{frame:?}");
}

/// A clean import into a document in another tab keeps the issues of that
/// document's card and adds Place beside to it.
#[test]
fn a_clean_import_keeps_the_issues_of_the_card() {
    let report = |issues: Value| json!({ "shapes": 1, "issues": issues });
    let agent = {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        run(
            &s,
            "object.import_svg",
            json!({ "svg": page(TINY), "name": "frame" }),
        )
    };
    let old = ImportCard::from_result(1, "Imported 'frame'".into(), &agent).unwrap();
    assert!(!old.all().is_empty());
    let clean = json!({ "id": 7, "report": report(json!([])) });
    let new = ImportCard::from_result(1, "Imported 'x'".into(), &clean).unwrap();
    let merged = old.clone().with_beside_of(new);
    assert_eq!(merged.all().len(), old.all().len());
    assert!(merged.ids.contains(&7));
}

/// A design of `n` small squares in one path: more path elements than the
/// window builds in the frame, so its shape is built on the worker.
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

/// A big trace whose shape lands long after the import: the card waits
/// for its box, however many frames that takes, and then offers the
/// button.
#[test]
fn place_beside_waits_for_a_shape_that_lands_late() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    agent_rect(&s, "design", 10.0, 10.0, 60.0, 60.0);
    h.run_plan();
    let go = Arc::new(AtomicBool::new(false));
    let g = go.clone();
    app_mut(&mut h).ui.prepare.cache.set_builder(move |input| {
        while !g.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        flatcraft::ui::prepare::build_shape(input)
    });
    // Dropped as a person would; the shape worker stays busy, so only the
    // import is waited for.
    let path = dir.path().join("dots.svg");
    std::fs::write(&path, big_design(1200)).unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Dropped(vec![path])]);
    common::wait_for_long(&mut h);
    let id = s.lock().unwrap().doc().document.objects[1].id.0;
    // Many frames while the shape is held back: no decision yet.
    for _ in 0..300 {
        h.run_plan();
    }
    let card = app(&h).ui.prepare.report.clone().expect("a card");
    assert!(card.ids.contains(&id));
    assert!(!card.beside, "not decided while the shape is built");
    go.store(true, Ordering::SeqCst);
    for _ in 0..200 {
        h.run_plan();
        if app(&h).ui.prepare.cache.building() == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    h.run_plan();
    h.run_plan();
    let card = app(&h).ui.prepare.report.clone().expect("a card");
    assert!(card.beside, "the late shape still gets the button");
    assert!(h.query_by_role_and_label(Role::Button, BESIDE).is_some());
}

// ---------------------------------------------------------------- the offer of a step per colour

/// 10 mm squares side by side, one per fill, on the page of [`page`].
fn squares(fills: &[&str]) -> String {
    fills
        .iter()
        .enumerate()
        .map(|(k, fill)| {
            let (x, y) = (k % 8 * 12, k / 8 * 12);
            format!(r#"<path d="M{x} {y}h10v10h-10Z" fill="{fill}"/>"#)
        })
        .collect()
}

const FLOWER: [&str; 3] = ["#FFFF00", "#FF0000", "#0000FF"];

const FOURTEEN: [&str; 14] = [
    "#FF0000", "#FF8000", "#FFFF00", "#00A000", "#006400", "#0000FF", "#000080", "#800080",
    "#FF69B4", "#8B4513", "#808080", "#000000", "#FFFFFF", "#00FFFF",
];

/// How many objects and steps the document has.
fn size(s: &SharedSession) -> (usize, usize) {
    let g = s.lock().unwrap();
    let d = &g.doc().document;
    (d.objects.len(), d.job.steps.len())
}

fn offered(h: &AppHarness) -> bool {
    h.query_by_role_and_label(Role::Button, SPLIT_BUTTON)
        .is_some()
}

/// The part of the window the card takes.
fn card_rect(h: &AppHarness) -> egui::Rect {
    app(h).ui.prepare.report_rect.expect("the card shows")
}

/// Every text painted on the card in the last frame.
fn card_texts(h: &AppHarness) -> Vec<String> {
    let card = card_rect(h);
    common::painted(h)
        .into_iter()
        .filter_map(|shape| match shape {
            egui::Shape::Text(t) if card.contains(t.pos) => Some(t.galley.text().to_string()),
            _ => None,
        })
        .collect()
}

/// The names of colours on the card, left to right and top to bottom.
fn names(h: &AppHarness) -> Vec<String> {
    let card = card_rect(h);
    let lead = h
        .query_all_by_label_contains(" colours. ")
        .next()
        .unwrap()
        .rect()
        .bottom();
    let button = h
        .get_by_role_and_label(Role::Button, SPLIT_BUTTON)
        .rect()
        .top();
    let mut rows: Vec<(egui::Rect, String)> = h
        .query_all_by_role(Role::Label)
        .filter(|n| card.contains_rect(n.rect()))
        .filter(|n| n.rect().top() >= lead - 1.0 && n.rect().bottom() <= button + 1.0)
        .filter_map(|n| {
            // The text of a label is its value.
            let node = n.accesskit_node();
            Some((n.rect(), node.value().or_else(|| node.label())?))
        })
        .collect();
    rows.sort_by(|a, b| {
        (a.0.top().round(), a.0.left())
            .partial_cmp(&(b.0.top().round(), b.0.left()))
            .unwrap()
    });
    rows.into_iter().map(|(_, name)| name).collect()
}

#[test]
fn a_design_of_three_colours_offers_a_step_per_colour() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    drop_svg(&mut h, &dir, "flower", &page(&squares(&FLOWER)));
    assert!(h.query_by_label("Import report").is_some());
    assert!(h.query_by_label("Imported 'flower': 3 shapes.").is_some());
    assert!(
        h.query_by_label("This design has 3 colours. Make one step per colour?")
            .is_some()
    );
    assert_eq!(names(&h), ["Yellow", "Red", "Blue"]);
    // The names are words: a code stands on the hover card only.
    let texts = card_texts(&h);
    assert!(texts.contains(&"Blue".to_string()));
    assert!(texts.iter().all(|t| !t.contains('#')), "{texts:?}");
    h.get_by_label("Red").hover();
    h.run_plan();
    h.run_plan();
    assert!(h.query_by_label("Red, #FF0000: 1 shape.").is_some());
    hover_button(&mut h, SPLIT_BUTTON);
    assert!(
        h.query_by_label(&flatcraft::ui::groups::full(SPLIT_BUTTON_CARD))
            .is_some()
    );
    // Asking changes nothing.
    assert_eq!(size(&s), (1, 1));
}

#[test]
fn the_offer_splits_with_one_click() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "flower", &page(&squares(&FLOWER)));
    let undo = common::undo_len(&s);
    h.get_by_role_and_label(Role::Button, SPLIT_BUTTON).click();
    wait_for_workers(&mut h);
    assert_eq!(size(&s), (3, 3));
    assert_eq!(common::undo_len(&s), undo + 1);
    assert!(h.query_by_label("Import report").is_none());
    let toasts: Vec<&str> = app(&h).ui.toasts.iter().map(|t| t.text.as_str()).collect();
    assert_eq!(toasts, ["3 colours, 3 steps. Assemble the team!"]);
}

/// The button works with the keyboard alone, and a second press, like the
/// second click of a double-click, splits nothing more.
#[test]
fn the_offer_splits_once_with_the_keyboard_and_a_double_click() {
    for keyboard in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h) = start(&dir);
        drop_svg(&mut h, &dir, "flower", &page(&squares(&FLOWER)));
        let undo = common::undo_len(&s);
        let at = h
            .get_by_role_and_label(Role::Button, SPLIT_BUTTON)
            .rect()
            .center();
        if keyboard {
            h.get_by_role_and_label(Role::Button, SPLIT_BUTTON).focus();
            h.step();
        }
        for _ in 0..2 {
            if keyboard {
                h.key_press(egui::Key::Space);
                h.step();
            } else {
                common::click_at(&mut h, at);
            }
        }
        wait_for_workers(&mut h);
        assert_eq!(size(&s), (3, 3), "keyboard {keyboard}");
        assert_eq!(common::undo_len(&s), undo + 1, "keyboard {keyboard}");
        let errors = app(&h).ui.toasts.len();
        assert_eq!(errors, 1, "only the notice: {:?}", app(&h).ui.toasts);
    }
}

#[test]
fn dismiss_keeps_one_step() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "flower", &page(&squares(&FLOWER)));
    let undo = common::undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Dismiss").click();
    wait_for_workers(&mut h);
    assert!(app(&h).ui.prepare.report.is_none());
    assert_eq!(size(&s), (1, 1));
    assert_eq!(common::undo_len(&s), undo);
}

#[test]
fn one_colour_offers_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut h) = start(&dir);
    drop_svg(
        &mut h,
        &dir,
        "red",
        &page(&squares(&["#FF0000", "#ED1C24"])),
    );
    assert!(!offered(&h));
    assert!(app(&h).ui.prepare.report.is_none());
}

#[test]
fn fourteen_colours_say_that_some_share() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    drop_svg(&mut h, &dir, "parrot", &page(&squares(&FOURTEEN)));
    assert!(
        h.query_by_label(
            "This design has 14 colours. A project has at most 9 steps, so the closest colours share one. Split it?"
        )
        .is_some()
    );
    let names = names(&h);
    assert_eq!(names.len(), 10, "{names:?}");
    assert!(names[9].starts_with("5 more colours: "), "{names:?}");
    // The other five have their names on the card of "+5".
    let last = app(&h).ui.prepare.report.clone().unwrap().colours.unwrap();
    h.get_by_label(&names[9]).hover();
    h.run_plan();
    h.run_plan();
    assert!(h.query_by_label("5 more colours").is_some());
    assert!(
        h.query_all_by_label_contains(&last.colours[13].0)
            .next()
            .is_some()
    );
    h.get_by_role_and_label(Role::Button, SPLIT_BUTTON).click();
    wait_for_workers(&mut h);
    assert_eq!(size(&s), (9, 9));
}

#[test]
fn mixed_colours_have_no_code() {
    let card = |name: &str, colour, shapes| colour_card(&(name.to_string(), colour, shapes));
    assert_eq!(
        card("Red", Some([255, 0, 0]), 12),
        "Red, #FF0000: 12 shapes."
    );
    assert_eq!(card("Mixed colours", None, 1), "Mixed colours: 1 shape.");
    let offer = |steps, ids: &[u64]| ColourOffer {
        pages: false,
        colours: vec![(String::new(), None, 1); 3],
        steps,
        ids: ids.to_vec(),
    };
    assert_eq!(
        colours_lead(&offer(3, &[1, 2])),
        "These files have 3 colours. Make one step per colour?"
    );
    assert_eq!(
        colours_lead(&offer(2, &[1, 2])),
        "These files have 3 colours. A project has at most 9 steps, so the closest colours share one. Split it?"
    );
}

#[test]
fn the_offer_goes_when_the_design_goes() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "flower", &page(&squares(&FLOWER)));
    let id = s.lock().unwrap().doc().document.objects[0].id.0;
    let change = |h: &mut AppHarness, command: &str, params: Value| {
        run(&s, command, params);
        wait_for_workers(h);
    };
    let undo = |h: &mut AppHarness| {
        run(&s, "edit.undo", json!({}));
        wait_for_workers(h);
    };
    assert!(offered(&h));
    // Split from the Edit list.
    h.get_by_role_and_label(Role::Button, "Edit").click();
    h.run_plan();
    h.get_by_label("Split by colour (Edit)").click();
    wait_for_workers(&mut h);
    assert_eq!(size(&s), (3, 3));
    assert!(!offered(&h), "split");
    assert!(h.query_by_label("Import report").is_none());
    undo(&mut h);
    assert!(offered(&h), "back");
    // Grouped, a group stays in one step.
    let other = import_square(&s);
    change(&mut h, "object.group", json!({ "ids": [id, other] }));
    assert!(!offered(&h), "in a group");
    undo(&mut h);
    assert!(offered(&h));
    // A move changes nothing about its colours.
    change(&mut h, "object.move", json!({ "ids": [id], "dx_mm": 5.0 }));
    assert!(offered(&h));
    change(&mut h, "object.delete", json!({ "ids": [id] }));
    assert!(!offered(&h), "deleted");
    assert!(h.query_by_label("Import report").is_none());
}

/// The file changed and was read again: the colours on the card are not
/// the design's any more.
#[test]
fn the_offer_goes_when_the_file_has_other_colours() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "flower", &page(&squares(&FLOWER)));
    assert!(offered(&h));
    let other = page(&squares(&["#FFFF00", "#FF0000", "#00A000"]));
    std::fs::write(dir.path().join("flower.svg"), other).unwrap();
    let id = s.lock().unwrap().doc().document.objects[0].id.0;
    run(&s, "object.reload", json!({ "ids": [id] }));
    wait_for_workers(&mut h);
    assert!(!offered(&h));
}

#[test]
fn the_offer_waits_with_its_reason() {
    use flatcraft_engine::colours::FOLLOWED;
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    drop_svg(&mut h, &dir, "flower", &page(&squares(&FLOWER)));
    let id = s.lock().unwrap().doc().document.objects[0].id.0;
    run(
        &s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 3.0 }),
    );
    wait_for_workers(&mut h);
    let button = h.get_by_role_and_label(Role::Button, SPLIT_BUTTON);
    assert!(button.accesskit_node().is_disabled());
    hover_button(&mut h, SPLIT_BUTTON);
    assert!(h.query_by_label(FOLLOWED).is_some());
}

#[test]
fn a_paste_offers_it_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let clipboard = common::FakeClipboard::working();
    let svg = page(&squares(&FLOWER));
    clipboard.copy_in_other_app(
        &[(flatcraft::ui::sysclip::WRITE_NAMES.svg, svg.as_bytes())],
        None,
    );
    let mut h = common::harness_with(&dir, s, move |app| app.with_system_clipboard(clipboard));
    to_layout(&mut h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::V);
    wait_for_workers(&mut h);
    assert!(h.query_by_label("Pasted an SVG: 3 shapes.").is_some());
    assert_eq!(names(&h), ["Yellow", "Red", "Blue"]);
}

#[test]
fn an_offer_does_not_hide_issues() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    let body = format!(
        "{}{}",
        squares(&["#FFFF00", "#0000FF"]),
        r##"<rect x="20" y="40" width="1" height="1" fill="#FF0000"/>"##
    );
    drop_svg(&mut h, &dir, "frame", &page(&body));
    let both = |h: &AppHarness| offered(h) && h.query_by_label(TINY_TEXT).is_some();
    assert!(both(&h));
    assert!(
        h.query_by_label("Imported 'frame': 3 shapes. A few things to know before you cut.")
            .is_some()
    );
    // Both come back when the design does.
    let id = s.lock().unwrap().doc().document.objects[0].id.0;
    run(&s, "object.delete", json!({ "ids": [id] }));
    wait_for_workers(&mut h);
    assert!(h.query_by_label("Import report").is_none());
    run(&s, "edit.undo", json!({}));
    wait_for_workers(&mut h);
    assert!(both(&h));
}

/// Place beside and the offer on one card: each button has its own line
/// above it, and the last import's offer replaces the one before.
#[test]
fn the_offer_stands_above_place_beside() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    // In the way, but no issue, see
    // `a_clean_import_on_a_frame_gets_a_card_with_place_beside`.
    let ids: Vec<u64> = (0..3)
        .map(|i| agent_rect(&s, "m", 150.0 + 30.0 * f64::from(i), 150.0, 20.0, 10.0))
        .collect();
    run(
        &s,
        "group.auto_arrange",
        json!({ "ids": ids, "frame": { "x": 20.0, "y": 20.0, "w": 60.0, "h": 40.0 } }),
    );
    let at = |x: u32, fills: &[&str]| {
        page(&format!(
            r#"<g transform="translate({x} 25)">{}</g>"#,
            squares(fills)
        ))
    };
    drop_svg(&mut h, &dir, "flower", &at(0, &FLOWER));
    drop_svg(&mut h, &dir, "leaf", &at(45, &["#00A000", "#8B4513"]));
    assert_eq!(names(&h).len(), 2);
    let lead = h.get_by_label(BESIDE_LEAD_ONE).rect();
    let beside = h.get_by_role_and_label(Role::Button, BESIDE).rect();
    let split = h.get_by_role_and_label(Role::Button, SPLIT_BUTTON).rect();
    assert!(split.bottom() <= lead.top() && lead.bottom() <= beside.top());
}

/// An import into another tab: its card waits there, with the offer of
/// the newer import.
#[test]
fn a_later_import_replaces_the_offer() {
    let result = |id: u64, name: &str, issues: Value| {
        json!({
            "id": id,
            "report": { "shapes": 2, "issues": issues },
            "colours": [
                { "name": name, "colour": "#FF0000", "shapes": 1 },
                { "name": "Mixed colours", "colour": null, "shapes": 1 },
            ],
            "colour_steps": 2,
        })
    };
    let card = |r: &Value| ImportCard::from_result(1, String::new(), r).unwrap();
    let old = card(&result(1, "Red", json!([])));
    assert!(old.shows() && !old.is_empty());
    let new = card(&result(2, "Dark red", json!([])));
    let offer = old.with_beside_of(new).colours.unwrap();
    assert_eq!(offer.ids, [2]);
    assert_eq!(offer.colours[0].0, "Dark red");
    assert_eq!(offer.colours[1].1, None);
}

/// A file read again after the split, which left the card of the import
/// hidden: its own report shows.
#[test]
fn a_reload_or_relink_after_the_split_has_its_report() {
    for relink in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h) = start(&dir);
        let clean = r#"<rect x="60" y="60" width="30" height="30"/>"#;
        drop_svg(&mut h, &dir, "frame", &page(clean));
        let other = s.lock().unwrap().doc().document.objects[0].id.0;
        drop_svg(&mut h, &dir, "flower", &page(&squares(&FLOWER)));
        h.get_by_role_and_label(Role::Button, SPLIT_BUTTON).click();
        wait_for_workers(&mut h);
        let name = if relink { "new" } else { "frame" };
        let path = dir.path().join(format!("{name}.svg"));
        std::fs::write(&path, page(&format!("{clean}{TINY}"))).unwrap();
        let (command, params) = if relink {
            ("object.relink", json!({ "id": other, "path": path }))
        } else {
            ("object.reload", json!({ "ids": [other] }))
        };
        let doc_id = s.lock().unwrap().doc().id();
        let ctx = h.ctx.clone();
        app_mut(&mut h).apply(&ctx, vec![Action::run(doc_id, command, params)]);
        wait_for_workers(&mut h);
        assert!(h.query_by_label("Reload report").is_some(), "{command}");
        assert!(h.query_by_label(TINY_TEXT).is_some(), "{command}");
    }
}

/// A file read again with nothing to report leaves the hidden offer be: an
/// Undo of both brings it back.
#[test]
fn a_clean_reload_keeps_the_offer_for_an_undo() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    let rect = |w: u32| page(&format!(r#"<rect x="60" y="60" width="{w}" height="30"/>"#));
    drop_svg(&mut h, &dir, "frame", &rect(30));
    let other = s.lock().unwrap().doc().document.objects[0].id.0;
    drop_svg(&mut h, &dir, "flower", &page(&squares(&FLOWER)));
    h.get_by_role_and_label(Role::Button, SPLIT_BUTTON).click();
    wait_for_workers(&mut h);
    std::fs::write(dir.path().join("frame.svg"), rect(35)).unwrap();
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    let reload = Action::run(doc_id, "object.reload", json!({ "ids": [other] }));
    app_mut(&mut h).apply(&ctx, vec![reload]);
    wait_for_workers(&mut h);
    assert!(h.query_by_label("Reload report").is_none());
    for _ in 0..2 {
        run(&s, "edit.undo", json!({}));
    }
    wait_for_workers(&mut h);
    assert!(offered(&h));
}

/// The question follows the steps the project has room for.
#[test]
fn the_question_follows_the_free_steps() {
    const SHARE: &str = "This design has 3 colours. A project has at most 9 steps, so the closest colours share one. Split it?";
    const EACH: &str = "This design has 3 colours. Make one step per colour?";
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "flower", &page(&squares(&FLOWER)));
    let add = |h: &mut AppHarness, n: usize| {
        for _ in 0..n {
            run(&s, "steps.add", json!({}));
        }
        wait_for_workers(h);
    };
    add(&mut h, 6);
    assert!(h.query_by_label(EACH).is_some(), "7 steps");
    add(&mut h, 1);
    assert!(h.query_by_label(SHARE).is_some(), "8 steps");
    add(&mut h, 1);
    assert!(!offered(&h), "9 steps: no room for two colours");
    assert!(h.query_by_label("Import report").is_none());
    run(&s, "edit.undo", json!({}));
    wait_for_workers(&mut h);
    assert!(h.query_by_label(SHARE).is_some(), "8 steps again");
    h.get_by_role_and_label(Role::Button, SPLIT_BUTTON).click();
    wait_for_workers(&mut h);
    assert_eq!(size(&s), (2, 9));
}

/// While the shape of a big design is still read, nobody knows its
/// colours: the button waits.
#[test]
fn the_offer_waits_for_a_shape_that_lands_late() {
    use flatcraft::ui::inside::EDIT_READING;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    let big = |fills: &[&str]| {
        let body: String = (0..1500)
            .map(|i| {
                let (x, y) = (i % 50 * 2, i / 50 * 2);
                let fill = fills[i % fills.len()];
                format!(r#"<path d="M{x} {y}h1v1h-1Z" fill="{fill}"/>"#)
            })
            .collect();
        page(&body)
    };
    drop_svg(&mut h, &dir, "big", &big(&FLOWER));
    let blocked = |h: &AppHarness| {
        app(h)
            .ui
            .prepare
            .report
            .as_ref()
            .unwrap()
            .split_blocked
            .clone()
    };
    assert!(offered(&h));
    assert_eq!(blocked(&h), None);
    let go = Arc::new(AtomicBool::new(false));
    let g = go.clone();
    app_mut(&mut h).ui.prepare.cache.set_builder(move |input| {
        let end = std::time::Instant::now() + common::WORKER_TIMEOUT;
        while !g.load(Ordering::SeqCst) && std::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        flatcraft::ui::prepare::build_shape(input)
    });
    std::fs::write(
        dir.path().join("big.svg"),
        big(&["#FFFF00", "#FF0000", "#00A000"]),
    )
    .unwrap();
    let id = s.lock().unwrap().doc().document.objects[0].id.0;
    run(&s, "object.reload", json!({ "ids": [id] }));
    for _ in 0..3 {
        h.step();
    }
    assert_eq!(blocked(&h).as_deref(), Some(EDIT_READING));
    go.store(true, Ordering::SeqCst);
    wait_for_workers(&mut h);
    assert!(!offered(&h), "other colours now");
}

/// The newer import's offer comes with its own title and count of shapes.
#[test]
fn a_kept_card_takes_the_title_with_the_offer() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = start(&dir);
    let import = |name: &str, body: &str| {
        let svg = page(body);
        let r = run(&s, "object.import_svg", json!({ "svg": svg, "name": name }));
        ImportCard::from_result(
            s.lock().unwrap().doc().id(),
            format!("Imported '{name}'"),
            &r,
        )
        .unwrap()
    };
    let old = import("frame", TINY);
    let new = import(
        "flower",
        &format!(r#"<g transform="translate(0 40)">{}</g>"#, squares(&FLOWER)),
    );
    app_mut(&mut h).ui.prepare.report = Some(old.with_beside_of(new));
    wait_for_workers(&mut h);
    assert!(h.query_by_label(TINY_TEXT).is_some());
    assert!(
        h.query_by_label("Imported 'flower': 3 shapes. A few things to know before you cut.")
            .is_some()
    );
}

/// "+5" is a sign for the eye; a screen reader gets the words.
#[test]
fn the_other_colours_have_a_name_for_a_screen_reader() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut h) = start(&dir);
    drop_svg(&mut h, &dir, "parrot", &page(&squares(&FOURTEEN)));
    let colours = app(&h).ui.prepare.report.clone().unwrap().colours.unwrap();
    let others: Vec<&str> = colours.colours[9..].iter().map(|c| c.0.as_str()).collect();
    let name = format!("5 more colours: {}", others.join(", "));
    assert!(h.query_by_label(&name).is_some());
    assert!(card_texts(&h).contains(&"+5".to_string()));
}
