//! The material picker in groups with a card per material and the "Start
//! with a test cut" hint, driven through egui_kittest.

use crate::common;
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
/// and mirror cards in the Plan panel.
fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
}

/// Prepare's Job panel (nothing selected).
fn job_panel(h: &mut AppHarness, s: &flatcraft_mcp::SharedSession) {
    select_none(s);
    to_layout(h);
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
    let text = &flatcraft::ui::groups::full(text);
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
fn the_picker_lists_types_by_group_with_their_products() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    open_picker(&mut h);
    let at = |h: &AppHarness, label: &str| h.get_by_label(label).rect().min;
    // Each group heading, its types by name, and under each type its
    // products by name.
    let order = [
        "Vinyl",
        "Adhesive vinyl (permanent)",
        "ORACAL 641",
        "ORACAL 651 (EU)",
        "ORACAL 651 (US)",
        "ORACAL 751C",
        "ORACAL 951",
        "Adhesive vinyl (removable)",
        "ORACAL 631",
        "Iron-on",
        "Heat transfer vinyl (flock)",
        "Heat transfer vinyl (glitter)",
        "Heat transfer vinyl (smooth)",
        "Paper and card",
        "Cardstock (heavy)",
        "Cardstock (light)",
        "Copy paper",
        "Kraft paper",
        "Sticker paper",
        "Vellum",
        "Film and other",
        "Printable magnet sheet (thin)",
        "Stencil and masking film",
        "Window cling",
    ];
    let ys: Vec<f32> = order.iter().map(|l| at(&h, l).y).collect();
    for (i, w) in ys.windows(2).enumerate() {
        assert!(w[0] < w[1], "{} is not above {}", order[i], order[i + 1]);
    }
    // A product sits indented under its type.
    assert!(
        at(&h, "ORACAL 641").x > at(&h, "Adhesive vinyl (permanent)").x,
        "the product is indented"
    );
    // Every entry is a material of the database.
    let shipped = flatcraft_materials::Database::shipped();
    let cards = {
        let st = s.lock().unwrap();
        let plotter = st.profiles.plotter(&st.doc().document.job.plotter_id).ok();
        materials::cards(&st, plotter.as_ref(), None, &st.cut_log())
    };
    assert_eq!(cards.len(), order.len() - 4, "four group headings");
    for c in &cards {
        assert!(
            shipped.types.contains_key(&c.id) || shipped.products.contains_key(&c.id),
            "{}",
            c.id
        );
    }
    // Picking a type or a product sets the step's material, its type and
    // its name.
    h.get_by_label("Adhesive vinyl (removable)").click();
    h.run_plan();
    {
        let st = s.lock().unwrap();
        let step = st.doc().document.job.primary();
        assert_eq!(step.material_id, "adhesive-vinyl-removable");
        assert_eq!(step.material_type, "adhesive-vinyl-removable");
    }
    open_picker(&mut h);
    h.get_by_label("ORACAL 651 (EU)").click();
    h.run_plan();
    {
        let st = s.lock().unwrap();
        let step = st.doc().document.job.primary();
        assert_eq!(step.material_id, "orafol-oracal-651-eu");
        assert_eq!(step.material_type, "adhesive-vinyl-permanent");
        assert_eq!(step.material_name, "ORACAL 651 (EU)");
    }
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
fn the_picker_card_shows_the_resolved_values() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    open_picker(&mut h);
    h.get_by_label("Heat transfer vinyl (glitter)").hover();
    h.run_plan();
    assert!(shows(&h, "Cut with the shiny carrier side down"));
    // Nothing cut yet: FlatCraft's suggestion for this machine.
    assert!(shows(
        &h,
        "FlatCraft suggests speed 4, force 18, 1 pass, blade 3 (the number you turn the blade cap to by hand)."
    ));
    assert!(shows(
        &h,
        "Mat: standard grip. The mat's tack is how sticky it is"
    ));
    assert!(shows(&h, materials::backing_text(true)));
    assert!(shows(&h, materials::MIRROR_TEXT));
    assert!(shows(&h, materials::NEVER_CUT_TEXT));
    // Further down the list: scrolled into view first.
    h.get_by_label("Copy paper").scroll_to_me();
    h.run_plan();
    h.get_by_label("Copy paper").hover();
    h.run_plan();
    assert!(shows(&h, materials::backing_text(false)));
    assert!(shows(&h, "Mat: light grip."));
    assert!(shows(
        &h,
        "FlatCraft suggests speed 10, force 15, 1 pass, blade 2"
    ));
    // A cut that worked on this machine is your setting from now on.
    let machine = {
        let st = s.lock().unwrap();
        let plotter = st.doc().document.job.plotter_id.clone();
        st.machines.for_profile(&plotter).unwrap().id.0.clone()
    };
    let line = json!({
        "kind": "result",
        "record": {
            "schema": 1, "app": "0.1.0", "type": "copy-paper",
            "machine": "silhouette-cameo-2", "mapping": "2026-11-30",
            "blade": "silhouette-ratchet", "blade_depth": 2,
            "cut_intent": "through", "date": "2026-12", "origin": "send",
            "cut": [{ "speed": 5, "force": 14, "passes": 1, "result": "worked" }],
        },
        "local": {
            "id": "r1", "machine_id": machine, "material": "copy-paper",
            "at": "2026-12-01T10:00:00Z",
        },
    });
    std::fs::write(
        dir.path().join(flatcraft_engine::cutlog::FILE),
        format!("{line}\n"),
    )
    .unwrap();
    h.key_press(egui::Key::Escape);
    h.run_plan();
    open_picker(&mut h);
    // Now under Tried on this machine at the top too: either entry has
    // the card.
    h.query_all_by_label("Copy paper").next().unwrap().hover();
    h.run_plan();
    assert!(
        shows(&h, "Your setting: speed 5, force 14, 1 pass, blade 2"),
        "the card follows the new result line"
    );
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

/// A pen cuts nothing: no test cut is offered for it, and the legend says so.
#[test]
fn a_pen_step_gets_no_test_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    h.get_by_label(materials::TEST_CUT_TITLE);
    let legend = |h: &AppHarness| {
        let has = |name: &str| {
            h.query_all_by_label(name)
                .any(|n| n.accesskit_node().role() == Role::Label)
        };
        (has("Cut"), has("Drawn"))
    };
    assert_eq!(legend(&h), (true, false));
    let tool = |h: &mut AppHarness, tool: &str| {
        s.lock()
            .unwrap()
            .execute("steps.set", json!({ "id": 1, "tool": tool }), Origin::User)
            .unwrap();
        h.run_plan();
    };
    tool(&mut h, "pen");
    assert!(h.query_by_label(materials::TEST_CUT_TITLE).is_none());
    assert_eq!(legend(&h), (false, true));
    tool(&mut h, "blade");
    h.get_by_label(materials::TEST_CUT_TITLE);
    assert_eq!(legend(&h), (true, false));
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
    // The test cut card is in the Plan panel.
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    wait_for_workers(&mut h);
    let before = object(&s, square);
    let b = h.get_by_role_and_label(Role::Button, materials::TEST_CUT_BUTTON);
    assert!(!b.accesskit_node().is_disabled());
    b.click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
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
    // The square's Skip is as it was.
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
    to_layout(&mut h);
    let doc = s.lock().unwrap().doc().id();
    let undo = s.lock().unwrap().doc().undo.undo_len();
    app_mut(&mut h).cut_the_test(doc);
    h.run_plan();
    assert_eq!(patterns(&s), [peel], "no second one");
    assert_eq!(s.lock().unwrap().doc().undo.undo_len(), undo);
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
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

/// When Send selected only cannot run (a simulator plays the whole job),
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
    to_layout(&mut h);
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

/// The button follows the room: without any on this mat it opens a new
/// project (`tests/all/test_project.rs`), and it is dimmed only when not even
/// the empty mat can hold the test.
#[test]
fn a_mat_too_small_for_the_test_dims_its_button() {
    use flatcraft_engine::test_project::TestRoom;
    let card = materials::TEST_CUT_CARD;
    let here = materials::peel_button(TestRoom::Here, card);
    assert_eq!((here.label, here.why), (materials::TEST_CUT_BUTTON, None));
    let new = materials::peel_button(TestRoom::NewProject, card);
    assert_eq!((new.label, new.why), (materials::TEST_NEW_BUTTON, None));
    let none = materials::peel_button(TestRoom::Nowhere, card);
    assert_eq!(
        (none.label, none.why),
        (materials::TEST_CUT_BUTTON, Some(materials::MAT_TOO_SMALL))
    );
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
        materials::TEST_NEW_BUTTON,
        materials::TEST_NEW_CARD,
        materials::MAT_TOO_SMALL,
        flatcraft::ui::materials_window::text::LADDER_NEW_HINT,
        flatcraft::ui::materials_window::text::NARROW_NEW_HINT,
        materials::TEST_CUT_TITLE,
        materials::TEST_CUT_BUTTON,
        materials::TEST_CUT_CARD,
        flatcraft::ui::cut::PEEL_ON_MAT,
        materials::backing_text(true),
        materials::backing_text(false),
        &materials::test_cut_text("Vellum", false, true),
        &materials::test_cut_text("Vinyl", true, true),
    ];
    for t in texts {
        assert!(!t.contains('\u{2014}'), "{t}");
    }
    for t in flatcraft_materials::facts::MatTack::ALL {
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
        ("adhesive-vinyl-permanent", true),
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
            shows(
                &h,
                "only a light line. If it is cut through, lower the force"
            ),
            backing,
            "{id}"
        );
    }
    assert!(!materials::test_cut_text("Vinyl", true, true).contains("drop out"));
    assert!(materials::test_cut_text("Copy paper", false, true).contains("drop out"));
}

