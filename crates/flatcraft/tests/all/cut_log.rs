//! The cut log in the window: the Job card's "Last time" line and the
//! "How did it go?" question, which only the person answers.

use crate::common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::outcome::{self, RatingDialog};
use flatcraft_engine::cutlog::{self, Target};
use flatcraft_engine::session::Origin;
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// A square on vinyl, sent once to File Output from the Cut workspace.
fn sent_once() -> (tempfile::TempDir, flatcraft_mcp::SharedSession, AppHarness) {
    let (dir, s, h, _) = sent_once_with_clock();
    (dir, s, h)
}

/// [`sent_once`] with the window's clock in the test's hand, so the
/// notices of the sends stay up while the test clicks.
fn sent_once_with_clock() -> (
    tempfile::TempDir,
    flatcraft_mcp::SharedSession,
    AppHarness,
    Arc<Mutex<Instant>>,
) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_material",
            json!({ "id": "adhesive-vinyl-permanent" }),
            Origin::User,
        )
        .unwrap();
    let now = Arc::new(Mutex::new(Instant::now()));
    let clock = now.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *clock.lock().unwrap())
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    settle(&mut h);
    settle(&mut h);
    (dir, s, h, now)
}

/// True while a notice ("Sent ...") shows.
fn notice_shows(h: &AppHarness) -> bool {
    !app(h).ui.toasts.is_empty()
}

/// The button `label` inside the open question.
fn in_dialog<'a>(h: &'a AppHarness, label: &'a str) -> egui_kittest::Node<'a> {
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Dialog)
        .find(|d| d.query_by_label(outcome::THROUGH_Q).is_some())
        .expect("the question is open")
        .get_by_role_and_label(Role::Button, label)
}

/// Rates the one step of the cut `entry`: worked, or with `worked` false
/// "Something else went wrong".
fn rate(s: &flatcraft_mcp::SharedSession, entry: &str, worked: bool, note: &str) {
    let block = flatcraft_engine::materials::StepAnswer {
        step: 0,
        through: flatcraft_engine::materials::Through::Yes,
        backing: Some(flatcraft_engine::materials::Backing::No),
        something_else: !worked,
        blade_depth: None,
    };
    s.lock()
        .unwrap()
        .record_rating(entry, &[block], note, false)
        .unwrap();
}

/// The question about `e`, as the window builds it.
fn question(s: &flatcraft_mcp::SharedSession, e: &cutlog::CutEntry) -> Option<RatingDialog> {
    RatingDialog::about(e, &s.lock().unwrap())
}

/// The label of the Job card's button for the newest unrated cut.
fn rate_button(dir: &tempfile::TempDir) -> String {
    let log = cutlog::read(dir.path());
    outcome::rate_label(log.to_rate("adhesive-vinyl-permanent").unwrap())
}

/// Clicks the rate button `label` in the Material list, scrolled into
/// view first. The scroll is a guard against a layout change that moves
/// the button out of view; today it is in view and the scroll does
/// nothing. A flake of these clicks was seen once (Task 60) and its cause
/// is unconfirmed.
fn click_rate(h: &mut AppHarness, label: &str) {
    h.get_by_role_and_label(Role::Button, label).scroll_to_me();
    settle(h);
    h.get_by_role_and_label(Role::Button, label).click();
    settle(h);
}

fn dialog_open(h: &AppHarness) -> bool {
    app(h).ui.outcome.is_some() && h.query_by_label(outcome::THROUGH_Q).is_some()
}

/// A File Output cut is never asked about on its own, but it can be
/// rated: the person may have cut the file by other means. Jobs
/// offers it like the Job card does.
#[test]
fn a_file_output_cut_can_be_rated_but_is_not_asked_about() {
    let (dir, s, _h) = sent_once();
    let e = cutlog::read(dir.path()).entries[0].clone();
    assert!(matches!(e.target, Target::File { .. }));
    assert!(outcome::after_send(&e, &s.lock().unwrap()).is_none());
    assert!(outcome::can_rate(&e));
    assert_eq!(outcome::why_not_rated(&e), None);
    // Rated, it is offered no more.
    rate(&s, &e.id, true, "");
    let rated = cutlog::read(dir.path()).entries[0].clone();
    assert!(!outcome::can_rate(&rated));
}

