//! "How did it go?": two questions per blade step of a cut, "This counts
//! as" live, the folded "More", and the force ladder's grid (spec Part
//! 5b). Only the person rates a cut; the thumbs are gone.

use crate::common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::outcome::{self, BlockState, RatingDialog, counts_as};
use flatcraft::ui::rated_step::{self, RatedStep};
use flatcraft_core::document::Tool;
use flatcraft_engine::cutlog::{self, CutEntry};
use flatcraft_engine::materials::{Backing, Through};
use flatcraft_engine::session::Origin;
use flatcraft_materials::record::{CutResult, RecordOrigin};
use serde_json::json;

const VINYL: &str = "adhesive-vinyl-permanent";
const PAPER: &str = "copy-paper";

fn run(
    s: &flatcraft_mcp::SharedSession,
    cmd: &str,
    params: serde_json::Value,
) -> serde_json::Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// A tall window with cards that open at once.
fn tall(dir: &tempfile::TempDir, s: &flatcraft_mcp::SharedSession) -> AppHarness {
    let h = harness_sized(dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    h
}

/// A square of `material` sent once to File Output.
fn sent(material: &str) -> (tempfile::TempDir, flatcraft_mcp::SharedSession) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": material }));
    run(&s, "job.send", json!({}));
    (dir, s)
}

fn newest(s: &flatcraft_mcp::SharedSession) -> CutEntry {
    s.lock().unwrap().cut_log().entries.last().unwrap().clone()
}

/// Opens the question about the newest cut.
fn open(h: &mut AppHarness, s: &flatcraft_mcp::SharedSession) {
    let e = newest(s);
    let d = RatingDialog::about(&e, &s.lock().unwrap()).expect("the cut can be rated");
    app_mut(h).ui.outcome = Some(d);
    h.run_plan();
}

fn dialog(h: &AppHarness) -> &RatingDialog {
    app(h).ui.outcome.as_ref().expect("the question is open")
}

/// The `i`-th radio button named `label` (one per block).
fn radio<'a>(h: &'a AppHarness, label: &'a str, i: usize) -> egui_kittest::Node<'a> {
    h.query_all_by_role_and_label(Role::RadioButton, label)
        .nth(i)
        .unwrap_or_else(|| panic!("radio {label} #{i}"))
}

fn pick(h: &mut AppHarness, label: &str, i: usize) {
    radio(h, label, i).click();
    h.run_plan();
}

/// The question's dialog node.
fn the_dialog(h: &AppHarness) -> egui_kittest::Node<'_> {
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Dialog)
        .find(|d| d.query_by_label(TITLE_TEXT).is_some())
        .expect("the question is open")
}

const TITLE_TEXT: &str = outcome::TITLE;

/// The button `label` in the question, if it shows.
fn in_dialog<'a>(h: &'a AppHarness, label: &'a str) -> Option<egui_kittest::Node<'a>> {
    the_dialog(h).query_by_role_and_label(Role::Button, label)
}

fn press(h: &mut AppHarness, label: &str) {
    in_dialog(h, label)
        .unwrap_or_else(|| panic!("{label}"))
        .click();
    h.run_plan();
}

fn save(h: &mut AppHarness) {
    press(h, outcome::SAVE);
    h.run_plan();
}

fn shows(h: &AppHarness, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.query_all_by_label_contains(text).next().is_some()
        || h.root()
            .children_recursive()
            .any(|n| n.accesskit_node().value().is_some_and(|v| v.contains(text)))
}

fn toasts(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

fn block(through: Option<Through>, backing: Option<Backing>, something_else: bool) -> BlockState {
    BlockState {
        through,
        backing,
        something_else,
        ..BlockState::default()
    }
}

#[test]
fn the_second_question_is_dimmed_after_no() {
    let (dir, s) = sent(VINYL);
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    h.get_by_label(outcome::THROUGH_Q);
    h.get_by_label(outcome::BACKING_Q);
    pick(&mut h, outcome::THROUGH_NO, 0);
    for label in [outcome::BACKING_NO, outcome::BACKING_YES] {
        assert!(
            radio(&h, label, 0).accesskit_node().is_disabled(),
            "{label}"
        );
    }
    pick(&mut h, outcome::THROUGH_YES, 0);
    for label in [outcome::BACKING_NO, outcome::BACKING_YES] {
        assert!(
            !radio(&h, label, 0).accesskit_node().is_disabled(),
            "{label}"
        );
    }
}

#[test]
fn this_counts_as_follows_the_table() {
    use Backing as B;
    use CutResult::*;
    use Through as T;
    // The six rows of spec Part 5b.
    let rows = [
        (block(Some(T::No), None, false), Some(TooShallow)),
        (block(Some(T::Places), Some(B::No), false), Some(TooShallow)),
        (block(Some(T::Places), Some(B::Yes), false), Some(Other)),
        (block(Some(T::Yes), Some(B::No), false), Some(Worked)),
        (block(Some(T::Yes), Some(B::Yes), false), Some(TooDeep)),
        (block(Some(T::Yes), Some(B::No), true), Some(Other)),
    ];
    for (b, want) in &rows {
        assert_eq!(counts_as(b), *want, "{b:?}");
    }
    // Not answered yet: nothing; "No" needs no second answer.
    assert_eq!(counts_as(&block(None, None, false)), None);
    assert_eq!(counts_as(&block(Some(T::Yes), None, false)), None);
    assert_eq!(
        counts_as(&block(Some(T::No), Some(B::Yes), false)),
        Some(TooShallow)
    );

    // In the window it follows the answers, with its card.
    let (dir, s) = sent(VINYL);
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    pick(&mut h, outcome::THROUGH_YES, 0);
    pick(&mut h, outcome::BACKING_NO, 0);
    let worked = outcome::counts_as_text(Some(Worked));
    assert_eq!(worked, "This counts as: Worked");
    h.get_by_label(&worked).hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, outcome::COUNTS_AS_HINT));
    assert_eq!(
        outcome::COUNTS_AS_HINT,
        "Too shallow: the blade needs more. Worked: right in the window. Too deep: the blade went into the backing or the mat.\nOther: not about force, so it stays in your log but does not move anything."
    );
    pick(&mut h, outcome::BACKING_YES, 0);
    h.get_by_label(&outcome::counts_as_text(Some(TooDeep)));
    h.get_by_role_and_label(Role::CheckBox, outcome::SOMETHING_ELSE)
        .click();
    h.run_plan();
    h.get_by_label(&outcome::counts_as_text(Some(Other)));
}

