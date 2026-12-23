//! Collapsible side panels with summary rails: collapse and open, the
//! summaries, the state dot, the automatic collapse by window width, what
//! the person chose by hand, and the preferences round trip.

mod common;
use common::RunPlan;

use common::*;
use egui::epaint::TextShape;
use egui::{Rect, Shape, vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::rails::{self, Dot, SidePanel};
use flatcraft::ui::{Workspace, prepare};
use flatcraft_engine::prefs::{PanelUser, Preferences};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap();
}

/// Four squares: ids 0..3. The first is selected.
fn four(width: f32) -> (tempfile::TempDir, SharedSession, AppHarness, Vec<u64>) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let ids: Vec<u64> = (0..4).map(|_| import_square(&s)).collect();
    run(&s, "object.select", json!({ "ids": [ids[0]] }));
    let mut h = harness_sized(&dir, s.clone(), [width, 900.0], 8, |a| a);
    to_layout(&mut h);
    h.run_plan();
    (dir, s, h, ids)
}

fn snap(h: &mut AppHarness) -> prepare::Snapshot {
    let ctx = h.ctx.clone();
    prepare::snapshot(app_mut(h), &ctx)
}

fn resize(h: &mut AppHarness, width: f32) {
    h.set_size(vec2(width, 900.0));
    h.run_plan();
}

fn has(h: &AppHarness, label: &str) -> bool {
    h.query_by_label_contains(label).is_some()
}

fn rail_open(h: &AppHarness, panel: &str) -> bool {
    has(h, &format!("Open the {panel} panel"))
}

fn collapse_button(h: &AppHarness, panel: &str) -> bool {
    has(h, &format!("Collapse the {panel} panel"))
}

#[test]
fn each_panel_collapses_and_opens() {
    let (_d, _s, mut h, _) = four(1400.0);
    for panel in ["Objects", "Object and Job"] {
        assert!(collapse_button(&h, panel), "{panel} is open at 1400 pt");
        h.get_by_label(&format!("Collapse the {panel} panel"))
            .click();
        h.run_plan();
        assert!(rail_open(&h, panel), "{panel} is a rail now");
        assert!(!collapse_button(&h, panel));
        h.get_by_label_contains(&format!("Open the {panel} panel"))
            .click();
        h.run_plan();
        assert!(collapse_button(&h, panel), "{panel} is open again");
    }
    // The Prepare workspace's Plan panel.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(collapse_button(&h, "Plan"));
    h.get_by_label("Collapse the Plan panel").click();
    h.run_plan();
    assert!(rail_open(&h, "Plan"));
    h.get_by_label_contains("Open the Plan panel").click();
    h.run_plan();
    assert!(collapse_button(&h, "Plan"));
}

#[test]
fn objects_summary_counts_only_what_is_not_zero() {
    let (_d, s, mut h, ids) = four(1400.0);
    let sum = |h: &mut AppHarness| rails::objects_summary(&snap(h)).parts;
    assert_eq!(sum(&mut h), ["4 objects", "1 selected"]);
    run(&s, "object.select", json!({ "ids": [] }));
    h.run_plan();
    assert_eq!(sum(&mut h), ["4 objects"]);
    run(
        &s,
        "object.set_cut",
        json!({ "ids": [ids[1]], "cut": false }),
    );
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [ids[2]], "visible": false }),
    );
    run(&s, "object.select", json!({ "ids": [ids[0], ids[3]] }));
    h.run_plan();
    assert_eq!(
        sum(&mut h),
        ["4 objects", "2 selected", "1 skipped", "1 hidden"]
    );
    let full = rails::objects_summary(&snap(&mut h)).full();
    assert_eq!(
        full,
        "4 objects \u{b7} 2 selected \u{b7} 1 skipped \u{b7} 1 hidden"
    );
}

#[test]
fn one_object_is_not_plural() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s, false);
    to_layout(&mut h);
    assert_eq!(rails::objects_summary(&snap(&mut h)).parts[0], "1 object");
}

#[test]
fn settings_summary_names_the_selection_and_the_job() {
    let (_d, s, mut h, ids) = four(1400.0);
    let parts = |h: &mut AppHarness| rails::settings_summary(&snap(h), Dot::Ready).parts;
    // The selection as the inspector's heading names it, with its mode,
    // then the job line: plotter, material, mat and strategy.
    let p = parts(&mut h);
    assert_eq!(p[0], "square: Object outlines");
    let job = flatcraft::ui::inspector::job::summary(&snap(&mut h), Dot::Ready, false);
    let plotter = job.plotter_short.clone().unwrap_or(job.plotter.clone());
    assert_eq!(&p[1..], [plotter, job.material, job.mat, job.strategy]);
    // Same mode on two objects, then mixed.
    run(&s, "object.select", json!({ "ids": [ids[0], ids[1]] }));
    h.run_plan();
    assert_eq!(parts(&mut h)[0], "2 objects: Object outlines");
    run(
        &s,
        "object.set_cut_options",
        json!({ "ids": [ids[1]], "mode": "all_lines" }),
    );
    h.run_plan();
    assert_eq!(parts(&mut h)[0], "2 objects: mixed");
    // No selection: the job only.
    run(&s, "object.select", json!({ "ids": [] }));
    h.run_plan();
    let p = parts(&mut h);
    assert_eq!(p.len(), 4, "{p:?}");
    assert!(!p[0].contains(':'), "{p:?}");
}

