//! The inspector on the right of Prepare: the job line, the Job panel's
//! sections with their summaries, the change dot and reset, the open
//! sections remembered in the preferences, and the Escape order.

use crate::common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui::{Key, Shape};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::inspector::{self, InspectorView, blocks, job, object};
use flatcraft::ui::prepare;
use flatcraft_engine::prefs::{PanelUser, Preferences};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

fn snap(h: &mut AppHarness) -> prepare::Snapshot {
    let ctx = h.ctx.clone();
    prepare::snapshot(app_mut(h), &ctx)
}

fn view(h: &AppHarness) -> InspectorView {
    app(h).ui.prepare.inspector
}

fn has(h: &AppHarness, label: &str) -> bool {
    h.query_by_label(label).is_some()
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

/// A Prepare window `w` points wide with the right panel open and nothing
/// selected; `setup` runs on the session first.
fn window(
    dir: &tempfile::TempDir,
    w: f32,
    setup: impl FnOnce(&SharedSession),
) -> (SharedSession, AppHarness) {
    window_sized(dir, w, setup, |a| a)
}

/// [`window`] at 1400 pt with a hook to adjust the app first.
fn window_with(
    dir: &tempfile::TempDir,
    setup: impl FnOnce(&SharedSession),
    app: impl FnOnce(flatcraft::ui::FlatCraftApp) -> flatcraft::ui::FlatCraftApp,
) -> (SharedSession, AppHarness) {
    window_sized(dir, 1400.0, setup, app)
}

fn window_sized(
    dir: &tempfile::TempDir,
    w: f32,
    setup: impl FnOnce(&SharedSession),
    app: impl FnOnce(flatcraft::ui::FlatCraftApp) -> flatcraft::ui::FlatCraftApp,
) -> (SharedSession, AppHarness) {
    let s = session(dir);
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    import_square(&s);
    run(&s, "object.select", json!({ "ids": [] }));
    setup(&s);
    let mut h = harness_sized(dir, s.clone(), [w, 900.0], 8, app);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    (s, h)
}

fn job_line(h: &AppHarness) -> egui_kittest::Node<'_> {
    h.get_by_label_contains("Job: ")
}

#[test]
fn job_line_shows_plotter_material_mat_strategy() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |s| {
        run(
            s,
            "job.set_material",
            json!({ "id": "adhesive-vinyl-permanent" }),
        );
    });
    let sn = snap(&mut h);
    // The machine by its own name, as the Machine row says.
    let (plotter, material, mat) = (
        flatcraft::ui::cut_bar::machine_name(&sn),
        sn.material.as_ref().unwrap().name.clone(),
        sn.mat.as_ref().unwrap().name.clone(),
    );
    let name = format!("Job: {plotter} · {material} · {mat} · Quality");
    assert_eq!(
        job_line(&h).accesskit_node().label().as_deref(),
        Some(&*name)
    );
    assert_eq!(job_line(&h).accesskit_node().role(), Role::Button);
    // It follows the document in the same frame.
    run(&s, "job.set_strategy", json!({ "strategy": "fast" }));
    h.step();
    h.get_by_label_contains("· Fast");
    // It is one line, cut short with its card holding all of it.
    assert!((job_line(&h).rect().height() - blocks::JOB_LINE_H).abs() < 0.5);
    let sn = snap(&mut h);
    let dot = flatcraft::ui::rails::job_dot(&sn, None);
    let card = blocks::job_line_card(&job::summary(&sn, dot, false));
    assert!(card.contains(&plotter) && card.contains(&material) && card.contains(&mat));
    assert!(!card.contains('\u{2014}'));
}

#[test]
fn job_line_click_shows_job_panel_with_a_selection_and_selection_change_returns() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    // Nothing selected: the Job panel, no cut options. A click on the job
    // line changes nothing then: the Job panel is already there.
    assert!(has(&h, "Machine") && !has(&h, "Line mode"));
    job_line(&h).click();
    h.run_plan();
    assert_eq!(view(&h), InspectorView::Selection);
    let first = selection_all(&s)[0];
    let second = import_square(&s);
    run(&s, "object.select", json!({ "ids": [first] }));
    h.run_plan();
    // A selection: the object inspector, the job is behind the job line.
    assert!(has(&h, "Line mode") && !has(&h, "Machine"));
    assert_eq!(view(&h), InspectorView::Selection);
    job_line(&h).click();
    h.run_plan();
    assert_eq!(view(&h), InspectorView::Job);
    assert!(!has(&h, "Line mode"), "only the Job panel");
    assert!(has(&h, "Machine") && has(&h, "Speed"));
    assert_eq!(selection(&s), vec![first], "the selection stays");
    // A second click goes back.
    job_line(&h).click();
    h.run_plan();
    assert_eq!(view(&h), InspectorView::Selection);
    assert!(has(&h, "Line mode"));
    // Another selection goes back too, in the same frame.
    job_line(&h).click();
    h.run_plan();
    assert_eq!(view(&h), InspectorView::Job);
    run(&s, "object.select", json!({ "ids": [second] }));
    h.step();
    assert_eq!(view(&h), InspectorView::Selection);
    assert!(has(&h, "Line mode"));
    // So does another document.
    job_line(&h).click();
    h.run_plan();
    run(&s, "document.new", json!({}));
    h.step();
    assert_eq!(view(&h), InspectorView::Selection);
    // It is UI state only: no undo step, nothing in the document.
    assert_eq!(undo_len(&s), 0);
}

fn selection_all(s: &SharedSession) -> Vec<u64> {
    let state = run(s, "document.state", json!({}));
    state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o["id"].as_u64().unwrap())
        .collect()
}

/// The change dots painted last frame, in the change colour.
fn change_dots(h: &AppHarness) -> usize {
    let colour = app(h).tokens.changed;
    painted(h)
        .iter()
        .filter(|s| matches!(s, Shape::Circle(c) if c.fill == colour))
        .count()
}

#[test]
fn changed_force_shows_dot_and_reset_is_one_undo_step() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    assert_eq!(change_dots(&h), 0);
    assert!(!has(&h, "Force (modified)"));
    assert!(!has(&h, "Reset force"));
    let material = s
        .lock()
        .unwrap()
        .doc()
        .document
        .job
        .primary()
        .material_id
        .clone();
    let base = snap(&mut h).material.unwrap().force;
    let other = if base == 10 { 12 } else { 10 };
    run(&s, "job.set_overrides", json!({ "force": other }));
    h.run_plan();
    h.get_by_label("Force (modified)");
    assert_eq!(change_dots(&h), 1);
    // The cards name the source and its value.
    let reset = h.get_by_role_and_label(Role::Button, "Reset force");
    reset.hover();
    h.run_plan();
    let text = format!("Puts back {base} from the material");
    assert!(
        h.query_by_label_contains(&text).is_some(),
        "the reset card says {text}"
    );
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Reset force").click();
    h.run_plan();
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    let job = s.lock().unwrap().doc().document.job.clone();
    assert_eq!(job.primary().force, None, "the material value again");
    assert_eq!(job.primary().material_id, material);
    assert!(!has(&h, "Force (modified)"));
    assert!(!has(&h, "Reset force"));
    assert_eq!(change_dots(&h), 0);
    // An override equal to the material value is no change.
    run(&s, "job.set_overrides", json!({ "force": base }));
    h.run_plan();
    assert_eq!(change_dots(&h), 0);
    assert!(!has(&h, "Force (modified)"));
}

#[test]
fn sections_remember_open_state() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |s| {
        // An id this version does not know is ignored.
        s.lock()
            .unwrap()
            .prefs
            .panel_sections
            .insert("nope.gone".into(), true);
    });
    let undo = undo_len(&s);
    // Folded by default: Weeding, Material tips and Advanced.
    assert!(!has(&h, "Weed box"));
    assert!(!has(&h, "Overcut"));
    assert!(has(&h, "Speed"));
    h.get_by_label("Weeding").click();
    h.run_plan();
    assert!(has(&h, "Weed box"));
    h.get_by_label("Cut values").click();
    h.run_plan();
    assert!(!has(&h, "Speed"));
    let stored = Preferences::load(dir.path()).panel_sections;
    assert_eq!(stored.get(job::WEEDING), Some(&true));
    assert_eq!(stored.get(job::VALUES), Some(&false));
    assert_eq!(stored.get("nope.gone"), Some(&true), "kept, not used");
    // Another window stored a section meanwhile: a fold here keeps it.
    s.lock()
        .unwrap()
        .update_prefs(|p| {
            p.panel_sections.insert(job::ORDER.into(), false);
        })
        .unwrap();
    h.get_by_label("Weeding").click();
    h.run_plan();
    h.get_by_label("Weeding").click();
    h.run_plan();
    let stored = Preferences::load(dir.path()).panel_sections;
    assert_eq!(stored.get(job::ORDER), Some(&false), "the other window's");
    assert_eq!(stored.get(job::WEEDING), Some(&true));
    assert_eq!(
        s.lock().unwrap().prefs.panel_sections.get(job::WEEDING),
        Some(&true)
    );
    // No undo step: it is no change to the document.
    assert_eq!(undo_len(&s), undo);
    // A new window opens them as they were left.
    drop(h);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    to_layout(&mut h);
    assert!(has(&h, "Weed box"));
    assert!(!has(&h, "Speed"));
    // The headers say whether they are open.
    assert_eq!(
        h.get_by_label("Weeding")
            .accesskit_node()
            .data()
            .is_expanded(),
        Some(true)
    );
    assert_eq!(
        h.get_by_label("Cut values")
            .accesskit_node()
            .data()
            .is_expanded(),
        Some(false)
    );
}

/// The painted text that equals `text`, if any.
fn painted_text(h: &AppHarness, text: &str) -> bool {
    painted(h).iter().any(|s| match s {
        Shape::Text(t) => t.galley.text() == text,
        _ => false,
    })
}

#[test]
fn section_summary_is_one_line_and_height_is_stable() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    let rects = |h: &AppHarness| -> Vec<egui::Rect> {
        ["Weeding", flatcraft::ui::settings::TIPS_HEADING, "Advanced"]
            .map(|l| h.get_by_label(l).rect())
            .to_vec()
    };
    let before = rects(&h);
    for r in &before {
        assert!((r.height() - blocks::HEADER_H).abs() < 0.5, "{r:?}");
    }
    assert!(painted_text(&h, "off"));
    // A change of a folded section's value changes only its summary.
    run(
        &s,
        "job.set_weeding",
        json!({ "box": true, "lines": "both" }),
    );
    h.run_plan();
    assert!(painted_text(&h, "box · lines both"));
    assert_eq!(rects(&h), before);
    // A summary longer than the room is cut short on its one line.
    run(&s, "job.set_weeding", json!({ "per_object": true }));
    let narrow = 900.0;
    h.set_size(egui::vec2(narrow, 900.0));
    h.run_plan();
    let r = h.get_by_label("Weeding").rect();
    assert!((r.height() - blocks::HEADER_H).abs() < 0.5, "{r:?}");
    let summary = job::weeding_summary(&snap(&mut h), false);
    assert_eq!(summary, "box per object · lines both");
    assert!(!summary.contains('\n'));
}

/// Opens the right panel if it is folded to its rail (at 900 pt it
/// starts folded).
fn open_right_panel(h: &mut AppHarness) {
    if let Some(rail) = h.query_by_label_contains("Open the Object and Job panel") {
        rail.click();
        h.run_plan();
    }
}