#[test]
fn a_through_cut_asks_about_the_mat() {
    let (dir, s) = sent(PAPER);
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    assert!(dialog(&h).blocks[0].mat, "copy paper is cut through");
    h.get_by_label(outcome::MAT_Q);
    assert!(h.query_by_label(outcome::BACKING_Q).is_none());
    // Vinyl on its backing sheet asks about the backing.
    let (dir, s) = sent(VINYL);
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    h.get_by_label(outcome::BACKING_Q);
    assert!(h.query_by_label(outcome::MAT_Q).is_none());
}

#[test]
fn more_is_folded_and_prefilled_with_the_depth() {
    let (dir, s) = sent(PAPER);
    let mut h = tall(&dir, &s);
    let logged = newest(&s).steps[0].blade_depth;
    assert!(logged.is_some());
    open(&mut h, &s);
    assert!(!dialog(&h).more_open);
    assert!(h.query_by_label(outcome::DEPTH_USED).is_none(), "folded");
    assert!(h.query_by_label(outcome::NEW_BLADE).is_none(), "folded");
    press(&mut h, outcome::MORE);
    assert!(dialog(&h).more_open);
    assert_eq!(dialog(&h).blocks[0].blade_depth, logged);
    let depth = h.get_by_label(outcome::DEPTH_USED);
    assert_eq!(
        depth.accesskit_node().value().as_deref(),
        Some(logged.unwrap().to_string().as_str())
    );
    h.get_by_role_and_label(Role::CheckBox, outcome::NEW_BLADE);
    h.get_by_label(outcome::NOTE);

    // A step with its own blade setting is prefilled with it.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": PAPER }));
    let step = s.lock().unwrap().doc().document.active_step().0;
    run(&s, "steps.set", json!({ "id": step, "blade_setting": 4 }));
    run(&s, "job.send", json!({}));
    let d = RatingDialog::about(&newest(&s), &s.lock().unwrap()).unwrap();
    assert_eq!(d.blocks[0].blade_depth, Some(4));
}

/// The rating word in Jobs is the worst result of the design steps: a cut
/// with one step that worked and one too deep reads "Too deep", and the
/// card lists both. A rated ladder alone reads "Rated".
#[test]
fn the_rating_word_is_the_worst_result_and_the_card_lists_every_step() {
    let (_dir, s) = sent(VINYL);
    let mut e = newest(&s);
    let mut second = e.steps[0].clone();
    second.name = "Second pass".into();
    e.steps.push(second);
    let first = e.steps[0].name.clone();
    let order = [
        CutResult::Worked,
        CutResult::Other,
        CutResult::TooShallow,
        CutResult::TooDeep,
    ];
    for (i, worse) in order.iter().enumerate() {
        for better in &order[..=i] {
            for steps in [
                vec![(0, *better), (1, *worse)],
                vec![(0, *worse), (1, *better)],
            ] {
                e.rating = Some(cutlog::EntryRating {
                    steps,
                    note: "crisp".into(),
                });
                assert_eq!(
                    outcome::rating_word(&e),
                    Some(outcome::result_name(*worse)),
                    "{better:?} and {worse:?}"
                );
            }
        }
    }
    e.rating = Some(cutlog::EntryRating {
        steps: vec![(0, CutResult::Worked), (1, CutResult::TooDeep)],
        note: "crisp".into(),
    });
    assert_eq!(outcome::rating_word(&e), Some("Too deep"));
    let card = outcome::rating_card(&e);
    assert!(card.contains(&format!("{first}: worked.")), "{card}");
    assert!(card.contains("Second pass: too deep."), "{card}");
    assert!(card.contains("Note: crisp"), "{card}");

    // A ladder alone: its squares are tries, so the word is "Rated".
    for st in &mut e.steps {
        st.ladder = Some(flatcraft_core::test_pattern::Ladder {
            start_force: 8,
            step: 2,
            count: 2,
        });
    }
    assert_eq!(outcome::rating_word(&e), Some("Rated"));
}