#[test]
fn every_group_heading_has_a_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    open_picker(&mut h);
    for g in flatcraft_materials::facts::MaterialGroup::ALL {
        // The last heading sits below the popup's fold.
        h.get_by_label(g.label()).scroll_to_me();
        h.run_plan();
        h.get_by_label(g.label()).hover();
        h.run_plan();
        assert!(shows(&h, materials::group_hint(g)), "{g:?}");
    }
    assert!(
        materials::group_hint(flatcraft_materials::facts::MaterialGroup::IronOn)
            .contains("mirrored")
    );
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
        materials::TEST_NEW_CARD.into(),
        materials::MAT_TOO_SMALL.into(),
        materials::TEST_CUT_TITLE.into(),
        materials::TEST_CUT_BUTTON.into(),
        materials::TEST_CUT_CARD.into(),
        flatcraft::ui::cut::PEEL_ON_MAT.into(),
        Setting::CutFromBack.card().into(),
        flatcraft::ui::cut_bar::MIRROR_CARD.into(),
        flatcraft::ui::cut_bar::MIRROR_OFF_CARD.into(),
        flatcraft::ui::cut_bar::MIRROR_LAYOUT_CARD.into(),
        flatcraft::ui::cut_bar::MIRROR_EACH_GROUP_CARD.into(),
        flatcraft_engine::mirror::QUESTION.into(),
        materials::backing_text(true).into(),
        materials::backing_text(false).into(),
        materials::test_cut_text("x", true, true),
        materials::test_cut_text("x", false, false),
        Setting::MatTack.card().into(),
        Setting::MaterialGroup.card().into(),
        Setting::PresetTips.card().into(),
        flatcraft::ui::settings::TIPS_HEADING.into(),
    ];
    for g in flatcraft_materials::facts::MaterialGroup::ALL {
        texts.push(g.label().into());
        texts.push(materials::group_hint(g).into());
    }
    for t in flatcraft_materials::facts::MatTack::ALL {
        texts.push(materials::tack_text(t).into());
    }
    for text in &texts {
        let low = text.to_lowercase();
        for b in BRANDS {
            assert!(!low.contains(b), "'{b}' in: {text}");
        }
    }
}