/// Scrolls the inspector down with the mouse wheel over `at`.
fn wheel_down(h: &mut AppHarness, at: egui::Pos2) {
    h.hover_at(at);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -120.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Trackpad,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_plan();
}

/// Every setting is in its section, at most one fold away, and can be
/// scrolled into view inside the window. egui only names the widgets it
/// lays out in view, so the person's way is followed: scroll, open the
/// section, scroll on.
fn reachable(h: &mut AppHarness, settings: &[(&str, &str)]) {
    let window = h.ctx.content_rect();
    for &(section, label) in settings {
        let title = job::SECTIONS
            .iter()
            .chain(&object::SECTIONS)
            .find(|(id, _)| *id == section)
            .unwrap()
            .1;
        let mut tries = 0;
        while h.query_by_label(label).is_none() {
            tries += 1;
            assert!(tries < 30, "{label} is not reachable");
            let header = h.get_by_label(title);
            let expanded = header.accesskit_node().data().is_expanded();
            // Over the inspector, away from the header and its card.
            let at = egui::pos2(job_line(h).rect().center().x, window.height() * 0.55);
            if expanded == Some(false) {
                header.scroll_to_me();
                h.run_plan();
                h.get_by_label(title).click();
                h.run_plan();
            } else {
                wheel_down(h, at);
            }
        }
        h.get_by_label(label).scroll_to_me();
        h.run_plan();
        let r = h.get_by_label(label).rect();
        assert!(window.contains_rect(r), "{label} at {r:?} in {window:?}");
        // The inspector's column, not under the canvas.
        assert!(r.left() > window.width() * 0.5, "{label} at {r:?}");
        assert_card(h, label);
    }
}

/// Hovering the widget named `label` shows its card, titled `label`.
fn assert_card(h: &mut AppHarness, label: &str) {
    let before = h.query_all_by_label(label).count();
    h.get_by_label(label).hover();
    h.run_plan();
    assert!(
        h.query_all_by_label(label).count() > before,
        "{label} shows no card"
    );
    // Away again, so the card covers nothing the next step clicks.
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
}

#[test]
fn every_job_setting_is_reachable() {
    for w in [900.0, 1920.0] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h) = window(&dir, w, |s| {
            s.lock().unwrap().prefs.panel_settings = PanelUser::None;
        });
        open_right_panel(&mut h);
        // Every section header has its card too.
        for (_, title) in job::SECTIONS {
            h.get_by_label(title).scroll_to_me();
            h.run_plan();
            assert_card(&mut h, title);
        }
        reachable(&mut h, &job::SETTINGS);
        // With a selection the job is one click on the job line away.
        let id = selection_all(&s)[0];
        run(&s, "object.select", json!({ "ids": [id] }));
        h.run_plan();
        assert!(!has(&h, "Machine"));
        job_line(&h).click();
        h.run_plan();
        reachable(&mut h, &job::SETTINGS);
    }
}

#[test]
fn every_job_row_and_section_has_a_plain_card() {
    for text in [
        flatcraft::ui::cut_bar::MACHINE_CARD,
        job::MAT_CARD,
        job::STRATEGY_CARD,
        inspector::SUBTITLES[0],
        inspector::SUBTITLES[1],
        job::COMPARE_CARD,
    ] {
        assert!(!text.is_empty());
        assert!(!text.contains('\u{2014}'), "{text}");
        assert!(text.ends_with('.'), "{text}");
    }
}

#[test]
fn escape_order_card_then_job_view_then_canvas() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    let id = selection_all(&s)[0];
    run(&s, "object.select", json!({ "ids": [id] }));
    h.run_plan();
    // A tool card (the tool card), the Job view and the Lasso tool.
    let sn = snap(&mut h);
    flatcraft::ui::arrange::open(
        &mut app_mut(&mut h).ui.prepare,
        &sn,
        flatcraft::ui::arrange::PanelKind::MoveCopy,
    );
    h.run_plan();
    job_line(&h).click();
    h.run_plan();
    app_mut(&mut h).ui.prepare.select_tool = prepare::SelectTool::Lasso;
    h.run_plan();
    assert!(app(&h).ui.prepare.panel.is_some());
    assert_eq!(view(&h), InspectorView::Job);
    // 1: the card cancels; nothing else changes.
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.panel.is_none());
    assert_eq!(view(&h), InspectorView::Job);
    assert_eq!(app(&h).ui.prepare.select_tool, prepare::SelectTool::Lasso);
    assert_eq!(selection(&s), vec![id]);
    // 2: the Job view goes back to the selection.
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(view(&h), InspectorView::Selection);
    assert_eq!(app(&h).ui.prepare.select_tool, prepare::SelectTool::Lasso);
    assert_eq!(selection(&s), vec![id]);
    // 3: then the canvas has it as before: the Lasso tool goes back to
    // Select, and the next one clears the selection.
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.select_tool, prepare::SelectTool::Select);
    assert_eq!(selection(&s), vec![id]);
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(selection(&s).is_empty());
    // With nothing selected the Job panel is the inspector anyway: Escape
    // is not taken by a Job view.
    job_line(&h).click();
    h.run_plan();
    let sn = snap(&mut h);
    assert!(!inspector::job_over_selection(&app(&h).ui.prepare, &sn));
}

#[test]
fn escape_cancels_a_lasso_in_progress_before_the_card_and_the_job_view() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    let id = selection_all(&s)[0];
    run(&s, "object.select", json!({ "ids": [id] }));
    h.run_plan();
    let sn = snap(&mut h);
    flatcraft::ui::arrange::open(
        &mut app_mut(&mut h).ui.prepare,
        &sn,
        flatcraft::ui::arrange::PanelKind::MoveCopy,
    );
    h.run_plan();
    job_line(&h).click();
    h.run_plan();
    app_mut(&mut h).ui.prepare.select_tool = prepare::SelectTool::Lasso;
    h.run_plan();
    // A lasso drawn on the empty mat, still held.
    let c = app(&h).ui.prepare.canvas_rect.center() + egui::vec2(60.0, 60.0);
    let path = [
        c,
        c + egui::vec2(30.0, 0.0),
        c + egui::vec2(30.0, 30.0),
        c + egui::vec2(0.0, 30.0),
    ];
    h.hover_at(path[0]);
    h.run_plan();
    h.drag_at(path[0]);
    h.run_plan();
    for p in &path[1..] {
        h.hover_at(*p);
        h.run_plan();
    }
    assert!(matches!(
        app(&h).ui.prepare.drag,
        Some(prepare::Drag::Frame { .. })
    ));
    // 1: the lasso in progress goes (and the Lasso tool with it); the
    // card and the Job view stay. A held gesture comes first, so the
    // card never closes under a running drag.
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.drag.is_none());
    assert_eq!(app(&h).ui.prepare.select_tool, prepare::SelectTool::Select);
    assert!(app(&h).ui.prepare.panel.is_some());
    assert_eq!(view(&h), InspectorView::Job);
    h.drop_at(path[3]);
    h.run_plan();
    assert_eq!(selection(&s), vec![id]);
    // 2: the card.
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(app(&h).ui.prepare.panel.is_none());
    assert_eq!(view(&h), InspectorView::Job);
    // 3: the Job view.
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(view(&h), InspectorView::Selection);
    assert_eq!(selection(&s), vec![id]);
    // 4: the canvas clears the selection.
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(selection(&s).is_empty());
}

/// The texts painted inside the job line, last frame.
fn job_line_texts(h: &AppHarness) -> Vec<String> {
    let r = job_line(h).rect();
    painted(h)
        .iter()
        .filter_map(|s| match s {
            Shape::Text(t) if r.contains(t.pos + egui::vec2(1.0, 1.0)) => {
                Some(t.galley.text().to_string())
            }
            _ => None,
        })
        .collect()
}

#[test]
fn job_line_always_paints_the_mat_and_the_strategy() {
    let dir = tempfile::tempdir().unwrap();
    // The longest material names, on a USB plotter and on File Output.
    for plotter in ["silhouette-cameo-2", "file-output-gpgl-cameo2"] {
        let (s, mut h) = window(&dir, 1400.0, |s| {
            run(s, "job.set_plotter", json!({ "id": plotter }));
            run(s, "job.set_material", json!({ "id": "cardstock-heavy" }));
        });
        // The panel has its default width.
        assert!(job_line(&h).rect().width() < 320.0);
        let texts = job_line_texts(&h);
        let sn = snap(&mut h);
        let mat = sn.mat.as_ref().unwrap().name.clone();
        assert!(texts.contains(&mat), "{texts:?}");
        assert!(texts.contains(&"Quality".to_string()), "{texts:?}");
        // A USB plotter (no machine of yours) shows its model, File
        // Output the start of its name, File.
        let short = if plotter == "silhouette-cameo-2" {
            "Cameo 2"
        } else {
            job::FILE_SHORT
        };
        assert!(texts.contains(&short.to_string()), "{texts:?}");
        // A long material shows its short name, never cut off in the
        // middle.
        assert!(texts.contains(&"Cardstock".to_string()), "{texts:?}");
        // A change of either shows at once.
        run(
            &s,
            "job.set_strategy",
            json!({ "strategy": "outlines_last" }),
        );
        let other = sn
            .plotter
            .as_ref()
            .unwrap()
            .media
            .iter()
            .find(|m| m.name != mat)
            .unwrap()
            .clone();
        run(&s, "job.set_media", json!({ "id": other.id }));
        h.run_plan();
        let texts = job_line_texts(&h);
        assert!(texts.contains(&"Outlines last".to_string()), "{texts:?}");
        assert!(texts.contains(&other.name), "{texts:?}");
        // The full text stays in the name (and the card).
        let name = job_line(&h).accesskit_node().label().unwrap_or_default();
        assert!(name.contains("Cardstock (heavy)"), "{name}");
        let full = flatcraft::ui::cut_bar::machine_name(&sn);
        assert!(name.contains(full.as_str()), "{name}");
    }
}

#[test]
fn the_inspector_keeps_its_width() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir, 1400.0, |s| {
        run(s, "job.set_material", json!({ "id": "cardstock-heavy" }));
    });
    let first = job_line(&h).rect();
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(job_line(&h).rect(), first, "no growth frame by frame");
    // Narrower and wider windows: the line fits its panel each time.
    for w in [1100.0, 1920.0, 1400.0] {
        h.set_size(egui::vec2(w, 900.0));
        h.run_plan();
        let r = job_line(&h).rect();
        for _ in 0..5 {
            h.step();
        }
        assert_eq!(job_line(&h).rect(), r, "stable at {w}");
        assert!(r.right() <= w, "inside the window at {w}");
    }
}

#[test]
fn escape_in_a_job_panel_field_only_leaves_the_field() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    let id = selection_all(&s)[0];
    run(&s, "object.select", json!({ "ids": [id] }));
    h.run_plan();
    job_line(&h).click();
    h.run_plan();
    h.get_by_label("Force").click();
    h.run_plan();
    assert!(h.get_by_label("Force").is_focused());
    // 1: the field lets go; the Job view and the selection stay.
    h.key_press(Key::Escape);
    h.run_plan();
    assert!(!h.get_by_label("Force").is_focused());
    assert_eq!(view(&h), InspectorView::Job);
    assert_eq!(selection(&s), vec![id]);
    // 2: the Job view goes back.
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(view(&h), InspectorView::Selection);
    assert_eq!(selection(&s), vec![id]);
}

