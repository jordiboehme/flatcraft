//! The X on hint cards, its note with Undo, the line "2 hidden hints" and
//! the checkboxes of Settings > General > Hints.

use crate::common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::inspector::hide::{self, *};
use flatcraft::ui::inspector::{KNOWN_TIPS, blocks, object};
use flatcraft::ui::{settings_window, toasts};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::prefs::{PanelUser, Preferences};
use flatcraft_engine::report::{Code, Issue, Severity};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock().unwrap().execute(id, params, Origin::User).unwrap()
}

fn moved(s: &SharedSession, id: u64, x: f64, y: f64) {
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
}

/// The window in Layout with the objects `places` (50 mm squares at these
/// corners), all selected.
fn window(dir: &tempfile::TempDir, places: &[(f64, f64)]) -> (SharedSession, AppHarness, Vec<u64>) {
    let s = session(dir);
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    let ids: Vec<u64> = places
        .iter()
        .map(|(x, y)| {
            let id = import_square(&s);
            moved(&s, id, *x, *y);
            id
        })
        .collect();
    run(&s, "object.select", json!({ "ids": ids }));
    let mut h = harness_sized(dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    (s, h, ids)
}

/// One hint good to know: two squares overlap.
const OVERLAP: [(f64, f64); 2] = [(20.0, 20.0), (40.0, 40.0)];
/// Two warnings: two pairs of squares that nearly touch.
const CLOSE: [(f64, f64); 4] = [(20.0, 20.0), (70.3, 20.0), (20.0, 150.0), (70.3, 150.0)];

fn settle_hints(h: &mut AppHarness) {
    h.run_plan();
    wait_for_workers(h);
    h.run_plan();
}

fn click(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    settle_hints(h);
}

/// The first X of a hint about the design.
fn first_x(h: &mut AppHarness) {
    h.query_all_by_label(HIDE_HERE)
        .next()
        .expect("an X")
        .click();
    settle_hints(h);
}

fn xs(h: &AppHarness) -> usize {
    h.query_all_by_label(HIDE_HERE).count()
}

fn says(h: &AppHarness, text: &str) -> bool {
    painted_texts(h).iter().any(|t| t == text)
}

fn notes(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

fn hidden_in(s: &SharedSession) -> (usize, usize) {
    let s = s.lock().unwrap();
    let d = &s.doc().document;
    (d.ignored_pairs.len(), d.hidden_issues.len())
}

fn stored(dir: &tempfile::TempDir) -> Preferences {
    Preferences::load(dir.path())
}

fn issue(code: Code, severity: Severity) -> Issue {
    Issue {
        code,
        severity,
        hidden: false,
        object_ids: vec![1],
        paths: 0,
        message: "m".into(),
        hint: "h".into(),
        fixes: Vec::new(),
    }
}

/// Every code in every severity: an X only where the hint can be hidden,
/// and the note that goes with it.
#[test]
fn an_x_is_only_on_what_can_be_hidden() {
    for code in Code::ALL {
        for severity in [Severity::Info, Severity::Warning, Severity::Error] {
            let i = issue(code, severity);
            let x = project_x(&i);
            assert_eq!(x.is_some(), i.can_hide(), "{code:?} {severity:?}");
            if severity == Severity::Error {
                assert!(x.is_none(), "{code:?}: nothing red has an X");
            }
            let Some(x) = x else { continue };
            let want = match severity {
                Severity::Info if code.good_to_know() => (HIDE_KIND_CARD, NOTE_KIND),
                Severity::Info => (HIDE_HINT_CARD, NOTE_HERE),
                _ => (HIDE_WARNING_CARD, NOTE_HERE),
            };
            assert_eq!((x.card, x.note), want, "{code:?} {severity:?}");
        }
    }
    let mut hidden = issue(Code::Hairline, Severity::Warning);
    hidden.hidden = true;
    assert!(project_x(&hidden).is_none());
}

#[test]
fn the_x_hides_a_hint_good_to_know_and_undo_brings_it_back() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, _) = window(&dir, &OVERLAP);
    assert_eq!(xs(&h), 1);
    let before = undo_len(&s);
    first_x(&mut h);
    assert_eq!(xs(&h), 0);
    assert_eq!(undo_len(&s), before + 1);
    assert_eq!(hidden_in(&s), (1, 0));
    assert!(
        notes(&h).contains(&NOTE_KIND.to_string()),
        "{:?}",
        notes(&h)
    );
    h.get_by_label("1 hidden hint");
    h.get_by_role_and_label(Role::Button, SHOW_AGAIN);
    assert!(says(&h, object::NOTHING_SHOWN));
    assert!(!says(&h, object::NO_HINTS));
    // The Undo of the note, not the one of the app bar.
    note_undo(&mut h);
    assert_eq!(xs(&h), 1);
    assert_eq!(hidden_in(&s), (0, 0));
    assert!(h.query_by_label("1 hidden hint").is_none());
}

