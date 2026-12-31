//! The "It didn't cut right..." helper in the window: it opens from the
//! Plan panel's Details and the Help menu, shows the engine's checklist for the
//! picked symptom in order, and its buttons run exactly the engine's
//! fixes (job overrides, one undo step each).

use crate::common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::help::HelpItem;
use flatcraft::ui::troubleshoot::{self, LABEL};
use flatcraft_engine::cutlog;
use flatcraft_engine::job::JobInput;
use flatcraft_engine::session::Origin;
use flatcraft_engine::troubleshoot::{Checklist, Symptom, checklist};
use serde_json::json;

fn open_from_send(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    // Details, in the Plan panel (open by default).
    h.get_by_role_and_label(Role::Button, LABEL).click();
    h.run_plan();
}

fn pick(h: &mut AppHarness, symptom: Symptom) {
    h.get_by_role_and_label(Role::Button, symptom.label())
        .click();
    h.run_plan();
}

fn engine_list(s: &flatcraft_mcp::SharedSession, symptom: Symptom) -> Checklist {
    let s = s.lock().unwrap();
    let input = JobInput::of(&s).unwrap();
    let good = s.last_good(s.doc().id());
    checklist(&input, symptom, good.as_ref())
}

fn job_force(s: &flatcraft_mcp::SharedSession) -> Option<u8> {
    s.lock().unwrap().doc().document.job.primary().force
}

#[test]
fn it_opens_under_the_send_button_and_asks_what_happened() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // Nothing to send: the helper is still there, the cut may be older.
    let mut h = harness(&dir, s.clone(), false);
    open_from_send(&mut h);
    assert!(app(&h).ui.troubleshoot.open);
    h.get_by_label(troubleshoot::TITLE);
    h.get_by_label(troubleshoot::ASK);
    for symptom in Symptom::ALL {
        h.get_by_role_and_label(Role::Button, symptom.label());
    }
    // Close keeps nothing open.
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run_plan();
    assert!(!app(&h).ui.troubleshoot.open);
    assert!(h.query_by_label(troubleshoot::ASK).is_none());
}

#[test]
fn each_symptom_shows_the_engine_list_in_order() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    open_from_send(&mut h);
    for symptom in Symptom::ALL {
        pick(&mut h, symptom);
        let list = engine_list(&s, symptom);
        let mut last_y = f32::MIN;
        for (n, it) in list.items.iter().enumerate() {
            let title = format!("{}. {}", n + 1, it.title);
            let node = h.get_by_label(&title);
            let y = node.accesskit_node().bounding_box().unwrap().y0 as f32;
            assert!(y > last_y, "{title} is out of order");
            last_y = y;
            h.get_by_label(&it.message);
        }
    }
}

#[test]
fn force_plus_two_changes_the_job_once_and_undo_takes_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    open_from_send(&mut h);
    pick(&mut h, Symptom::NotThrough);
    let want = engine_list(&s, Symptom::NotThrough);
    let fix = want
        .items
        .iter()
        .flat_map(|i| &i.fixes)
        .find(|f| f.label == "Force +2")
        .unwrap()
        .clone();
    let before = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Force +2").click();
    h.run_plan();
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    assert_eq!(job_force(&s), Some(17));
    // The window ran the engine's fix, with its args.
    assert_eq!(fix.command, "job.set_overrides");
    let step = s.lock().unwrap().doc().document.active_step().0;
    assert_eq!(fix.args, json!({ "force": 17, "step": step }));
    // The material stays.
    let material = {
        let s = s.lock().unwrap();
        let doc = &s.doc().document;
        let mut step = doc.job.primary().clone();
        step.material_id = "copy-paper".into();
        s.resolve_step(doc, &step).unwrap()
    };
    assert_eq!(material.force, 15);
    // The list says the new force.
    h.get_by_label(
        &engine_list(&s, Symptom::NotThrough)
            .items
            .iter()
            .find(|i| i.title == "Force")
            .unwrap()
            .message,
    );
    // Close, then the app bar's Undo.
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Undo").click();
    h.run_plan();
    assert_eq!(job_force(&s), None);
}