/// Drops the blade depths the newest cut logged, as for a blade step
/// whose material gave no depth.
fn forget_depths(dir: &tempfile::TempDir) {
    let path = cutlog::path(dir.path());
    let text = std::fs::read_to_string(&path).unwrap();
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let i = lines
        .iter()
        .rposition(|l| l.contains(r#""steps""#))
        .expect("the cut's line");
    let mut v: serde_json::Value = serde_json::from_str(&lines[i]).unwrap();
    v["blade_depth"] = serde_json::Value::Null;
    for st in v["steps"].as_array_mut().unwrap() {
        st["blade_depth"] = serde_json::Value::Null;
    }
    lines[i] = v.to_string();
    std::fs::write(&path, lines.join("\n") + "\n").unwrap();
}

/// A blade step that logged no depth starts with an empty depth field
/// whose card asks for it, and a rating that never touched it stores no
/// depth: FlatCraft never invents a fact of a cut.
#[test]
fn an_unknown_depth_starts_empty_and_is_never_stored() {
    let (dir, s) = sent(PAPER);
    forget_depths(&dir);
    let e = newest(&s);
    assert_eq!(e.steps[0].blade_depth, None);
    assert!(e.steps[0].blade.is_some(), "a blade with a depth range");
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    assert_eq!(dialog(&h).blocks[0].blade_depth, None);
    press(&mut h, outcome::MORE);
    let depth = h.get_by_label(outcome::DEPTH_USED);
    assert_eq!(depth.accesskit_node().value().as_deref(), Some(""));
    depth.hover();
    h.run_plan();
    assert!(shows(&h, outcome::DEPTH_UNKNOWN));
    pick(&mut h, outcome::THROUGH_YES, 0);
    pick(&mut h, outcome::BACKING_NO, 0);
    save(&mut h);
    let log = s.lock().unwrap().cut_log();
    let sent = log
        .records()
        .iter()
        .find(|r| r.record.origin == RecordOrigin::Send)
        .expect("the rating's record");
    assert_eq!(sent.record.blade_depth, None);
}

/// Two blade steps and a force ladder in one job: one block per blade
/// step, and the grid for the ladder.
#[test]
fn a_mixed_job_shows_one_block_per_blade_step_and_the_grid() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": VINYL }));
    {
        let mut g = s.lock().unwrap();
        let other = g
            .execute(
                "object.import_svg",
                json!({ "svg": SQUARE_SVG.replace("x=\"20\"", "x=\"120\""), "name": "other" }),
                Origin::User,
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        g.execute("steps.add", json!({ "ids": [other] }), Origin::User)
            .unwrap();
    }
    run(&s, "materials.force_ladder", json!({ "id": PAPER }));
    run(&s, "job.send", json!({}));
    let e = newest(&s);
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    let d = dialog(&h).clone();
    assert_eq!(d.blocks.len(), 2, "{:?}", d.blocks);
    assert!(
        d.blocks
            .iter()
            .all(|b| e.steps[b.step as usize].ladder.is_none())
    );
    assert_eq!(d.ladders.len(), 1);
    let grid = &d.ladders[0];
    assert!(e.steps[grid.run as usize].ladder.is_some());
    assert!(
        grid.heading
            .starts_with("Force ladder on Copy paper, Cameo 2, speed "),
        "{}",
        grid.heading
    );
    assert!(grid.heading.contains(" 1 pass"), "{}", grid.heading);
    let forces: Vec<u8> = e
        .steps
        .iter()
        .filter(|st| st.ladder.is_some())
        .map(|st| st.force)
        .collect();
    assert_eq!(grid.squares.iter().map(|q| q.0).collect::<Vec<_>>(), forces);
    assert!(
        grid.squares.iter().all(|q| q.1.is_none()),
        "every square starts at Skip"
    );
    // Two blocks of questions, then the grid with its columns and rows.
    assert_eq!(
        h.query_all_by_role_and_label(Role::RadioButton, outcome::THROUGH_YES)
            .count(),
        2
    );
    h.get_by_label(&grid.heading);
    for col in [
        outcome::NOT_THROUGH,
        outcome::THROUGH_FINE,
        outcome::BACKING_CUT,
        outcome::SKIP,
    ] {
        h.get_by_label(col);
    }
    for f in &forces {
        h.get_by_label(&format!("Force {f}"));
        h.get_by_role_and_label(
            Role::RadioButton,
            &outcome::square_name(*f, outcome::NOT_THROUGH),
        );
    }
    // Block headings name the steps.
    for b in &d.blocks {
        assert!(shows(&h, &b.values), "{}", b.values);
    }
}

#[test]
fn the_ladder_grid_stores_rated_squares_and_skips_the_rest() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(&s, "job.set_material", json!({ "id": PAPER }));
    run(&s, "materials.force_ladder", json!({ "id": PAPER }));
    run(&s, "job.send", json!({}));
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    assert!(dialog(&h).blocks.is_empty(), "only the ladder");
    let forces: Vec<u8> = dialog(&h).ladders[0].squares.iter().map(|q| q.0).collect();
    // Save waits for a rated square.
    assert!(
        in_dialog(&h, outcome::SAVE)
            .unwrap()
            .accesskit_node()
            .is_disabled()
    );
    let name = |f: u8, col: &str| outcome::square_name(f, col);
    h.get_by_role_and_label(Role::RadioButton, &name(forces[0], outcome::NOT_THROUGH))
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::RadioButton, &name(forces[2], outcome::THROUGH_FINE))
        .click();
    h.run_plan();
    let last = *forces.last().unwrap();
    h.get_by_role_and_label(Role::RadioButton, &name(last, outcome::BACKING_CUT))
        .click();
    h.run_plan();
    // A square picked and set back to Skip is not stored.
    h.get_by_role_and_label(Role::RadioButton, &name(forces[1], outcome::THROUGH_FINE))
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::RadioButton, &name(forces[1], outcome::SKIP))
        .click();
    h.run_plan();
    save(&mut h);
    assert!(app(&h).ui.outcome.is_none());
    let log = s.lock().unwrap().cut_log();
    let all = log.records();
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].record.origin, RecordOrigin::Ladder);
    let cuts: Vec<(u8, CutResult)> = all[0]
        .record
        .cut
        .iter()
        .map(|c| (c.force, c.result))
        .collect();
    assert_eq!(
        cuts,
        [
            (forces[0], CutResult::TooShallow),
            (forces[2], CutResult::Worked),
            (last, CutResult::TooDeep)
        ]
    );
    assert_eq!(
        toasts(&h),
        [outcome::SAVED],
        "a ladder never makes the setting"
    );
}