/// The Undo of the newest note.
fn note_undo(h: &mut AppHarness) {
    let undo = h
        .query_all_by_role_and_label(Role::Button, toasts::UNDO)
        .last()
        .expect("a note with Undo");
    undo.click();
    settle_hints(h);
}

#[test]
fn hidden_warnings_are_counted_and_show_again_brings_them_back() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, _) = window(&dir, &CLOSE);
    assert_eq!(xs(&h), 2);
    first_x(&mut h);
    assert!(
        notes(&h).contains(&NOTE_HERE.to_string()),
        "{:?}",
        notes(&h)
    );
    h.get_by_label("1 hidden hint");
    first_x(&mut h);
    h.get_by_label("2 hidden hints");
    assert!(says(&h, object::NOTHING_SHOWN));
    assert!(!says(&h, object::NO_HINTS));
    click(&mut h, SHOW_AGAIN);
    assert_eq!(xs(&h), 2);
    assert_eq!(hidden_in(&s), (0, 0));
    assert!(h.query_by_label("2 hidden hints").is_none());
}

#[test]
fn undo_of_the_note_keeps_later_work_and_finds_its_project() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, ids) = window(&dir, &CLOSE);
    first_x(&mut h);
    let first_note = app(&h).ui.toasts.last().unwrap().clone();
    first_x(&mut h);
    // The person goes on working, then looks at another project.
    moved(&s, ids[0], 20.0, 22.0);
    let doc_id = s.lock().unwrap().doc().id();
    run(&s, "document.new", json!({}));
    settle_hints(&mut h);
    app_mut(&mut h).ui.toasts.retain(|t| t.id == first_note.id);
    h.run_plan();
    note_undo(&mut h);
    let s = s.lock().unwrap();
    let doc = &s.docs[s.doc_index(doc_id).unwrap()].document;
    assert_eq!(doc.ignored_pairs.len(), 1, "only the first hint is back");
    let center = doc.get(ObjectId(ids[0])).unwrap().transform.center_mm;
    assert!((center.y - 47.0).abs() < 0.01, "the move stays: {center:?}");
    assert_ne!(s.doc().id(), doc_id, "the other project stays in front");
}

#[test]
fn a_hint_that_stops_the_cut_has_no_x() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, h, _) = window(&dir, &[(-20.0, 20.0)]);
    assert!(
        says(&h, Code::OutsideArea.title()),
        "{:?}",
        painted_texts(&h)
    );
    assert_eq!(xs(&h), 0);
    assert!(h.query_by_label(blocks::HIDE_TIP).is_none());
}

#[test]
fn the_x_works_with_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, _) = window(&dir, &OVERLAP);
    let focused = |h: &AppHarness| {
        h.get_by_role_and_label(Role::Button, HIDE_HERE)
            .accesskit_node()
            .is_focused()
    };
    let mut tabs = 0;
    while !focused(&h) {
        tabs += 1;
        assert!(tabs < 200, "Tab never reaches the X");
        h.key_press(Key::Tab);
        h.run_plan();
    }
    h.key_press(Key::Enter);
    settle_hints(&mut h);
    assert_eq!(hidden_in(&s), (1, 0));
}