#[test]
fn cut_summary_names_the_device() {
    let s = rails::cut_summary("Send to File Output", Dot::Ready);
    assert_eq!(s.parts, ["Send to File Output"]);
    assert_eq!(s.full(), "Send to File Output \u{b7} Ready to send");
}

fn both_dots(h: &mut AppHarness) -> (Dot, Dot) {
    let sn = snap(h);
    let prepare = rails::job_dot(&sn, None);
    let ws = app(h).ui.workspace;
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let cut = rails::job_dot(&sn, Some(&app(h).ui.cut));
    app_mut(h).ui.workspace = ws;
    h.run_plan();
    (prepare, cut)
}

#[test]
fn the_dot_says_ready_warning_or_nothing_to_cut() {
    let (_d, s, mut h, ids) = four(1400.0);
    assert_eq!(both_dots(&mut h), (Dot::Ready, Dot::Ready));
    // Hiding or skipping an object is the person's choice: still ready.
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [ids[0]], "visible": false }),
    );
    run(
        &s,
        "object.set_cut",
        json!({ "ids": [ids[1]], "cut": false }),
    );
    h.run_plan();
    assert_eq!(both_dots(&mut h), (Dot::Ready, Dot::Ready));
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [ids[0]], "visible": true }),
    );
    run(
        &s,
        "object.set_cut",
        json!({ "ids": [ids[1]], "cut": true }),
    );
    // One object sticks out of the cutting area: a real problem.
    run(
        &s,
        "object.move",
        json!({ "ids": [ids[3]], "dx_mm": 5000.0 }),
    );
    h.run_plan();
    assert_eq!(both_dots(&mut h), (Dot::Warning, Dot::Warning));
    // Skipping that object solves it.
    run(
        &s,
        "object.set_cut",
        json!({ "ids": [ids[3]], "cut": false }),
    );
    h.run_plan();
    assert_eq!(both_dots(&mut h), (Dot::Ready, Dot::Ready));
    // Nothing left to cut.
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [ids[0], ids[1], ids[2]], "visible": false }),
    );
    h.run_plan();
    assert_eq!(both_dots(&mut h), (Dot::Nothing, Dot::Nothing));
}

/// The first warning that a stencil or a full sheet would always give is no
/// warning: no free spot for the alignment cut keeps the dot green and
/// shows as a fact in Details.
#[test]
fn no_room_for_the_warm_up_cut_is_a_fact_and_no_warning() {
    use flatcraft::ui::cut::{NO_WARM_UP, NO_WARM_UP_CARD, WARM_UP, WARM_UP_CARD};
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("host.toml"),
        "id = \"host\"\nname = \"host\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = { Host = { offset_mm = 0.45, pivot_threshold_deg = 0.0 } }\n",
    )
    .unwrap();
    let s = session(&dir);
    run(&s, "job.set_plotter", json!({ "id": "host" }));
    import_square(&s);
    let frame = r#"<svg xmlns="http://www.w3.org/2000/svg" width="298mm" height="298mm" viewBox="0 0 298 298"><path d="M0 0H298V298H0Z"/></svg>"#;
    let around = s
        .lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": frame, "name": "around" }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "object.move",
        json!({ "ids": [around], "x_mm": 1.0, "y_mm": 1.0 }),
    );
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [around], "visible": false }),
    );
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let hover = |h: &mut AppHarness, value: &str| {
        let at = h.get_by_label(value).rect().center();
        h.hover_at(at);
        for _ in 0..10 {
            h.run_plan();
        }
    };
    let quiet = flatcraft_engine::job::NO_ROOM_TO_ALIGN;
    let job = app(&h).ui.cut.job().unwrap();
    assert!(job.warnings.iter().any(|w| w == quiet), "agents read it");
    assert_eq!(both_dots(&mut h).1, Dot::Ready);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(!has(&h, quiet), "no hint card");
    assert!(h.query_by_label(WARM_UP).is_some());
    hover(&mut h, NO_WARM_UP);
    assert!(has(&h, NO_WARM_UP_CARD));

    // The simulation says it quietly too, and counts no hint.
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::ShowSimulation]);
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
    assert!(!has(&h, quiet), "no hint card");
    assert!(has(&h, flatcraft::ui::cut::NO_WARM_UP_LINE));
    app_mut(&mut h).ui.cut.sim_view = false;

    // With room the same row says how long the cut is.
    run(&s, "object.delete", json!({ "ids": [around] }));
    h.run_plan();
    assert!(h.query_by_label(NO_WARM_UP).is_none());
    hover(&mut h, "4.0 mm");
    assert!(has(&h, WARM_UP_CARD));

    // The simulation has the same name for it.
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::ShowSimulation]);
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
    assert!(has(&h, WARM_UP), "in the legend");
    assert!(!has(&h, "lignment"));
    app_mut(&mut h).ui.cut.sim_view = false;

    // The plotter that steers the blade itself gets no such cut.
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    h.run_plan();
    assert!(h.query_by_label(WARM_UP).is_none());
}

