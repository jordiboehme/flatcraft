//! The import report card in Prepare and the "why nothing cuts" card in
//! Cut: the engine's issues, and buttons that run the fixes' commands.

mod common;
use common::RunPlan;

use common::{
    AppHarness, app, app_mut, harness, import_square, session, to_layout, wait_for_workers,
};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::report::{BESIDE, BESIDE_CARD, ImportCard};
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
        h.query_by_label(
            "Import an SVG, a PDF or an image (Import in the ribbon, or drop a file on the window), or make test patterns."
        )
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
    let c = run(&s, "document.check", json!({}));
    assert_eq!(c["issues"], json!([]), "{c}");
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
    assert!(h.query_by_label(BESIDE_CARD).is_some(), "its hover card");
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
    assert!(h.query_by_label(BESIDE_CARD).is_some());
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