/// Without any value the hint sends nobody into a test cut that is refused: the
/// ladder finds the force, and the test waits for a typed one.
#[test]
fn the_test_cut_card_of_a_material_without_values_offers_the_ladder() {
    let dir = tempfile::tempdir().unwrap();
    common::own_type(
        dir.path(),
        "copy-paper",
        "own-mystery-foil",
        "Mystery",
        |t| t.split("[[start]]").next().unwrap().to_string(),
    );
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "own-mystery-foil");
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    let off = |h: &AppHarness, label: &str| {
        let b = h.get_by_role_and_label(egui::accesskit::Role::Button, label);
        b.accesskit_node().is_disabled()
    };
    assert!(off(&h, materials::TEST_CUT_BUTTON));
    assert!(!off(&h, flatcraft::ui::materials_window::text::LADDER));
    h.get_by_label(materials::TEST_CUT_TITLE).hover();
    h.run_plan();
    assert!(!shows(&h, "These are starting values"));
    assert!(shows(&h, "FlatCraft has no values for "));
    // The picker does not send there either.
    let card = {
        let g = s.lock().unwrap();
        let p = g
            .profiles
            .plotter(&g.doc().document.job.plotter_id)
            .unwrap();
        let cards = materials::cards(&g, Some(&p), None, &g.cut_log());
        let own = cards.iter().find(|c| c.id == "own-mystery-foil").unwrap();
        materials::card_text(own)
    };
    assert!(!card.contains(materials::NEVER_CUT_TEXT), "{card}");
    assert!(card.contains("force ladder"), "{card}");
    // With a typed force the test can go.
    s.lock()
        .unwrap()
        .execute("job.set_overrides", json!({ "force": 9 }), Origin::User)
        .unwrap();
    h.run_plan();
    assert!(!off(&h, materials::TEST_CUT_BUTTON));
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
    assert!(
        h.query_by_label(&flatcraft::ui::groups::full(&test_cut_text(
            &name, false, true
        )))
        .is_some()
    );
}

/// A test pattern with the peel test is the test cut already: neither
/// the Plan panel nor the Job panel offers another one.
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
    s.lock()
        .unwrap()
        .execute(
            "object.set_test_pattern",
            json!({ "id": id, "disable": ["peel"] }),
            Origin::User,
        )
        .unwrap();
    // Without its peel test, the card is back (in the Plan panel; Prepare
    // keeps none).
    wait_for_workers(&mut h);
    assert!(h.query_by_label(materials::TEST_CUT_TITLE).is_none());
    to_cut(&mut h);
    wait_for_workers(&mut h);
    h.get_by_label(materials::TEST_CUT_TITLE);
}