/// Small round corners and dots are what an intricate design is made of:
/// Prepare shows no card about them and the dot stays ready.
#[test]
fn a_design_full_of_small_curves_stays_ready() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut body = String::new();
    for k in 0..12 {
        let x = 10 + k * 7;
        body += &format!(
            r#"<rect x="{x}" y="20" width="4" height="3" rx="0.2"/><circle cx="{x}" cy="40" r="0.2"/>"#
        );
    }
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"#
    );
    run(
        &s,
        "object.import_svg",
        json!({ "svg": svg, "name": "dense" }),
    );
    let mut h = harness_sized(&dir, s, [1400.0, 900.0], 8, |a| a);
    h.run_plan();
    assert_eq!(both_dots(&mut h), (Dot::Ready, Dot::Ready));
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert_eq!(app(&h).ui.cut.job().unwrap().warnings, Vec::<String>::new());
    assert!(!has(&h, "tighter than"));
}

#[test]
fn the_job_tells_choices_from_problems_and_nothing_to_cut() {
    let (_d, s, mut h, ids) = four(1400.0);
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [ids[0]], "visible": false }),
    );
    h.run_plan();
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let job = app(&h).ui.cut.job().unwrap();
    assert_eq!(job.warnings.len(), 1);
    assert_eq!(job.choice_warnings, 1);
    assert_eq!(job.problem_warnings(), 0);
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [ids[1], ids[2], ids[3]], "visible": false }),
    );
    h.run_plan();
    assert!(app(&h).ui.cut.plan.as_ref().unwrap().is_err());
    assert!(app(&h).ui.cut.nothing_to_cut);
    run(
        &s,
        "object.set_visible",
        json!({ "ids": [ids[1]], "visible": true }),
    );
    h.run_plan();
    assert!(!app(&h).ui.cut.nothing_to_cut);
}

#[test]
fn small_windows_collapse_the_panels_on_their_own() {
    // Objects folds first: the right panel holds the job and Send.
    const { assert!(rails::LEFT_BELOW > rails::RIGHT_BELOW) };
    let (_d, _s, mut h, _) = four(1200.0);
    assert!(rail_open(&h, "Objects"), "left: below 1240 pt");
    assert!(
        collapse_button(&h, "Object and Job"),
        "right: 1200 pt is above 1100 pt"
    );
    resize(&mut h, 1000.0);
    assert!(rail_open(&h, "Object and Job"), "right: below 1100 pt");
    assert!(rail_open(&h, "Objects"));
    resize(&mut h, 1400.0);
    assert!(collapse_button(&h, "Object and Job"), "they open again");
    assert!(collapse_button(&h, "Objects"));
}