#[test]
fn a_fix_at_the_limit_is_dimmed_with_its_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock()
        .unwrap()
        .execute("job.set_overrides", json!({ "force": 33 }), Origin::User)
        .unwrap();
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    open_from_send(&mut h);
    pick(&mut h, Symptom::NotThrough);
    let b = h.get_by_role_and_label(Role::Button, "Force +2");
    assert!(b.accesskit_node().is_disabled());
    b.hover();
    h.run_plan();
    h.get_by_label("Force is at this plotter's maximum, 33. Add a pass, or check the blade depth.");
}

/// The test cut item's button is Cut the test, which does what the test
/// cut card's does: adds the peel test on a free spot and sends only it.
#[test]
fn the_troubleshooter_cuts_the_test() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let square = import_square(&s);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    // The Plan panel's own test cut card has a button of the same name:
    // put that tip away first. Its X folds it to one line, the line's X
    // hides it.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    for _ in 0..2 {
        h.get_by_role_and_label(Role::Button, "Hide this tip")
            .click();
        h.run_plan();
    }
    open_from_send(&mut h);
    pick(&mut h, Symptom::NotThrough);
    let before = undo_len(&s);
    let label = flatcraft::ui::materials::TEST_CUT_BUTTON;
    // The last item: scroll the list down to it first.
    h.get_by_role_and_label(Role::Button, label).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_plan();
    assert_eq!(undo_len(&s), before + 1);
    // The helper closed, so the person sees the send in Cut.
    assert!(!app(&h).ui.troubleshoot.open);
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    let doc = s.lock().unwrap().doc().document.clone();
    let pattern = doc
        .objects
        .iter()
        .find(|o| o.test_pattern.is_some())
        .expect("a peel test was added");
    let tests: Vec<_> = pattern
        .test_pattern
        .as_ref()
        .unwrap()
        .tests
        .iter()
        .copied()
        .collect();
    assert_eq!(tests, [flatcraft_core::test_pattern::PatternTest::Peel]);
    let id = pattern.id.0;
    let out = dir.path().join("output");
    wait_until(&mut h, |a| {
        a.sends.busy() || !out.read_dir().is_ok_and(|mut d| d.next().is_some())
    });
    wait_until(&mut h, |_| {
        !s.lock()
            .unwrap()
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .is_some_and(|o| o.cut_alone)
    });
    let doc = s.lock().unwrap().doc().document.clone();
    assert!(
        doc.get(flatcraft_core::document::ObjectId(id))
            .unwrap()
            .cut_alone
    );
    assert!(
        doc.get(flatcraft_core::document::ObjectId(square))
            .unwrap()
            .cut_enabled,
        "Skip stays as it is"
    );
    // The listing names only the peel test.
    let mut listed = Vec::new();
    for e in std::fs::read_dir(&out).unwrap().flatten() {
        if e.path().extension().is_some_and(|x| x == "txt") {
            let text = std::fs::read_to_string(e.path()).unwrap();
            listed.extend(
                text.lines()
                    .filter_map(|l| l.split("object ").nth(1))
                    .filter_map(|n| n.split(' ').next())
                    .filter_map(|n| n.parse::<u64>().ok()),
            );
        }
    }
    listed.sort_unstable();
    listed.dedup();
    assert_eq!(listed, [id]);
    // The test went through but did not cut right: the helper offers the
    // next test again, and it lands on a fresh spot, not on the cut one.
    // A person looks at the test for longer than Send's short pause.
    app_mut(&mut h).ui.cut.sent_at = None;
    open_from_send(&mut h);
    pick(&mut h, Symptom::NotThrough);
    h.get_by_role_and_label(Role::Button, label).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, label).click();
    h.run_plan();
    let peel_tests = |s: &flatcraft_mcp::SharedSession| -> Vec<(u64, kurbo::Rect)> {
        let st = s.lock().unwrap();
        st.doc()
            .document
            .objects
            .iter()
            .filter(|o| o.test_pattern.is_some())
            .map(|o| (o.id.0, flatcraft_engine::commands::placed_frame(o).unwrap()))
            .collect()
    };
    let both = peel_tests(&s);
    assert_eq!(both.len(), 2, "a second peel test was added");
    let (new, new_page) = *both.iter().find(|(i, _)| *i != id).unwrap();
    let old_page = both.iter().find(|(i, _)| *i == id).unwrap().1;
    let x = old_page.intersect(new_page);
    assert!(
        x.width() <= 0.0 || x.height() <= 0.0,
        "{old_page:?} {new_page:?}"
    );
    wait_until(&mut h, |_| {
        !s.lock()
            .unwrap()
            .doc()
            .document
            .get(flatcraft_core::document::ObjectId(new))
            .is_some_and(|o| o.cut_alone)
    });
}

