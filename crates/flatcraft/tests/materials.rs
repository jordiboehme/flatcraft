//! The material picker in groups with a card per material, the "Start
//! with a test cut" hint, and the Cut panel's mirror reminder for iron-on
//! material, driven through egui_kittest.

mod common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::materials;
use flatcraft_engine::session::Origin;
use serde_json::json;

fn tall(dir: &tempfile::TempDir, s: &flatcraft_mcp::SharedSession) -> AppHarness {
    harness_sized(dir, s.clone(), [1400.0, 1200.0], 8, |a| a)
}

/// The Cut workspace: the material picker on the Cut bar, the test cut
/// and mirror cards in the Cut panel.
fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Cut;
    h.run_plan();
}

/// Prepare's Job panel (nothing selected).
fn job_panel(h: &mut AppHarness, s: &flatcraft_mcp::SharedSession) {
    select_none(s);
    to_prepare(h);
    h.run_plan();
}

fn set_material(s: &flatcraft_mcp::SharedSession, id: &str) {
    s.lock()
        .unwrap()
        .execute("job.set_material", json!({ "id": id }), Origin::User)
        .unwrap();
}

/// True when some node's label contains `text` (a hover card is one label).
fn shows(h: &AppHarness, text: &str) -> bool {
    h.root().children_recursive().any(|n| {
        let a = n.accesskit_node();
        a.label().is_some_and(|l| l.contains(text)) || a.value().is_some_and(|v| v.contains(text))
    })
}

fn open_picker(h: &mut AppHarness) {
    h.get_by_label("Material").click();
    h.run_plan();
}

#[test]
fn the_picker_lists_materials_in_their_groups() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    open_picker(&mut h);
    let y = |h: &AppHarness, label: &str| h.get_by_label(label).rect().min.y;
    let order = [
        "Vinyl",
        "Adhesive vinyl (permanent)",
        "Adhesive vinyl (removable)",
        "Iron-on",
        "Heat transfer vinyl (smooth)",
        "Heat transfer vinyl (glitter)",
        "Heat transfer vinyl (flock)",
        "Paper and card",
        "Sticker paper",
        "Copy paper",
        "Cardstock (light, about 160-200 g/m2)",
        "Cardstock (heavy, about 250-300 g/m2)",
        "Kraft paper",
        "Vellum",
        "Film and other",
        "Stencil and masking film",
        "Window cling",
        "Printable magnet sheet (thin)",
    ];
    let ys: Vec<f32> = order.iter().map(|l| y(&h, l)).collect();
    for (i, w) in ys.windows(2).enumerate() {
        assert!(w[0] < w[1], "{} is not above {}", order[i], order[i + 1]);
    }
    // Picking one sets the document's material, also one far down the
    // list (scrolled into view first).
    h.get_by_label("Adhesive vinyl (removable)").click();
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().material_id,
        "vinyl-removable"
    );
    open_picker(&mut h);
    h.get_by_label("Vellum").scroll_to_me();
    h.run_plan();
    h.get_by_label("Vellum").click();
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().material_id,
        "vellum"
    );
}

#[test]
fn a_material_card_explains_tips_values_mat_and_backing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    open_picker(&mut h);
    h.get_by_label("Heat transfer vinyl (glitter)").hover();
    h.run_plan();
    assert!(shows(
        &h,
        "Mirror the design and cut with the shiny carrier side down"
    ));
    assert!(shows(
        &h,
        "Starts at speed 4, force 18, 1 pass, blade 3 (the number you turn the blade to by hand)."
    ));
    assert!(shows(
        &h,
        "Mat: standard grip. The mat's tack is how sticky it is"
    ));
    assert!(shows(&h, materials::backing_text(true)));
    assert!(shows(&h, materials::MIRROR_TEXT));
    assert!(shows(&h, materials::NEVER_CUT_TEXT));
    h.get_by_label("Copy paper").hover();
    h.run_plan();
    assert!(shows(&h, materials::backing_text(false)));
    assert!(shows(&h, "Mat: light grip."));
}