/// When a send of the document ended, the Plan panel offers "Rate this
/// cut" right above Send, until the cut is rated or the next job starts.
#[test]
fn the_cut_screen_offers_rating_after_a_job_ended() {
    use flatcraft::ui::cut;
    let (dir, s, mut h, now) = sent_once_with_clock();
    let first = cutlog::read(dir.path()).entries[0].clone();
    let b = h.get_by_role_and_label(Role::Button, cut::RATE_THIS_CUT);
    let send = h.get_by_role_and_label(Role::Button, "Send to File Output");
    assert!(
        b.rect().bottom() <= send.rect().top(),
        "it sits above Send, so Send never moves"
    );
    b.click();
    settle(&mut h);
    assert_eq!(app(&h).ui.outcome.as_ref().unwrap().entry, first.id);
    // Cancel keeps the offer.
    in_dialog(&h, outcome::CANCEL).click();
    settle(&mut h);
    assert!(app(&h).ui.outcome.is_none());
    h.get_by_role_and_label(Role::Button, cut::RATE_THIS_CUT);
    // Rated, it goes away.
    rate(&s, &first.id, true, "");
    settle(&mut h);
    assert!(
        h.query_by_label(cut::RATE_THIS_CUT).is_none(),
        "a rated cut is not offered again"
    );
    // The next send brings it back, for the new cut.
    *now.lock().unwrap() += std::time::Duration::from_secs(5);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    settle(&mut h);
    settle(&mut h);
    let log = cutlog::read(dir.path());
    assert_eq!(log.entries.len(), 2);
    h.get_by_role_and_label(Role::Button, cut::RATE_THIS_CUT)
        .click();
    settle(&mut h);
    assert_eq!(
        app(&h).ui.outcome.as_ref().unwrap().entry,
        log.entries[1].id
    );
}

/// The Cut screen's offer follows the job: none while it is not finished
/// (the next job started), one once it ended and can be rated.
#[test]
fn the_rate_offer_waits_for_the_job_to_end() {
    use flatcraft::ui::cut;
    use flatcraft_engine::jobs::JobState;
    let (dir, _s, _h) = sent_once();
    let log = cutlog::read(dir.path());
    let id = log.entries[0].id.clone();
    let running = JobState::Running {
        step: 0,
        progress: 0.5,
        left_s: 10.0,
        phase: flatcraft_engine::jobs::JobPhase::Sending,
    };
    for state in [JobState::Preparing, JobState::Queued, running] {
        assert!(
            cut::rate_offer(&state, Some(&id), &log).is_none(),
            "{state:?}"
        );
    }
    assert!(cut::rate_offer(&JobState::Done, None, &log).is_none());
    assert_eq!(
        cut::rate_offer(&JobState::Done, Some(&id), &log).map(|e| e.id.as_str()),
        Some(id.as_str())
    );
    // Its card names the cut, in plain words.
    let card = cut::rate_this_cut_card(&log.entries[0]);
    assert!(card.contains(&outcome::cut_text(&log.entries[0])), "{card}");
    assert!(!card.contains('\u{2014}'));
    assert!(!outcome::CANCEL_HINT.contains("job settings"));
    assert!(outcome::CANCEL_HINT.contains("Rate... in Jobs"));
    assert!(!outcome::CANCEL_HINT.contains('\u{2014}'));
}