// ---------------------------------------------------------------- object inspector

/// The nodes named `label` in the inspector's column (right of the
/// canvas, below the ribbon): the ribbon and the Objects panel have some
/// of the same names.
fn in_inspector<'a>(h: &'a AppHarness, label: &'a str) -> Vec<egui_kittest::Node<'a>> {
    let left = app(h).ui.prepare.canvas_rect.right();
    let top = job_line(h).rect().top();
    h.query_all_by_label(label)
        .filter(|n| n.rect().left() >= left && n.rect().top() >= top)
        .collect()
}

fn the(h: &AppHarness, label: &str) -> egui::Rect {
    let found = in_inspector(h, label);
    assert_eq!(found.len(), 1, "{label} in the inspector");
    found[0].rect()
}

/// The shown value of the combo (or field) named `label`.
fn value(h: &AppHarness, label: &str) -> String {
    let found = in_inspector(h, label);
    assert_eq!(found.len(), 1, "{label} in the inspector");
    found[0].accesskit_node().value().unwrap_or_default()
}

fn rename(s: &SharedSession, id: u64, name: &str) {
    run(s, "object.rename", json!({ "id": id, "name": name }));
}

/// Two squares, "alpha" at 20,20 and "beta" at 100,20, nothing selected.
fn two_squares(s: &SharedSession) -> (u64, u64) {
    let a = selection_all(s)[0];
    let b = import_square(s);
    run(s, "object.move", json!({ "ids": [b], "x_mm": 100.0 }));
    rename(s, a, "alpha");
    rename(s, b, "beta");
    run(s, "object.select", json!({ "ids": [] }));
    (a, b)
}

#[test]
fn inspector_follows_selection_in_the_same_frame() {
    let dir = tempfile::tempdir().unwrap();
    let ids = std::cell::Cell::new((0, 0));
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let (a, b) = two_squares(s);
        run(
            s,
            "object.set_keep",
            json!({ "ids": [b], "keep": "stencil" }),
        );
        ids.set((a, b));
    });
    let (a, b) = ids.get();
    let line = job_line(&h).rect();
    let job_heading = the(&h, "Job");
    run(&s, "object.select", json!({ "ids": [a] }));
    h.step();
    assert_eq!(the(&h, "alpha"), job_heading, "the heading stays put");
    assert_eq!(value(&h, "Keep"), "Pieces");
    // Another selection: the heading and the values follow in one frame.
    run(&s, "object.select", json!({ "ids": [b] }));
    h.step();
    assert!(in_inspector(&h, "alpha").is_empty());
    the(&h, "beta");
    assert_eq!(value(&h, "Keep"), "Stencil");
    // Back to nothing: the Job panel, in the same place.
    run(&s, "object.select", json!({ "ids": [] }));
    h.step();
    assert_eq!(the(&h, "Job"), job_heading);
    assert!(in_inspector(&h, "Keep").is_empty());
    assert_eq!(job_line(&h).rect(), line, "the job line never moves");
    // A group: named as one; a member of an entered group: its name and
    // its group.
    let g = run(&s, "object.group", json!({ "ids": [a, b] }))["group_id"]
        .as_u64()
        .unwrap();
    rename(&s, g, "Badge");
    run(&s, "object.select", json!({ "ids": [a, b] }));
    h.step();
    the(&h, "Group 'Badge'");
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.prepare.entered = Some((doc, g));
    run(&s, "object.select", json!({ "ids": [b] }));
    h.step();
    the(&h, "beta");
    // The group is on the heading's second line.
    let (_, sub) = object::heading(&snap(&mut h));
    assert_eq!(sub, "in group Badge");
    assert!(painted_text(&h, "in group Badge"));
    assert_eq!(value(&h, "Keep"), "Stencil");
}

#[test]
fn mixed_selection_shows_mixed() {
    let dir = tempfile::tempdir().unwrap();
    let ids = std::cell::Cell::new((0, 0));
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let (a, b) = two_squares(s);
        run(
            s,
            "object.set_keep",
            json!({ "ids": [b], "keep": "stencil" }),
        );
        run(s, "object.rotate", json!({ "ids": [b], "angle_deg": 30.0 }));
        run(s, "object.select", json!({ "ids": [a, b] }));
        ids.set((a, b));
    });
    the(&h, "2 objects");
    assert_eq!(value(&h, "Keep"), "Mixed");
    // What they share shows as it is.
    assert_eq!(value(&h, "Line mode"), "Object outlines");
    assert_eq!(value(&h, "Strokes"), "Auto");
    // Folded, the Cut summary says it too.
    h.get_by_label("Lines").click();
    h.run_plan();
    assert!(painted_text(&h, "Object outlines · Mixed"));
    h.get_by_label("Lines").click();
    h.run_plan();
    // Position and size: the common box, and no one angle.
    h.get_by_label("Position and size").click();
    h.run_plan();
    assert_eq!(value(&h, "X"), "20.00");
    assert_eq!(value(&h, "Angle"), "", "turned different ways");
    assert!(painted_text(&h, "Mixed"));
    // A change applies to both, one step to undo.
    let undo = undo_len(&s);
    let (a, b) = ids.get();
    h.get_by_label("Keep").click();
    h.run_plan();
    h.get_by_label("Both").click();
    h.run_plan();
    assert_eq!(undo_len(&s), undo + 1);
    let keep = |id: u64| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap()
            .keep
    };
    assert_eq!(keep(a), flatcraft_core::document::KeepMode::Both);
    assert_eq!(keep(b), flatcraft_core::document::KeepMode::Both);
    assert_eq!(value(&h, "Keep"), "Both");
}

#[test]
fn object_cut_mode_offers_merged_and_visible() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let id = selection_all(s)[0];
        run(s, "object.select", json!({ "ids": [id] }));
    });
    let id = selection_all(&s)[0];
    let mode = |s: &SharedSession| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap()
            .cut
            .mode
    };
    for (entry, want) in [
        (
            "Merged outline",
            flatcraft_core::document::CutMode::MergedOutline,
        ),
        (
            "Visible outline",
            flatcraft_core::document::CutMode::VisibleOutline,
        ),
    ] {
        let undo = undo_len(&s);
        h.get_by_label("Line mode").click();
        h.run_plan();
        h.get_by_label(entry).click();
        h.run_plan();
        assert_eq!(mode(&s), want);
        assert_eq!(undo_len(&s), undo + 1, "one step to undo");
        assert_eq!(value(&h, "Line mode"), entry);
    }
    // Strokes do not apply to All lines: dimmed, and its card says why.
    run(
        &s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines" }),
    );
    h.run_plan();
    let strokes = in_inspector(&h, "Strokes");
    assert!(strokes[0].accesskit_node().is_disabled());
    h.get_by_label("Strokes").hover();
    h.run_plan();
    assert!(
        h.query_by_label(object::STROKES_ALL_LINES).is_some(),
        "the card says why"
    );
}

#[test]
fn hint_card_fix_runs_existing_command() {
    let dir = tempfile::tempdir().unwrap();
    let ids = std::cell::Cell::new((0, 0));
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let (a, b) = two_squares(s);
        // 0.3 mm apart: too close to cut cleanly.
        run(
            s,
            "object.move",
            json!({ "ids": [b], "x_mm": 70.3, "y_mm": 20.0 }),
        );
        run(s, "object.select", json!({ "ids": [a, b] }));
        ids.set((a, b));
    });
    let (a, b) = ids.get();
    let ignore = flatcraft::ui::inspector::hide::HIDE_HERE;
    the(&h, ignore);
    the(&h, "Move apart");
    // The X runs document.ignore_issue: one undo step, stored with the
    // document, and the hint is gone.
    let undo = undo_len(&s);
    h.get_by_label(ignore).click();
    h.run_plan();
    assert_eq!(undo_len(&s), undo + 1);
    let ignored = s.lock().unwrap().doc().document.ignored_pairs.clone();
    assert_eq!(ignored.len(), 1);
    assert_eq!(ignored[0].ids, [a.min(b), a.max(b)]);
    assert!(h.query_by_label("Move apart").is_none());
    // Kept quiet, not gone: the header does not say "all good".
    assert!(painted_text(&h, object::NOTHING_SHOWN));
    h.get_by_label("1 hidden hint");
    // Undo brings it back; Move apart runs the fix's object.move.
    run(&s, "edit.undo", json!({}));
    h.run_plan();
    let before = s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(b))
        .unwrap()
        .transform
        .center_mm;
    h.get_by_label("Move apart").click();
    h.run_plan();
    let after = s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(b))
        .unwrap()
        .transform
        .center_mm;
    assert_ne!(before, after, "moved apart");
    assert!(h.query_by_label("Move apart").is_none());
}

/// Every setting of `settings` is in its object inspector section, at
/// most one fold away, can be scrolled into view in the inspector's
/// column, and shows its card on hover.
fn reachable_objects(h: &mut AppHarness, settings: &[(&str, &str)]) {
    reachable_in(h, settings, &[]);
}

/// [`reachable_objects`], with the header names of `sections` looked up
/// first (a section whose header is named by what it shows).
fn reachable_in(h: &mut AppHarness, settings: &[(&str, &str)], sections: &[(&str, &str)]) {
    let window = h.ctx.content_rect();
    for &(section, label) in settings {
        let title = sections
            .iter()
            .chain(&object::SECTIONS)
            .chain(&object::INSIDE_SECTIONS)
            .chain(&object::TEXT_SECTIONS)
            .chain(&object::HANDWRITING_SECTIONS)
            .find(|(id, _)| *id == section)
            .unwrap()
            .1;
        let mut tries = 0;
        while in_inspector(h, label).is_empty() {
            tries += 1;
            assert!(tries < 30, "{label} is not reachable");
            let header = h.get_by_label(title);
            let expanded = header.accesskit_node().data().is_expanded();
            let at = egui::pos2(job_line(h).rect().center().x, window.height() * 0.55);
            if expanded == Some(false) {
                header.scroll_to_me();
                h.run_plan();
                h.get_by_label(title).click();
                h.run_plan();
            } else {
                wheel_down(h, at);
            }
        }
        in_inspector(h, label)[0].scroll_to_me();
        h.run_plan();
        let r = the(h, label);
        assert!(window.contains_rect(r), "{label} at {r:?} in {window:?}");
        // Its card shows on hover.
        let before = h.query_all_by_label(label).count();
        in_inspector(h, label)[0].hover();
        h.run_plan();
        assert!(
            h.query_all_by_label(label).count() > before,
            "{label} at {r:?} in {window:?} shows no card"
        );
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }
}