/// On a full mat the troubleshooter's button opens a new project with the
/// peel test, and nothing is sent.
#[test]
fn the_troubleshooter_tests_in_a_new_project_without_room() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "object.scale",
            json!({ "ids": [id], "width_mm": 270.0, "anchor": "top_left" }),
            Origin::User,
        )
        .unwrap();
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    for _ in 0..2 {
        h.get_by_role_and_label(Role::Button, "Hide this tip")
            .click();
        h.run_plan();
    }
    open_from_send(&mut h);
    pick(&mut h, Symptom::NotThrough);
    let label = flatcraft::ui::materials::TEST_NEW_BUTTON;
    h.get_by_role_and_label(Role::Button, label).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, label).click();
    for _ in 0..3 {
        h.run_plan();
    }
    assert!(!app(&h).ui.troubleshoot.open);
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert!(!app(&h).sends.busy());
    let g = s.lock().unwrap();
    assert_eq!(g.docs.len(), 2);
    assert_eq!(g.docs[0].document.objects.len(), 1, "the design stays");
    assert!(g.doc().document.objects[0].test_pattern.is_some());
    assert!(g.cut_log().entries.is_empty(), "nothing is sent");
}

#[test]
fn the_last_good_cut_shows_with_its_day() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    {
        let mut g = s.lock().unwrap();
        g.execute(
            "job.set_overrides",
            json!({ "force": 14, "passes": 2 }),
            Origin::User,
        )
        .unwrap();
        g.execute("job.send", json!({}), Origin::User).unwrap();
        let id = cutlog::read(dir.path()).entries[0].id.clone();
        let worked = flatcraft_engine::materials::StepAnswer {
            step: 0,
            through: flatcraft_engine::materials::Through::Yes,
            backing: Some(flatcraft_engine::materials::Backing::No),
            something_else: false,
            blade_depth: None,
        };
        g.record_rating(&id, &[worked], "", false).unwrap();
        g.execute("job.set_overrides", json!({ "clear": true }), Origin::User)
            .unwrap();
    }
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    open_from_send(&mut h);
    pick(&mut h, Symptom::NotThrough);
    h.get_by_label("Last good cut with this material: force 14, 2 passes, speed 10.");
    let e = &cutlog::read(dir.path()).entries[0];
    h.get_by_label(&format!("Cut on {}", flatcraft::ui::outcome::day(&e.date)));
    // The worked rating made these values "Your setting": the job already
    // cuts with them, so the button rests, and its card says why.
    let label = "Use these settings";
    h.get_by_role_and_label(Role::Button, label).scroll_to_me();
    h.run_plan();
    let b = h.get_by_role_and_label(Role::Button, label);
    assert!(b.accesskit_node().is_disabled(), "nothing to change");
    b.hover();
    h.run_plan();
    h.get_by_label_contains("This job already cuts with these settings.");
    {
        let g = s.lock().unwrap();
        let doc = &g.doc().document;
        let m = g.resolve_step(doc, doc.job.primary()).unwrap();
        assert_eq!(m.source, flatcraft_materials::ValueSource::Setting);
        assert_eq!((m.speed, m.force, m.passes), (10, 14, 2));
    }

    // Another force by hand: the button puts the last good cut back.
    s.lock()
        .unwrap()
        .execute("job.set_overrides", json!({ "force": 20 }), Origin::User)
        .unwrap();
    h.run_plan();
    assert_eq!(job_force(&s), Some(20));
    pick(&mut h, Symptom::NotThrough);
    h.get_by_role_and_label(Role::Button, label).scroll_to_me();
    h.run_plan();
    let b = h.get_by_role_and_label(Role::Button, label);
    assert!(!b.accesskit_node().is_disabled(), "force 20 is not 14");
    b.click();
    h.run_plan();
    let step = s.lock().unwrap().doc().document.job.primary().clone();
    assert_eq!(
        (step.speed, step.force, step.passes),
        (Some(10), Some(14), Some(2))
    );
}

