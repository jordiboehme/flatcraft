//! A test cut on a full mat: the peel test and the force ladder open a new
//! project with the design's machine, mat and material, and nothing is
//! sent by itself there.

mod common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::materials;
use flatcraft::ui::materials_window::text;
use flatcraft_core::document::MAX_STEPS;
use flatcraft_core::test_pattern::PatternTest;
use flatcraft_engine::session::Origin;
use flatcraft_engine::test_project::MatTest;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

const PEEL_NEW: &str = "Test in a new project";
const LADDER_NEW: &str = "Ladder in a new project";
const PEEL_TOAST: &str =
    "The peel test for Copy paper is in a new project. Load a spare piece, then press Send.";
const LADDER_TOAST: &str =
    "The force ladder for Copy paper is in a new project. Load a spare piece, then press Send.";

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

/// A design of one rectangle `w` x `h` mm in the corner of the 12x12 mat.
fn design(s: &SharedSession, w: f64, h: f64) {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300"><rect x="6" y="6" width="{w}" height="{h}"/></svg>"#
    );
    run(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "design" }),
    );
    run(s, "job.set_material", json!({ "id": "copy-paper" }));
}

/// No free spot for any test.
fn full(s: &SharedSession) {
    design(s, 285.0, 285.0);
}

/// Room for the peel test beside the design, but not for the ladder.
fn narrow_strip(s: &SharedSession) {
    design(s, 225.0, 285.0);
}

fn tall(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    harness_sized(dir, s.clone(), [1400.0, 1200.0], 8, |a| a)
}

fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    wait_for_workers(h);
    h.run_plan();
}

/// The last button named `label`: a window's, over the Job card's.
fn button<'a>(h: &'a AppHarness, label: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_role_and_label(Role::Button, label)
        .last()
        .unwrap_or_else(|| panic!("no button {label:?}"))
}

fn click(h: &mut AppHarness, label: &str) {
    button(h, label).scroll_to_me();
    h.run_plan();
    let b = button(h, label);
    assert!(!b.accesskit_node().is_disabled(), "{label}");
    b.click();
    h.run_plan();
}

fn toasts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

/// Everything of the document `i` an edit or a click would change.
type Look = (u64, u64, String, Vec<u64>, usize, bool);

fn look(s: &SharedSession, i: usize) -> Look {
    let g = s.lock().unwrap();
    let d = &g.docs[i];
    (
        d.id(),
        d.revision(),
        serde_json::to_string(&d.document).unwrap(),
        d.selection.iter().map(|i| i.0).collect(),
        d.undo.undo_len(),
        d.dirty,
    )
}

/// The new project: active, in Cut, holding only `test`, selected, with
/// nothing sent.
fn is_in_a_new_project(h: &mut AppHarness, s: &SharedSession, out: &std::path::Path) {
    for _ in 0..3 {
        h.run_plan();
    }
    {
        let g = s.lock().unwrap();
        assert_eq!(g.docs.len(), 2, "a new project");
        assert_eq!(g.active, 1);
        let d = g.doc();
        assert_eq!(d.document.objects.len(), 1);
        let o = &d.document.objects[0];
        assert!(o.test_pattern.is_some());
        assert_eq!(d.selection.iter().copied().collect::<Vec<_>>(), [o.id]);
        assert!(g.cut_log().entries.is_empty(), "nothing is sent");
        assert!(g.jobs.jobs().is_empty(), "no job waits");
    }
    assert_eq!(app(h).ui.workspace, Workspace::Prepare);
    assert!(app(h).ui.cut.pending_selected.is_none());
    assert!(!app(h).sends.busy());
    assert_eq!(std::fs::read_dir(out).unwrap().count(), 0, "no file");
}