#[test]
fn a_material_never_cut_suggests_a_test_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    h.get_by_label(materials::TEST_CUT_TITLE);
    let b = h.get_by_role_and_label(Role::Button, materials::TEST_CUT_BUTTON);
    assert!(!b.accesskit_node().is_disabled());
    b.click();
    h.run_plan();
    assert!(peel_pattern(&s).is_some());
    let out = dir.path().join("output");
    wait_until(&mut h, |a| a.sends.busy() || listed_in(&out).is_empty());
    // After a cut with this material the hint is gone.
    s.lock()
        .unwrap()
        .execute("job.send", json!({}), Origin::User)
        .unwrap();
    h.run_plan();
    assert!(h.query_by_label(materials::TEST_CUT_TITLE).is_none());
    // Another material that was never cut shows it again.
    set_material(&s, "kraft-paper");
    h.run_plan();
    h.get_by_label(materials::TEST_CUT_TITLE);
}

/// The Peel test pattern of the active document, if there is one.
fn peel_pattern(s: &flatcraft_mcp::SharedSession) -> Option<u64> {
    let peel = std::collections::BTreeSet::from([flatcraft_core::test_pattern::PatternTest::Peel]);
    s.lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.test_pattern.as_ref().is_some_and(|p| p.tests == peel))
        .map(|o| o.id.0)
}

/// The ids of the test patterns of the active document.
fn patterns(s: &flatcraft_mcp::SharedSession) -> Vec<u64> {
    s.lock()
        .unwrap()
        .doc()
        .document
        .objects
        .iter()
        .filter(|o| o.test_pattern.is_some())
        .map(|o| o.id.0)
        .collect()
}

fn object(s: &flatcraft_mcp::SharedSession, id: u64) -> flatcraft_core::document::Object {
    s.lock()
        .unwrap()
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap()
        .clone()
}

/// The object ids the readable listings in `dir` name.
fn listed_in(dir: &std::path::Path) -> std::collections::BTreeSet<u64> {
    let mut out = std::collections::BTreeSet::new();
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

#[test]
fn cut_the_test_adds_the_peel_test_and_sends_only_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let square = import_square(&s);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    wait_for_workers(&mut h);
    let before = object(&s, square);
    let b = h.get_by_role_and_label(Role::Button, materials::TEST_CUT_BUTTON);
    assert!(!b.accesskit_node().is_disabled());
    b.click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Cut);
    let pattern = peel_pattern(&s).expect("a peel test was added");
    assert_eq!(patterns(&s), [pattern]);
    let out = dir.path().join("output");
    wait_until(&mut h, |a| a.sends.busy() || listed_in(&out).is_empty());
    assert_eq!(
        listed_in(&out),
        std::collections::BTreeSet::from([pattern]),
        "only the peel test is cut"
    );
    wait_until(&mut h, |_| !object(&s, pattern).cut_alone);
    assert!(object(&s, pattern).cut_alone);
    // The square's Skip cutting is as it was.
    assert_eq!(object(&s, square).cut_enabled, before.cut_enabled);
    assert!(object(&s, square).cut_enabled);
    h.run_plan();
    h.get_by_label(materials::LEFT_OUT_TITLE);
    // It fired once: nothing is left for the next frame.
    assert!(app(&h).ui.cut.pending_selected.is_none());
}