#[test]
fn every_object_setting_is_reachable() {
    for w in [900.0, 1920.0] {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("logo.svg");
        std::fs::write(&file, common::SQUARE_SVG).unwrap();
        let (s, mut h) = window(&dir, w, |s| {
            s.lock().unwrap().prefs.panel_settings = PanelUser::None;
            let id = run(s, "object.import", json!({ "path": file }))["id"]
                .as_u64()
                .unwrap();
            run(s, "object.select", json!({ "ids": [id] }));
        });
        wait_for_workers(&mut h);
        open_right_panel(&mut h);
        // Every section header has its card, titled as it reads.
        for (_, name) in object::SECTIONS {
            let title = if name == object::ARRANGE_NAME {
                "Arrange"
            } else {
                name
            };
            h.get_by_label(name).scroll_to_me();
            h.run_plan();
            let before = h.query_all_by_label(title).count();
            h.get_by_label(name).hover();
            h.run_plan();
            assert!(
                h.query_all_by_label(title).count() > before,
                "{name} shows no card"
            );
            h.hover_at(egui::pos2(1.0, 1.0));
            h.run_plan();
        }
        reachable_objects(&mut h, &object::SETTINGS);
        // The lengths of the line style, in the Lines section's Advanced
        // part.
        let advanced = blocks::advanced_id(object::CUT);
        let rows: Vec<(&str, &str)> = object::LINE_STYLE_ROWS
            .iter()
            .map(|l| (advanced.as_str(), *l))
            .collect();
        reachable_in(&mut h, &rows, &[(advanced.as_str(), "Advanced")]);
        // The Source actions, always all of them.
        let sn = snap(&mut h);
        let ids: Vec<u64> = sn.selection.iter().copied().collect();
        let names: Vec<String> = object::SOURCE_ITEMS
            .iter()
            .chain(&object::GROUP_ITEMS)
            .map(|(i, _)| i.text(&sn, &ids))
            .collect();
        let source: Vec<(&str, &str)> =
            names.iter().map(|n| (object::SOURCE, n.as_str())).collect();
        reachable_objects(&mut h, &source);
        // The common path: speed and force, one click on the job line.
        job_line(&h).click();
        h.run_plan();
        reachable(&mut h, &[(job::VALUES, "Speed"), (job::VALUES, "Force")]);
        drop(s);
    }
}

#[test]
fn every_bridge_row_is_reachable() {
    for w in [900.0, 1920.0] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h) = window(&dir, w, |s| {
            s.lock().unwrap().prefs.panel_settings = PanelUser::None;
            run(
                s,
                "object.add_bridge",
                json!({ "points_mm": [[20.0, 20.0], [40.0, 20.0]] }),
            );
        });
        wait_for_workers(&mut h);
        open_right_panel(&mut h);
        let rows = object::BRIDGE_ROWS.map(|r| (object::CUT, r));
        reachable_objects(&mut h, &rows);
        drop(s);
    }
}

#[test]
fn every_text_setting_is_reachable() {
    for w in [900.0, 1920.0] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h) = window(&dir, w, |s| {
            s.lock()
                .unwrap()
                .set_fonts(flatcraft_import::text::testing::fixed_library());
            s.lock().unwrap().prefs.panel_settings = PanelUser::None;
            run(
                s,
                "object.text",
                json!({ "text": "Hello", "at": { "x": 50.0, "y": 40.0 } }),
            );
        });
        wait_for_workers(&mut h);
        open_right_panel(&mut h);
        reachable_objects(&mut h, &object::TEXT_SETTINGS);
        drop(s);
    }
}

#[test]
fn every_handwriting_setting_is_reachable() {
    for w in [900.0, 1920.0] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h) = window(&dir, w, |s| {
            crate::handwriting_worker::Pen::new(s, 4);
            s.lock().unwrap().prefs.panel_settings = PanelUser::None;
            run(
                s,
                "object.handwriting",
                json!({ "lines": ["Hello"], "at": { "x": 50.0, "y": 40.0 } }),
            );
        });
        wait_for_workers(&mut h);
        open_right_panel(&mut h);
        reachable_objects(&mut h, &object::HANDWRITING_SETTINGS);
        drop(s);
    }
}

#[test]
fn every_basic_shape_setting_is_reachable() {
    for w in [900.0, 1920.0] {
        for (kind, rows) in object::BASIC_SETTINGS {
            let dir = tempfile::tempdir().unwrap();
            let (s, mut h) = window(&dir, w, |s| {
                s.lock().unwrap().prefs.panel_settings = PanelUser::None;
                run(s, "object.add_basic_shape", json!({ "kind": kind.key() }));
            });
            wait_for_workers(&mut h);
            open_right_panel(&mut h);
            let header = object::BASIC_SECTIONS
                .iter()
                .find(|(k, _, _)| *k == kind)
                .map(|(_, id, name)| (*id, *name))
                .unwrap();
            reachable_in(&mut h, rows, &[header]);
            drop(s);
        }
    }
}

#[test]
fn every_shape_row_is_reachable() {
    for w in [900.0, 1920.0] {
        let dir = tempfile::tempdir().unwrap();
        let mut donkey = 0;
        let (s, mut h) = window(&dir, w, |s| {
            s.lock().unwrap().prefs.panel_settings = PanelUser::None;
            donkey = common::prepare::import_donkey(s);
            // A changed shape: Reset all shows too.
            run(
                s,
                "shape.move",
                json!({ "id": donkey, "shapes": [{ "shape": 2 }], "dx_mm": 1.0 }),
            );
            run(s, "object.select", json!({ "ids": [donkey] }));
        });
        wait_for_workers(&mut h);
        open_right_panel(&mut h);
        // Outside: the Shapes line's buttons, at the top of Cut.
        reachable_objects(&mut h, &object::SHAPES_ROW);
        // Inside, every shape picked: the Shape section first.
        h.key_press(Key::Enter);
        h.run_plan();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        h.run_plan();
        assert_eq!(snap(&mut h).inside.map(|v| v.picked.len()), Some(3));
        reachable_objects(&mut h, &object::SHAPE_SETTINGS);
        drop(s);
    }
}

#[test]
fn tab_switch_never_shows_other_document_values() {
    let dir = tempfile::tempdir().unwrap();
    let docs = std::cell::Cell::new((0, 0));
    let (_s, mut h) = window(&dir, 1400.0, |s| {
        // The first document: alpha and beta 0.3 mm apart, a hint, alpha
        // kept as a stencil.
        let (a, b) = two_squares(s);
        run(
            s,
            "object.move",
            json!({ "ids": [b], "x_mm": 70.3, "y_mm": 20.0 }),
        );
        run(
            s,
            "object.set_keep",
            json!({ "ids": [a], "keep": "stencil" }),
        );
        run(s, "object.select", json!({ "ids": [a, b] }));
        let first = s.lock().unwrap().doc().id();
        // The second: one square, "gamma", alone.
        run(s, "document.new", json!({}));
        let c = import_square(s);
        rename(s, c, "gamma");
        run(s, "object.select", json!({ "ids": [c] }));
        let second = s.lock().unwrap().doc().id();
        docs.set((first, second));
    });
    let (first, second) = docs.get();
    let ctx = h.ctx.clone();
    for _ in 0..2 {
        app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Switch(first)]);
        h.step();
        the(&h, "2 objects");
        assert_eq!(value(&h, "Keep"), "Mixed");
        // The hints are checked on a worker; never the other document's.
        h.run_plan();
        the(&h, "Move apart");
        app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Switch(second)]);
        h.step();
        assert!(in_inspector(&h, "2 objects").is_empty());
        the(&h, "gamma");
        assert_eq!(value(&h, "Keep"), "Pieces");
        assert!(
            h.query_by_label("Move apart").is_none(),
            "no hint of the other document"
        );
        h.run_plan();
        assert!(h.query_by_label("Move apart").is_none());
    }
}

#[test]
fn compare_link_opens_the_strategy_comparison() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir, 1400.0, |_| {});
    h.get_by_label(job::COMPARE).click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, flatcraft::ui::Workspace::Prepare);
    assert!(app(&h).ui.cut.sim_view, "the simulation view opens");
}

#[test]
fn position_fields_in_the_inspector_apply_like_the_ribbon() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let id = selection_all(s)[0];
        run(s, "object.select", json!({ "ids": [id] }));
        s.lock()
            .unwrap()
            .prefs
            .panel_sections
            .insert(object::POSITION.into(), true);
    });
    let id = selection_all(&s)[0];
    let bounds = |h: &mut AppHarness| snap(h).box_of(&[id]).unwrap();
    assert_eq!(value(&h, "X"), "20.00");
    let undo = undo_len(&s);
    // A calculation, applied when the field loses the focus by Enter.
    in_inspector(&h, "X")[0].click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.event(egui::Event::Text("20+15".into()));
    h.run_plan();
    // The ribbon's X shows what is typed while the inspector edits it.
    assert_eq!(app(&h).ui.prepare.fields.x, "20+15");
    h.key_press(Key::Enter);
    h.run_plan();
    let b = bounds(&mut h);
    assert!((b.x0 - 35.0).abs() < 1e-6, "{b:?}");
    assert_eq!(undo_len(&s), undo + 1, "one step to undo");
    assert_eq!(value(&h, "X"), "35.00");
    // The ribbon's field shows it too.
    assert_eq!(field_text(&h, "X (mm)"), "35.00");
    // Esc puts the shown value back.
    in_inspector(&h, "Width")[0].click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.event(egui::Event::Text("99".into()));
    h.run_plan();
    h.key_press(Key::Escape);
    h.run_plan();
    assert_eq!(undo_len(&s), undo + 1);
    assert_eq!(value(&h, "Width"), "50.00");
    // The ribbon's View tab does not end an edit in the inspector.
    in_inspector(&h, "Y")[0].click();
    h.run_plan();
    app_mut(&mut h).ui.prepare.tab = prepare::RibbonTab::View;
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.event(egui::Event::Text("40".into()));
    h.run_plan();
    h.key_press(Key::Tab);
    h.run_plan();
    let b = bounds(&mut h);
    assert!((b.y0 - 40.0).abs() < 1e-6, "{b:?}");
}

#[test]
fn typed_width_and_height_keep_the_top_left_in_the_inspector() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let id = selection_all(s)[0];
        run(s, "object.select", json!({ "ids": [id] }));
        s.lock()
            .unwrap()
            .prefs
            .panel_sections
            .insert(object::POSITION.into(), true);
    });
    let id = selection_all(&s)[0];
    let before = snap(&mut h).box_of(&[id]).unwrap();
    for (label, text) in [("Width", "100"), ("Height", "30")] {
        in_inspector(&h, label)[0].click();
        h.run_plan();
        h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        h.run_plan();
        h.event(egui::Event::Text(text.into()));
        h.run_plan();
        h.key_press(Key::Enter);
        h.run_plan();
        let b = snap(&mut h).box_of(&[id]).unwrap();
        assert!(
            (b.x0 - before.x0).abs() < 1e-6 && (b.y0 - before.y0).abs() < 1e-6,
            "{label}: {before:?} {b:?}"
        );
    }
    let b = snap(&mut h).box_of(&[id]).unwrap();
    assert!((b.height() - 30.0).abs() < 1e-6, "{b:?}");
}