#[test]
fn a_full_mat_puts_the_peel_test_in_a_new_project_and_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    run(
        &s,
        "job.set_overrides",
        json!({ "speed": 3, "force": 14, "passes": 2 }),
    );
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    assert!(h.query_by_label("Cut the test").is_none());
    // The machine picked in the Cut bar goes along.
    let machine = s.lock().unwrap().machines.list[0].id.clone();
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h)
        .ui
        .cut
        .machine_pick
        .insert(doc, machine.clone());
    h.run_plan();
    let before = look(&s, 0);
    click(&mut h, PEEL_NEW);
    is_in_a_new_project(&mut h, &s, &dir.path().join("output"));
    assert_eq!(look(&s, 0), before, "the design is as it was");
    assert_eq!(toasts(&h), [PEEL_TOAST]);
    let g = s.lock().unwrap();
    let d = g.doc();
    let p = d.document.objects[0].test_pattern.as_ref().unwrap();
    assert!(p.tests.len() == 1 && p.tests.contains(&PatternTest::Peel));
    let step = d.document.job.primary();
    assert_eq!(
        (step.speed, step.force, step.passes),
        (Some(3), Some(14), Some(2))
    );
    assert_eq!(app(&h).ui.cut.machine_pick.get(&d.id()), Some(&machine));
}

#[test]
fn a_full_mat_puts_the_ladder_in_a_new_project_and_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    let before = look(&s, 0);
    click(&mut h, LADDER_NEW);
    is_in_a_new_project(&mut h, &s, &dir.path().join("output"));
    assert_eq!(look(&s, 0), before, "the design is as it was");
    assert_eq!(toasts(&h), [LADDER_TOAST]);
}

/// The Plan panel of a project that is only a test: no card about an empty
/// document, none that asks for a test cut.
fn panel_is_quiet(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    wait_for_workers(h);
    h.run_plan();
    assert!(h.query_by_label("Empty document").is_none());
    assert!(h.query_by_label(materials::TEST_CUT_TITLE).is_none());
    assert!(
        h.query_by_label(&materials::test_cut_line("Copy paper"))
            .is_none()
    );
}

/// Presses Send and returns the forces of the runs that were cut.
fn send(h: &mut AppHarness, s: &SharedSession) -> Vec<u8> {
    click(h, "Send to File Output");
    wait_until(h, |a| {
        a.sends.busy() || a.session.lock().unwrap().cut_log().entries.is_empty()
    });
    let g = s.lock().unwrap();
    let e = g.cut_log().entries.last().unwrap().clone();
    e.steps.iter().map(|st| st.force).collect()
}

#[test]
fn the_ladder_project_is_ready_to_send() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    click(&mut h, LADDER_NEW);
    panel_is_quiet(&mut h);
    let forces = {
        let g = s.lock().unwrap();
        let doc = &g.doc().document;
        assert_eq!(doc.job.steps.len(), 1);
        doc.objects[0]
            .test_pattern
            .as_ref()
            .unwrap()
            .ladder
            .forces()
    };
    assert_eq!(forces.len(), 7);
    assert_eq!(send(&mut h, &s), forces);
}

#[test]
fn the_peel_project_is_ready_to_send() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    run(&s, "job.set_overrides", json!({ "force": 14 }));
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    click(&mut h, PEEL_NEW);
    panel_is_quiet(&mut h);
    assert_eq!(send(&mut h, &s), [14]);
}

/// "Force only" alone on the mat is the test cut too, however it came.
#[test]
fn a_force_ladder_alone_asks_for_no_test_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    run(
        &s,
        "tools.test_patterns",
        json!({ "tests": ["force_ladder"] }),
    );
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    panel_is_quiet(&mut h);
}

/// A ladder next to a design is no test cut of its own: the card stays.
#[test]
fn a_ladder_beside_a_design_keeps_the_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    run(&s, "materials.force_ladder", json!({ "id": "copy-paper" }));
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    h.get_by_label(materials::TEST_CUT_TITLE);
}