/// A Peel test pattern that is shown, cut and not cut alone is cut
/// again instead of a second one; one cut on its own already is not: a
/// fresh one goes on the mat.
#[test]
fn cut_the_test_reuses_a_peel_test_that_is_not_cut_yet() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let peel = s
        .lock()
        .unwrap()
        .execute(
            "tools.test_patterns",
            json!({ "preset": "peel_test", "place": "free_spot" }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    select_none(&s);
    let mut h = tall(&dir, &s);
    to_prepare(&mut h);
    let doc = s.lock().unwrap().doc().id();
    let undo = s.lock().unwrap().doc().undo.undo_len();
    app_mut(&mut h).cut_the_test(doc);
    h.run_plan();
    assert_eq!(patterns(&s), [peel], "no second one");
    assert_eq!(s.lock().unwrap().doc().undo.undo_len(), undo);
    assert_eq!(app(&h).ui.workspace, Workspace::Cut);
    let selected: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .selection
        .iter()
        .map(|i| i.0)
        .collect();
    assert_eq!(selected, [peel]);
    let out = dir.path().join("output");
    wait_until(&mut h, |a| a.sends.busy() || listed_in(&out).is_empty());
    assert_eq!(listed_in(&out), std::collections::BTreeSet::from([peel]));
    wait_until(&mut h, |_| !object(&s, peel).cut_alone);
    // Cut on its own already: Cut the test puts a fresh one on the mat.
    app_mut(&mut h).cut_the_test(doc);
    h.run_plan();
    let now = patterns(&s);
    assert_eq!(now.len(), 2, "{now:?}");
    let fresh = *now.iter().find(|id| **id != peel).unwrap();
    let selected: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .selection
        .iter()
        .map(|i| i.0)
        .collect();
    assert_eq!(selected, [fresh]);
}

/// When Cut selected only cannot run (a simulator plays the whole job),
/// the peel test stays on the mat, selected, and a notice says why.
#[test]
fn cut_the_test_on_a_simulator_leaves_the_peel_test_and_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_plotter",
            json!({ "id": "simulator:silhouette-cameo-2" }),
            Origin::User,
        )
        .unwrap();
    let mut h = tall(&dir, &s);
    to_prepare(&mut h);
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).cut_the_test(doc);
    h.run_plan();
    let peel = peel_pattern(&s).expect("the peel test stays on the mat");
    let selected: Vec<u64> = s
        .lock()
        .unwrap()
        .doc()
        .selection
        .iter()
        .map(|i| i.0)
        .collect();
    assert_eq!(selected, [peel]);
    assert!(!object(&s, peel).cut_alone);
    let toasts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert_eq!(
        toasts,
        [format!(
            "{} {}",
            flatcraft::ui::cut::PEEL_ON_MAT,
            flatcraft::ui::cut::SIMULATOR_WHOLE
        )]
    );
    assert_eq!(
        flatcraft::ui::cut::PEEL_ON_MAT,
        "The peel test is on the mat."
    );
    // It fired once.
    h.run_plan();
    assert_eq!(app(&h).ui.toasts.len(), 1);
}

/// A pending Cut the test send of another document (the active one
/// changed meanwhile) is dropped: nothing is sent, nothing is said.
#[test]
fn a_pending_test_send_of_another_document_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let square = import_square(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).ui.cut.pending_selected = Some((doc + 1000, vec![square]));
    h.run_plan();
    assert!(app(&h).ui.cut.pending_selected.is_none());
    assert!(app(&h).ui.toasts.is_empty());
    assert!(!app(&h).sends.busy());
    assert!(listed_in(&dir.path().join("output")).is_empty());
}

#[test]
fn cut_the_test_is_dimmed_without_room() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A square over nearly the whole cutting area leaves no free spot.
    let id = import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "object.scale",
            json!({ "ids": [id], "width_mm": 270.0, "anchor": "top_left" }),
            Origin::User,
        )
        .unwrap();
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    let b = h.get_by_role_and_label(Role::Button, materials::TEST_CUT_BUTTON);
    assert!(b.accesskit_node().is_disabled());
    b.hover();
    h.run_plan();
    h.get_by_label(materials::NO_ROOM);
    // The engine's refusal, word for word: it names the peel test's page.
    assert!(materials::NO_ROOM.contains("53 x 28 mm"));
    assert_eq!(
        materials::NO_ROOM,
        flatcraft_engine::troubleshoot::no_free_spot(
            "the peel test",
            flatcraft_engine::patterns::peel_page()
        )
    );
    // Cut the test does nothing on a full mat but say why.
    let doc = s.lock().unwrap().doc().id();
    app_mut(&mut h).cut_the_test(doc);
    h.run_plan();
    assert!(patterns(&s).is_empty());
    assert!(app(&h).ui.cut.pending_selected.is_none());
}

#[test]
fn iron_on_without_mirror_gets_a_reminder_that_never_blocks() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = import_square(&s);
    set_material(&s, "heat-transfer-vinyl");
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    h.get_by_label(materials::MIRROR_TITLE);
    // The send button stays usable.
    let send = h.get_by_role_and_label(Role::Button, "Send to File Output");
    assert!(!send.accesskit_node().is_disabled());
    h.get_by_role_and_label(Role::Button, materials::MIRROR_BUTTON)
        .click();
    h.run_plan();
    let mirrored = s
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
    assert!(mirrored);
    assert!(h.query_by_label(materials::MIRROR_TITLE).is_none());
}