#[test]
fn the_help_menu_opens_it_from_home() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Help").click();
    h.run_plan();
    h.get_by_label(HelpItem::Troubleshoot.label()).click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert!(app(&h).ui.troubleshoot.open);
    h.get_by_label(troubleshoot::ASK);
    assert_eq!(HelpItem::Troubleshoot.label(), LABEL);
}

#[test]
fn show_me_points_at_the_objects_that_are_not_mirrored() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_material",
            json!({ "id": "heat-transfer-vinyl" }),
            Origin::User,
        )
        .unwrap();
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    open_from_send(&mut h);
    pick(&mut h, Symptom::WrongPlaceOrSize);
    h.get_by_label(troubleshoot::LIKELY);
    h.get_by_role_and_label(Role::Button, "Show me").click();
    h.run_plan();
    assert!(!app(&h).ui.troubleshoot.open, "it leaves for Prepare");
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    let sel: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .selection
        .iter()
        .map(|i| i.0)
        .collect();
    assert_eq!(sel, [id]);
}

#[test]
fn no_em_dash_in_the_helper_texts() {
    for text in [
        troubleshoot::LABEL,
        troubleshoot::TITLE,
        troubleshoot::OPEN_HINT,
        troubleshoot::ASK,
        troubleshoot::CLOSE_HINT,
        troubleshoot::LIKELY,
    ] {
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

#[test]
fn mirror_comes_first_and_its_fix_answers_the_question() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_material",
            json!({ "id": "heat-transfer-vinyl" }),
            Origin::User,
        )
        .unwrap();
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    open_from_send(&mut h);
    pick(&mut h, Symptom::WrongPlaceOrSize);
    h.get_by_label("1. Mirror");
    let before = undo_len(&s);
    h.get_by_role_and_label(Role::Button, "Mirror the whole layout")
        .click();
    h.run_plan();
    assert_eq!(undo_len(&s), before + 1);
    let g = s.lock().unwrap();
    let doc = &g.doc().document;
    assert_eq!(
        doc.job.mirror,
        Some(flatcraft_core::document::Mirror::Layout)
    );
    // Only the cut flips: the design stays the right way round.
    assert!(doc.objects.iter().all(|o| !o.transform.mirror));
    drop(g);
    // Answered: no fix is left, and the list order is back to normal.
    h.run_plan();
    assert!(
        h.query_by_role_and_label(Role::Button, "Mirror the whole layout")
            .is_none()
    );
    h.get_by_label("1. Size");
    assert_eq!(undo_len(&s), before + 1);
}

#[test]
fn the_list_is_made_again_only_when_something_changed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    open_from_send(&mut h);
    pick(&mut h, Symptom::NotThrough);
    let first = app(&h).ui.troubleshoot.builds();
    assert!(first >= 1);
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(
        app(&h).ui.troubleshoot.builds(),
        first,
        "no change, no rebuild"
    );
    h.get_by_role_and_label(Role::Button, "Force +2").click();
    h.run_plan();
    assert_eq!(app(&h).ui.troubleshoot.builds(), first + 1);
    // A material note changes the list without a document change.
    flatcraft_materials::own::save_notes(
        dir.path(),
        &[("copy-paper".to_string(), "Use the blue mat.".to_string())].into(),
    )
    .unwrap();
    s.lock().unwrap().reload_materials();
    h.run_plan();
    h.get_by_label("1. Your notes");
}