#[test]
fn object_overcut_follows_the_material_until_it_is_set() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let id = selection_all(s)[0];
        run(s, "object.select", json!({ "ids": [id] }));
    });
    let id = selection_all(&s)[0];
    let overcut = |s: &SharedSession| {
        s.lock()
            .unwrap()
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap()
            .cut
            .overcut_mm
    };
    let base = snap(&mut h).material.unwrap().overcut_mm;
    let shown = |h: &AppHarness, label: &str| value(h, label).parse::<f64>().unwrap();
    // Material is the default: the field shows its overcut, unchanged.
    assert_eq!(overcut(&s), None);
    assert!((shown(&h, "Overcut") - base).abs() < 1e-9);
    assert!(!has(&h, "Reset overcut"));
    // Its card says what overcut is and when to change it.
    in_inspector(&h, "Overcut")[0].hover();
    h.run_plan();
    assert!(
        h.query_by_label_contains("past the start").is_some(),
        "the card says what overcut is"
    );
    // A typed value is this object's own overcut, one step to undo.
    let undo = undo_len(&s);
    in_inspector(&h, "Overcut")[0].click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.event(egui::Event::Text("0".into()));
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
    assert_eq!(overcut(&s), Some(0.0));
    assert_eq!(undo_len(&s), undo + 1, "one step to undo");
    assert!((shown(&h, "Overcut (modified)") - 0.0).abs() < 1e-9);
    // The arrow puts the material's overcut back.
    h.get_by_role_and_label(Role::Button, "Reset overcut")
        .click();
    h.run_plan();
    assert_eq!(overcut(&s), None);
    assert_eq!(undo_len(&s), undo + 2);
    assert!(!has(&h, "Reset overcut"));
    // Two objects that differ: the card says so, and the arrow is there.
    let other = import_square(&s);
    run(
        &s,
        "object.set_cut_options",
        json!({ "ids": [other], "overcut_mm": 1.5 }),
    );
    run(&s, "object.select", json!({ "ids": [id, other] }));
    h.run_plan();
    assert!(has(&h, "Reset overcut"));
    in_inspector(&h, "Overcut (modified)")[0].hover();
    h.run_plan();
    assert!(
        h.query_by_label_contains("The objects differ").is_some(),
        "the card says the objects differ"
    );
}

#[test]
fn every_object_section_has_a_plain_card() {
    for text in [
        object::CUT_CARD,
        object::POSITION_CARD,
        object::ARRANGE_CARD,
        object::SOURCE_CARD,
        object::HINTS_CARD,
        object::HEADING_CARD,
        object::STROKES_ALL_LINES,
        &object::on_the_card(1),
        &object::on_the_card(2),
    ] {
        assert!(!text.is_empty());
        assert!(!text.contains('\u{2014}'), "{text}");
        assert!(text.ends_with('.'), "{text}");
    }
}

#[test]
fn sections_keep_their_place_whatever_is_selected() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    {
        let mut st = s.lock().unwrap();
        st.prefs.panel_settings = PanelUser::Open;
        for id in [object::POSITION, object::ARRANGE, object::SOURCE] {
            st.prefs.panel_sections.insert(id.into(), true);
        }
    }
    // A plain object, linked copies, a group and an object with a file.
    let plain = import_square(&s);
    let k = import_square(&s);
    run(&s, "object.move", json!({ "ids": [k], "x_mm": 100.0 }));
    let copy = run(&s, "object.duplicate", json!({ "ids": [k] }));
    let k2 = copy["ids"][0]
        .as_u64()
        .or_else(|| copy["id"].as_u64())
        .unwrap();
    run(&s, "object.link", json!({ "ids": [k, k2] }));
    let g1 = import_square(&s);
    let g2 = import_square(&s);
    run(
        &s,
        "object.move",
        json!({ "ids": [g1], "x_mm": 20.0, "y_mm": 150.0 }),
    );
    run(
        &s,
        "object.move",
        json!({ "ids": [g2], "x_mm": 80.0, "y_mm": 150.0 }),
    );
    run(&s, "object.group", json!({ "ids": [g1, g2] }));
    let file = dir.path().join("logo.svg");
    std::fs::write(&file, common::SQUARE_SVG).unwrap();
    let linked = run(&s, "object.import", json!({ "path": file }))["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "object.move",
        json!({ "ids": [linked], "x_mm": 150.0, "y_mm": 150.0 }),
    );
    run(&s, "object.select", json!({ "ids": [plain] }));
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1600.0], 8, |a| a);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let headers = |h: &AppHarness| -> Vec<egui::Rect> {
        object::SECTIONS
            .iter()
            .map(|(_, name)| h.get_by_label(name).rect())
            .collect()
    };
    let first = headers(&h);
    for ids in [vec![k], vec![g1, g2], vec![linked], vec![plain]] {
        run(&s, "object.select", json!({ "ids": ids }));
        h.run_plan();
        assert_eq!(headers(&h), first, "{ids:?}");
    }
}

#[test]
fn hints_are_checked_off_the_ui_thread_and_the_last_check_shows_faded() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let ids = std::cell::Cell::new((0, 0));
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let (a, b) = two_squares(s);
        run(
            s,
            "object.move",
            json!({ "ids": [b], "x_mm": 70.3, "y_mm": 20.0 }),
        );
        ids.set((a, b));
    });
    let (a, b) = ids.get();
    // A checker that notes its thread and waits until it is let go.
    let open = Arc::new(AtomicBool::new(false));
    let threads = Arc::new(Mutex::new(Vec::new()));
    let (gate, seen) = (open.clone(), threads.clone());
    app_mut(&mut h)
        .ui
        .prepare
        .object_hints
        .set_checker(Arc::new(move |input, ids, stop| {
            seen.lock().unwrap().push(std::thread::current().id());
            while !gate.load(Ordering::SeqCst) {
                if stop() {
                    return None;
                }
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            flatcraft_engine::report::check_selection_until(input, ids, stop)
        }));
    run(&s, "object.select", json!({ "ids": [a, b] }));
    // Frames go on while the check waits: it says it checks, nothing else.
    for _ in 0..5 {
        h.step();
    }
    the(&h, object::CHECKING);
    assert!(h.query_by_label("Move apart").is_none());
    // Pointing at "checking..." is pointing at the header: its card shows
    // and its caret lights up.
    let header = the(&h, "Hints");
    let cards = h.query_all_by_label("Hints").count();
    h.hover_at(the(&h, object::CHECKING).center());
    // Past the card's delay.
    for _ in 0..60 {
        h.step();
    }
    assert!(
        h.query_all_by_label("Hints").count() > cards,
        "the header's card"
    );
    let ink = flatcraft::ui::theme::Tokens::of(&h.ctx.global_style().visuals).text;
    let caret = painted(&h).into_iter().any(|s| match s {
        Shape::Path(p) => {
            p.closed
                && p.fill == ink
                && p.points
                    .iter()
                    .all(|q| q.x < header.left() + 16.0 && header.y_range().contains(q.y))
        }
        _ => false,
    });
    assert!(caret, "the caret lights up");
    h.hover_at(egui::pos2(1.0, 1.0));
    h.step();
    open.store(true, Ordering::SeqCst);
    h.run_plan();
    let fresh = the(&h, "Move apart");
    assert!(in_inspector(&h, object::CHECKING).is_empty());
    let ui = std::thread::current().id();
    assert!(!threads.lock().unwrap().is_empty());
    assert!(threads.lock().unwrap().iter().all(|t| *t != ui));
    // A change: the last check shows, faded, its buttons dimmed with the
    // reason, until the new one lands.
    open.store(false, Ordering::SeqCst);
    run(
        &s,
        "object.move",
        json!({ "ids": [b], "x_mm": 70.4, "y_mm": 20.0 }),
    );
    for _ in 0..5 {
        h.step();
    }
    the(&h, object::CHECKING);
    let fix = &in_inspector(&h, "Move apart")[0];
    assert!(fix.accesskit_node().is_disabled());
    // The check says so in the header: the faded card stays where it was.
    assert_eq!(fix.rect(), fresh, "the stale card does not move");
    open.store(true, Ordering::SeqCst);
    h.run_plan();
    let fix = &in_inspector(&h, "Move apart")[0];
    assert!(!fix.accesskit_node().is_disabled());
    assert_eq!(
        fix.rect(),
        fresh,
        "the fresh card is where the stale one was"
    );
    // The Job view hides the hints: no check runs for it.
    job_line(&h).click();
    h.run_plan();
    let started = app(&h).ui.prepare.object_hints.started;
    run(
        &s,
        "object.move",
        json!({ "ids": [b], "x_mm": 70.5, "y_mm": 20.0 }),
    );
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.object_hints.started, started);
    // Back to the objects: checked again.
    job_line(&h).click();
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.object_hints.started, started + 1);
}

/// The offset of the blade is no part of the design, but the hints are
/// checked with it.
#[test]
fn hints_follow_a_changed_offset_of_the_blade() {
    use std::sync::{Arc, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let tool = std::cell::RefCell::new(None);
    let (s, mut h) = window(&dir, 1400.0, |s| {
        *tool.borrow_mut() = Some(common::jinka_with_blade(s, 0.3));
        two_squares(s);
    });
    let (machine, blade) = tool.take().unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let note = seen.clone();
    app_mut(&mut h)
        .ui
        .prepare
        .object_hints
        .set_checker(Arc::new(move |input, ids, stop| {
            note.lock().unwrap().push(input.plotter.blade_offset_mm);
            flatcraft_engine::report::check_selection_until(input, ids, stop)
        }));
    let id = s.lock().unwrap().doc().document.objects[0].id.0;
    run(&s, "object.select", json!({ "ids": [id] }));
    h.run_plan();
    assert_eq!(seen.lock().unwrap().last(), Some(&0.3));
    let wide = flatcraft_engine::machine_tools::ToolChange::Offset(0.9);
    (s.lock().unwrap())
        .change_tool(&machine, &blade, wide)
        .unwrap();
    h.run_plan();
    assert_eq!(seen.lock().unwrap().last(), Some(&0.9));
}

#[test]
fn hints_say_when_there_is_nothing_to_check_with_and_count_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    // No material: nothing to check with, and never "good to go".
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let id = selection_all(s)[0];
        s.lock()
            .unwrap()
            .doc_mut()
            .document
            .job
            .primary_mut()
            .material_id = "gone".into();
        // Its type and the default material are gone too: nothing can
        // stand in.
        s.lock().unwrap().prefs.default_material = "gone".into();
        s.lock()
            .unwrap()
            .doc_mut()
            .document
            .job
            .primary_mut()
            .material_type
            .clear();
        run(s, "object.select", json!({ "ids": [id] }));
    });
    assert!(snap(&mut h).material.is_none());
    the(&h, object::NO_PROFILES);
    assert!(in_inspector(&h, object::NO_HINTS).is_empty());
    assert!(!painted_text(&h, object::NO_HINTS));
    // Many hints: the first ones as cards, the rest counted.
    let tiny = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="10" height="10"/><rect x="40" y="20" width="0.5" height="0.5"/></svg>"#;
    s.lock().unwrap().prefs.default_material = "copy-paper".into();
    run(&s, "document.new", json!({}));
    let mut all = Vec::new();
    for k in 0..(object::MAX_CARDS + 3) {
        let id = run(
            &s,
            "object.import_svg",
            json!({ "svg": tiny, "name": format!("t{k}") }),
        )["id"]
            .as_u64()
            .unwrap();
        let (x, y) = ((k % 5) as f64 * 50.0, (k / 5) as f64 * 50.0);
        run(
            &s,
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": y }),
        );
        all.push(id);
    }
    run(&s, "object.select", json!({ "ids": all }));
    h.run_plan();
    let sn = snap(&mut h);
    let st = &app(&h).ui.prepare;
    let view = st.object_hints.view(&sn);
    let n = object::hint_issues(&[], st, &sn, &view).0.len();
    assert!(n > object::MAX_CARDS, "{n}");
    let more = object::more_hints(n - object::MAX_CARDS);
    let at = egui::pos2(job_line(&h).rect().center().x, 600.0);
    for _ in 0..30 {
        if !in_inspector(&h, &more).is_empty() {
            break;
        }
        wheel_down(&mut h, at);
    }
    the(&h, &more);
    let cards = painted(&h)
        .iter()
        .filter(|sh| matches!(sh, Shape::Text(t) if t.galley.text() == "Tiny shapes"))
        .count();
    assert!(cards <= object::MAX_CARDS, "{cards}");
}