/// While the plan (and so the cut geometry) is still built, the iron-on
/// reminder keeps its last answer only while it still holds: never for a
/// material that is not iron-on, and never when an object it names is
/// gone (its Mirror button would name old ids).
#[test]
fn no_stale_iron_on_reminder_while_the_cut_geometry_is_built() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let a = import_square(&s);
    let b = import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [b], "dx_mm": 80.0 }),
            Origin::User,
        )
        .unwrap();
    set_material(&s, "heat-transfer-vinyl");
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    h.get_by_label(materials::MIRROR_TITLE);
    // From here, plans (and their cut geometry) wait for the gate.
    let open = Arc::new(AtomicBool::new(false));
    let gate = open.clone();
    app_mut(&mut h).ui.cut.set_builder(move |input| {
        while !gate.load(Ordering::SeqCst) {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        flatcraft_engine::job::build_classified(input)
    });
    let frames = |h: &mut AppHarness| {
        for _ in 0..5 {
            h.step();
        }
    };
    // The window's input has no cut geometry it could use without a build.
    let stale = |s: &flatcraft_mcp::SharedSession| {
        let g = s.lock().unwrap();
        let st = g.doc();
        let input = flatcraft_engine::job::JobInput::from_parts(
            &st.document,
            g.profiles.plotter(&st.document.job.plotter_id).unwrap(),
            &g.profiles
                .material(&st.document.job.primary().material_id)
                .unwrap(),
        )
        .with_seed(st.cached_cut_geometry());
        input.cut_geometry_if_ready().is_none()
    };
    // Vinyl and an edit at once: no reminder, though the cache is stale.
    set_material(&s, "vinyl");
    s.lock()
        .unwrap()
        .execute(
            "object.move",
            json!({ "ids": [a], "dx_mm": 2.0 }),
            Origin::User,
        )
        .unwrap();
    frames(&mut h);
    assert!(stale(&s));
    assert!(h.query_by_label(materials::MIRROR_TITLE).is_none());
    // Back to iron-on, built: the reminder is back.
    set_material(&s, "heat-transfer-vinyl");
    open.store(true, Ordering::SeqCst);
    wait_for_workers(&mut h);
    h.get_by_label(materials::MIRROR_TITLE);
    // One of its objects deleted while the plan is built: the remembered
    // reminder (and its Mirror button) names a deleted object, so it is
    // not shown.
    open.store(false, Ordering::SeqCst);
    s.lock()
        .unwrap()
        .execute("object.delete", json!({ "ids": [b] }), Origin::User)
        .unwrap();
    frames(&mut h);
    assert!(stale(&s));
    assert!(h.query_by_label(materials::MIRROR_TITLE).is_none());
    // Built: the reminder of what is left.
    open.store(true, Ordering::SeqCst);
    wait_for_workers(&mut h);
    h.get_by_label(materials::MIRROR_TITLE);
}

#[test]
fn vinyl_gets_no_mirror_reminder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "vinyl");
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    assert!(h.query_by_label(materials::MIRROR_TITLE).is_none());
}

#[test]
fn the_job_card_shows_the_material_tips() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    set_material(&s, "window-cling");
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    // The section starts folded; a click on its title opens it.
    assert!(!shows(&h, "Cling side up, backing down."));
    h.get_by_label(flatcraft::ui::settings::TIPS_HEADING)
        .click();
    h.run_plan();
    assert!(shows(&h, "Cling side up, backing down."));
}

#[test]
fn the_new_texts_have_no_em_dash() {
    let texts = [
        materials::PICKER_HINT,
        materials::NEVER_CUT_TEXT,
        materials::MIRROR_TEXT,
        materials::NO_ROOM,
        materials::TEST_CUT_TITLE,
        materials::TEST_CUT_BUTTON,
        materials::TEST_CUT_CARD,
        flatcraft::ui::cut::PEEL_ON_MAT,
        materials::MIRROR_TITLE,
        materials::MIRROR_BUTTON,
        materials::backing_text(true),
        materials::backing_text(false),
        &materials::test_cut_text("Vellum", false),
        &materials::test_cut_text("Vinyl", true),
    ];
    for t in texts {
        assert!(!t.contains('\u{2014}'), "{t}");
    }
    for t in flatcraft_device::MatTack::ALL {
        assert!(!materials::tack_text(t).contains('\u{2014}'));
    }
}