/// From Home: the ladder alone, on the machine of the window.
#[test]
fn a_ladder_from_home_is_the_only_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    open_window(&mut h, "copy-paper");
    click(&mut h, text::LADDER);
    {
        let g = s.lock().unwrap();
        assert_eq!(g.docs.len(), 1, "the untouched document takes it");
        let job = &g.doc().document.job;
        assert_eq!(job.steps.len(), 1);
        assert_eq!(job.steps[0].name, "Force ladder");
        assert!(!g.doc().undo.can_undo());
    }
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    assert_eq!(toasts(&h), [text::ladder_project("Copy paper")]);
    panel_is_quiet(&mut h);
}

/// The room is judged per test: the smaller peel test still goes on this
/// mat, the ladder does not.
#[test]
fn room_is_judged_per_test() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    narrow_strip(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    h.get_by_role_and_label(Role::Button, materials::TEST_CUT_BUTTON);
    h.get_by_role_and_label(Role::Button, LADDER_NEW);
    assert!(h.query_by_label(PEEL_NEW).is_none());
    assert!(h.query_by_label(text::LADDER).is_none());
}

/// With room the ladder goes into the design, as before.
#[test]
fn with_room_the_ladder_stays_in_the_document() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    let before = undo_len(&s);
    click(&mut h, text::LADDER);
    let g = s.lock().unwrap();
    assert_eq!(g.docs.len(), 1);
    assert_eq!(g.doc().undo.undo_len(), before + 1);
    assert_eq!(g.doc().document.job.steps.len(), 2);
}

#[test]
fn the_folded_line_tests_in_a_new_project_too() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    let mut h = tall(&dir, &s);
    materials::fold_test_cut(&h.ctx.clone(), "copy-paper");
    to_cut(&mut h);
    h.get_by_label(&materials::test_cut_line("Copy paper"));
    click(&mut h, PEEL_NEW);
    is_in_a_new_project(&mut h, &s, &dir.path().join("output"));
    assert_eq!(toasts(&h), [PEEL_TOAST]);
}

/// The button says where the test goes; its card says the rest.
#[test]
fn the_cards_say_what_happens() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    let mut h = tall(&dir, &s);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    to_cut(&mut h);
    // Both long names fit the panel, on two lines.
    let (a, b) = (button(&h, PEEL_NEW).rect(), button(&h, LADDER_NEW).rect());
    assert!(a.right() < 1400.0 && b.right() < 1400.0);
    assert!(!a.intersects(b));
    for label in [PEEL_NEW, LADDER_NEW] {
        h.get_by_role_and_label(Role::Button, label).hover();
        h.run_plan();
        h.run_plan();
        let says = |what: &str| {
            h.root().children_recursive().any(|n| {
                n.accesskit_node().label().is_some_and(|l| l.contains(what))
                    || n.accesskit_node().value().is_some_and(|l| l.contains(what))
            })
        };
        assert!(says("same machine, mat and material"), "{label}");
        assert!(says("Your design stays open in its tab"), "{label}");
    }
}

/// A job that is full is refused with its own reason, also on a full mat.
#[test]
fn a_full_job_never_becomes_a_new_project() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    for _ in 1..MAX_STEPS {
        run(&s, "steps.add", json!({}));
    }
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    click(&mut h, text::LADDER);
    assert_eq!(s.lock().unwrap().docs.len(), 1);
    assert_eq!(toasts(&h), [flatcraft_engine::steps::TOO_MANY]);
}

/// When the test cannot be added, the reason shows and no project stays.
#[test]
fn a_failure_shows_the_reason_and_leaves_no_project() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    let mut h = tall(&dir, &s);
    to_layout(&mut h);
    let before = look(&s, 0);
    // A preset that went away: the new project is made, the test is not.
    s.lock().unwrap().doc_mut().document.job.plotter_id = "gone".into();
    assert!(!app_mut(&mut h).test_in_new_project(before.0, &MatTest::Peel));
    assert_eq!(toasts(&h), ["no plotter preset with id 'gone'"]);
    let g = s.lock().unwrap();
    assert_eq!((g.docs.len(), g.active), (1, 0));
    assert_eq!(g.doc().id(), before.0);
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
}