#[test]
fn a_kind_switched_off_shows_nowhere_and_is_not_counted() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, _) = window(&dir, &OVERLAP);
    blocks::hide_tip(&h.ctx, &kind_tip(Code::ObjectsOverlap));
    settle_hints(&mut h);
    assert!(stored(&dir).hidden_tips.contains("hint.objects_overlap"));
    assert_eq!(xs(&h), 0);
    assert!(!says(&h, Code::ObjectsOverlap.title()));
    assert!(
        !h.query_all_by_label_contains("hidden hint")
            .next()
            .is_some()
    );
    assert!(says(&h, object::NOTHING_SHOWN));
    assert!(!says(&h, object::NO_HINTS));
    assert_eq!(hidden_in(&s), (0, 0));
    // No note: nothing was hidden with an X.
    assert!(notes(&h).is_empty(), "{:?}", notes(&h));
}

#[test]
fn the_report_of_an_import_leaves_out_a_kind_switched_off() {
    let dir = tempfile::tempdir().unwrap();
    let (s, h, ids) = window(&dir, &OVERLAP);
    drop(h);
    let result = run(&s, "document.check", json!({ "ids": ids }));
    let doc_id = s.lock().unwrap().doc().id();
    let mut card = flatcraft::ui::report::ImportCard::from_result(
        doc_id,
        "Test".into(),
        &json!({ "ids": ids, "report": result }),
    )
    .expect("a card with the overlap");
    assert_eq!(card.all().len(), 1);
    assert!(card.shows());
    card.off = vec![Code::ObjectsOverlap];
    assert!(card.all().is_empty());
    assert!(!card.shows());
}

// ------------------------------------------------------------- Settings

fn open_settings(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "General").click();
    h.run_plan();
}

fn tick(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::CheckBox, label).click();
    h.run_plan();
}

fn ticked(h: &AppHarness, label: &str) -> bool {
    h.get_by_role_and_label(Role::CheckBox, label)
        .accesskit_node()
        .toggled()
        == Some(egui::accesskit::Toggled::True)
}

fn press(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, label).click();
    settle_hints(h);
}

const TITLES: [&str; 8] = [
    "Start with a test cut",
    "Different from your last good cut",
    "How a blade angle is counted",
    "Strokes cut once",
    "Objects overlap",
    "Close objects in a group",
    "Merged outline in pieces",
    "Thin band",
];

#[test]
fn settings_has_a_checkbox_per_kind() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .update_prefs(|p| {
            p.hidden_tips.insert("gone.tip".into());
        })
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    open_settings(&mut h);
    for title in TITLES {
        assert!(ticked(&h, title), "{title}");
    }
    for text in ["Tips", "Good to know", settings_window::WARNINGS_NOTE] {
        h.get_by_label(text);
    }
    assert!(
        h.get_by_role_and_label(Role::Button, settings_window::SHOW_ALL)
            .accesskit_node()
            .is_disabled()
    );
    // Cancel keeps everything on.
    tick(&mut h, "Objects overlap");
    assert!(!ticked(&h, "Objects overlap"));
    press(&mut h, "Cancel");
    assert_eq!(stored(&dir).hidden_tips.len(), 1);
    // Apply stores it, Show all hints turns it on again.
    open_settings(&mut h);
    tick(&mut h, "Objects overlap");
    tick(&mut h, "Start with a test cut");
    press(&mut h, "Apply");
    let off = stored(&dir).hidden_tips;
    assert!(off.contains("hint.objects_overlap"), "{off:?}");
    assert!(off.contains(KNOWN_TIPS[0]), "{off:?}");
    assert!(blocks::tip_hidden(&h.ctx, "hint.objects_overlap"));
    press(&mut h, settings_window::SHOW_ALL);
    for title in TITLES {
        assert!(ticked(&h, title), "{title}");
    }
    press(&mut h, "OK");
    // An id this version does not know stays in the file.
    assert_eq!(stored(&dir).hidden_tips, ["gone.tip".to_string()].into());
    assert!(!blocks::tip_hidden(&h.ctx, "hint.objects_overlap"));
}