#[test]
fn save_toasts_say_remember_or_your_setting() {
    assert_eq!(outcome::SAVED, "Saved. FlatCraft will remember.");
    assert_eq!(outcome::SAVED_SETTING, "Saved. This is your setting now.");
    let (dir, s) = sent(VINYL);
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    pick(&mut h, outcome::THROUGH_NO, 0);
    save(&mut h);
    assert_eq!(toasts(&h), [outcome::SAVED]);
    app_mut(&mut h).ui.toasts.clear();
    run(&s, "job.send", json!({}));
    open(&mut h, &s);
    pick(&mut h, outcome::THROUGH_YES, 0);
    pick(&mut h, outcome::BACKING_NO, 0);
    save(&mut h);
    assert_eq!(toasts(&h), [outcome::SAVED_SETTING]);
    for t in [outcome::SAVED, outcome::SAVED_SETTING] {
        assert!(!t.contains('\u{2014}'));
    }
}

/// A worked rating clears the step's overrides that hold the rated
/// values; one changed after the cut stays.
#[test]
fn a_worked_rating_clears_only_equal_overrides() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": VINYL }));
    run(&s, "job.set_overrides", json!({ "speed": 3, "force": 12 }));
    let path = dir.path().join("output").join("rated.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    run(&s, "job.send", json!({}));
    run(&s, "job.set_overrides", json!({ "speed": 4 }));
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    pick(&mut h, outcome::THROUGH_YES, 0);
    pick(&mut h, outcome::BACKING_NO, 0);
    save(&mut h);
    let step = s.lock().unwrap().doc().document.job.primary().clone();
    assert_eq!(step.force, None, "the rated force is the setting now");
    assert_eq!(step.speed, Some(4), "changed after the cut: it stays");
}

#[test]
fn the_new_blade_tick_marks_the_machine() {
    let (dir, s) = sent(VINYL);
    let machine = newest(&s).machine_id.clone().unwrap();
    assert!(
        s.lock()
            .unwrap()
            .machines
            .get(&machine)
            .unwrap()
            .new_blade_at
            .is_none()
    );
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    press(&mut h, outcome::MORE);
    h.get_by_role_and_label(Role::CheckBox, outcome::NEW_BLADE)
        .click();
    h.run_plan();
    assert!(dialog(&h).new_blade);
    pick(&mut h, outcome::THROUGH_YES, 0);
    pick(&mut h, outcome::BACKING_NO, 0);
    save(&mut h);
    assert!(
        s.lock()
            .unwrap()
            .machines
            .get(&machine)
            .unwrap()
            .new_blade_at
            .is_some()
    );
}

/// When the answers of the questions cannot be saved but a ladder's
/// squares can, the dialog says so, and the new-blade tick still marks
/// the machine with the ladder.
#[test]
fn a_failed_rating_still_marks_the_new_blade_with_the_ladder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": VINYL }));
    run(&s, "materials.force_ladder", json!({ "id": PAPER }));
    run(&s, "job.send", json!({}));
    let machine = newest(&s).machine_id.clone().unwrap();
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    {
        let d = app_mut(&mut h).ui.outcome.as_mut().unwrap();
        assert_eq!((d.blocks.len(), d.ladders.len()), (1, 1));
        let b = &mut d.blocks[0];
        b.through = Some(Through::Yes);
        b.backing = Some(Backing::No);
        // A depth the blade does not have: the engine refuses the answers.
        b.blade_depth = Some(99);
        d.ladders[0].squares[0].1 = Some(CutResult::TooShallow);
        d.new_blade = true;
    }
    h.run_plan();
    save(&mut h);
    let log = s.lock().unwrap().cut_log();
    assert!(
        log.records()
            .iter()
            .any(|r| r.record.origin == RecordOrigin::Ladder),
        "the ladder is saved"
    );
    assert!(
        toasts(&h)
            .iter()
            .any(|t| t.starts_with("The answers were not saved")),
        "{:?}",
        toasts(&h)
    );
    assert!(
        s.lock()
            .unwrap()
            .machines
            .get(&machine)
            .unwrap()
            .new_blade_at
            .is_some(),
        "the tick is kept"
    );
}

/// Through only in places with a cut backing is uneven pressure, not a
/// force problem: the dialog points to "It didn't cut right...".
#[test]
fn only_in_places_with_backing_cut_points_to_the_troubleshooter() {
    let (dir, s) = sent(VINYL);
    let mut h = tall(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    open(&mut h, &s);
    assert!(in_dialog(&h, outcome::TROUBLESHOOT).is_none());
    pick(&mut h, outcome::THROUGH_PLACES, 0);
    pick(&mut h, outcome::BACKING_NO, 0);
    assert!(
        in_dialog(&h, outcome::TROUBLESHOOT).is_none(),
        "too shallow"
    );
    pick(&mut h, outcome::BACKING_YES, 0);
    h.get_by_label(&outcome::counts_as_text(Some(CutResult::Other)));
    h.get_by_label(outcome::UNEVEN);
    press(&mut h, outcome::TROUBLESHOOT);
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none(), "one dialog at a time");
    assert!(app(&h).ui.troubleshoot.open);
    // The answers were saved first.
    let log = s.lock().unwrap().cut_log();
    assert_eq!(log.records().len(), 1);
    let c = &log.records()[0].record.cut[0];
    assert_eq!(
        (c.result, c.through.as_str(), c.backing.as_str()),
        (CutResult::Other, "places", "yes")
    );
}

#[test]
fn there_are_no_thumbs_any_more() {
    let (dir, s) = sent(VINYL);
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    for gone in ["It went well", "It did not go well", "thumbs"] {
        assert!(
            h.query_all_by_label_contains(gone).next().is_none(),
            "{gone}"
        );
    }
    for text in [outcome::ASK_HINT, outcome::SAVE_HINT, outcome::CANCEL_HINT] {
        assert!(!text.to_lowercase().contains("thumb"), "{text}");
        assert!(!text.contains('\u{2014}'), "{text}");
    }
    // The Job card's "Last time" line says the result in words.
    pick(&mut h, outcome::THROUGH_YES, 0);
    pick(&mut h, outcome::BACKING_NO, 0);
    save(&mut h);
    let e = newest(&s);
    let line = outcome::last_time_text(&e);
    assert!(line.ends_with(" - worked"), "{line}");
}