#[test]
fn mirror_keeps_an_uneven_design_in_place_in_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (big, small) = {
        let mut g = s.lock().unwrap();
        let panel = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect width="200" height="100"/></svg>"#;
        let dot = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect width="20" height="20"/></svg>"#;
        let big = g
            .execute(
                "object.import_svg",
                json!({ "name": "panel", "svg": panel }),
                Origin::User,
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        g.execute(
            "object.move",
            json!({ "ids": [big], "x_mm": 10.0, "y_mm": 20.0 }),
            Origin::User,
        )
        .unwrap();
        let small = g
            .execute(
                "object.import_svg",
                json!({ "name": "dot", "svg": dot }),
                Origin::User,
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        g.execute(
            "object.move",
            json!({ "ids": [small], "x_mm": 230.0, "y_mm": 60.0 }),
            Origin::User,
        )
        .unwrap();
        g.execute(
            "job.set_material",
            json!({ "id": "heat-transfer-vinyl" }),
            Origin::User,
        )
        .unwrap();
        (big, small)
    };
    let union = |s: &flatcraft_mcp::SharedSession| {
        let v = s
            .lock()
            .unwrap()
            .execute("document.state", json!({}), Origin::User)
            .unwrap();
        v["objects"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| {
                let b = &o["bounds_mm"];
                kurbo::Rect::new(
                    b["x0"].as_f64().unwrap(),
                    b["y0"].as_f64().unwrap(),
                    b["x1"].as_f64().unwrap(),
                    b["y1"].as_f64().unwrap(),
                )
            })
            .reduce(|a, b| a.union(b))
            .unwrap()
    };
    let before = union(&s);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    open_from_send(&mut h);
    pick(&mut h, Symptom::WrongPlaceOrSize);
    h.get_by_role_and_label(Role::Button, "Mirror the whole layout")
        .click();
    h.run_plan();
    let after = union(&s);
    assert!(
        (after.x0 - before.x0).abs() < 1e-6 && (after.x1 - before.x1).abs() < 1e-6,
        "{before:?} vs {after:?}"
    );
    assert!((after.y0 - before.y0).abs() < 1e-6 && (after.y1 - before.y1).abs() < 1e-6);
    let p = s
        .lock()
        .unwrap()
        .execute("job.preview", json!({}), Origin::User)
        .unwrap();
    assert_eq!(p["ready"], true, "{p}");
    assert_eq!(p["mirror"], "layout", "{p}");
    let _ = (big, small);
}

/// With several steps the title names the one the list is about, and the list
/// follows the active step.
#[test]
fn the_helper_names_its_step_and_follows_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let run = |id: &str, params: serde_json::Value| {
        let mut g = s.lock().unwrap();
        g.execute(id, params, Origin::User).unwrap()
    };
    let first = s.lock().unwrap().doc().document.active_step().0;
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    open_from_send(&mut h);
    pick(&mut h, Symptom::NotThrough);
    h.get_by_label(troubleshoot::TITLE);

    run("steps.add", json!({}));
    let second = s.lock().unwrap().doc().document.job.steps[1].id.0;
    for (id, name, material, force) in [
        (first, "Card", "cardstock-light", 21),
        (second, "Paper", "copy-paper", 11),
    ] {
        run("steps.set", json!({ "id": id, "name": name }));
        run("job.set_material", json!({ "id": material, "step": id }));
        run("job.set_overrides", json!({ "force": force, "step": id }));
    }
    for (id, title, force) in [
        (second, "It didn't cut right? - Paper", 11),
        (first, "It didn't cut right? - Card", 21),
    ] {
        run("steps.show", json!({ "id": id, "active": true }));
        h.run_plan();
        h.get_by_label(title);
        let ctx = h.ctx.clone();
        let sn = flatcraft::ui::prepare::snapshot_with(app_mut(&mut h), &ctx, true);
        let list = app_mut(&mut h).ui.troubleshoot.checklist(&sn).unwrap();
        assert_eq!((list.settings.step, list.settings.force), (id, force));
    }
    // Two steps of one name go by their place in the job.
    run("steps.set", json!({ "id": second, "name": "Card" }));
    h.run_plan();
    h.get_by_label("It didn't cut right? - Card (1 of 2)");
}

