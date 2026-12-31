//! Mirror for iron-on in the window: the Prepare canvas stays the right
//! way round, the Cut workspace asks once, and the Cut bar's Mirror group
//! changes the answer, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use std::time::{Duration, Instant};

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::collapse;
use flatcraft::ui::cut_bar::{self, BarGroup};
use flatcraft_core::document::Mirror;
use flatcraft_engine::mirror;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

/// An L, 30 x 20 mm: not the same when flipped.
const ELL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="20mm" viewBox="0 0 30 20"><path d="M0 0H10V10H30V20H0Z"/></svg>"#;

fn run(s: &SharedSession, cmd: &str, params: serde_json::Value) -> serde_json::Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

/// An L on iron-on vinyl, and the harness, in Prepare.
pub(crate) fn iron_on_ell(material: &str) -> (tempfile::TempDir, SharedSession, AppHarness, u64) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = run(
        &s,
        "object.import_svg",
        json!({ "svg": ELL, "name": "ell" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "x_mm": 40.0, "y_mm": 30.0 }),
    );
    run(&s, "job.set_material", json!({ "id": material }));
    let h = harness_sized(&dir, s.clone(), [1400.0, 1000.0], 8, |a| a);
    (dir, s, h, id)
}

pub(crate) fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
}

fn snapshot(h: &mut AppHarness) -> flatcraft::ui::prepare::Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot_with(app_mut(h), &ctx, true)
}

fn job_mirror(s: &SharedSession) -> Option<Mirror> {
    s.lock().unwrap().doc().document.job.mirror
}

/// Steps frames until `found` holds; fails after a few seconds.
fn wait(h: &mut AppHarness, what: &str, found: impl Fn(&AppHarness) -> bool) {
    let start = Instant::now();
    while !found(h) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{what} did not show"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn no_tooltip_delay(h: &mut AppHarness) {
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
}

fn shows(h: &AppHarness, text: &str) -> bool {
    h.query_by_label_contains(text).is_some()
}

/// Whether the bar's Mirror button showing `label` is pressed.
fn pressed(h: &AppHarness, label: &str) -> bool {
    h.get_by_label(&cut_bar::mirror_name(label))
        .accesskit_node()
        .toggled()
        == Some(egui::accesskit::Toggled::True)
}

/// The middle of the bar's Mirror button showing `label`.
fn bar_button(h: &AppHarness, label: &str) -> egui::Pos2 {
    let name = cut_bar::mirror_name(label);
    h.get_by_label(&name).rect().center()
}

/// Clicks the bar's Mirror button showing `label`.
fn click_bar(h: &mut AppHarness, label: &str) {
    let name = cut_bar::mirror_name(label);
    h.get_by_label(&name).click();
    h.run_plan();
}

#[test]
fn canvas_stays_right_way_round() {
    let (_d, s, mut h, id) = iron_on_ell("heat-transfer-vinyl");
    run(&s, "job.set_mirror", json!({ "mirror": "layout" }));
    h.run_plan();
    // Prepare draws the document as it is.
    let snap = snapshot(&mut h);
    let o = snap.objects.iter().find(|o| o.id == id).unwrap();
    assert!(!o.transform.mirror);
    // The Cut workspace plans the flipped cut, but the document, the
    // objects it draws and the canvas's own input stay unflipped.
    to_cut(&mut h);
    let snap = snapshot(&mut h);
    let flipped = |r: &Option<Result<flatcraft_engine::job::JobInput, _>>| {
        let input = r.as_ref().unwrap().as_ref().unwrap();
        input
            .objects
            .iter()
            .find(|o| o.id.0 == id)
            .unwrap()
            .transform
            .mirror
    };
    assert!(flipped(&snap.step_input), "the plan is of the flipped cut");
    assert!(!flipped(&snap.job_input), "the canvas input stays");
    assert!(
        !snap
            .objects
            .iter()
            .find(|o| o.id == id)
            .unwrap()
            .transform
            .mirror
    );
    let doc_mirror = s
        .lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.id.0 == id)
        .unwrap()
        .transform
        .mirror;
    assert!(!doc_mirror);
    // The objects under the toolpaths flip with the cut, in place: the
    // line is the middle of the L's cut box.
    let flip = snap.place.flip.as_ref().expect("the cut flips");
    let x = flip.axes[&flatcraft_core::document::ObjectId(id)];
    assert!((x - 55.0).abs() < 0.5, "{x}");
    // Back in Prepare, the objects are as they are.
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    let snap = snapshot(&mut h);
    assert!(snap.place.flip.is_none());
}