#[test]
fn the_test_cut_room_is_measured_once_per_revision() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    let builds = |h: &AppHarness| app(h).ui.prepare.test_cut_cache.builds;
    let first = builds(&h);
    assert!(first >= 1);
    // Frames without a change reuse the answer.
    for _ in 0..5 {
        h.run_plan();
    }
    assert_eq!(builds(&h), first);
    // Another material (a new revision) measures again, once.
    set_material(&s, "kraft-paper");
    h.run_plan();
    h.run_plan();
    assert_eq!(builds(&h), first + 1);
}

#[test]
fn the_test_cut_card_follows_the_backing_sheet() {
    // On a backing sheet the blade must not go through it: nothing drops
    // out, the backing shows a light line only.
    for (id, backing) in [
        ("vinyl", true),
        ("sticker-paper", true),
        ("copy-paper", false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        set_material(&s, id);
        // An empty document has no test cut card: something to cut first.
        import_square(&s);
        let mut h = tall(&dir, &s);
        to_cut(&mut h);
        h.get_by_label(materials::TEST_CUT_TITLE).hover();
        h.run_plan();
        assert_eq!(shows(&h, "drop out"), !backing, "{id}");
        assert_eq!(
            shows(&h, "only a light line, not a cut through it"),
            backing,
            "{id}"
        );
    }
    assert!(!materials::test_cut_text("Vinyl", true).contains("drop out"));
    assert!(materials::test_cut_text("Copy paper", false).contains("drop out"));
}

#[test]
fn every_group_heading_has_a_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    open_picker(&mut h);
    for g in flatcraft_device::MaterialGroup::ALL {
        // The last heading sits below the popup's fold.
        h.get_by_label(g.label()).scroll_to_me();
        h.run_plan();
        h.get_by_label(g.label()).hover();
        h.run_plan();
        assert!(shows(&h, materials::group_hint(g)), "{g:?}");
    }
    assert!(materials::group_hint(flatcraft_device::MaterialGroup::IronOn).contains("mirrored"));
}

#[test]
fn a_skipped_user_file_for_the_material_shows_in_the_job_card() {
    let dir = tempfile::tempdir().unwrap();
    let materials_dir = dir.path().join("profiles/materials");
    std::fs::create_dir_all(&materials_dir).unwrap();
    std::fs::write(
        materials_dir.join("vellum.toml"),
        "id = \"vellum\"\nname = \"My vellum\"\ninherits = \"copy-paper\"\n",
    )
    .unwrap();
    let s = session(&dir);
    set_material(&s, "vellum");
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    h.get_by_label(materials::skipped_text(true)).hover();
    h.run_plan();
    assert!(shows(&h, "new id"));
    // Another material: no note.
    set_material(&s, "kraft-paper");
    h.run_plan();
    assert!(h.query_by_label(materials::skipped_text(true)).is_none());
}

#[test]
fn the_picker_entries_are_built_once_until_something_changes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    let builds = |h: &AppHarness| app(h).ui.prepare.cards_cache.builds;
    let first = builds(&h);
    for _ in 0..5 {
        h.run_plan();
    }
    assert_eq!(builds(&h), first);
    // A cut changes the log: the "never cut" marks are built again.
    s.lock()
        .unwrap()
        .execute("job.send", json!({}), Origin::User)
        .unwrap();
    h.run_plan();
    h.run_plan();
    assert_eq!(builds(&h), first + 1);
}

/// Brand and product words of cutting machines and their materials.
const BRANDS: &[&str] = &[
    "silhouette",
    "cameo",
    "portrait",
    "curio",
    "cricut",
    "brother",
    "scanncut",
    "siser",
    "easyweed",
    "stahls",
    "oracal",
    "orafol",
    "avery",
    "onlinelabels",
    "mylar",
    "thermoflex",
    "glitterflex",
    "graphtec",
    "sizzix",
    "singer",
    "roland",
    "heat n bond",
    "teckwrap",
    "hotmarks",
];