/// Two steps, Card at force 21 (active) and Paper at 11, with the list of
/// "It did not cut through" open; the ids of the steps.
fn two_steps(dir: &tempfile::TempDir) -> (flatcraft_mcp::SharedSession, AppHarness, [u32; 2]) {
    let s = session(dir);
    import_square(&s);
    let ids = {
        let mut g = s.lock().unwrap();
        let mut run = |id: &str, params| g.execute(id, params, Origin::User).unwrap();
        run("steps.add", json!({}));
        run("steps.set", json!({ "id": 1, "name": "Card" }));
        run("steps.set", json!({ "id": 2, "name": "Paper" }));
        run("job.set_overrides", json!({ "force": 21, "step": 1 }));
        run("job.set_overrides", json!({ "force": 11, "step": 2 }));
        run("steps.show", json!({ "id": 1, "active": true }));
        [1, 2]
    };
    let mut h = harness_sized(dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    open_from_send(&mut h);
    pick(&mut h, Symptom::NotThrough);
    (s, h, ids)
}

/// An agent shows the other step just before the press, or while the button is
/// down: the click changes neither step.
#[test]
fn a_click_never_changes_a_step_that_was_not_shown() {
    for down in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let (s, mut h, [_, paper]) = two_steps(&dir);
        let at = h
            .get_by_role_and_label(Role::Button, "Force +2")
            .rect()
            .center();
        h.hover_at(at);
        h.run_plan();
        let agent = || {
            let mut g = s.lock().unwrap();
            let show = json!({ "id": paper, "active": true });
            g.execute("steps.show", show, Origin::Agent).unwrap();
        };
        let forces = || {
            let g = s.lock().unwrap();
            let steps = &g.doc().document.job.steps;
            [steps[0].force, steps[1].force]
        };
        if !down {
            agent();
        }
        h.drag_at(at);
        h.step();
        if down {
            agent();
            h.step();
        }
        h.drop_at(at);
        h.step();
        h.run_plan();
        assert_eq!(forces(), [Some(21), Some(11)], "down: {down}");
        // The next click is one on what shows now.
        click_at(&mut h, at);
        h.run_plan();
        assert_eq!(forces(), [Some(21), Some(13)], "down: {down}");
    }
}

/// With several steps the cards speak of the step the button changes.
#[test]
fn the_cards_speak_of_the_step() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, _) = two_steps(&dir);
    let says = |h: &mut AppHarness, text: &str| {
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
        h.get_by_role_and_label(Role::Button, "Force +2").hover();
        h.run_plan();
        h.run_plan();
        h.query_by_label_contains(text).is_some()
    };
    let step = "Sets the force of this step to 23. Only this step changes, not the material.";
    assert!(says(&mut h, step));
    s.lock()
        .unwrap()
        .execute("steps.remove", json!({ "id": 2 }), Origin::User)
        .unwrap();
    h.run_plan();
    let job = "Sets the force of this job to 23. Only this job changes, not the material.";
    assert!(says(&mut h, job));
}