#[test]
fn a_pen_only_job_is_not_offered_for_rating() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": VINYL }));
    let step = s.lock().unwrap().doc().document.active_step().0;
    run(&s, "steps.set", json!({ "id": step, "tool": "pen" }));
    run(&s, "job.send", json!({}));
    let e = newest(&s);
    assert!(e.steps.iter().all(|st| st.tool == Tool::Pen));
    assert!(RatingDialog::about(&e, &s.lock().unwrap()).is_none());
    assert_eq!(outcome::why_not_rated(&e), Some(cutlog::PEN_NOT_RATED));
    assert!(!outcome::can_rate(&e));
    assert!(s.lock().unwrap().cut_log().to_rate(VINYL).is_none());
    // The Job card offers no "Rate the cut of ...".
    let mut h = tall(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    assert!(
        h.query_all_by_label_contains("Rate the cut of")
            .next()
            .is_none(),
        "no rate button"
    );
}

/// A cut on an export machine is rated like any other; its record names
/// no machine model, so no pool takes it.
#[test]
fn a_rating_on_an_export_machine_is_saved_and_fits_nothing() {
    let (dir, s) = sent(PAPER);
    let file = dir.path().join(cutlog::FILE);
    let text = std::fs::read_to_string(&file).unwrap();
    let mut e: serde_json::Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    e["id"] = json!("cricut-1");
    e["plotter_id"] = json!("cricut-design-space-svg");
    e["plotter"] = json!("Cricut Design Space (SVG)");
    std::fs::write(&file, format!("{e}\n")).unwrap();
    let cameo = s
        .lock()
        .unwrap()
        .profiles
        .plotter("file-output-gpgl-cameo2")
        .unwrap();
    let before = s
        .lock()
        .unwrap()
        .suggestion(PAPER, None, &cameo, None)
        .unwrap()
        .counts;
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    // The values were set in the other app: the block does not show
    // FlatCraft's numbers as if they were cut.
    let values = dialog(&h).blocks[0].values.clone();
    assert!(!values.contains("force"), "{values}");
    assert!(values.contains("Cricut Design Space (SVG)"), "{values}");
    pick(&mut h, outcome::THROUGH_YES, 0);
    pick(&mut h, outcome::BACKING_NO, 0);
    save(&mut h);
    let log = s.lock().unwrap().cut_log();
    assert_eq!(log.records().len(), 1, "the rating is kept");
    assert_eq!(log.records()[0].record.machine, "");
    let after = s
        .lock()
        .unwrap()
        .suggestion(PAPER, None, &cameo, None)
        .unwrap()
        .counts;
    assert_eq!(
        (after.total, after.own),
        (before.total, before.own),
        "no pool holds it"
    );
}

#[test]
fn re_rating_a_ladder_replaces_its_record() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(&s, "job.set_material", json!({ "id": PAPER }));
    run(&s, "materials.force_ladder", json!({ "id": PAPER }));
    run(&s, "job.send", json!({}));
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    let forces: Vec<u8> = dialog(&h).ladders[0].squares.iter().map(|q| q.0).collect();
    let name = |f: u8, col: &str| outcome::square_name(f, col);
    h.get_by_role_and_label(Role::RadioButton, &name(forces[0], outcome::NOT_THROUGH))
        .click();
    h.run_plan();
    save(&mut h);
    // Opened again, the grid shows the rating; another answer replaces it.
    open(&mut h, &s);
    assert_eq!(
        dialog(&h).ladders[0].squares[0],
        (forces[0], Some(CutResult::TooShallow))
    );
    h.get_by_role_and_label(Role::RadioButton, &name(forces[1], outcome::THROUGH_FINE))
        .click();
    h.run_plan();
    save(&mut h);
    let log = s.lock().unwrap().cut_log();
    let ladders: Vec<_> = log
        .records()
        .iter()
        .filter(|r| r.record.origin == RecordOrigin::Ladder)
        .collect();
    assert_eq!(ladders.len(), 1);
    let cuts: Vec<(u8, CutResult)> = ladders[0]
        .record
        .cut
        .iter()
        .map(|c| (c.force, c.result))
        .collect();
    assert_eq!(
        cuts,
        [
            (forces[0], CutResult::TooShallow),
            (forces[1], CutResult::Worked)
        ]
    );
}

/// The one-tap answers of the end note classify as the result they name.
#[test]
fn one_tap_answers_classify_as_their_result() {
    use flatcraft_engine::materials::classify;
    for r in [
        CutResult::TooShallow,
        CutResult::Worked,
        CutResult::TooDeep,
        CutResult::Other,
    ] {
        let a = outcome::one_tap_answer(3, r);
        assert_eq!(a.step, 3);
        assert_eq!(a.blade_depth, None, "the logged depth");
        assert_eq!(classify(a.through, a.backing, a.something_else), r);
    }
    let worked = outcome::one_tap_answer(0, CutResult::Worked);
    assert_eq!(
        (worked.through, worked.backing, worked.something_else),
        (Through::Yes, Some(Backing::No), false)
    );
    let shallow = outcome::one_tap_answer(0, CutResult::TooShallow);
    assert_eq!(shallow.through, Through::No);
    let deep = outcome::one_tap_answer(0, CutResult::TooDeep);
    assert_eq!(
        (deep.through, deep.backing, deep.something_else),
        (Through::Yes, Some(Backing::Yes), false)
    );
}