#[test]
fn question_card_sets_mirror_and_preview_flips() {
    let (_d, s, mut h, _) = iron_on_ell("heat-transfer-vinyl");
    no_tooltip_delay(&mut h);
    to_cut(&mut h);
    wait_for_workers(&mut h);
    assert!(shows(&h, mirror::QUESTION));
    // Send waits for the answer, and its card says why.
    let snap = snapshot(&mut h);
    assert_eq!(
        flatcraft::ui::cut::send_gate(&app(&h).ui.cut, &snap),
        Err(mirror::CHOOSE_FIRST)
    );
    let send = h.get_by_role_and_label(Role::Button, "Send to File Output");
    assert!(send.accesskit_node().is_disabled());
    send.hover();
    wait(&mut h, "Send's reason", |h| shows(h, mirror::CHOOSE_FIRST));
    // Not mirrored yet.
    assert_eq!(app(&h).ui.cut.job().unwrap().cut_mirror, None);
    // The usual choice is marked, and every choice has its card.
    for (label, card) in [
        (cut_bar::MIRROR_USUAL, cut_bar::MIRROR_LAYOUT_CARD),
        (cut_bar::MIRROR_EACH_GROUP, cut_bar::MIRROR_EACH_GROUP_CARD),
        (cut_bar::MIRROR_OFF, cut_bar::MIRROR_OFF_CARD),
    ] {
        let at = h.get_by_role_and_label(Role::Button, label).rect().center();
        h.hover_at(at);
        wait(&mut h, label, |h| {
            shows(h, &flatcraft::ui::groups::full(card))
        });
    }
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, cut_bar::MIRROR_USUAL)
        .click();
    h.run_plan();
    assert_eq!(job_mirror(&s), Some(Mirror::Layout));
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    assert!(!shows(&h, mirror::QUESTION), "asked once");
    // The preview flips at once: the plan is of the flipped cut.
    wait_for_workers(&mut h);
    wait(&mut h, "the flipped plan", |h| {
        app(h)
            .ui
            .cut
            .job()
            .is_some_and(|j| j.cut_mirror == Some(Mirror::Layout))
    });
    let snap = snapshot(&mut h);
    assert_ne!(
        flatcraft::ui::cut::send_gate(&app(&h).ui.cut, &snap),
        Err(mirror::CHOOSE_FIRST)
    );
    // The Cut bar shows the same answer.
    assert!(pressed(&h, cut_bar::MIRROR_LAYOUT));
}

#[test]
fn other_materials_never_ask_in_the_window() {
    let (_d, s, mut h, _) = iron_on_ell("adhesive-vinyl-permanent");
    to_cut(&mut h);
    wait_for_workers(&mut h);
    assert!(!shows(&h, mirror::QUESTION));
    assert!(pressed(&h, cut_bar::MIRROR_OFF));
    assert!(!pressed(&h, cut_bar::MIRROR_LAYOUT));
    assert_eq!(job_mirror(&s), None);
}