#[test]
fn a_file_output_send_is_logged_and_asks_nothing() {
    let (dir, _s, mut h) = sent_once();
    let log = cutlog::read(dir.path());
    assert_eq!(log.entries.len(), 1);
    assert_eq!(log.entries[0].material_id, "adhesive-vinyl-permanent");
    assert!(!dialog_open(&h), "no question after File Output");
    assert!(app(&h).ui.outcome.is_none());

    // The Job card recalls it.
    // The last cut with the material is in the Cut bar's Material list.
    h.get_by_label("Material list").click();
    h.run_plan();
    let line = outcome::last_time_text(&log.entries[0]);
    assert!(line.starts_with("Last time with this material: "), "{line}");
    assert!(line.ends_with(" - not rated yet"), "{line}");
    assert!(!line.contains('\u{2014}'));
    h.get_by_label(&line);
}

#[test]
fn the_person_answers_from_the_job_card() {
    let (dir, s, mut h) = sent_once();
    // The last cut with the material is in the Cut bar's Material list.
    h.get_by_label("Material list").click();
    h.run_plan();
    click_rate(&mut h, &rate_button(&dir));
    assert!(dialog_open(&h));
    assert!(
        in_dialog(&h, outcome::SAVE).accesskit_node().is_disabled(),
        "the answers first"
    );
    h.get_by_role_and_label(Role::RadioButton, outcome::THROUGH_YES)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::RadioButton, outcome::BACKING_NO)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, outcome::MORE).click();
    h.run_plan();
    h.get_by_label(outcome::NOTE).click();
    h.run_plan();
    h.get_by_label(outcome::NOTE).type_text("clean edges");
    h.run_plan();
    in_dialog(&h, outcome::SAVE).click();
    h.run_plan();
    h.run_plan();
    assert!(!dialog_open(&h));
    let log = cutlog::read(dir.path());
    let r = log.entries[0].rating.as_ref().unwrap();
    assert_eq!(
        r.steps,
        [(0, flatcraft_materials::record::CutResult::Worked)]
    );
    assert_eq!(r.note, "clean edges");
    // Kept as a result line of the cut's blade step.
    assert_eq!(log.records().len(), 1);
    assert_eq!(
        log.records()[0].local.entry,
        Some(log.entries[0].id.clone())
    );
    let line = outcome::last_time_text(&s.lock().unwrap().cut_log().entries[0]);
    assert!(line.ends_with(" - worked: clean edges"), "{line}");
    h.get_by_label(&line);
}

#[test]
fn cancel_records_nothing() {
    let (dir, _s, mut h) = sent_once();
    let before = std::fs::read_to_string(dir.path().join(cutlog::FILE)).unwrap();
    // The last cut with the material is in the Cut bar's Material list.
    h.get_by_label("Material list").click();
    h.run_plan();
    click_rate(&mut h, &rate_button(&dir));
    h.get_by_role_and_label(Role::RadioButton, outcome::THROUGH_NO)
        .click();
    h.run_plan();
    in_dialog(&h, outcome::CANCEL).click();
    h.run_plan();
    assert!(!dialog_open(&h));
    assert_eq!(
        std::fs::read_to_string(dir.path().join(cutlog::FILE)).unwrap(),
        before
    );
}

#[test]
fn only_a_cut_on_a_plotter_asks_right_after_the_send() {
    let (dir, s, _h) = sent_once();
    let mut e = cutlog::read(dir.path()).entries[0].clone();
    assert!(outcome::after_send(&e, &s.lock().unwrap()).is_none());
    e.target = Target::Usb;
    let d = outcome::after_send(&e, &s.lock().unwrap()).unwrap();
    assert_eq!(Some(d.clone()), question(&s, &e));
    assert!(d.about.contains("Adhesive vinyl"), "{}", d.about);
}

/// A calibration cut (an offset test series) is never asked about, even
/// on a plotter, and its line says what it was.
#[test]
fn a_calibration_cut_is_not_asked_about() {
    let (dir, s, _h) = sent_once();
    let mut e = cutlog::read(dir.path()).entries[0].clone();
    e.target = Target::Usb;
    e.calibration = Some(cutlog::Calibration::OffsetSeries {
        offsets_mm: vec![0.25, 0.3],
    });
    assert!(outcome::after_send(&e, &s.lock().unwrap()).is_none());
    assert!(
        outcome::cut_text(&e).contains(", offset test series, "),
        "{}",
        outcome::cut_text(&e)
    );
}