#[test]
fn a_new_selection_stops_a_long_check_and_never_waits_behind_it() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let ids = std::cell::Cell::new((0, 0));
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let (a, b) = two_squares(s);
        run(
            s,
            "object.move",
            json!({ "ids": [b], "x_mm": 70.3, "y_mm": 20.0 }),
        );
        ids.set((a, b));
    });
    let (a, b) = ids.get();
    // A check of both objects runs until it is told to stop; a check of
    // one object is quick.
    let stopped = Arc::new(AtomicBool::new(false));
    let seen = stopped.clone();
    app_mut(&mut h)
        .ui
        .prepare
        .object_hints
        .set_checker(Arc::new(move |input, ids, stop| {
            if ids.len() == 2 {
                while !stop() {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                seen.store(true, Ordering::SeqCst);
                return None;
            }
            flatcraft_engine::report::check_selection_until(input, ids, stop)
        }));
    run(&s, "object.select", json!({ "ids": [a, b] }));
    for _ in 0..5 {
        h.step();
    }
    the(&h, object::CHECKING);
    // Another selection: its check starts at once and lands; the long one
    // was told to stop.
    run(&s, "object.select", json!({ "ids": [a] }));
    h.run_plan();
    assert!(in_inspector(&h, object::CHECKING).is_empty());
    the(&h, "Move apart");
    let deadline = std::time::Instant::now() + common::WORKER_TIMEOUT;
    while !stopped.load(Ordering::SeqCst) {
        assert!(
            std::time::Instant::now() < deadline,
            "the long check never stopped"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_worker_that_cannot_start_is_said_once_and_not_tried_every_frame() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    app_mut(&mut h).ui.prepare.object_hints.fail_spawns(true);
    let id = selection_all(&s)[0];
    run(&s, "object.select", json!({ "ids": [id] }));
    h.run_plan();
    the(&h, object::CANNOT_CHECK);
    assert!(!painted_text(&h, object::NO_HINTS));
    let tried = app(&h).ui.prepare.object_hints.tried;
    assert_eq!(tried, 1);
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(
        app(&h).ui.prepare.object_hints.tried,
        tried,
        "no retry every frame"
    );
    // Another state tries again, once.
    run(&s, "object.move", json!({ "ids": [id], "x_mm": 30.0 }));
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.object_hints.tried, tried + 1);
    assert_eq!(app(&h).ui.prepare.object_hints.started, 0);
}

/// Three squares in a row, far apart, nothing selected.
fn three_squares(s: &SharedSession) -> (u64, u64, u64) {
    let (a, b) = two_squares(s);
    let c = import_square(s);
    run(s, "object.move", json!({ "ids": [c], "x_mm": 180.0 }));
    run(s, "object.select", json!({ "ids": [] }));
    (a, b, c)
}

/// Runs frames until no stopped check still runs.
fn wait_stopped(h: &mut AppHarness) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while app_mut(h).ui.prepare.object_hints.stopping() > 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "a stopped check never ended"
        );
        h.step();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

#[test]
fn a_panicking_check_frees_its_slot_and_says_it_cannot_check() {
    let dir = tempfile::tempdir().unwrap();
    let ids = std::cell::Cell::new((0, 0, 0));
    let (s, mut h) = window(&dir, 1400.0, |s| ids.set(three_squares(s)));
    let (a, b, _) = ids.get();
    app_mut(&mut h)
        .ui
        .prepare
        .object_hints
        .set_checker(std::sync::Arc::new(|input, ids, stop| {
            if ids.len() == 2 {
                // Stopped, it panics instead of giving up.
                while !stop() {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                panic!("a check that panics (test)");
            }
            if ids.len() == 1 && ids[0].0 % 2 == 0 {
                panic!("a check that panics at once (test)");
            }
            flatcraft_engine::report::check_selection_until(input, ids, stop)
        }));
    run(&s, "object.select", json!({ "ids": [a, b] }));
    for _ in 0..3 {
        h.step();
    }
    // A new selection stops it; the panic still frees its slot.
    let odd = if a % 2 == 1 { a } else { b };
    let even = if a % 2 == 0 { a } else { b };
    run(&s, "object.select", json!({ "ids": [odd] }));
    h.run_plan();
    wait_stopped(&mut h);
    // A check that panics while it runs: the objects cannot be checked,
    // and no frame tries again.
    run(&s, "object.select", json!({ "ids": [even] }));
    h.run_plan();
    the(&h, object::CANNOT_CHECK);
    let tried = app(&h).ui.prepare.object_hints.tried;
    for _ in 0..10 {
        h.step();
    }
    assert_eq!(app(&h).ui.prepare.object_hints.tried, tried);
}

#[test]
fn selecting_again_tries_a_check_that_could_not_start() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    app_mut(&mut h).ui.prepare.object_hints.fail_spawns(true);
    let id = selection_all(&s)[0];
    run(&s, "object.select", json!({ "ids": [id] }));
    h.run_plan();
    the(&h, object::CANNOT_CHECK);
    // The same objects selected again, as a click does: tried again.
    app_mut(&mut h).ui.prepare.object_hints.fail_spawns(false);
    let doc = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![flatcraft::ui::Action::run(
            doc,
            "object.select",
            json!({ "ids": [id] }),
        )],
    );
    h.run_plan();
    assert!(in_inspector(&h, object::CANNOT_CHECK).is_empty());
    assert!(painted_text(&h, object::NO_HINTS));
    assert_eq!(app(&h).ui.prepare.object_hints.started, 1);
}

#[test]
fn a_stopped_check_that_still_answers_is_never_shown_or_cached() {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let ids = std::cell::Cell::new((0, 0));
    // The canvas builds its cut geometry on a copy of its input, so it
    // never fills the document's cache here: what the cache holds can only
    // come from a check.
    let (s, mut h) = window_with(
        &dir,
        |s| {
            let (a, b) = two_squares(s);
            run(
                s,
                "object.move",
                json!({ "ids": [b], "x_mm": 70.3, "y_mm": 20.0 }),
            );
            ids.set((a, b));
        },
        |mut app| {
            app.ui.prepare.cut_view.set_builder(|input, stop| {
                let mut own = input.clone();
                own.cut = flatcraft_engine::job::CutSeed::default();
                own.cut_geometry_until(stop)
            });
            app
        },
    );
    let (a, b) = ids.get();
    let gate = Arc::new(AtomicBool::new(false));
    let built = Arc::new(Mutex::new(None));
    let (g, out) = (gate.clone(), built.clone());
    app_mut(&mut h)
        .ui
        .prepare
        .object_hints
        .set_checker(Arc::new(move |input, ids, stop| {
            if ids.len() == 2 {
                // Ignores the stop flag and answers anyway, with the whole
                // document's geometry.
                while !g.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                *out.lock().unwrap() = Some(input.cut_geometry());
                let all = flatcraft_engine::report::check(input, None);
                return Some((all, true));
            }
            flatcraft_engine::report::check_selection_until(input, ids, stop)
        }));
    run(&s, "object.select", json!({ "ids": [a, b] }));
    for _ in 0..3 {
        h.step();
    }
    run(&s, "object.select", json!({ "ids": [a] }));
    h.run_plan();
    the(&h, "Move apart");
    gate.store(true, Ordering::SeqCst);
    wait_stopped(&mut h);
    for _ in 0..5 {
        h.step();
    }
    // Its answer is for a selection that is gone: not shown...
    let sn = snap(&mut h);
    let view = app(&h).ui.prepare.object_hints.view(&sn);
    assert!(view.issues.is_some() && !view.stale && !view.checking);
    assert_eq!(sn.selection.iter().copied().collect::<Vec<_>>(), vec![a]);
    // ...and its geometry never went into the document's cache.
    let stale = built
        .lock()
        .unwrap()
        .clone()
        .expect("the stopped check built");
    let cached = s.lock().unwrap().doc().cached_cut_geometry();
    assert!(cached.is_none_or(|c| !Arc::ptr_eq(&c, &stale)));
    // Selecting both again asks a new check, not the stopped one's.
    let started = app(&h).ui.prepare.object_hints.started;
    run(&s, "object.select", json!({ "ids": [a, b] }));
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.object_hints.started, started + 1);
}

#[test]
fn with_two_stopped_checks_winding_down_the_newest_starts_when_one_ends() {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let ids = std::cell::Cell::new((0, 0, 0));
    let (s, mut h) = window(&dir, 1400.0, |s| ids.set(three_squares(s)));
    let (a, b, c) = ids.get();
    // Checks of two or three objects ignore the stop flag and wait for
    // their own gate; one object is quick.
    let gates: Arc<Mutex<BTreeMap<Vec<u64>, Arc<AtomicBool>>>> = Default::default();
    for set in [vec![a, b, c], vec![a, b], vec![b, c]] {
        gates
            .lock()
            .unwrap()
            .insert(set, Arc::new(AtomicBool::new(false)));
    }
    let g = gates.clone();
    app_mut(&mut h)
        .ui
        .prepare
        .object_hints
        .set_checker(Arc::new(move |input, ids, stop| {
            let key: Vec<u64> = ids.iter().map(|i| i.0).collect();
            let gate = g.lock().unwrap().get(&key).cloned();
            if let Some(gate) = gate {
                while !gate.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                return None;
            }
            flatcraft_engine::report::check_selection_until(input, ids, stop)
        }));
    let open = |set: Vec<u64>| gates.lock().unwrap()[&set].store(true, Ordering::SeqCst);
    for set in [vec![a, b, c], vec![a, b], vec![b, c]] {
        run(&s, "object.select", json!({ "ids": set }));
        for _ in 0..3 {
            h.step();
        }
    }
    // Two stopped checks still run, the third runs: the newest waits.
    assert_eq!(app_mut(&mut h).ui.prepare.object_hints.stopping(), 2);
    run(&s, "object.select", json!({ "ids": [a] }));
    for _ in 0..5 {
        h.step();
    }
    the(&h, object::CHECKING);
    let started = app(&h).ui.prepare.object_hints.started;
    assert_eq!(started, 3, "the newest waits for a slot");
    // One stopped check ends: the newest starts and lands.
    open(vec![a, b, c]);
    h.run_plan();
    assert_eq!(app(&h).ui.prepare.object_hints.started, started + 1);
    assert!(in_inspector(&h, object::CHECKING).is_empty());
    assert!(painted_text(&h, object::NO_HINTS));
    open(vec![a, b]);
    open(vec![b, c]);
    wait_stopped(&mut h);
}