#[test]
fn the_rows_are_named_like_the_hints_and_search_finds_them() {
    for code in Code::ALL.into_iter().filter(|c| c.good_to_know()) {
        let row = settings_window::row(&kind_tip(code));
        assert_eq!(row.label, code.title());
    }
    assert_eq!(
        Code::ALL.into_iter().filter(|c| c.good_to_know()).count(),
        5
    );
    for id in KNOWN_TIPS {
        assert!(settings_window::has_pref(id), "{id}");
    }
    for title in TITLES {
        assert_eq!(settings_window::search(title)[0].label, title);
    }
}

#[test]
fn an_x_while_settings_has_changes_is_not_lost() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    open_settings(&mut h);
    tick(&mut h, "Thin band");
    // The X of an advice, while the change above waits for Apply.
    blocks::hide_tip(&h.ctx, KNOWN_TIPS[0]);
    settle_hints(&mut h);
    assert!(!ticked(&h, "Start with a test cut"), "the X unticks it");
    assert!(!ticked(&h, "Thin band"), "the change stays");
    press(&mut h, "OK");
    let p = stored(&dir).hidden_tips;
    assert!(p.contains(KNOWN_TIPS[0]), "{p:?}");
    assert!(p.contains("hint.offset_band_thin"), "{p:?}");
}

/// Apply writes only what the person changed, so a tip hidden meanwhile
/// stays hidden.
#[test]
fn apply_merges_hidden_tips_one_by_one() {
    let base = Preferences::default();
    let mut draft = base.clone();
    draft.hidden_tips.insert("hint.objects_overlap".into());
    let mut stored = base.clone();
    stored.hidden_tips.insert(KNOWN_TIPS[0].into());
    settings_window::merge(&draft, &base, &mut stored);
    assert_eq!(stored.hidden_tips.len(), 2, "{:?}", stored.hidden_tips);
}

/// The preferences 0.1.0 to 0.4.0 wrote load as they are, and 0.4.0 reads
/// what this version writes: the new ids are only more strings in the set
/// it already has.
#[test]
fn settings_of_earlier_versions_keep_what_was_hidden() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("preferences.toml"),
        "hidden_tips = [\"job.test_cut\", \"job.test_cut.folded/kraft-paper\"]\n",
    )
    .unwrap();
    let mut p = stored(&dir);
    assert!(p.hidden_tips.contains(KNOWN_TIPS[0]));
    assert_eq!(p.hidden_tips.len(), 2);
    p.hidden_tips.extend(
        Code::ALL
            .into_iter()
            .filter(|c| c.good_to_know())
            .map(kind_tip),
    );
    p.hidden_tips
        .extend(KNOWN_TIPS.iter().map(|i| i.to_string()));
    p.save(dir.path()).unwrap();
    // 0.4.0 reads `hidden_tips` as a set of strings and ignores keys it
    // does not know.
    let text = std::fs::read_to_string(dir.path().join("preferences.toml")).unwrap();
    let old: toml::Table = toml::from_str(&text).unwrap();
    let old: std::collections::BTreeSet<String> = old["hidden_tips"].clone().try_into().unwrap();
    assert!(old.contains(KNOWN_TIPS[0]));
    assert!(old.contains("job.test_cut.folded/kraft-paper"));
}