/// Ruling X2: an HPGL cut rated Worked is kept, but it is no setting. The
/// card of "This counts as: Worked" says so for an HPGL job; a GPGL job
/// keeps the table's card.
#[test]
fn worked_on_an_hpgl_entry_names_no_force() {
    assert_eq!(
        outcome::WORKED_HPGL,
        "Cut through, backing fine. FlatCraft keeps this cut in the journal. It does not become your setting.\nAn HPGL cutter takes its force from its own panel, so FlatCraft cannot know it."
    );
    assert!(outcome::WORKED_HPGL.contains("does not become your setting"));
    assert!(!outcome::WORKED_HPGL.contains('\u{2014}'));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // The File Output machine's Format decides what is written.
    file_output_format(&s, "file-output-hpgl");
    run(&s, "job.set_plotter", json!({ "id": "file-output-hpgl" }));
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": VINYL }));
    run(&s, "job.send", json!({}));
    assert_eq!(newest(&s).language, cutlog::CutLanguage::Hpgl);
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    pick(&mut h, outcome::THROUGH_YES, 0);
    pick(&mut h, outcome::BACKING_NO, 0);
    let worked = outcome::counts_as_text(Some(CutResult::Worked));
    h.get_by_label(&worked).hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, outcome::WORKED_HPGL));
    assert!(!shows(&h, outcome::COUNTS_AS_HINT));
    // Saved, it thanks without "your setting".
    save(&mut h);
    assert_eq!(toasts(&h), [outcome::SAVED]);
}

/// Ruling X2: the cards of "Rate this cut" and of Save say that a job for
/// an HPGL cutter changes no setting, next to the export rule.
#[test]
fn the_rating_cards_say_an_hpgl_job_changes_no_setting() {
    for card in [outcome::ASK_HINT, outcome::SAVE_HINT] {
        assert!(
            card.contains(
                "An export or an HPGL job changes no setting: the other app or the cutter's own panel sets the force."
            ),
            "{card}"
        );
        assert!(!card.contains('\u{2014}'), "{card}");
    }
    // The export rule, then the HPGL rule; what stays on this computer is
    // the answer, never the cutter's panel.
    let ask = outcome::ASK_HINT;
    let export = ask.find("An export").unwrap();
    let hpgl = ask.find("an HPGL job").unwrap();
    assert!(export < hpgl, "{ask}");
    assert!(
        ask.contains("own panel sets the force. Answers stay on this computer."),
        "{ask}"
    );
    assert!(!ask.contains(". It stays"), "{ask}");
}

// ---------------------------------------------- the step a cut was made from

fn doc_id(s: &flatcraft_mcp::SharedSession) -> u64 {
    s.lock().unwrap().doc().id()
}

fn active_step(s: &flatcraft_mcp::SharedSession) -> u32 {
    s.lock().unwrap().doc().document.active_step().0
}

/// Where the step `index` of the newest cut is now.
fn found(s: &flatcraft_mcp::SharedSession, index: u32) -> Result<RatedStep, &'static str> {
    let e = newest(s);
    rated_step::find(&s.lock().unwrap(), &e, index)
}

/// Two steps on vinyl, "One" and "Two", each with a square, sent once:
/// their ids.
fn two_sent() -> (tempfile::TempDir, flatcraft_mcp::SharedSession, [u32; 2]) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": VINYL }));
    let one = active_step(&s);
    run(&s, "steps.add", json!({}));
    let two = s.lock().unwrap().doc().document.job.steps[1].id.0;
    for (id, name) in [(one, "One"), (two, "Two")] {
        run(
            &s,
            "steps.set",
            json!({ "id": id, "name": name, "material_id": VINYL }),
        );
    }
    run(&s, "steps.show", json!({ "id": two, "active": true }));
    import_square(&s);
    run(&s, "steps.show", json!({ "id": one, "active": true }));
    run(&s, "job.send", json!({}));
    assert_eq!(newest(&s).steps.len(), 2);
    (dir, s, [one, two])
}

#[test]
fn an_open_design_that_was_never_saved_is_found() {
    let (_dir, s) = sent(VINYL);
    let (doc_id, step) = (doc_id(&s), active_step(&s));
    assert_eq!(newest(&s).path, None);
    assert_eq!(found(&s, 0), Ok(RatedStep { doc_id, step }));
}

#[test]
fn a_design_in_another_tab_is_found() {
    let (_dir, s) = sent(VINYL);
    let (doc_id, step) = (doc_id(&s), active_step(&s));
    run(&s, "document.new", json!({}));
    assert_ne!(self::doc_id(&s), doc_id);
    assert_eq!(found(&s, 0), Ok(RatedStep { doc_id, step }));
}

/// A square on vinyl, saved as `sign.flatcraft` and sent.
fn saved_and_sent() -> (
    tempfile::TempDir,
    flatcraft_mcp::SharedSession,
    std::path::PathBuf,
) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": VINYL }));
    let path = dir.path().join("sign.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    run(&s, "job.send", json!({}));
    (dir, s, path)
}

#[test]
fn a_saved_design_is_found_by_its_file_when_it_is_opened_again() {
    let (_dir, s, path) = saved_and_sent();
    let before = doc_id(&s);
    run(
        &s,
        "document.close",
        json!({ "doc_id": before, "discard_changes": true }),
    );
    assert_eq!(found(&s, 0), Err(rated_step::OPEN_FIRST));
    run(&s, "project.open", json!({ "path": path }));
    let (doc_id, step) = (doc_id(&s), active_step(&s));
    assert_ne!(doc_id, before);
    assert_eq!(found(&s, 0), Ok(RatedStep { doc_id, step }));
}

#[test]
fn a_closed_design_that_was_not_saved_says_so() {
    let (_dir, s) = sent(VINYL);
    let id = doc_id(&s);
    run(
        &s,
        "document.close",
        json!({ "doc_id": id, "discard_changes": true }),
    );
    assert_eq!(found(&s, 0), Err(rated_step::CLOSED_UNSAVED));
}