#[test]
fn the_cut_panel_follows_the_right_threshold() {
    let (_d, _s, mut h, _) = four(1000.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(rail_open(&h, "Plan"));
    resize(&mut h, 1400.0);
    assert!(collapse_button(&h, "Plan"));
}

#[test]
fn a_hand_set_state_wins_over_the_width() {
    let (_d, s, mut h, _) = four(1000.0);
    let prefs = |s: &SharedSession| s.lock().unwrap().prefs.clone();
    // Opened by hand in a narrow window: stays open at 900 and 1400 pt.
    h.get_by_label_contains("Open the Object and Job panel")
        .click();
    h.run_plan();
    assert_eq!(prefs(&s).panel_settings, PanelUser::Open);
    resize(&mut h, 900.0);
    assert!(collapse_button(&h, "Object and Job"));
    resize(&mut h, 1400.0);
    assert!(collapse_button(&h, "Object and Job"));
    // Collapsed by hand in a wide window: stays collapsed.
    h.get_by_label("Collapse the Objects panel").click();
    h.run_plan();
    resize(&mut h, 1600.0);
    assert!(rail_open(&h, "Objects"));
    assert_eq!(prefs(&s).panel_objects, PanelUser::Collapsed);
}

#[test]
fn a_choice_the_width_would_make_anyway_follows_the_width_again() {
    let (_d, s, mut h, _) = four(1400.0);
    let prefs = |s: &SharedSession| s.lock().unwrap().prefs.clone();
    // Wide window: collapse, then open again: no choice is left.
    h.get_by_label("Collapse the Objects panel").click();
    h.run_plan();
    assert_eq!(prefs(&s).panel_objects, PanelUser::Collapsed);
    h.get_by_label_contains("Open the Objects panel").click();
    h.run_plan();
    assert_eq!(prefs(&s).panel_objects, PanelUser::None);
    resize(&mut h, 900.0);
    assert!(rail_open(&h, "Objects"), "it follows the width again");
    // Narrow window: open by hand, then collapse again: no choice either.
    h.get_by_label_contains("Open the Objects panel").click();
    h.run_plan();
    assert_eq!(prefs(&s).panel_objects, PanelUser::Open);
    h.get_by_label("Collapse the Objects panel").click();
    h.run_plan();
    assert_eq!(prefs(&s).panel_objects, PanelUser::None);
    resize(&mut h, 1400.0);
    assert!(collapse_button(&h, "Objects"));
    // The ribbon toggle does the same.
    let st = &mut app_mut(&mut h).ui.prepare.panels;
    st.toggle(SidePanel::Settings);
    st.toggle(SidePanel::Settings);
    assert_eq!(st.user(SidePanel::Settings), PanelUser::None);
}

#[test]
fn the_ribbon_toggles_act_on_the_same_state() {
    let (_d, _s, mut h, _) = four(1400.0);
    let toggle = |h: &mut AppHarness, id: &str| {
        let sn = snap(h);
        let tool = flatcraft::ui::tools::TOOLS
            .iter()
            .find(|t| t.id == id)
            .unwrap();
        let mut actions = Vec::new();
        tool.run(&sn, &mut app_mut(h).ui.prepare, &mut actions);
        let checked = tool.selected(&app(h).ui.prepare);
        h.run_plan();
        checked
    };
    assert_eq!(toggle(&mut h, "panel.settings"), Some(false));
    assert!(rail_open(&h, "Object and Job"));
    assert_eq!(toggle(&mut h, "panel.objects"), Some(false));
    assert!(rail_open(&h, "Objects"));
    // The rail's choice shows in the toggle too.
    h.get_by_label_contains("Open the Objects panel").click();
    h.run_plan();
    assert!(collapse_button(&h, "Objects"));
    let tool = flatcraft::ui::tools::TOOLS
        .iter()
        .find(|t| t.id == "panel.objects")
        .unwrap();
    assert_eq!(tool.selected(&app(&h).ui.prepare), Some(true));
    // Narrow window: the toggle shows what is on screen, and a press opens.
    resize(&mut h, 900.0);
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(SidePanel::Settings, false);
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .toggle(SidePanel::Settings);
    h.run_plan();
    assert!(rail_open(&h, "Object and Job"));
}

#[test]
fn the_choices_round_trip_in_the_preferences() {
    let (dir, s, mut h, _) = four(1400.0);
    h.get_by_label("Collapse the Object and Job panel").click();
    h.run_plan();
    let stored = Preferences::read(dir.path()).unwrap();
    assert_eq!(stored.panel_settings, PanelUser::Collapsed);
    assert_eq!(stored.panel_objects, PanelUser::None);
    // A new window starts as it was.
    let panels = rails::Panels::from_prefs(&stored);
    assert!(panels.collapsed(SidePanel::Settings));
    assert!(!panels.collapsed(SidePanel::Objects));
    drop(h);
    let h2 = harness(&dir, s, false);
    assert!(app(&h2).ui.prepare.panels.collapsed(SidePanel::Settings));
    // The fourth and the fifth panel keep their choice too.
    let mut p4 = Preferences::default();
    rails::Panels::write(
        [
            PanelUser::None,
            PanelUser::None,
            PanelUser::None,
            PanelUser::Open,
            PanelUser::Collapsed,
            PanelUser::None,
            PanelUser::Collapsed,
            PanelUser::Open,
            PanelUser::Collapsed,
        ],
        &mut p4,
    );
    assert_eq!(p4.panel_machines, PanelUser::Open);
    assert!(!rails::Panels::from_prefs(&p4).collapsed(SidePanel::Machines));
    assert_eq!(p4.panel_cut, PanelUser::None);
    assert_eq!(p4.panel_jobs, PanelUser::Collapsed);
    assert!(rails::Panels::from_prefs(&p4).collapsed(SidePanel::Jobs));
    assert_eq!(p4.panel_machine_list, PanelUser::Collapsed);
    assert!(rails::Panels::from_prefs(&p4).collapsed(SidePanel::MachineList));
    assert_eq!(p4.panel_material_details, PanelUser::Open);
    assert_eq!(p4.panel_material, PanelUser::Collapsed);
    assert!(rails::Panels::from_prefs(&p4).collapsed(SidePanel::Material));
    // Older files without the keys read as "none".
    let p: Preferences = toml::from_str("theme = \"Dark\"").unwrap();
    assert_eq!(p.panel_objects, PanelUser::None);
}

/// The details of Materials fold below 1100 pt; the rail opens them again.
#[test]
fn the_material_details_fold_in_a_narrow_window() {
    let mut p = rails::Panels::default();
    for (w, folded) in [
        (900.0, true),
        (1099.0, true),
        (1100.0, false),
        (1700.0, false),
    ] {
        p.window_w = w;
        assert_eq!(p.collapsed(SidePanel::MaterialDetails), folded, "{w}");
    }
    let dir = tempfile::tempdir().unwrap();
    let s = common::session(&dir);
    let mut h = common::harness_sized(&dir, s, [1000.0, 900.0], 8, |a| a);
    app_mut(&mut h).ui.workspace = flatcraft::ui::Workspace::Materials;
    app_mut(&mut h).ui.materials.selected = Some("vellum".into());
    h.run_plan();
    // The rail names the material.
    assert!(common::painted_texts(&h).iter().any(|t| t == "Vellum"));
    h.get_by_label("Open the material details. Vellum").click();
    h.run_plan();
    h.get_by_label("Collapse the material details");
}

/// The Material card of Prepare folds below 1240 pt; the rail opens it, and
/// Send stays in reach in the smallest window, also with the card open.
#[test]
fn the_material_card_folds_in_a_narrow_window() {
    use egui::accesskit::Role;
    let mut p = rails::Panels::default();
    for (w, folded) in [
        (900.0, true),
        (1239.0, true),
        (1240.0, false),
        (1700.0, false),
    ] {
        p.window_w = w;
        assert_eq!(p.collapsed(SidePanel::Material), folded, "{w}");
    }
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_sized(&dir, s, flatcraft::ui::MIN_WINDOW, 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let send = |h: &AppHarness| {
        let b = h.get_by_role_and_label(Role::Button, "Send to File Output");
        assert!(!b.accesskit_node().is_disabled(), "Send can be pressed");
        b.rect()
    };
    let at = send(&h);
    assert!(rail_open(&h, "Material"));
    // The rail names the material.
    assert!(
        common::painted_texts(&h)
            .iter()
            .any(|t| t.starts_with("Copy paper"))
    );
    h.get_by_label_contains("Open the Material panel").click();
    h.run_plan();
    assert!(collapse_button(&h, "Material"));
    assert_eq!(send(&h), at, "Send does not move");
    let canvas = app(&h).ui.cut.canvas_rect;
    assert!(canvas.contains_rect(at), "{at:?} in {canvas:?}");
    assert!(canvas.width() >= 600.0, "{canvas:?}");
}

/// The Details panel of the Journal stays open in the smallest window;
/// only the person folds it, and the choice is stored.
#[test]
fn the_details_panel_folds_only_by_hand() {
    let mut p = rails::Panels::default();
    p.window_w = 900.0;
    assert_eq!(flatcraft::ui::MIN_WINDOW[0], rails::JOURNAL_BELOW);
    assert!(!p.collapsed(SidePanel::Journal), "open at 900 pt");
    let stored = Preferences {
        panel_journal: PanelUser::Collapsed,
        ..Preferences::default()
    };
    let mut p = rails::Panels::from_prefs(&stored);
    assert!(p.collapsed(SidePanel::Journal));
    assert_eq!(p.take_changed(), None, "stored already");
    // Settings puts it back to Auto: the window adopts it.
    p.adopt(&Preferences::default());
    assert!(!p.collapsed(SidePanel::Journal));
    assert_eq!(p.take_changed(), None);
    p.set_collapsed(SidePanel::Journal, true);
    let users = p.take_changed().expect("a new choice");
    let mut back = Preferences::default();
    rails::Panels::write(users, &mut back);
    assert_eq!(back, stored);
}

#[test]
fn the_machines_panel_folds_first() {
    assert!(rails::auto_collapsed(SidePanel::Machines, 1599.0));
    assert!(!rails::auto_collapsed(SidePanel::Machines, 1600.0));
    assert!(!rails::auto_collapsed(SidePanel::Objects, 1300.0));
    assert!(rails::auto_collapsed(SidePanel::Machines, 1300.0));
}

#[test]
fn an_open_tool_card_holds_the_settings_panel_open() {
    let mut p = rails::Panels::default();
    p.window_w = 900.0;
    assert!(p.collapsed(SidePanel::Settings), "a rail at 900 pt");
    p.card_open = true;
    assert!(!p.collapsed(SidePanel::Settings), "open for the card");
    // Even when the person folded it; their choice stays as it was.
    p.card_open = false;
    p.window_w = 1400.0;
    p.set_collapsed(SidePanel::Settings, true);
    p.card_open = true;
    assert!(!p.collapsed(SidePanel::Settings));
    assert_eq!(p.user(SidePanel::Settings), PanelUser::Collapsed);
    p.card_open = false;
    assert!(p.collapsed(SidePanel::Settings));
    // The others do not care.
    p.card_open = true;
    p.window_w = 900.0;
    assert!(p.collapsed(SidePanel::Objects));
    assert!(rails::auto_collapsed(SidePanel::Cut, 1000.0));
}

#[test]
fn a_waiting_start_check_holds_the_jobs_panel_open() {
    let mut p = rails::Panels::default();
    p.window_w = 900.0;
    assert!(p.collapsed(SidePanel::Jobs), "a rail at 900 pt");
    p.jobs_wait = true;
    assert!(!p.collapsed(SidePanel::Jobs), "open while a check waits");
    // Even when the person folded it; their choice stays as it was.
    p.jobs_wait = false;
    p.window_w = 1400.0;
    p.set_collapsed(SidePanel::Jobs, true);
    p.jobs_wait = true;
    assert!(!p.collapsed(SidePanel::Jobs));
    assert_eq!(p.user(SidePanel::Jobs), PanelUser::Collapsed);
    assert!(
        p.take_changed()
            .is_some_and(|u| u[4] == PanelUser::Collapsed)
    );
    // The others do not care.
    p.window_w = 900.0;
    assert!(p.collapsed(SidePanel::Cut));
}

fn rotated(h: &AppHarness) -> Vec<TextShape> {
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            Shape::Text(t) if t.angle.abs() > 1.0 => Some(t),
            _ => None,
        })
        .collect()
}