#[test]
fn the_new_texts_name_no_brand() {
    use flatcraft::ui::tools::Setting;
    let mut texts: Vec<String> = vec![
        materials::PICKER_HINT.into(),
        materials::NEVER_CUT_TEXT.into(),
        materials::MIRROR_TEXT.into(),
        materials::NO_ROOM.into(),
        materials::TEST_CUT_TITLE.into(),
        materials::TEST_CUT_BUTTON.into(),
        materials::TEST_CUT_CARD.into(),
        flatcraft::ui::cut::PEEL_ON_MAT.into(),
        materials::MIRROR_TITLE.into(),
        materials::MIRROR_BUTTON.into(),
        materials::backing_text(true).into(),
        materials::backing_text(false).into(),
        materials::test_cut_text("x", true),
        materials::test_cut_text("x", false),
        materials::skipped_text(true).into(),
        materials::skipped_text(false).into(),
        Setting::MatTack.card().into(),
        Setting::MaterialGroup.card().into(),
        Setting::PresetTips.card().into(),
        flatcraft::ui::settings::TIPS_HEADING.into(),
    ];
    for g in flatcraft_device::MaterialGroup::ALL {
        texts.push(g.label().into());
        texts.push(materials::group_hint(g).into());
    }
    for t in flatcraft_device::MatTack::ALL {
        texts.push(materials::tack_text(t).into());
    }
    for text in &texts {
        let low = text.to_lowercase();
        for b in BRANDS {
            assert!(!low.contains(b), "'{b}' in: {text}");
        }
    }
}

#[test]
fn a_skipped_file_is_worded_after_why_it_was_skipped() {
    // Unreadable, with the id as its name: "could not be read".
    let dir = tempfile::tempdir().unwrap();
    let m = dir.path().join("profiles/materials");
    std::fs::create_dir_all(&m).unwrap();
    std::fs::write(m.join("vellum.toml"), "id = [").unwrap();
    let s = session(&dir);
    set_material(&s, "vellum");
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    h.get_by_label(materials::skipped_text(false));
    assert!(h.query_by_label(materials::skipped_text(true)).is_none());
    // The id inside a file of another name is found too.
    let dir = tempfile::tempdir().unwrap();
    let m = dir.path().join("profiles/materials");
    std::fs::create_dir_all(&m).unwrap();
    std::fs::write(
        m.join("old-vellum.toml"),
        "id = \"vellum\"\nname = \"Old\"\ninherits = \"copy-paper\"\n",
    )
    .unwrap();
    let s = session(&dir);
    set_material(&s, "vellum");
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    h.get_by_label(materials::skipped_text(false));
}

/// The folded test cut line names a long material by its short name and
/// its card follows the material's backing sheet, like the full card.
#[test]
fn the_folded_test_cut_line_is_short_and_follows_the_backing() {
    use flatcraft::ui::materials::{fold_test_cut, test_cut_line, test_cut_text};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    set_material(&s, "cardstock-heavy");
    import_square(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    fold_test_cut(&h.ctx.clone(), "cardstock-heavy");
    h.run_plan();
    let line = test_cut_line("Cardstock");
    h.get_by_label(&line).hover();
    h.run_plan();
    h.run_plan();
    // Cardstock has no backing sheet: the card speaks of parts dropping out.
    let ctx = h.ctx.clone();
    let name = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx)
        .material
        .unwrap()
        .name;
    assert!(h.query_by_label(&test_cut_text(&name, false)).is_some());
}

/// A test pattern with the peel test is the test cut already: neither
/// the Cut panel nor the Job panel offers another one.
#[test]
fn a_pattern_with_the_peel_test_hides_the_test_cut_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = s
        .lock()
        .unwrap()
        .execute("tools.test_patterns", json!({}), Origin::User)
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    wait_for_workers(&mut h);
    assert!(h.query_by_label(materials::TEST_CUT_TITLE).is_none());
    job_panel(&mut h, &s);
    wait_for_workers(&mut h);
    assert!(h.query_by_label(materials::TEST_CUT_TITLE).is_none());
    // Without its peel test, the card is back in both.
    s.lock()
        .unwrap()
        .execute(
            "object.set_test_pattern",
            json!({ "id": id, "disable": ["peel"] }),
            Origin::User,
        )
        .unwrap();
    wait_for_workers(&mut h);
    h.get_by_label(materials::TEST_CUT_TITLE);
    to_cut(&mut h);
    wait_for_workers(&mut h);
    h.get_by_label(materials::TEST_CUT_TITLE);
}