/// The same for a cross of the assistant that lines up a mat.
#[test]
fn a_cross_is_not_asked_about() {
    let (dir, s, _h) = sent_once();
    let mut e = cutlog::read(dir.path()).entries[0].clone();
    e.target = Target::Usb;
    e.calibration = Some(cutlog::Calibration::Cross {
        planned_mm: [50.0, 50.0],
    });
    assert!(outcome::after_send(&e, &s.lock().unwrap()).is_none());
    let text = outcome::cut_text(&e);
    assert!(text.contains(", cross to line up a mat, "), "{text}");
}

/// A calibration cut has no question to open, says why, and the session
/// refuses its rating too.
#[test]
fn a_calibration_cut_cannot_be_rated() {
    let (dir, s, _h) = sent_once();
    let mut e = cutlog::read(dir.path()).entries[0].clone();
    e.calibration = Some(cutlog::Calibration::OffsetSeries {
        offsets_mm: vec![0.25, 0.3],
    });
    assert!(question(&s, &e).is_none());
    assert_eq!(
        outcome::why_not_rated(&e),
        Some(cutlog::CALIBRATION_NOT_RATED)
    );
    assert!(!outcome::can_rate(&e));
    assert!(!cutlog::CALIBRATION_NOT_RATED.contains('\u{2014}'));

    // A real calibration entry: the session refuses its rating.
    let series = cutlog::CutEntry {
        id: "calib-1".into(),
        ..e
    };
    let line = serde_json::json!({ "kind": "cut" });
    let mut text = serde_json::to_value(&series).unwrap();
    text.as_object_mut()
        .unwrap()
        .extend(line.as_object().unwrap().clone());
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(dir.path().join(cutlog::FILE))
        .unwrap();
    use std::io::Write as _;
    writeln!(f, "{text}").unwrap();
    drop(f);
    let block = flatcraft_engine::materials::StepAnswer {
        step: 0,
        through: flatcraft_engine::materials::Through::Yes,
        backing: Some(flatcraft_engine::materials::Backing::No),
        something_else: false,
        blade_depth: None,
    };
    assert_eq!(
        s.lock()
            .unwrap()
            .record_rating("calib-1", &[block], "", false)
            .map(|_| ()),
        Err(cutlog::CALIBRATION_NOT_RATED.to_string())
    );
}

#[test]
fn rate_asks_about_the_newest_unrated_cut_while_the_line_shows_the_rated_one() {
    let (dir, s, mut h, _now) = sent_once_with_clock();
    // A second send while the first one's notice shows: it must not cover
    // the button. Then rate the first one.
    assert!(notice_shows(&h));
    // Send rests a second after a send; this one comes later on purpose.
    app_mut(&mut h).ui.cut.sent_at = None;
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    settle(&mut h);
    settle(&mut h);
    let (older, newer) = {
        let log = cutlog::read(dir.path());
        assert_eq!(log.entries.len(), 2);
        (log.entries[0].clone(), log.entries[1].clone())
    };
    rate(&s, &older.id, true, "clean");
    // The last cut with the material is in the Cut bar's Material list.
    h.get_by_label("Material list").click();
    settle(&mut h);
    let log = s.lock().unwrap().cut_log();
    // The line keeps the rule: the newest rated cut.
    h.get_by_label(&outcome::last_time_text(log.get(&older.id).unwrap()));
    // The button asks about the newer, unrated cut, and says which.
    let label = outcome::rate_label(&newer);
    assert!(label.starts_with("Rate the cut of "), "{label}");
    // In the 900 pt window the button sits low in the stage panel; the
    // notices of the sends show over the canvas, not over it.
    assert!(notice_shows(&h));
    click_rate(&mut h, &label);
    assert_eq!(app(&h).ui.outcome.as_ref().unwrap().entry, newer.id);
}