/// The text of one rail stays inside the rail's own layout: below the
/// arrow and the dot, above the bottom padding, inside its width.
fn assert_text_inside(h: &AppHarness, panel: &str, text: &TextShape, dot: bool) -> Rect {
    let rail = h
        .get_by_label_contains(&format!("Open the {panel} panel"))
        .rect();
    let lay = rails::layout(rail, dot);
    let b = text.visual_bounding_rect();
    let eps = 0.5;
    assert!(
        b.top() >= lay.arrow.bottom() - eps,
        "{b:?} under {:?}",
        lay.arrow
    );
    assert!(
        b.top() >= lay.text_top - eps,
        "{b:?} starts at {}",
        lay.text_top
    );
    if let Some(d) = lay.dot {
        assert!(b.top() > d.y + 4.5, "{b:?} clear of the dot at {d:?}");
    }
    assert!(
        b.bottom() <= lay.text_top + lay.text_len + eps,
        "{b:?} ends at {}",
        lay.text_top + lay.text_len
    );
    assert!(b.left() >= rail.left() - eps && b.right() <= rail.right() + eps);
    // Right under the arrow: the text block starts at the top.
    assert!(
        b.top() <= lay.text_top + eps,
        "{b:?} starts right under the arrow"
    );
    b
}

#[test]
fn rail_text_is_turned_and_stays_inside_the_rail() {
    let (_d, _s, h, _) = four(900.0);
    let shapes = rotated(&h);
    assert_eq!(shapes.len(), 3, "one text per rail");
    let left = shapes
        .iter()
        .find(|t| t.angle < 0.0)
        .expect("left rail reads bottom to top");
    let right = shapes
        .iter()
        .find(|t| t.angle > 0.0 && t.galley.text() != "Machines")
        .expect("right rail reads top to bottom");
    let machines = shapes
        .iter()
        .find(|t| t.angle > 0.0 && t.galley.text() == "Machines")
        .expect("the Machines rail reads top to bottom");
    assert!(left.galley.text().starts_with("4 objects"));
    assert!(right.galley.text().starts_with("square: Object outlines"));
    assert!(!left.galley.text().ends_with("..."), "it fits whole");
    assert_text_inside(&h, "Objects", left, false);
    assert_text_inside(&h, "Object and Job", right, true);
    assert_text_inside(&h, "Machines", machines, false);
}