#[test]
fn an_idle_window_starts_the_waiting_check_when_a_stopped_one_ends() {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let dir = tempfile::tempdir().unwrap();
    let ids = std::cell::Cell::new((0, 0, 0));
    let (s, mut h) = window(&dir, 1400.0, |s| ids.set(three_squares(s)));
    let (a, b, c) = ids.get();
    let gates: Arc<Mutex<BTreeMap<Vec<u64>, Arc<AtomicBool>>>> = Default::default();
    for set in [vec![a, b, c], vec![a, b], vec![b, c]] {
        gates
            .lock()
            .unwrap()
            .insert(set, Arc::new(AtomicBool::new(false)));
    }
    let g = gates.clone();
    app_mut(&mut h)
        .ui
        .prepare
        .object_hints
        .set_checker(Arc::new(move |input, ids, stop| {
            let key: Vec<u64> = ids.iter().map(|i| i.0).collect();
            let gate = g.lock().unwrap().get(&key).cloned();
            if let Some(gate) = gate {
                while !gate.load(Ordering::SeqCst) {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                return None;
            }
            flatcraft_engine::report::check_selection_until(input, ids, stop)
        }));
    for set in [vec![a, b, c], vec![a, b], vec![b, c]] {
        run(&s, "object.select", json!({ "ids": set }));
        for _ in 0..3 {
            h.step();
        }
    }
    run(&s, "object.select", json!({ "ids": [a] }));
    for _ in 0..3 {
        h.step();
    }
    let started = app(&h).ui.prepare.object_hints.started;
    assert_eq!(started, 3, "the newest waits for a slot");
    // The window goes idle: no frame is asked for.
    let deadline = std::time::Instant::now() + common::WORKER_TIMEOUT;
    while h.ctx.has_requested_repaint() {
        assert!(
            std::time::Instant::now() < deadline,
            "the window never went idle"
        );
        h.step();
    }
    // A stopped check ends: it asks for a frame itself, and that frame
    // starts the waiting check. No input comes meanwhile. Only a request
    // of a hints worker counts: any other thread may ask for a frame at
    // any time, and that frame could come before the check ended. The two
    // other checks wait at their gates, so the first hints request is the
    // ended check's, made after it marked itself ended.
    let (asked, hints_asked) = std::sync::mpsc::channel();
    h.ctx.set_repaint_observer(move |_| {
        if std::thread::current().name() == Some("flatcraft-hints") {
            let _ = asked.send(());
        }
    });
    gates.lock().unwrap()[&vec![a, b, c]].store(true, Ordering::SeqCst);
    hints_asked
        .recv_timeout(common::WORKER_TIMEOUT)
        .expect("the ended check asked for no frame");
    assert!(h.ctx.has_requested_repaint());
    h.step();
    assert_eq!(app(&h).ui.prepare.object_hints.started, started + 1);
    for set in [vec![a, b], vec![b, c]] {
        gates.lock().unwrap()[&set].store(true, Ordering::SeqCst);
    }
    h.run_plan();
    wait_stopped(&mut h);
}

#[test]
fn job_weeding_rows_show_the_change_dot_and_reset() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    h.get_by_role_and_label(Role::Button, "Weeding").click();
    h.run_plan();
    assert_eq!(change_dots(&h), 0);
    run(
        &s,
        "job.set_weeding",
        json!({ "box": true, "margin_mm": 4.0, "lines": "both" }),
    );
    h.run_plan();
    for name in ["Weed box", "Box margin", "Weed lines"] {
        h.get_by_label(&format!("{name} (modified)"));
    }
    assert!(!has(&h, "One box per object (modified)"));
    assert_eq!(change_dots(&h), 3);
    // An unchanged row's card says it matches the default.
    h.get_by_label("One box per object").hover();
    h.run_plan();
    let same = format!("Unchanged: {} says off too.", job::DEFAULT_SOURCE);
    assert!(h.query_by_label_contains(&same).is_some(), "{same}");
    // The weed unit is the top-level group: the card says so.
    let group = "A group counts as one object and gets one box.";
    assert!(h.query_by_label_contains(group).is_some(), "{group}");
    // The card names FlatCraft's default.
    let reset = h.get_by_role_and_label(Role::Button, "Reset box margin");
    reset.hover();
    h.run_plan();
    assert!(
        h.query_by_label_contains(&format!("from {}", job::DEFAULT_SOURCE))
            .is_some()
    );
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Reset box margin")
        .click();
    h.run_plan();
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    let d = flatcraft_core::document::WeedSettings::default();
    assert_eq!(
        s.lock()
            .unwrap()
            .doc()
            .document
            .job
            .primary()
            .weed
            .margin_mm,
        d.margin_mm
    );
    h.get_by_role_and_label(Role::Button, "Reset weed lines")
        .click();
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().weed.lines,
        d.lines
    );
    assert_eq!(undo_len(&s), undo + 2, "one undo step");
    assert_eq!(change_dots(&h), 1);
}

#[test]
fn job_weed_lines_choices_have_cards_like_the_cut_bar() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h) = window(&dir, 1400.0, |_| {});
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.get_by_role_and_label(Role::Button, "Weeding").click();
    h.run_plan();
    h.get_by_role_and_label(Role::ComboBox, "Weed lines")
        .click();
    h.run_plan();
    for (l, card) in flatcraft::ui::settings::WEED_LINES_HINTS {
        let name = flatcraft::ui::settings::weed_lines_name(l);
        let at = h.get_by_label(name).rect().center();
        h.hover_at(at);
        h.run_plan();
        h.run_plan();
        assert!(h.query_by_label_contains(card).is_some(), "{name}: {card}");
    }
}

/// Lines that no step cuts show in the Hints of the object, with the same
/// fix as document.check, and the fix runs from there.
#[test]
fn lines_cut_nowhere_show_in_the_hints() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let id = selection_all(s)[0];
        run(
            s,
            "object.set_line_style",
            json!({ "ids": [id], "style": "none" }),
        );
    });
    let id = selection_all(&s)[0];
    run(&s, "object.select", json!({ "ids": [id] }));
    h.run_plan();
    the(&h, "Cut it here");
    in_inspector(&h, "Cut it here")[0].click();
    h.run_plan();
    let style = s
        .lock()
        .unwrap()
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap()
        .line_style
        .clone();
    assert_eq!(style, flatcraft_core::line_style::LineStyle::Cut);
    assert!(in_inspector(&h, "Cut it here").is_empty());
}

/// The Machines of the session as they are on disk, with `f` applied.
fn update_machines(s: &SharedSession, f: impl FnOnce(&mut flatcraft_engine::machines::Machines)) {
    let mut g = s.lock().unwrap();
    let dir = g.config_dir.clone();
    let (fresh, written) = flatcraft_engine::machines::Machines::update(&dir, &g.machines, f);
    written.unwrap();
    g.machines = fresh;
}

/// Prepare asks where the job goes with the Cut bar's own list: your
/// machines by their own names, the simulators and the kinds to add, the
/// USB kinds dimmed with why. The row is "Machine", never "Plotter".
#[test]
fn prepare_lists_your_machines_like_the_cut_bar() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    assert!(has(&h, "Machine") && !has(&h, "Plotter"));
    h.get_by_label("Machine").click();
    h.run_plan();
    // A USB kind is listed, dimmed: a plotter over USB is added in Manage
    // machines, where FlatCraft sees which plotter it is.
    assert!(
        h.get_by_label("Add Silhouette Cameo 2")
            .accesskit_node()
            .is_disabled()
    );
    assert!(has(&h, flatcraft::ui::cut_bar::YOUR_MACHINES));
    assert!(has(&h, "Simulator (Silhouette Cameo 2)"));
    h.get_by_label("Add Cricut Design Space (SVG)").click();
    h.run_plan();
    h.run_plan();
    let doc_id = s.lock().unwrap().doc().id();
    let cricut = {
        let g = s.lock().unwrap();
        assert_eq!(g.doc().document.job.plotter_id, "cricut-design-space-svg");
        g.machines
            .list
            .iter()
            .find(|m| m.profile_id == "cricut-design-space-svg")
            .expect("added")
            .id
            .clone()
    };
    // Your machine by its own name, on Prepare too.
    update_machines(&s, |m| m.rename(&cricut, "Mum's Cricut").unwrap());
    h.run_plan();
    h.run_plan();
    assert!(
        painted_text(&h, "Mum's Cricut"),
        "the row shows the machine's own name"
    );
    // The job line above it names the machine too, never the preset.
    let sn = snap(&mut h);
    let line = job::summary(&sn, flatcraft::ui::rails::job_dot(&sn, None), false);
    assert_eq!(line.plotter, "Mum's Cricut");
    assert!(line.plotter_short.is_none(), "{:?}", line.plotter_short);
    // Picking File Output by its name sends the job there, as the Cut
    // bar does.
    h.get_by_label("Machine").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "File Output").click();
    h.run_plan();
    h.run_plan();
    let g = s.lock().unwrap();
    assert_eq!(
        g.doc().document.job.plotter_id,
        flatcraft_engine::machines::SEED_PROFILE
    );
    let seeded = g
        .machines
        .for_profile(flatcraft_engine::machines::SEED_PROFILE)
        .unwrap()
        .id
        .clone();
    assert_eq!(g.machine_pick(doc_id), Some(&seeded));
}

/// Layout's way on to Prepare: "Go to Prepare" is pinned at the foot of
/// the right panel, with nothing selected and with a selection, and a
/// click opens Prepare.
#[test]
fn go_to_prepare_is_pinned_at_the_foot_of_layout() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    let window = h.ctx.content_rect();
    let b = h.get_by_role_and_label(Role::Button, job::GO_TO_PREPARE);
    let r = b.rect();
    assert!(window.contains_rect(r), "{r:?} in {window:?}");
    assert!(
        r.bottom() > window.bottom() - 2.0 * flatcraft::ui::metrics::ROW,
        "at the foot: {r:?}"
    );
    assert!(r.left() > window.width() * 0.5, "in the right panel: {r:?}");
    assert_eq!(job::GO_TO_PREPARE, "Go to Prepare");
    assert!(h.query_by_label("Go to Cut").is_none());
    let text = job::GO_TO_PREPARE_CARD;
    assert_eq!(
        text,
        "Goes to Prepare, where you check the cut and send it. It shows the cut order, the machine and the Send button.\nCmd+3 (Ctrl+3 on Windows and Linux) does the same."
    );
    assert!(!text.contains('\u{2014}'), "{text}");
    assert!(text.contains("Cmd+3"), "{text}");
    // With a selection it stays in the same place.
    let id = selection_all(&s)[0];
    run(&s, "object.select", json!({ "ids": [id] }));
    h.run_plan();
    let again = h
        .get_by_role_and_label(Role::Button, job::GO_TO_PREPARE)
        .rect();
    assert_eq!(again, r);
    h.get_by_role_and_label(Role::Button, job::GO_TO_PREPARE)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, flatcraft::ui::Workspace::Prepare);
}

#[test]
fn the_job_card_opens_machine_and_material_only() {
    let dir = tempfile::tempdir().unwrap();
    // A new install: no section was opened or folded yet.
    let (_s, h) = window(&dir, 1400.0, |s| {
        s.lock().unwrap().prefs.panel_sections.clear();
    });
    assert!(has(&h, "Machine"));
    assert!(has(&h, "Material"));
    // Cut values and Order start folded, their values in the summary.
    assert!(!has(&h, "Speed"));
    assert!(!has(&h, "Strategy"));
    assert!(painted_text(&h, "Quality"));
    for title in ["Cut values", "Order"] {
        assert_eq!(
            h.get_by_label(title).accesskit_node().data().is_expanded(),
            Some(false),
            "{title}"
        );
    }
}