#[test]
fn texts_have_no_em_dash_and_no_we() {
    for t in [
        HIDE_HERE,
        HIDE_KIND_CARD,
        HIDE_WARNING_CARD,
        HIDE_HINT_CARD,
        NOTE_TIP,
        NOTE_KIND,
        NOTE_HERE,
        UNDO_HIDE_CARD,
        SHOW_AGAIN_CARD,
        settings_window::WARNINGS_NOTE,
    ] {
        assert!(!t.contains('\u{2014}'), "{t}");
        assert!(
            !t.split_whitespace().any(|w| w.eq_ignore_ascii_case("we")),
            "{t}"
        );
    }
    let _ = (hide::hidden_line(1), Modifiers::NONE);
}

/// Three squares in one group: two nearly touch, the third is far away.
fn grouped(h: &mut AppHarness, s: &SharedSession, ids: &[u64]) {
    run(s, "object.group", json!({ "ids": ids }));
    settle_hints(h);
}

#[test]
fn a_card_with_an_x_has_no_ignore_button() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, ids) = window(&dir, &CLOSE);
    assert_eq!(xs(&h), 2);
    assert!(h.query_by_label("Ignore for this object pair").is_none());
    assert_eq!(h.query_all_by_label("Move apart").count(), 2);
    grouped(&mut h, &s, &ids[..2]);
    assert!(says(&h, Code::GroupObjectsClose.title()));
    assert!(h.query_by_label("Ignore for this group").is_none());
}

/// The X of a group's card hides what its button hid: the group's hint,
/// whatever its members do later.
#[test]
fn the_x_of_a_group_card_hides_the_hint_for_the_group() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, ids) = window(&dir, &[(20.0, 20.0), (70.3, 20.0), (200.0, 200.0)]);
    grouped(&mut h, &s, &ids);
    assert_eq!(xs(&h), 1);
    let before = undo_len(&s);
    first_x(&mut h);
    assert_eq!(undo_len(&s), before + 1);
    // The third one comes close: the same group, so still hidden.
    moved(&s, ids[2], 120.6, 20.0);
    settle_hints(&mut h);
    assert_eq!(xs(&h), 0, "{:?}", painted_texts(&h));
    h.get_by_label("1 hidden hint");
    note_undo(&mut h);
    assert_eq!(xs(&h), 1);
    assert!(h.query_by_label("1 hidden hint").is_none());
}

#[test]
fn a_hint_good_to_know_says_so_and_a_warning_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, h, _) = window(&dir, &OVERLAP);
    h.get_by_label("Good to know");
    let dir = tempfile::tempdir().unwrap();
    let (_s, h, _) = window(&dir, &CLOSE);
    assert_eq!(xs(&h), 2);
    assert!(h.query_by_label("Good to know").is_none());
}

#[test]
fn the_x_of_a_card_is_level_with_its_title() {
    let dir = tempfile::tempdir().unwrap();
    for places in [&OVERLAP[..], &CLOSE[..]] {
        let (_s, h, _) = window(&dir, places);
        let x = h.query_all_by_label(HIDE_HERE).next().unwrap().rect();
        let title = if places.len() == 2 {
            Code::ObjectsOverlap
        } else {
            Code::ObjectsClose
        };
        let title = h.query_all_by_label(title.title()).next().unwrap().rect();
        let off = x.center().y - title.center().y;
        // Text snaps to whole pixels, so a point either way.
        assert!(off.abs() <= 1.0, "{off}: {x:?} {title:?}");
    }
}

#[test]
fn the_x_is_dimmed_while_the_objects_are_checked_again() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, ids) = window(&dir, &OVERLAP);
    let dimmed = |h: &AppHarness| {
        h.get_by_role_and_label(Role::Button, HIDE_HERE)
            .accesskit_node()
            .is_disabled()
    };
    assert!(!dimmed(&h));
    // A check that runs until it is told to stop.
    app_mut(&mut h)
        .ui
        .prepare
        .object_hints
        .set_checker(std::sync::Arc::new(|_, _, stop| {
            while !stop() {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            None
        }));
    moved(&s, ids[1], 41.0, 40.0);
    for _ in 0..5 {
        h.step();
    }
    assert!(dimmed(&h));
}