#[test]
fn a_long_summary_ends_in_dots_and_never_runs_past_the_rail() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for _ in 0..3 {
        import_square(&s);
    }
    run(&s, "object.select", json!({ "ids": [] }));
    // A short window: the summaries do not fit and are cut.
    let mut h = harness_sized(&dir, s, [900.0, 260.0], 8, |a| a);
    to_layout(&mut h);
    h.run_plan();
    let shapes = rotated(&h);
    assert_eq!(shapes.len(), 3, "Objects, Machines, Object and Job");
    let right = shapes
        .iter()
        .find(|t| t.angle > 0.0 && t.galley.text() != "Machines")
        .unwrap();
    let text = right.galley.text();
    assert!(text.ends_with("..."), "{text}");
    let b = assert_text_inside(&h, "Object and Job", right, true);
    let lay = rails::layout(
        h.get_by_label_contains("Open the Object and Job panel")
            .rect(),
        true,
    );
    // It uses the room it has, to within one character.
    assert!(
        b.height() > lay.text_len - 12.0,
        "{b:?} of {}",
        lay.text_len
    );
    let left = shapes.iter().find(|t| t.angle < 0.0).unwrap();
    assert_text_inside(&h, "Objects", left, false);
    // The tooltip and the name still hold everything, to the strategy.
    let sum = rails::settings_summary(&snap(&mut h), Dot::Ready);
    assert!(has(&h, sum.parts.last().unwrap()), "{sum:?}");
}

#[test]
fn an_open_tool_card_keeps_the_canvas_usable_at_900() {
    let (_d, _s, mut h, _) = four(900.0);
    let sn = snap(&mut h);
    flatcraft::ui::arrange::open(
        &mut app_mut(&mut h).ui.prepare,
        &sn,
        flatcraft::ui::arrange::PanelKind::MoveCopy,
    );
    h.run_plan();
    assert!(app(&h).ui.prepare.panel.is_some());
    // The card sits on top of the inspector: the Object and Job panel opens
    // for it, and no third column takes the canvas' room.
    assert!(rail_open(&h, "Objects") && collapse_button(&h, "Object and Job"));
    let w = app(&h).ui.prepare.canvas_rect.width();
    assert!(w > 450.0, "the canvas is {w} pt wide");
    resize(&mut h, 1200.0);
    assert!(collapse_button(&h, "Object and Job"));
    assert!(app(&h).ui.prepare.canvas_rect.width() > 600.0);
}