#[test]
fn an_empty_hints_section_is_one_row() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    let id = selection_all(&s)[0];
    run(&s, "object.select", json!({ "ids": [id] }));
    for _ in 0..200 {
        h.run_plan();
        if snap(&mut h).selection.contains(&id) && painted_text(&h, object::NO_HINTS) {
            break;
        }
    }
    // "all good" sits on the header's line; nothing is under it.
    let header = the(&h, "Hints");
    let line = painted(&h)
        .into_iter()
        .find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == object::NO_HINTS => Some(t.visual_bounding_rect()),
            _ => None,
        })
        .expect("all good is painted");
    assert!(
        header.y_range().contains(line.center().y),
        "{header:?} {line:?}"
    );
    assert!(!painted_text(
        &h,
        "Nothing to tell. These objects are good to go."
    ));
}

#[test]
fn steady_feed_in_the_job_says_how_to_change_it() {
    use flatcraft_engine::materials::{STEADY_NO_CAPABILITY, STEADY_NOT_CAMEO12};
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |_| {});
    let sn = snap(&mut h);
    // The job cuts with the preset of the machine it goes to.
    let machine = sn.choice.machine.as_ref().unwrap();
    assert_eq!(
        sn.cut_plotter.as_ref().map(|p| p.id.as_str()),
        Some(machine.profile_id.as_str())
    );
    let (cameo2, cameo4, cricut) = {
        let g = s.lock().unwrap();
        let p = |id: &str| g.profiles.plotter(id).unwrap();
        (
            p("silhouette-cameo-2"),
            p("silhouette-cameo-4"),
            p("cricut-design-space-svg"),
        )
    };
    let mut m = sn.material.clone().unwrap();
    m.name = "My vinyl".into();
    m.track_enhancing = true;
    let mut cards = Vec::new();
    let (value, card) = job::steady_feed_row(&m, false, Some(&cameo2));
    assert_eq!(value, "On");
    assert!(card.contains(job::STEADY_EDIT_TO_CHANGE), "{card}");
    assert!(
        card.contains("It comes from the material My vinyl."),
        "{card}"
    );
    assert!(!card.contains(STEADY_NOT_CAMEO12), "{card}");
    cards.push(card);
    // No plotter: nothing says no.
    assert_eq!(job::steady_feed_row(&m, false, None).0, "On");
    let (value, card) = job::steady_feed_row(&m, true, Some(&cameo2));
    assert_eq!(value, "On");
    assert!(card.contains(job::STEADY_COPY_TO_CHANGE), "{card}");
    assert!(!card.contains(job::STEADY_EDIT_TO_CHANGE), "{card}");
    cards.push(card);
    // On a Cameo 4 the job sends none: off, and why.
    let (value, card) = job::steady_feed_row(&m, false, Some(&cameo4));
    assert_eq!(value, "Off");
    assert!(card.contains(STEADY_NOT_CAMEO12), "{card}");
    cards.push(card);
    let (value, card) = job::steady_feed_row(&m, true, Some(&cricut));
    assert_eq!(value, "Off");
    assert!(card.contains(STEADY_NO_CAPABILITY), "{card}");
    cards.push(card);
    // The material has it off: no reason to give.
    m.track_enhancing = false;
    let (value, card) = job::steady_feed_row(&m, false, Some(&cameo4));
    assert_eq!(value, "Off");
    assert!(!card.contains(STEADY_NOT_CAMEO12), "{card}");
    assert!(card.contains(job::STEADY_EDIT_TO_CHANGE), "{card}");
    cards.push(card);
    for card in &cards {
        assert!(!card.contains('\u{2014}'), "{card}");
    }
}

/// An own material with Steady feed on, picked for the document.
fn steady_material(s: &SharedSession) {
    let id = s
        .lock()
        .unwrap()
        .new_material(flatcraft_engine::materials::NewMaterial {
            name: "Steady vinyl".into(),
            type_id: "adhesive-vinyl-permanent".into(),
            facts: flatcraft_materials::model::FactsOverride {
                track_enhancing: Some(true),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    run(s, "job.set_material", json!({ "id": id }));
}

/// What the job sends: `settings.track_enhancing` of `job.preview`.
fn plans_steady(s: &SharedSession) -> bool {
    run(s, "job.preview", json!({}))["settings"]["track_enhancing"]
        .as_bool()
        .unwrap()
}

/// A preset derived from File Output saves through the File Output
/// machine but plans with its own preset: the job settings show what
/// that preset does, as the send does.
#[test]
fn steady_feed_follows_the_preset_a_derived_file_preset_sends_with() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("custom.toml"),
        "id = \"custom\"\nname = \"Custom\"\ninherits = \"file-output-gpgl-cameo2\"\n\n[capabilities]\ntrack_enhancing = false\n",
    )
    .unwrap();
    let (s, mut h) = window(&dir, 1400.0, |s| {
        run(s, "job.set_plotter", json!({ "id": "custom" }));
        steady_material(s);
    });
    let sn = snap(&mut h);
    // The machine is the File Output one; the job plans with Custom.
    assert_eq!(
        sn.choice.machine.as_ref().unwrap().profile_id,
        flatcraft_engine::machines::SEED_PROFILE
    );
    assert_eq!(sn.cut_plotter.as_ref().unwrap().id, "custom");
    assert!(!plans_steady(&s));
    let m = sn.material.as_ref().unwrap();
    assert!(m.track_enhancing);
    let (value, card) = job::steady_feed_row(m, false, sn.cut_plotter.as_ref());
    assert_eq!(value, "Off");
    assert!(
        card.contains(flatcraft_engine::materials::STEADY_NO_CAPABILITY),
        "{card}"
    );
    assert!(job::advanced_summary(&sn).contains("track off"));
}

/// The File Output machine stays the one a derived file preset saves
/// through once its Format is HPGL: the Plan panel shows that machine
/// and plans with the derived preset, as the send does.
#[test]
fn a_derived_file_preset_shows_file_output_after_its_format_turned_hpgl() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("custom.toml"),
        "id = \"custom\"\nname = \"Custom\"\ninherits = \"file-output-gpgl-cameo2\"\n",
    )
    .unwrap();
    let mut seed = None;
    let (_s, mut h) = window(&dir, 1400.0, |s| {
        {
            let mut g = s.lock().unwrap();
            let m = &mut g.machines.list[0];
            m.profile_id = "file-output-hpgl".into();
            seed = Some(m.id.clone());
        }
        run(s, "job.set_plotter", json!({ "id": "custom" }));
    });
    let sn = snap(&mut h);
    let machine = sn.choice.machine.as_ref().expect("no machine shown");
    assert_eq!(Some(&machine.id), seed.as_ref());
    assert_eq!(sn.cut_plotter.as_ref().unwrap().id, "custom");
}

/// A USB machine on a user copy of the Cameo 2 preset (the same model
/// family) sends with the copy: the job settings show the copy's Steady
/// feed, the plotter the send plans with, not the document's preset.
#[test]
fn steady_feed_follows_the_family_copy_a_usb_machine_sends_with() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("my-cameo.toml"),
        "id = \"my-cameo\"\nname = \"My Cameo\"\ninherits = \"silhouette-cameo-2\"\n\n[capabilities]\ntrack_enhancing = false\n",
    )
    .unwrap();
    let (s, mut h) = window(&dir, 1400.0, |s| {
        {
            let mut g = s.lock().unwrap();
            let info = g
                .profiles
                .plotters()
                .into_iter()
                .find(|p| p.id == "my-cameo")
                .unwrap();
            let mut machines =
                flatcraft_engine::machines::Machines::seeded(Some(dir.path().join("output")));
            machines.add_with_serial(&info, false, Some("SER1".into()));
            machines.save(dir.path()).unwrap();
            g.machines = machines;
        }
        run(s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
        steady_material(s);
    });
    let sn = snap(&mut h);
    // The document is on the Cameo 2 preset; the machine is the copy.
    assert_eq!(
        s.lock().unwrap().docs[0].document.job.plotter_id,
        "silhouette-cameo-2"
    );
    let machine = sn.choice.machine.as_ref().unwrap();
    assert_eq!(machine.profile_id, "my-cameo");
    // The window shows what the send plans with.
    let shown = sn.cut_plotter.as_ref().unwrap();
    assert_eq!(shown.id, machine.profile_id);
    assert!(!shown.capabilities.track_enhancing);
    let sent = {
        let g = s.lock().unwrap();
        let doc = g.docs[0].id();
        flatcraft_engine::jobs::send::click(&g, doc, None, None, None, Origin::User).unwrap()
    };
    assert_eq!(sent.machine().profile_id, "my-cameo");
    // The preset the send plans with is the one the window shows.
    assert_eq!(sent.profile().id, shown.id);
    assert_eq!(&shown.capabilities, &sent.profile().capabilities);
    let (value, _) = job::steady_feed_row(sn.material.as_ref().unwrap(), false, Some(shown));
    assert_eq!(value, "Off");
}

/// On a Cameo 4 the job sends no Steady feed, so the Advanced summary
/// never says "on" for it, whatever the material says.
#[test]
fn the_advanced_summary_says_track_off_on_a_cameo_4() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = window(&dir, 1400.0, |s| {
        let info = flatcraft_device::PresetInfo {
            id: "silhouette-cameo-4".into(),
            name: "Cameo 4".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let mut g = s.lock().unwrap();
        let config = g.config_dir.clone();
        let (fresh, written) =
            flatcraft_engine::machines::Machines::update(&config, &g.machines, |m| {
                m.add(&info, true);
            });
        written.unwrap();
        g.machines = fresh;
        drop(g);
        run(s, "job.set_plotter", json!({ "id": "silhouette-cameo-4" }));
        steady_material(s);
    });
    let sn = snap(&mut h);
    assert_eq!(
        sn.choice.machine.as_ref().unwrap().profile_id,
        "silhouette-cameo-4"
    );
    assert!(sn.material.as_ref().unwrap().track_enhancing);
    let summary = job::advanced_summary(&sn);
    assert!(summary.contains("track off"), "{summary}");
    assert!(!plans_steady(&s));
}

/// Scrolled to its end, the inspector's last row stands clear of Go to
/// Prepare: the body ends with `SPACE_8` of room, on top of the gap.
#[test]
fn the_inspector_scrolls_its_last_row_clear_of_go_to_prepare() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    // A text: its inspector is taller than the panel.
    s.lock()
        .unwrap()
        .set_fonts(flatcraft_import::text::library::FontLibrary::shipped());
    let id = run(
        &s,
        "object.text",
        json!({ "text": "Hello maker", "at": { "x": 20, "y": 30 } }),
    )["id"]
        .clone();
    run(&s, "object.select", json!({ "ids": [id] }));
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 600.0], 8, |a| a);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let go = h
        .get_by_role_and_label(Role::Button, job::GO_TO_PREPARE)
        .rect();
    h.hover_at(go.center() - egui::vec2(0.0, 150.0));
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -20000.0),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Trackpad,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_plan();
    let rows = [
        Role::Label,
        Role::Button,
        Role::CheckBox,
        Role::TextInput,
        Role::ComboBox,
        Role::SpinButton,
        Role::Slider,
    ];
    let last = h
        .query_all_by(|n| rows.contains(&n.role()))
        .map(|n| n.rect())
        .filter(|r| {
            r.left() >= go.left() - 1.0 && r.right() <= go.right() + 1.0 && r.bottom() <= go.top()
        })
        .map(|r| r.bottom())
        .fold(f32::NEG_INFINITY, f32::max);
    assert!(
        go.top() - last >= 2.0 * flatcraft::ui::metrics::SPACE_8 - 0.5,
        "the last row ends at {last}, Go to Prepare starts at {}",
        go.top()
    );
}