/// The Job card's "Last time" line reads the result lines the rating
/// wrote: "Something else went wrong" shows as "other" with its note.
#[test]
fn last_time_reads_the_rating_from_the_result_lines() {
    let (dir, s, mut h) = sent_once();
    let id = cutlog::read(dir.path()).entries[0].id.clone();
    rate(&s, &id, false, "it tore");
    let log = cutlog::read(dir.path());
    assert!(!log.records().is_empty(), "a result line was written");
    let line = outcome::last_time_text(&log.entries[0]);
    assert!(line.ends_with(" - other: it tore"), "{line}");
    h.get_by_label("Material list").click();
    settle(&mut h);
    h.get_by_label(&line);
    // Rated: no "Rate the cut of ..." for it any more.
    assert!(log.to_rate("adhesive-vinyl-permanent").is_none());
    assert!(
        h.query_by_role_and_label(Role::Button, &outcome::rate_label(&log.entries[0]))
            .is_none()
    );
}

/// A job that only drew with the pen is never asked about and has no
/// question to open; a force ladder on a plotter is asked about, with its
/// grid.
#[test]
fn pen_cuts_are_not_asked_about_and_ladders_are() {
    let (dir, s, _h) = sent_once();
    let mut pen = cutlog::read(dir.path()).entries[0].clone();
    pen.target = Target::Usb;
    let mut ladder = pen.clone();
    for st in &mut pen.steps {
        st.tool = flatcraft_core::document::Tool::Pen;
    }
    assert!(outcome::after_send(&pen, &s.lock().unwrap()).is_none());
    assert!(!outcome::can_rate(&pen));
    assert!(question(&s, &pen).is_none());
    assert_eq!(outcome::why_not_rated(&pen), Some(cutlog::PEN_NOT_RATED));
    assert!(!cutlog::PEN_NOT_RATED.contains('\u{2014}'));
    ladder.steps[0].ladder = Some(flatcraft_core::test_pattern::Ladder {
        start_force: 8,
        step: 2,
        count: 3,
    });
    assert!(outcome::can_rate(&ladder));
    let d = outcome::after_send(&ladder, &s.lock().unwrap()).unwrap();
    assert!(d.blocks.is_empty());
    assert_eq!(d.ladders.len(), 1);
}

#[test]
fn the_day_follows_the_time_zone_offset() {
    let at = "2026-11-26T23:30:00.000000000Z";
    assert_eq!(cutlog::day_at(at, 3600), "2026-11-27", "UTC+1");
    assert_eq!(cutlog::day_at(at, 0), "2026-11-26");
    assert_eq!(cutlog::day_at("2026-03-01T00:10:00Z", -3600), "2026-02-28");
    assert_eq!(cutlog::day_at("2024-03-01T00:10:00Z", -3600), "2024-02-29");
    assert_eq!(cutlog::day_at("2026-12-31T23:30:00Z", 3600), "2027-01-01");
    assert_eq!(cutlog::day_at("not a date", 0), "not a date");
}

#[test]
fn the_local_day_uses_the_offset_of_that_instant() {
    use jiff::tz::{Offset, TimeZone};
    let plus_1 = TimeZone::fixed(Offset::from_hours(1).unwrap());
    assert_eq!(
        outcome::day_in("2026-11-26T23:30:00.000000000Z", &plus_1),
        "2026-11-27"
    );
    assert_eq!(
        outcome::day_in("2026-11-26T23:30:00.000000000Z", &TimeZone::UTC),
        "2026-11-26"
    );
    // A zone with summer time: +1 in winter, +2 in summer.
    let berlin = TimeZone::get("Europe/Berlin").unwrap();
    assert_eq!(
        outcome::day_in("2026-11-26T22:30:00Z", &berlin),
        "2026-11-26"
    );
    assert_eq!(
        outcome::day_in("2026-11-26T23:30:00Z", &berlin),
        "2026-11-27"
    );
    assert_eq!(
        outcome::day_in("2026-07-01T22:30:00Z", &berlin),
        "2026-07-02"
    );
    assert_eq!(outcome::day_in("not a date", &berlin), "not a date");
}