#[test]
fn the_ribbon_toggle_knows_about_an_open_tool_card_in_the_same_frame() {
    let (_d, _s, mut h, _) = four(1000.0);
    let tool = flatcraft::ui::tools::TOOLS
        .iter()
        .find(|t| t.id == "panel.settings")
        .unwrap();
    assert_eq!(tool.selected(&app(&h).ui.prepare), Some(false));
    let sn = snap(&mut h);
    flatcraft::ui::arrange::open(
        &mut app_mut(&mut h).ui.prepare,
        &sn,
        flatcraft::ui::arrange::PanelKind::MoveCopy,
    );
    h.step();
    // The frame has set card_open before the ribbon asked.
    assert!(app(&h).ui.prepare.panels.card_open);
    assert_eq!(tool.selected(&app(&h).ui.prepare), Some(true));
}

const THIN_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="100" y="20" width="50" height="0.0001"/></svg>"#;

/// The colour of the state dot painted in a rail, if one is there.
fn dot_colour(h: &AppHarness) -> Option<egui::Color32> {
    painted(h).into_iter().find_map(|s| match s {
        Shape::Circle(c) if (c.radius - 4.5).abs() < 0.01 => Some(c.fill),
        _ => None,
    })
}

#[test]
fn a_collapsed_prepare_rail_shows_the_dot_of_the_cut_plan() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(
        &s,
        "object.import_svg",
        json!({ "svg": THIN_SVG, "name": "thin" }),
    );
    let mut h = harness_sized(&dir, s, [1000.0, 900.0], 8, |a| a);
    to_layout(&mut h);
    h.run_plan();
    assert!(rail_open(&h, "Object and Job"));
    let t = app(&h).tokens;
    // The job builder warns that a filled path is too thin to cut.
    let prepare = dot_colour(&h).expect("a dot on the collapsed rail");
    assert_eq!(prepare, t.warn);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    let sn = snap(&mut h);
    assert_eq!(rails::job_dot(&sn, Some(&app(&h).ui.cut)), Dot::Warning);
    // With the panel open Prepare does not build the job, the snapshot
    // rule is used.
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    resize(&mut h, 1400.0);
    assert!(collapse_button(&h, "Object and Job"));
}

#[test]
fn the_rail_dot_does_not_rebuild_the_job_during_a_drag_or_nudge() {
    use flatcraft::ui::prepare::{Drag, Nudge};
    let (_d, s, mut h, ids) = four(1000.0);
    assert!(rail_open(&h, "Object and Job"));
    let plan = |h: &AppHarness| app(h).ui.cut.job().expect("a plan");
    let first = plan(&h);
    let change = |h: &mut AppHarness, dx: f64| {
        run(&s, "object.move", json!({ "ids": [ids[0]], "dx_mm": dx }));
        h.run_plan();
    };
    // A nudge burst: the plan input changed, nothing is built.
    app_mut(&mut h).ui.prepare.nudge = Some(Nudge {
        doc_id: s.lock().unwrap().doc().id(),
        ids: vec![ids[0]],
        burst: 1,
        last: std::time::Instant::now(),
    });
    change(&mut h, 1.0);
    assert!(
        std::sync::Arc::ptr_eq(&first, &plan(&h)),
        "no rebuild in a burst"
    );
    // A drag: the same.
    app_mut(&mut h).ui.prepare.nudge = None;
    app_mut(&mut h).ui.prepare.drag = Some(Drag::Pan);
    change(&mut h, 1.0);
    assert!(
        std::sync::Arc::ptr_eq(&first, &plan(&h)),
        "no rebuild in a drag"
    );
    // After the drag it is built once, with the changes of both.
    app_mut(&mut h).ui.prepare.drag = None;
    h.run_plan();
    let after = plan(&h);
    assert!(
        !std::sync::Arc::ptr_eq(&first, &after),
        "rebuilt after release"
    );
    h.run_plan();
    assert!(std::sync::Arc::ptr_eq(&after, &plan(&h)), "once");
}