fn open_window(h: &mut AppHarness, material: &str) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(
        &ctx,
        vec![flatcraft::ui::Action::OpenMaterials {
            select: Some(material.into()),
        }],
    );
    h.run_plan();
    h.run_plan();
}

#[test]
fn the_materials_window_puts_the_ladder_in_a_new_project() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    open_window(&mut h, "vellum");
    let before = look(&s, 0);
    click(&mut h, LADDER_NEW);
    is_in_a_new_project(&mut h, &s, &dir.path().join("output"));
    assert_eq!(look(&s, 0), before, "the design is as it was");
    assert_ne!(app(&h).ui.workspace, Workspace::Materials);
    assert_eq!(
        toasts(&h),
        ["The force ladder for Vellum is in a new project. Load a spare piece, then press Send."]
    );
    let g = s.lock().unwrap();
    let steps = &g.doc().document.job.steps;
    assert!(steps.iter().all(|st| st.material_id == "vellum"));
}

/// "Narrow it down" goes the same way once a rated ladder left an edge to
/// narrow.
#[test]
fn narrow_it_down_goes_into_a_new_project_too() {
    use flatcraft_materials::record::CutResult;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    let ladder = run(&s, "materials.force_ladder", json!({ "id": "copy-paper" }));
    run(
        &s,
        "object.set_test_pattern",
        json!({ "id": ladder["id"], "ladder": { "start_force": 1, "step": 2, "count": 7 } }),
    );
    run(&s, "job.send", json!({}));
    {
        let mut g = s.lock().unwrap();
        let e = g.cut_log().entries.last().unwrap().clone();
        let first = e.steps.iter().position(|st| st.ladder.is_some()).unwrap() as u32;
        let squares: Vec<_> = (1u8..=13)
            .step_by(2)
            .map(|f| {
                let r = if f < 5 {
                    CutResult::TooShallow
                } else {
                    CutResult::Worked
                };
                (f, Some(r))
            })
            .collect();
        g.record_ladder(&e.id, first, &squares, "").unwrap();
    }
    run(&s, "document.new", json!({}));
    full(&s);
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    open_window(&mut h, "copy-paper");
    click(&mut h, text::NARROW_NEW);
    h.run_plan();
    assert_eq!(toasts(&h), [LADDER_TOAST]);
    let g = s.lock().unwrap();
    assert_eq!(g.docs.len(), 3);
    assert_eq!(g.docs[1].document.objects.len(), 1, "the design stays");
    let p = g.doc().document.objects[0].test_pattern.as_ref().unwrap();
    assert_eq!(p.ladder.step, 1, "the narrow ladder");
    assert_eq!(g.cut_log().entries.len(), 1, "nothing more is sent");
}

#[test]
fn the_materials_window_keeps_its_other_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    for _ in 1..MAX_STEPS {
        run(&s, "steps.add", json!({}));
    }
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
    open_window(&mut h, "copy-paper");
    assert!(h.query_by_label(LADDER_NEW).is_none());
    assert!(button(&h, text::LADDER).accesskit_node().is_disabled());
}

/// Many frames, one measurement: also for the ladder.
#[test]
fn the_room_is_not_measured_every_frame() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    full(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    let pages = |h: &AppHarness| app(h).ui.prepare.ladder_pages.builds;
    let rooms = |h: &AppHarness| app(h).ui.prepare.test_cut_cache.builds;
    let first = (pages(&h), rooms(&h));
    assert!(first.0 >= 1 && first.1 >= 1);
    for _ in 0..5 {
        h.run_plan();
    }
    assert_eq!((pages(&h), rooms(&h)), first);
    select_none(&s);
    to_layout(&mut h);
    open_window(&mut h, "copy-paper");
    let first = app(&h).ui.materials.room_builds();
    assert!(first.0 >= 1 && first.1 >= 1);
    for _ in 0..5 {
        h.run_plan();
    }
    assert_eq!(app(&h).ui.materials.room_builds(), first);
}