/// The id of a removed last step goes to the next new one.
#[test]
fn a_step_that_took_the_id_of_a_removed_one_is_not_it() {
    let (_dir, s, [_, two]) = two_sent();
    assert!(found(&s, 1).is_ok());
    run(&s, "steps.remove", json!({ "id": two }));
    assert_eq!(found(&s, 1), Err(rated_step::STEP_CHANGED), "removed");
    run(&s, "steps.add", json!({}));
    let new = s.lock().unwrap().doc().document.job.steps[1].id.0;
    assert_eq!(new, two, "the id is used again");
    assert_eq!(found(&s, 1), Err(rated_step::STEP_CHANGED), "a new step");
}

#[test]
fn a_step_with_another_material_name_or_tool_is_not_it() {
    let (_dir, s, [one, _]) = two_sent();
    for (change, back) in [
        (json!({ "name": "Other" }), json!({ "name": "One" })),
        (
            json!({ "material_id": PAPER }),
            json!({ "material_id": VINYL }),
        ),
        (json!({ "tool": "pen" }), json!({ "tool": "blade" })),
    ] {
        let set = |mut v: serde_json::Value| {
            v["id"] = json!(one);
            run(&s, "steps.set", v);
        };
        assert!(found(&s, 0).is_ok(), "{change}");
        set(change.clone());
        assert_eq!(found(&s, 0), Err(rated_step::STEP_CHANGED), "{change}");
        set(back);
    }
    // Its speed and force may change: that is what the helper does.
    run(&s, "job.set_overrides", json!({ "force": 5, "step": one }));
    assert!(found(&s, 0).is_ok());
}

#[test]
fn two_steps_with_one_name_are_told_apart_by_their_id() {
    let (_dir, s, [one, two]) = two_sent();
    for id in [one, two] {
        run(&s, "steps.set", json!({ "id": id, "name": "Cut" }));
    }
    run(&s, "job.send", json!({}));
    assert_eq!(found(&s, 0).map(|r| r.step), Ok(one));
    assert_eq!(found(&s, 1).map(|r| r.step), Ok(two));
}

#[test]
fn an_old_entry_without_a_step_id_is_not_guessed() {
    let (_dir, s) = sent(VINYL);
    let mut e = newest(&s);
    e.steps[0].step_id = None;
    let s = s.lock().unwrap();
    assert_eq!(
        rated_step::find(&s, &e, 0),
        Err(rated_step::STEP_CHANGED),
        "no id"
    );
    assert_eq!(
        rated_step::find(&s, &e, 7),
        Err(rated_step::STEP_CHANGED),
        "no such step"
    );
}

/// Two steps with the names and the vinyl they start with, both sent.
fn two_plain_sent() -> (tempfile::TempDir, flatcraft_mcp::SharedSession, u32) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": VINYL }));
    let two = add_step(&s);
    run(&s, "steps.show", json!({ "id": two, "active": true }));
    import_square(&s);
    run(&s, "job.send", json!({}));
    assert_eq!(newest(&s).steps.len(), 2);
    (dir, s, two)
}

/// Adds a step at the end: its id.
fn add_step(s: &flatcraft_mcp::SharedSession) -> u32 {
    run(s, "steps.add", json!({}));
    let s = s.lock().unwrap();
    s.doc().document.job.steps.last().unwrap().id.0
}

/// A new step gets the id, the name and the material of the removed one:
/// only when it was made tells them apart.
#[test]
fn a_new_step_like_the_removed_one_is_not_it() {
    let (_dir, s, two) = two_plain_sent();
    let remove = json!({ "id": two, "objects": "delete" });
    run(&s, "steps.remove", remove);
    assert_eq!(add_step(&s), two);
    let g = s.lock().unwrap();
    let now = &g.doc().document.job.steps[1];
    let cut = &g.cut_log().entries.last().unwrap().steps[1].clone();
    assert_eq!((&now.name, &now.material_id), (&cut.name, &cut.material_id));
    drop(g);
    assert_eq!(found(&s, 1), Err(rated_step::STEP_CHANGED));
    assert!(found(&s, 0).is_ok());
    // A cut of the new one is about it.
    import_square(&s);
    run(&s, "steps.show", json!({ "id": two, "active": true }));
    import_square(&s);
    run(&s, "job.send", json!({}));
    assert_eq!(found(&s, 1).map(|r| r.step), Ok(two));
}