/// The workspace's main action is visible at every window size: at the
/// smallest window the Plan panel is a rail, yet Send (with its line) sits
/// whole on the canvas, "Back to the job" too in the simulation view, and
/// Prepare's Import stays in the ribbon.
#[test]
fn the_main_action_is_visible_at_the_smallest_window() {
    use egui::accesskit::Role;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_sized(&dir, s, flatcraft::ui::MIN_WINDOW, 8, |a| a);
    let screen = h.ctx.content_rect();
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(
        rail_open(&h, "Plan"),
        "the panel folds at the smallest size"
    );
    let canvas = app(&h).ui.cut.canvas_rect;
    let send = h.get_by_role_and_label(Role::Button, "Send to File Output");
    assert!(
        canvas.contains_rect(send.rect()),
        "{:?} in {canvas:?}",
        send.rect()
    );
    assert!(screen.contains_rect(send.rect()));
    assert!(!send.accesskit_node().is_disabled(), "Send can be pressed");
    h.get_by_label(flatcraft::ui::cut::READY_FILE);
    let block = h.get_by_label(flatcraft::ui::cut::COMPACT_SEND).rect();
    // In the bottom-right corner, clear of the mat's top-left.
    assert!(block.min.x > canvas.center().x && block.min.y > canvas.center().y);
    // It clicks.
    send.click();
    h.run_plan();
    assert!(
        app(&h)
            .ui
            .toasts
            .last()
            .is_some_and(|t| t.text.starts_with("Sent!"))
    );
    // The simulation view keeps its way back.
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::ShowSimulation]);
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
    let back = h.get_by_role_and_label(Role::Button, flatcraft::ui::cut::BACK_TO_JOB);
    assert!(screen.contains_rect(back.rect()));
    h.get_by_role_and_label(Role::Button, "Send to File Output");
    back.click();
    h.run_plan();
    assert!(!app(&h).ui.cut.sim_view);
    // With the panel open again the compact block goes away.
    resize(&mut h, 1400.0);
    assert!(h.query_by_label(flatcraft::ui::cut::COMPACT_SEND).is_none());
    // Prepare: Import stays in the ribbon at the smallest size.
    h.set_size(egui::Vec2::from(flatcraft::ui::MIN_WINDOW));
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    let import = h.get_by_label("Import").rect();
    assert!(screen.contains_rect(import), "{import:?}");
}

/// The Machines panel opened by hand in the smallest window takes room
/// from the canvas, yet the compact Send stays whole on the canvas,
/// inside the window and under nothing.
#[test]
fn send_stays_reachable_at_the_smallest_window_with_machines_open() {
    use egui::accesskit::Role;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_sized(&dir, s, flatcraft::ui::MIN_WINDOW, 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(rail_open(&h, "Machines"), "folded at the smallest size");
    app_mut(&mut h).set_machines_open(true);
    h.run_plan();
    assert!(collapse_button(&h, "Machines"), "opened by hand");
    let screen = h.ctx.content_rect();
    let canvas = app(&h).ui.cut.canvas_rect;
    let panel = app(&h).ui.machines.rect.expect("the panel shows");
    let send = h.get_by_role_and_label(Role::Button, "Send to File Output");
    let r = send.rect();
    assert!(canvas.contains_rect(r), "{r:?} in {canvas:?}");
    assert!(screen.contains_rect(r), "{r:?} in {screen:?}");
    assert!(!panel.intersects(r), "{panel:?} covers {r:?}");
    assert!(!send.accesskit_node().is_disabled(), "Send can be pressed");
}

/// In a narrow window the Plan panel is a rail, so the compact Send's
/// reason points at the panel on the right, not at cards "above". Its
/// line keeps one height, so the button does not move when the reason
/// changes.
#[test]
fn the_compact_send_points_at_the_cut_panel_and_does_not_jump() {
    use egui::accesskit::Role;
    use flatcraft::ui::cut;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s.clone(), flatcraft::ui::MIN_WINDOW, 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    // Nothing to send yet.
    h.get_by_label(cut::COMPACT_NOTHING_TO_SEND);
    assert!(h.query_by_label(cut::NOTHING_TO_SEND).is_none());
    let empty = h
        .get_by_role_and_label(Role::Button, "Send to File Output")
        .rect();
    // Ready: a shorter line, the same place.
    import_square(&s);
    h.run_plan();
    h.get_by_label(cut::READY_FILE);
    let ready = h
        .get_by_role_and_label(Role::Button, "Send to File Output")
        .rect();
    assert_eq!(empty, ready);
    assert_eq!(cut::compact_reason(cut::FIX_FIRST), cut::COMPACT_FIX_FIRST);
    for t in [cut::COMPACT_FIX_FIRST, cut::COMPACT_NOTHING_TO_SEND] {
        assert!(!t.contains("above") && !t.contains('\u{2014}'), "{t}");
    }
}

/// The notices over the canvas never cover the compact Send block, at
/// any width: across from it they stack above it.
#[test]
fn notices_never_cover_the_compact_send() {
    use flatcraft::ui::toasts::{Toast, stack_rect};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_sized(&dir, s, flatcraft::ui::MIN_WINDOW, 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    for w in [900.0, 760.0, 640.0, 520.0] {
        h.set_size(egui::vec2(w, 600.0));
        app_mut(&mut h).ui.toasts.clear();
        for text in ["first", "second", "third"] {
            app_mut(&mut h).toast(Toast::info(text));
        }
        h.run_plan();
        h.run_plan();
        let block = app(&h)
            .ui
            .cut
            .compact_send_rect
            .expect("the compact Send shows");
        let stack = stack_rect(&h.ctx).expect("the notices show");
        assert!(!stack.intersects(block), "{w}: {stack:?} covers {block:?}");
    }
}