/// A very long name of a step stays clear of the close button, and the dialog
/// keeps its size.
#[test]
fn a_long_step_name_fits_the_title() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, _) = two_steps(&dir);
    for name in ["Wide Mmmmmm Wwwwww ".repeat(10), "W".repeat(200)] {
        let params = json!({ "id": 1, "name": name.trim() });
        s.lock()
            .unwrap()
            .execute("steps.set", params, Origin::User)
            .unwrap();
        h.run_plan();
        let title = h.query_all_by_label_contains("It didn't cut right? - W");
        // The dialog itself goes by the same name.
        let title = title
            .map(|n| n.rect())
            .min_by(|a, b| a.height().total_cmp(&b.height()))
            .expect("the title");
        let close = h.get_by_label("Close dialog").rect();
        assert!(!title.intersects(close), "{title:?} {close:?}");
        assert!(title.height() < 90.0, "{title:?}");
        assert!(h.ctx.content_rect().contains_rect(close));
    }
}

/// A pen step is asked about its line, gets the pen's checks, and no way
/// to Materials: the force there is for cutting.
#[test]
fn a_pen_step_gets_the_pens_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    {
        let mut s = s.lock().unwrap();
        let id = s.doc().document.active_step().0;
        s.execute(
            "steps.set",
            json!({ "id": id, "tool": "pen" }),
            Origin::User,
        )
        .unwrap();
    }
    let mut h = harness(&dir, s.clone(), false);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, troubleshoot::LABEL_PEN)
        .click();
    h.run_plan();
    h.run_plan();
    h.get_by_label(troubleshoot::TITLE_PEN);
    let of_a_blade = Symptom::NotThrough.label();
    assert!(
        h.query_by_role_and_label(Role::Button, of_a_blade)
            .is_none()
    );
    h.get_by_role_and_label(Role::Button, "The line is faint or has gaps")
        .click();
    h.run_plan();
    h.run_plan();
    h.get_by_label("1. The pen");
    h.get_by_role_and_label(Role::Button, "Force +2");
    let open = flatcraft::ui::materials_window::text::TROUBLESHOOT_OPEN;
    assert!(h.query_by_role_and_label(Role::Button, open).is_none());
}

/// The values of another blade are no fix here either, and the list follows
/// the blade of the step while it is open.
#[test]
fn the_last_good_cut_of_another_blade_cannot_be_used() {
    use flatcraft_engine::machine_tools::NewTool;
    use flatcraft_engine::materials::{Backing, StepAnswer, Through};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let (sixty, first) = {
        let mut g = s.lock().unwrap();
        let run = |g: &mut flatcraft_engine::Session, id: &str, p| {
            g.execute(id, p, Origin::User).unwrap();
        };
        run(&mut g, "job.set_overrides", json!({ "force": 25 }));
        run(&mut g, "job.send", json!({}));
        let entry = g.cut_log().entries[0].clone();
        let worked = StepAnswer {
            step: 0,
            through: Through::Yes,
            backing: Some(Backing::No),
            something_else: false,
            blade_depth: None,
        };
        g.record_rating(&entry.id, &[worked], "", false).unwrap();
        run(&mut g, "job.set_overrides", json!({ "force": 9 }));
        let machine = entry.machine_id.unwrap();
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.4,
            name: "Flock".into(),
        };
        let sixty = g.add_tool(&machine, new, None).unwrap();
        (sixty, entry.blade.unwrap())
    };
    let step_blade = |id: &str| {
        let mut g = s.lock().unwrap();
        g.doc_mut().document.job.steps[0].tool_id = Some(id.into());
    };
    step_blade(&first);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    open_from_send(&mut h);
    pick(&mut h, Symptom::NotThrough);
    let label = "Use these settings";
    let dimmed = |h: &AppHarness| {
        let b = h.get_by_role_and_label(Role::Button, label);
        b.accesskit_node().is_disabled()
    };
    assert!(!dimmed(&h), "its own blade");
    step_blade(&sixty);
    h.run_plan();
    assert!(dimmed(&h));
    h.get_by_label_contains("That was with Ratchet blade.");
    h.get_by_role_and_label(Role::Button, label).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, label).hover();
    h.run_plan();
    h.get_by_label_contains("this step cuts with Flock.");
}