/// The question owns the keys: while it shows, the Send key does not send
/// the job again behind it (with a plotter, that would cut the used mat a
/// second time), and the menu bar is closed too.
#[test]
fn the_question_owns_the_send_key_and_the_menu() {
    use egui::{Key, Modifiers};
    let (dir, s, mut h) = sent_once();
    let log = cutlog::read(dir.path());
    assert_eq!(log.entries.len(), 1);
    app_mut(&mut h).ui.outcome = question(&s, &log.entries[0]);
    settle(&mut h);
    assert!(dialog_open(&h));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Enter);
    settle(&mut h);
    settle(&mut h);
    assert_eq!(cutlog::read(dir.path()).entries.len(), 1, "sent again");
    assert!(flatcraft::ui::modal_open(app(&h)));
    let doc_id = app(&h).session.lock().unwrap().doc().id();
    let send = flatcraft::ui::Action::Send {
        doc_id,
        plotter_id: "file-output".into(),
    };
    assert_eq!(
        app(&h).menu_gate(vec![send, flatcraft::ui::Action::Quit]),
        vec![flatcraft::ui::Action::Quit]
    );
}

/// While the question shows in Prepare, Delete does not remove the
/// selected object behind it.
#[test]
fn the_question_owns_the_delete_key() {
    use egui::Key;
    let (dir, s, mut h) = sent_once();
    let id = s.lock().unwrap().doc().document.objects[0].id;
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": [id] }), Origin::User)
        .unwrap();
    settle(&mut h);
    let log = cutlog::read(dir.path());
    app_mut(&mut h).ui.outcome = question(&s, &log.entries[0]);
    settle(&mut h);
    h.key_press(Key::Delete);
    settle(&mut h);
    assert_eq!(s.lock().unwrap().doc().document.objects.len(), 1);
}

/// B4: the end note of a File Output job stays as it was. It offers no
/// rating, it fades after its lifetime, and a click on it shows the file.
/// Jobs still offers "Rate...".
#[test]
fn file_output_end_note_stays_as_it_was() {
    use flatcraft::ui::jobs as jb;
    use flatcraft::ui::toasts::{LIFETIME, ToastAction};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock()
        .unwrap()
        .execute(
            "job.set_material",
            json!({ "id": "adhesive-vinyl-permanent" }),
            Origin::User,
        )
        .unwrap();
    let now = Arc::new(Mutex::new(Instant::now()));
    let clock = now.clone();
    let revealed = FakeRevealer::default();
    let r = revealed.clone();
    let mut h = harness_with(&dir, s.clone(), move |a| {
        a.with_clock(move || *clock.lock().unwrap())
            .with_revealer(r)
    });
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    settle(&mut h);
    settle(&mut h);
    let e = cutlog::read(dir.path()).entries[0].clone();
    assert!(outcome::toast_rating(&e, &s.lock().unwrap()).is_none());
    let note = app(&h)
        .ui
        .toasts
        .iter()
        .find(|t| t.text.starts_with("Sent!"))
        .expect("the end note")
        .clone();
    assert!(note.action.is_none(), "{:?}", note.action);
    assert!(
        !app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| matches!(t.action, Some(ToastAction::Rate { .. })))
    );
    assert!(h.query_by_label(outcome::WORKED).is_none());
    assert!(app(&h).ui.outcome.is_none() && app(&h).ui.outcome_next.is_empty());
    // A click on it shows the file.
    h.get_by_role_and_label(Role::Button, flatcraft::ui::files::reveal_label())
        .click();
    settle(&mut h);
    assert_eq!(revealed.0.lock().unwrap().len(), 1);
    // It fades after its lifetime.
    h.hover_at(egui::pos2(1.0, 1.0));
    settle(&mut h);
    *now.lock().unwrap() += LIFETIME + std::time::Duration::from_millis(100);
    settle(&mut h);
    assert!(!app(&h).ui.toasts.iter().any(|t| t.id == note.id));
    // Jobs still offers Rate...
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    settle(&mut h);
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, jb::RATE);
}