/// A job run again has no tab of its own: the job it repeats has.
#[test]
fn an_unsaved_design_is_found_for_a_job_run_again() {
    let (_dir, s) = sent(VINYL);
    let (doc_id, step) = (doc_id(&s), active_step(&s));
    for _ in 0..2 {
        let before = newest(&s).id;
        let id = flatcraft_engine::unlocked::run_again(&s, &before, None).unwrap();
        let runner = std::sync::Arc::clone(&s.lock().unwrap().jobs);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while runner.get(id).unwrap().cut_log_entry.is_none() {
            assert!(std::time::Instant::now() < until, "{:?}", runner.get(id));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(newest(&s).again_of, Some(before));
        assert_eq!(found(&s, 0), Ok(RatedStep { doc_id, step }));
    }
}

#[test]
fn a_removed_step_that_undo_brought_back_is_it() {
    let (_dir, s, two) = two_plain_sent();
    run(&s, "steps.remove", json!({ "id": two }));
    assert!(found(&s, 1).is_err());
    run(&s, "edit.undo", json!({}));
    assert_eq!(found(&s, 1).map(|r| r.step), Ok(two));
}

/// The same in a file opened again: the job knows only the tab it had.
#[test]
fn a_new_step_in_a_design_opened_again_is_not_it() {
    let (dir, s, two) = two_plain_sent();
    let path = dir.path().join("two.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    run(&s, "job.send", json!({}));
    let id = doc_id(&s);
    run(&s, "document.close", json!({ "doc_id": id }));
    run(&s, "project.open", json!({ "path": path }));
    assert!(found(&s, 1).is_ok());
    run(
        &s,
        "steps.remove",
        json!({ "id": two, "objects": "delete" }),
    );
    assert_eq!(add_step(&s), two);
    assert_eq!(found(&s, 1), Err(rated_step::STEP_CHANGED));
}

// ------------------------------------------ the helper for the rated step

/// Answers block `i`: through only in places, with the backing cut.
fn uneven(h: &mut AppHarness, i: usize) {
    pick(h, outcome::THROUGH_PLACES, i);
    pick(h, outcome::BACKING_YES, i);
}

/// The `i`-th button that leads to the helper.
fn helper_button(h: &AppHarness, i: usize) -> egui_kittest::Node<'_> {
    the_dialog(h)
        .query_all_by_role_and_label(Role::Button, outcome::TROUBLESHOOT)
        .nth(i)
        .expect("the button to the helper")
}

/// The force the active document's step `id` is set to.
fn force_of(s: &flatcraft_mcp::SharedSession, doc: u64, id: u32) -> Option<u8> {
    let s = s.lock().unwrap();
    let doc = s.docs.iter().find(|d| d.id() == doc).unwrap();
    let step = flatcraft_core::document::StepId(id);
    doc.document.job.step(step).unwrap().force
}

#[test]
fn the_helper_opens_for_the_rated_design() {
    let (dir, s) = sent(VINYL);
    let (rated, step) = (doc_id(&s), active_step(&s));
    run(&s, "document.new", json!({}));
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": PAPER }));
    let other = doc_id(&s);
    let mut h = tall(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    open(&mut h, &s);
    uneven(&mut h, 0);
    helper_button(&h, 0).click();
    h.run_plan();
    h.run_plan();
    assert_eq!(doc_id(&s), rated);
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert!(app(&h).ui.troubleshoot.open);
    // Its buttons change the rated design and leave the other alone.
    let symptom = flatcraft_engine::troubleshoot::Symptom::NotThrough;
    h.get_by_role_and_label(Role::Button, symptom.label())
        .click();
    h.run_plan();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Force +2").click();
    h.run_plan();
    assert!(force_of(&s, rated, step).is_some());
    let first = flatcraft_core::document::StepId(1).0;
    assert_eq!(force_of(&s, other, first), None);
}

#[test]
fn the_helper_opens_for_the_rated_step() {
    let (dir, s, [one, two]) = two_sent();
    let mut h = tall(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert_eq!(active_step(&s), one);
    open(&mut h, &s);
    uneven(&mut h, 0);
    uneven(&mut h, 1);
    // Two steps are more than the question shows at once.
    helper_button(&h, 1).scroll_to_me();
    h.run_plan();
    h.run_plan();
    helper_button(&h, 1).click();
    h.run_plan();
    h.run_plan();
    assert_eq!(active_step(&s), two);
    h.get_by_label("It didn't cut right? - Two");
}

#[test]
fn the_button_is_dimmed_with_the_reason() {
    let (dir, s, path) = saved_and_sent();
    let id = doc_id(&s);
    run(&s, "document.close", json!({ "doc_id": id }));
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    uneven(&mut h, 0);
    let b = helper_button(&h, 0);
    assert!(b.accesskit_node().is_disabled());
    b.hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, rated_step::OPEN_FIRST));
    // Save works without the helper, and the design can be opened meanwhile.
    assert!(
        !in_dialog(&h, outcome::SAVE)
            .unwrap()
            .accesskit_node()
            .is_disabled()
    );
    run(&s, "project.open", json!({ "path": path }));
    h.run_plan();
    assert!(!helper_button(&h, 0).accesskit_node().is_disabled());
}

/// "Answer first" comes before any other reason.
#[test]
fn an_open_question_is_the_first_reason() {
    let (dir, s, [one, _]) = two_sent();
    run(&s, "steps.set", json!({ "id": one, "name": "Other" }));
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    uneven(&mut h, 0);
    helper_button(&h, 0).hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, outcome::ANSWER_FIRST));
    assert!(!shows(&h, rated_step::STEP_CHANGED));
}

/// The design goes away between the frame and the click: a note says why
/// there is no helper.
#[test]
fn a_design_closed_meanwhile_gives_a_toast() {
    let (dir, s) = sent(VINYL);
    let id = doc_id(&s);
    let mut h = tall(&dir, &s);
    open(&mut h, &s);
    uneven(&mut h, 0);
    run(
        &s,
        "document.close",
        json!({ "doc_id": id, "discard_changes": true }),
    );
    // What the button of the last frame asks for.
    let e = newest(&s);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![flatcraft::ui::Action::TroubleshootRated {
            entry: e.id,
            index: 0,
            loaded: None,
        }],
    );
    h.run_plan();
    assert!(!app(&h).ui.troubleshoot.open);
    assert!(toasts(&h).contains(&rated_step::CLOSED_UNSAVED.to_string()));
}

/// The Journal hands its own copy of an entry on, also one that is only
/// in an archive.
#[test]
fn the_helper_opens_from_the_journals_copy() {
    let (dir, s) = sent(VINYL);
    let rated = doc_id(&s);
    let e = newest(&s);
    run(&s, "document.new", json!({}));
    let mut h = tall(&dir, &s);
    let d = RatingDialog::about(&e, &s.lock().unwrap())
        .unwrap()
        .with_loaded(&e);
    app_mut(&mut h).ui.outcome = Some(d);
    // The log itself does not have it any more.
    std::fs::write(cutlog::path(dir.path()), "").unwrap();
    h.run_plan();
    uneven(&mut h, 0);
    helper_button(&h, 0).click();
    h.run_plan();
    h.run_plan();
    assert_eq!(doc_id(&s), rated);
    assert!(app(&h).ui.troubleshoot.open);
}