#[test]
fn cut_bar_mirror_group_has_three_choices() {
    // Between Material and Cut order.
    let names: Vec<&str> = cut_bar::GROUPS.iter().map(|g| g.title()).collect();
    assert_eq!(
        names,
        [
            "Machine",
            "Material",
            "Mirror",
            "Cut order",
            "Weeding",
            "Show"
        ]
    );
    assert!(
        BarGroup::Mirror
            .card()
            .contains("Layout canvas stays the right way round")
    );
    // It folds after Cut order and before Material.
    let n = cut_bar::fold_of;
    assert!(n(BarGroup::CutOrder).icons < n(BarGroup::Mirror).icons);
    assert!(n(BarGroup::Mirror).icons < n(BarGroup::Material).icons);
    assert!(n(BarGroup::CutOrder).tile < n(BarGroup::Mirror).tile);
    assert!(n(BarGroup::Mirror).tile < n(BarGroup::Material).tile);

    let (_d, s, mut h, _) = iron_on_ell("heat-transfer-vinyl");
    no_tooltip_delay(&mut h);
    to_cut(&mut h);
    // While the question is open, nothing is pressed and the footer asks.
    for name in [
        cut_bar::MIRROR_OFF,
        cut_bar::MIRROR_LAYOUT,
        cut_bar::MIRROR_EACH_GROUP,
    ] {
        assert!(!pressed(&h, name), "{name}");
    }
    assert!(painted_texts(&h).iter().any(|t| t == cut_bar::CHOOSE_ONE));
    // Every button has its card.
    for (name, card) in [
        (cut_bar::MIRROR_OFF, cut_bar::MIRROR_OFF_CARD),
        (cut_bar::MIRROR_LAYOUT, cut_bar::MIRROR_LAYOUT_CARD),
        (cut_bar::MIRROR_EACH_GROUP, cut_bar::MIRROR_EACH_GROUP_CARD),
    ] {
        let at = bar_button(&h, name);
        h.hover_at(at);
        wait(&mut h, name, |h| {
            shows(h, &flatcraft::ui::groups::full(card))
        });
    }
    // A click answers, one pressed at a time.
    click_bar(&mut h, cut_bar::MIRROR_EACH_GROUP);
    assert_eq!(job_mirror(&s), Some(Mirror::EachGroup));
    assert!(pressed(&h, cut_bar::MIRROR_EACH_GROUP));
    assert!(!pressed(&h, cut_bar::MIRROR_LAYOUT));
    assert!(!painted_texts(&h).iter().any(|t| t == cut_bar::CHOOSE_ONE));
    assert!(!shows(&h, mirror::QUESTION));
    click_bar(&mut h, cut_bar::MIRROR_OFF);
    assert_eq!(job_mirror(&s), Some(Mirror::Off));
    assert!(pressed(&h, cut_bar::MIRROR_OFF));

    // It folds like the others: a footer, icons only, then a tile that
    // opens the three choices.
    let mut tiled = false;
    for width in [1400.0f32, 1024.0, 800.0, 640.0] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        run(
            &s,
            "job.set_material",
            json!({ "id": "heat-transfer-vinyl" }),
        );
        let mut h = harness_sized(&dir, s, [width, 700.0], 8, |a| a);
        to_cut(&mut h);
        assert!(collapse::level(&h.ctx, cut_bar::bar_id()).is_some());
        let footer = h
            .query_by_label(&cut_bar::footer_name(BarGroup::Mirror))
            .is_some();
        let tile = !footer
            && h.query_by_role_and_label(Role::Button, BarGroup::Mirror.title())
                .is_some();
        assert!(footer || tile, "{width}");
        if width >= 1400.0 {
            assert!(footer, "full at {width}");
        }
        if tile {
            tiled = true;
            h.get_by_role_and_label(Role::Button, BarGroup::Mirror.title())
                .click();
            h.run_plan();
            for name in [
                cut_bar::MIRROR_OFF,
                cut_bar::MIRROR_LAYOUT,
                cut_bar::MIRROR_EACH_GROUP,
            ] {
                assert!(
                    h.query_by_label(&cut_bar::mirror_name(name)).is_some(),
                    "{width}: {name}"
                );
            }
        }
    }
    assert!(tiled, "Mirror folds into its tile on a small window");
}

#[test]
fn mirrored_twice_shows_an_info_line_in_cut() {
    let (_d, s, mut h, id) = iron_on_ell("heat-transfer-vinyl");
    run(
        &s,
        "object.mirror",
        json!({ "ids": [id], "axis": "horizontal" }),
    );
    run(&s, "job.set_mirror", json!({ "mirror": "layout" }));
    to_cut(&mut h);
    wait_for_workers(&mut h);
    assert!(shows(&h, &mirror::twice_line(1)));
    run(
        &s,
        "object.mirror",
        json!({ "ids": [id], "axis": "horizontal" }),
    );
    h.run_plan();
    assert!(!shows(&h, &mirror::twice_line(1)));
}

#[test]
fn an_export_machine_says_its_file_is_not_flipped() {
    let (_d, s, mut h, _) = iron_on_ell("heat-transfer-vinyl");
    no_tooltip_delay(&mut h);
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    to_cut(&mut h);
    // It still asks, and says the file is written the right way round.
    assert!(shows(&h, mirror::QUESTION));
    assert!(shows(&h, flatcraft::ui::cut::MIRROR_EXPORT_NOTE));
    // Nothing is flipped in Cut.
    run(&s, "job.set_mirror", json!({ "mirror": "layout" }));
    h.run_plan();
    assert!(snapshot(&mut h).place.flip.is_none());
    // The group's card says so too.
    let snap = snapshot(&mut h);
    assert_eq!(
        cut_bar::card_of(BarGroup::Mirror, &snap),
        cut_bar::MIRROR_EXPORT_CARD
    );
    assert!(!cut_bar::MIRROR_EXPORT_CARD.contains("cut preview"));
    let at = h
        .get_by_label(&cut_bar::footer_name(BarGroup::Mirror))
        .rect()
        .center();
    h.hover_at(at);
    wait(&mut h, "the export card", |h| {
        shows(h, &flatcraft::ui::groups::full(cut_bar::MIRROR_EXPORT_CARD))
    });
}

#[test]
fn a_test_cut_on_its_own_never_waits_for_the_answer() {
    let (_d, s, mut h, ell) = iron_on_ell("heat-transfer-vinyl");
    let pattern = run(&s, "tools.test_patterns", json!({ "tests": ["peel"] }))["id"]
        .as_u64()
        .unwrap();
    to_cut(&mut h);
    let gate = |h: &mut AppHarness| {
        let snap = snapshot(h);
        flatcraft::ui::cut::selected_gate(&app(h).ui.cut, &snap)
    };
    run(&s, "object.select", json!({ "ids": [pattern] }));
    h.run_plan();
    assert_ne!(gate(&mut h), Err(mirror::CHOOSE_FIRST));
    run(&s, "object.select", json!({ "ids": [ell] }));
    h.run_plan();
    assert_eq!(gate(&mut h), Err(mirror::CHOOSE_FIRST));
}

#[test]
fn the_simulation_draws_and_plays_the_flipped_cut() {
    let (_d, s, mut h, _) = iron_on_ell("heat-transfer-vinyl");
    run(&s, "job.set_mirror", json!({ "mirror": "layout" }));
    to_cut(&mut h);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::ShowSimulation]);
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
    let start = Instant::now();
    let run = loop {
        let snap = snapshot(&mut h);
        if let Some(Ok(c)) = app(&h).ui.cut.sim.current(&snap) {
            break c.run.clone();
        }
        assert!(start.elapsed() < Duration::from_secs(20), "no simulation");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    };
    let snap = snapshot(&mut h);
    // It plays the flipped cut, and the objects under the knife are drawn
    // flipped with it (the same flip as the plan's).
    assert_eq!(run.job.cut_mirror, Some(Mirror::Layout));
    assert!(
        snap.place.flip.is_some(),
        "the objects under the knife flip"
    );
}

/// Prepare plans a roll job where a send cuts it, at once after the switch
/// or the default in Settings changed. The canvas's own input stays.
#[test]
fn prepare_plans_the_job_at_the_origin() {
    let (_d, s, mut h, id) = iron_on_ell("copy-paper");
    run(&s, "job.set_media", json!({ "id": "no-mat" }));
    to_cut(&mut h);
    let center = |h: &mut AppHarness| {
        let snap = snapshot(h);
        let at = |r: &Option<Result<flatcraft_engine::job::JobInput, _>>| {
            let input = r.as_ref().unwrap().as_ref().unwrap();
            let o = input.objects.iter().find(|o| o.id.0 == id).unwrap();
            (o.transform.center_mm, input.start)
        };
        let (layout, none) = at(&snap.job_input);
        assert!(none.is_none());
        let (cut, start) = at(&snap.step_input);
        assert_eq!(start, snap.place.start);
        assert_eq!(cut, layout + start.map_or(Default::default(), |m| m.by));
        let step = snap.step_input.unwrap().unwrap();
        let sent = {
            let s = s.lock().unwrap();
            flatcraft_engine::job::JobInput::of_step(&s, snap.active_step).unwrap()
        };
        assert!(step == sent, "the send cuts what Prepare plans");
        start.map(|m| (m.along_mm, m.across_mm))
    };
    assert_eq!(center(&mut h), Some((5.0, 5.0)));
    s.lock().unwrap().prefs.roll_start_gap_mm = 20.0;
    assert_eq!(center(&mut h), Some((20.0, 20.0)));
    wait_for_workers(&mut h);
    wait(&mut h, "the plan at 20 mm", |h| {
        app(h)
            .ui
            .cut
            .job()
            .is_some_and(|j| j.start.is_some_and(|m| m.along_mm == 20.0))
    });
    run(&s, "job.set_start_at_origin", json!({ "distance_mm": 0 }));
    assert_eq!(center(&mut h), Some((0.0, 0.0)));
    run(&s, "job.set_start_at_origin", json!({ "on": false }));
    assert_eq!(center(&mut h), None);
    // In Layout nothing moves.
    run(&s, "job.set_start_at_origin", json!({ "on": true }));
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    assert!(snapshot(&mut h).place.start.is_none());
}
