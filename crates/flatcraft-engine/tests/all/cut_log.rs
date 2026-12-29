//! The cut log: every completed send appends an entry to
//! `<config dir>/cut-log.jsonl`; only the person rates how it went, as
//! result lines (own records) with every fact a later exporter needs.

use crate::common;

use flatcraft_device::ProfileStore;
use std::collections::HashSet;

use flatcraft_engine::cutlog::{
    self, CANCELLED_NOT_RATED, CutLanguage, JobEnd, PEN_NOT_RATED, Target,
};
use flatcraft_engine::materials::{Backing, StepAnswer, Through};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::registry;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_materials::ValueSource;
use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::record::{BladeAge, CutResult, RecordOrigin};
use serde_json::{Value, json};

fn session(dir: &tempfile::TempDir) -> Session {
    let profiles = ProfileStore::load(dir.path()).unwrap();
    // Seeded once: a second session on the same folder (another window)
    // sees the same machines. A send never makes the folder: it is there.
    let out = dir.path().join("output");
    std::fs::create_dir_all(&out).unwrap();
    let seeded = flatcraft_engine::machines::Machines::seeded(Some(out));
    flatcraft_engine::machines::Machines::update(dir.path(), &seeded, |_| {})
        .1
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, dir.path().to_path_buf())
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="50" height="50"/></svg>"#;

/// A document with one square on File Output and vinyl, force 12.
fn ready(dir: &tempfile::TempDir) -> Session {
    let mut s = session(dir);
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
    );
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    run(&mut s, "job.set_overrides", json!({ "force": 12 }));
    s
}

fn log_text(dir: &tempfile::TempDir) -> String {
    std::fs::read_to_string(dir.path().join(cutlog::FILE)).unwrap_or_default()
}

/// The answers for the step at `step`: all the way through with a clean
/// backing (worked), or with `worked` false "Something else went wrong".
fn answer(step: u32, worked: bool) -> StepAnswer {
    StepAnswer {
        step,
        through: Through::Yes,
        backing: Some(Backing::No),
        something_else: !worked,
        blade_depth: None,
    }
}

use common::rate_all;

/// The result of each rated step of `entry`.
fn results(s: &Session, entry: &str) -> Vec<(u32, CutResult)> {
    s.cut_log()
        .get(entry)
        .and_then(|e| e.rating.clone())
        .map(|r| r.steps)
        .unwrap_or_default()
}

#[test]
fn a_completed_send_appends_an_entry() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    let path = dir.path().join("coasters.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let sent = run(&mut s, "job.send", json!({}));
    let log = cutlog::read(dir.path());
    assert_eq!(log.diagnostics, Vec::<String>::new());
    assert_eq!(log.entries.len(), 1);
    let e = &log.entries[0];
    assert_eq!(sent["cut_log_entry"], e.id.as_str());
    assert_eq!(e.document, "coasters");
    assert_eq!(e.path.as_deref(), Some(path.as_path()));
    assert_eq!(e.plotter_id, "file-output-gpgl-cameo2");
    assert_eq!(e.plotter, "File Output (GPGL Cameo 2)");
    assert_eq!(e.material_id, "adhesive-vinyl-permanent");
    assert_eq!(e.material, "Adhesive vinyl (permanent)");
    assert!(!e.mat_id.is_empty() && !e.mat.is_empty());
    assert_eq!(e.force, 12);
    assert!(e.speed >= 1 && e.passes >= 1);
    assert_eq!(e.strategy, s.doc().document.job.primary().strategy);
    assert_eq!(e.size.bytes, sent["bytes_sent"].as_u64().unwrap() as usize);
    assert_eq!(
        e.size.toolpaths,
        sent["toolpaths"].as_u64().unwrap() as usize
    );
    assert_eq!(e.keep_mode.as_deref(), Some("pieces"));
    match &e.target {
        Target::File { files } => assert_eq!(files.len(), 3, "{files:?}"),
        other => panic!("{other:?}"),
    }
    assert!(e.date.ends_with('Z') && e.date.len() >= 20, "{}", e.date);
    assert_eq!(e.rating, None);
    assert!(
        !cutlog::asks_after(&e.target),
        "File Output cut nothing yet"
    );

    // An agent's send is a completed send too. Agents never write into
    // the config dir, so the machine gets a folder outside it.
    let out = tempfile::tempdir().unwrap();
    let id = s.machines.list[0].id.0.clone();
    s.execute(
        "machines.set_folder",
        json!({ "machine_id": id, "folder": out.path() }),
        Origin::Agent,
    )
    .unwrap();
    s.execute("job.send", json!({}), Origin::Agent).unwrap();
    assert_eq!(cutlog::read(dir.path()).entries.len(), 2);
    assert_eq!(s.cut_log().entries.len(), 2, "the cached log follows");
}

#[test]
fn a_send_that_fails_appends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    // Nothing to send.
    assert!(s.execute("job.send", json!({}), Origin::User).is_err());
    assert_eq!(log_text(&dir), "");
}

#[test]
fn the_newest_rating_of_a_step_counts() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let id = s.cut_log().entries[0].id.clone();
    rate_all(&mut s, &id, false, "did not cut through").unwrap();
    rate_all(&mut s, &id, true, "force 14 did it").unwrap();
    let log = cutlog::read(dir.path());
    let r = log.entries[0].rating.as_ref().unwrap();
    assert_eq!(r.steps, [(0, CutResult::Worked)]);
    assert_eq!(r.note, "force 14 did it");
    assert_eq!(results(&s, &id), [(0, CutResult::Worked)]);
    // The re-rating replaced the first one.
    assert_eq!(log.records().len(), 1);
    // Append-only: the cut line and both result lines are all there.
    assert_eq!(log_text(&dir).lines().count(), 3);
    assert!(rate_all(&mut s, "nope", true, "").is_err());
    assert_eq!(log_text(&dir).lines().count(), 3);
}

#[test]
fn last_time_prefers_the_newest_rated_cut() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let first = s.cut_log().entries[0].id.clone();
    run(&mut s, "job.send", json!({}));
    let second = s.cut_log().entries[1].id.clone();
    // No rating yet: the newest.
    assert_eq!(
        s.cut_log()
            .last_time("adhesive-vinyl-permanent")
            .unwrap()
            .id,
        second
    );
    rate_all(&mut s, &first, true, "").unwrap();
    assert_eq!(
        s.cut_log()
            .last_time("adhesive-vinyl-permanent")
            .unwrap()
            .id,
        first
    );
    // Another material has its own history.
    assert!(s.cut_log().last_time("cardstock-light").is_none());
}

/// A force ladder alone is never the Job card's "last time", rated or
/// not: its squares are tries, not a cut of the design.
#[test]
fn last_time_never_falls_back_to_a_ladder_alone() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    run(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "copy-paper" }),
    );
    run(&mut s, "job.send", json!({}));
    let e = s.cut_log().entries[0].clone();
    assert_eq!(e.material_id, "copy-paper");
    assert!(
        (0..e.steps.len()).all(|i| e.of_a_ladder(i)),
        "{:?}",
        e.steps
    );
    let run_index = e.steps.iter().position(|st| st.ladder.is_some()).unwrap();
    let force = e.steps[run_index].ladder.unwrap().start_force;
    s.record_ladder(
        &e.id,
        run_index as u32,
        &[(force, Some(CutResult::Worked))],
        "",
    )
    .unwrap();
    assert!(s.cut_log().last_time("copy-paper").is_none());
}

#[test]
fn a_broken_line_is_skipped_with_a_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    // A hand edit, and a last line a crash cut short.
    let mut text = log_text(&dir);
    text.push_str("this is not json\n{\"kind\":\"cut\",\"id\":\"x\"");
    std::fs::write(dir.path().join(cutlog::FILE), text).unwrap();
    run(&mut s, "job.send", json!({}));
    let log = cutlog::read(dir.path());
    assert_eq!(log.entries.len(), 2, "both good cuts count");
    assert_eq!(log.diagnostics.len(), 2, "{:?}", log.diagnostics);
    assert!(
        log.diagnostics[0].contains("line 2"),
        "{:?}",
        log.diagnostics
    );
    assert!(
        log.diagnostics[1].contains("line 3"),
        "{:?}",
        log.diagnostics
    );
    let h = run(&mut s, "job.history", json!({}));
    assert_eq!(h["diagnostics"].as_array().unwrap().len(), 2);
}

/// A done File Output cut as 0.1.0 wrote it.
pub const LINE_0_1_0: &str = r#"{"kind":"cut","id":"c-0001","date":"2026-12-10T10:00:00Z","document":"Fox","plotter_id":"file-output-gpgl-cameo2","plotter":"File Output (GPGL, Cameo 2)","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":1200,"toolpaths":3,"cut_mm":400.0,"travel_mm":120.0},"target":{"kind":"file","files":["/tmp/out/Fox.gpgl"]},"machine_id":"m-0123456789abcdef","machine":"File Output","end":{"state":"done"},"steps":[{"name":"Cut","tool":"blade","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","speed":5,"force":12,"passes":1,"state":"done","blade":"silhouette-ratchet","blade_depth":2,"cut_intent":"kiss","step_id":1,"material_type":"vinyl"}],"blade":"silhouette-ratchet","blade_depth":2,"cut_intent":"kiss","blade_cut_m":1.5}"#;

/// A stopped USB cut as 0.2.0 wrote it.
pub const LINE_0_2_0: &str = r#"{"kind":"cut","id":"c-0002","date":"2026-12-16T10:00:00Z","document":"Owl","plotter_id":"silhouette-cameo-2","plotter":"Silhouette Cameo 2","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":12,"passes":1,"strategy":"quality","size":{"bytes":900,"toolpaths":2,"cut_mm":300.0,"travel_mm":80.0},"target":{"kind":"usb"},"machine_id":"m-fedcba9876543210","machine":"Cameo","end":{"state":"stopped"},"steps":[{"name":"Cut","tool":"blade","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","speed":5,"force":12,"passes":1,"state":"stopped","blade":"silhouette-ratchet","step_id":1}],"blade":"silhouette-ratchet"}"#;

#[test]
fn cut_logs_of_0_1_0_and_0_2_0_load_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(cutlog::FILE),
        format!("{LINE_0_1_0}\n{LINE_0_2_0}\n"),
    )
    .unwrap();
    let log = cutlog::read(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(log.entries.len(), 2);
    assert_eq!(log.entries[0].end, Some(JobEnd::Done));
    assert_eq!(log.entries[1].end, Some(JobEnd::Stopped));
    assert_eq!(log.entries[0].rateable(), Ok(()));
    assert_eq!(log.entries[1].rateable(), Err(cutlog::NOT_DONE_NOT_RATED));
    assert!(!log.entries[0].unsaved_changes && !log.entries[1].unsaved_changes);
    assert!(log.removed.is_empty() && log.removed_entries.is_empty());
    assert!(
        log.entries
            .iter()
            .all(|e| e.language == CutLanguage::Gpgl && e.hpgl_speed.is_none())
    );
    assert!(
        log.entries
            .iter()
            .all(|e| e.recipe.is_none() && e.notes.is_empty())
    );
    assert!(log.loose_notes.is_empty());
}

/// An HPGL cut of a design with unsaved changes as 0.3.0 wrote it.
pub const LINE_0_3_0: &str = r#"{"kind":"cut","id":"c-0003","date":"2026-12-19T10:00:00.250000000Z","document":"Bee","path":"/designs/Bee.flatcraft","plotter_id":"jinka-xl-pro-1351","plotter":"Jinka XL Pro 1351","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"roll","mat":"Roll","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":900,"toolpaths":2,"cut_mm":300.0,"travel_mm":80.0},"target":{"kind":"usb"},"machine_id":"m-fedcba9876543210","machine":"Jinka","end":{"state":"done"},"steps":[{"name":"Cut","tool":"blade","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","speed":5,"force":12,"passes":1,"state":"done","step_id":1,"material_type":"vinyl"}],"thumbnail":"c-0003.png","unsaved_changes":true,"language":"hpgl","hpgl_speed":20}"#;

/// A line without "again_of" and "test_cut" is a job that was not run
/// again and no test cut, and an entry without them is written back byte
/// for byte, so 0.3.0 reads it as before.
#[test]
fn cut_logs_of_0_1_0_and_0_3_0_load_without_the_run_again_fields() {
    for line in [LINE_0_1_0, LINE_0_2_0, LINE_0_3_0] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(cutlog::FILE), format!("{line}\n")).unwrap();
        let log = cutlog::read(dir.path());
        assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
        let e = &log.entries[0];
        assert_eq!((&e.again_of, e.test_cut), (&None, false));
        let other = tempfile::tempdir().unwrap();
        cutlog::append(other.path(), e).unwrap();
        assert_eq!(log_text(&other), format!("{line}\n"));

        let mut e = e.clone();
        e.again_of = Some("c-0000".into());
        e.test_cut = true;
        cutlog::append(other.path(), &e).unwrap();
        assert_eq!(cutlog::read(other.path()).entries[1], e);
    }
}

/// A job as 0.5.0 wrote it says nothing about whether it reached its plotter,
/// and is written back without the mark.
#[test]
fn a_cut_log_of_0_5_0_does_not_know_what_reached_the_plotter() {
    let cut = LINE_0_3_0.replace(
        r#""material_type":"vinyl"}"#,
        r#""material_type":"vinyl","cut_mm":300.0,"blade_name":"Blade"}"#,
    );
    let saved = cut
        .replace(r#""kind":"cut""#, r#""kind":"saved_file""#)
        .replace(
            r#""target":{"kind":"usb"}"#,
            r#""target":{"kind":"saved","files":["/stick/bee.plt"]}"#,
        );
    assert!(cut != LINE_0_3_0 && saved != cut);
    for line in [cut, saved] {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(cutlog::FILE), format!("{line}\n")).unwrap();
        let log = cutlog::read(dir.path());
        assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
        let e = &log.entries[0];
        assert_eq!((e.reached, e.reached_plotter()), (None, None));
        let other = tempfile::tempdir().unwrap();
        cutlog::append(other.path(), e).unwrap();
        assert_eq!(log_text(&other), format!("{line}\n"));
        for reached in [true, false] {
            let mut e = e.clone();
            e.reached = Some(reached);
            cutlog::append(other.path(), &e).unwrap();
            assert_eq!(cutlog::read(other.path()).entries.last(), Some(&e));
        }
    }
}

/// Ruling X3: a cut line without "language" and "hpgl_speed" (0.1.0,
/// 0.2.0) is a GPGL job, and a GPGL entry is written back without them.
#[test]
fn a_0_2_0_cut_line_loads_as_gpgl() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(cutlog::FILE), format!("{LINE_0_2_0}\n")).unwrap();
    let log = cutlog::read(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    let e = &log.entries[0];
    assert_eq!(e.language, CutLanguage::Gpgl);
    assert_eq!(e.hpgl_speed, None);
    let other = tempfile::tempdir().unwrap();
    cutlog::append(other.path(), e).unwrap();
    let text = log_text(&other);
    assert!(
        !text.contains("language") && !text.contains("hpgl_speed"),
        "{text}"
    );
    assert_eq!(cutlog::read(other.path()).entries[0], *e);
}

#[test]
fn unsaved_changes_is_written_only_when_true() {
    let dir = tempfile::tempdir().unwrap();
    let src = tempfile::tempdir().unwrap();
    std::fs::write(src.path().join(cutlog::FILE), format!("{LINE_0_1_0}\n")).unwrap();
    let mut a = cutlog::read(src.path()).entries[0].clone();
    a.id = "a".into();
    let mut b = a.clone();
    b.id = "b".into();
    b.unsaved_changes = true;
    cutlog::append(dir.path(), &a).unwrap();
    cutlog::append(dir.path(), &b).unwrap();
    let text = log_text(&dir);
    let lines: Vec<&str> = text.lines().collect();
    assert!(!lines[0].contains("unsaved_changes"), "{}", lines[0]);
    assert!(
        lines[1].contains(r#""unsaved_changes":true"#),
        "{}",
        lines[1]
    );
    let log = cutlog::read(dir.path());
    assert!(!log.entries[0].unsaved_changes);
    assert!(log.entries[1].unsaved_changes);
}

/// Two sends of the square; the first is rated worked. The ids of both.
fn two_sends_first_rated(s: &mut Session) -> (String, String) {
    run(s, "job.send", json!({}));
    run(s, "job.send", json!({}));
    let first = s.cut_log().entries[0].id.clone();
    let second = s.cut_log().entries[1].id.clone();
    rate_all(s, &first, true, "clean").unwrap();
    (first, second)
}

const VINYL: &str = "adhesive-vinyl-permanent";

#[test]
fn a_removed_entry_is_skipped_and_its_rating_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    let (first, second) = two_sends_first_rated(&mut s);
    assert_eq!(
        s.cut_log().last_time(VINYL).map(|e| e.id.clone()),
        Some(first.clone())
    );
    let lines = log_text(&dir).lines().count();
    s.remove_cut_entries(std::slice::from_ref(&first)).unwrap();
    assert!(s.cut_log().get(&first).is_none());
    assert!(
        s.cut_log()
            .records()
            .iter()
            .all(|r| r.local.entry.as_deref() != Some(first.as_str()))
    );
    assert_eq!(s.cut_log().removed, HashSet::from([first.clone()]));
    assert_eq!(
        s.cut_log().last_time(VINYL).map(|e| e.id.clone()),
        Some(second.clone())
    );
    // One line more; the cut and its rating stay on disk.
    let text = log_text(&dir);
    assert_eq!(text.lines().count(), lines + 1);
    assert!(
        text.lines()
            .last()
            .unwrap()
            .contains(&format!(r#"{{"kind":"entry_removed","id":"{first}"}}"#)),
        "{text}"
    );
}

#[test]
fn a_removed_entry_is_kept_in_its_own_list() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    let (first, _) = two_sends_first_rated(&mut s);
    s.remove_cut_entries(std::slice::from_ref(&first)).unwrap();
    let log = s.cut_log();
    assert_eq!(
        log.removed_entries
            .iter()
            .map(|e| e.id.clone())
            .collect::<Vec<_>>(),
        vec![first.clone()]
    );
    assert!(log.removed_entries[0].rating.is_some());
}

#[test]
fn a_restore_brings_back_the_entry_and_its_rating() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    let (first, _) = two_sends_first_rated(&mut s);
    s.remove_cut_entries(std::slice::from_ref(&first)).unwrap();
    s.restore_cut_entries(std::slice::from_ref(&first)).unwrap();
    assert!(
        log_text(&dir)
            .lines()
            .last()
            .unwrap()
            .contains(&format!(r#"{{"kind":"entry_restored","id":"{first}"}}"#))
    );
    let log = s.cut_log();
    assert!(log.get(&first).unwrap().rating.is_some());
    assert!(log.removed_entries.is_empty() && log.removed.is_empty());
    assert_eq!(
        log.last_time(VINYL).map(|e| e.id.clone()),
        Some(first.clone())
    );
    // The later of two lines wins: removed, restored, removed -> removed.
    s.remove_cut_entries(std::slice::from_ref(&first)).unwrap();
    let log = s.cut_log();
    assert!(log.get(&first).is_none());
    assert_eq!(log.removed, HashSet::from([first.clone()]));
}

/// A removal of an id with no cut line in this read (an archived entry)
/// still counts as removed.
#[test]
fn a_removal_of_an_entry_not_in_the_log_is_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    s.remove_cut_entries(&["gone".to_string(), "also".to_string()])
        .unwrap();
    // One write, two lines.
    assert_eq!(log_text(&dir).lines().count(), 2);
    let log = s.cut_log();
    assert_eq!(
        log.removed,
        HashSet::from(["gone".to_string(), "also".to_string()])
    );
    assert!(log.removed_entries.is_empty() && log.diagnostics.is_empty());
}

#[test]
fn a_cancelled_at_plotter_entry_roundtrips_and_cannot_be_rated() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let mut e = s.cut_log().entries.last().unwrap().clone();
    // Rateable while done: the cancelled end alone refuses it.
    assert_eq!(e.rateable(), Ok(()));
    e.end = Some(JobEnd::CancelledAtPlotter);
    let other = tempfile::tempdir().unwrap();
    cutlog::append(other.path(), &e).unwrap();
    let text = log_text(&other);
    assert!(
        text.contains(r#""end":{"state":"cancelled_at_plotter"}"#),
        "{text}"
    );
    let log = cutlog::read(other.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(log.entries, vec![e]);
    assert_eq!(log.entries[0].rateable(), Err(CANCELLED_NOT_RATED));
}

#[test]
fn agents_read_the_history_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-light" }),
    );
    run(&mut s, "job.send", json!({}));
    let first = s.cut_log().entries[0].id.clone();
    rate_all(&mut s, &first, true, "clean").unwrap();
    let before = log_text(&dir);
    let h = s.execute("job.history", json!({}), Origin::Agent).unwrap();
    let entries = h["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0]["material_id"], "cardstock-light");
    assert_eq!(
        entries[1]["rating"]["steps"],
        json!([{ "step": 0, "result": "worked" }])
    );
    assert_eq!(entries[1]["rating"]["note"], "clean");
    assert_eq!(entries[0]["rating"], Value::Null);
    let h = s
        .execute(
            "job.history",
            json!({ "material_id": "adhesive-vinyl-permanent", "limit": 5 }),
            Origin::Agent,
        )
        .unwrap();
    assert_eq!(h["entries"].as_array().unwrap().len(), 1);
    let h = s
        .execute("job.history", json!({ "limit": 1 }), Origin::Agent)
        .unwrap();
    assert_eq!(h["entries"].as_array().unwrap().len(), 1);
    assert_eq!(h["total"], 2);
    assert_eq!(log_text(&dir), before, "reading changes nothing");
}

/// Which job a repeat came from and whether a job was only a test: the
/// history returns both, so its description names both.
#[test]
fn the_history_names_the_run_again_fields() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let mut e = s.cut_log().entries[0].clone();
    e.id = "c-again".into();
    e.again_of = Some("c-first".into());
    e.test_cut = true;
    cutlog::append(dir.path(), &e).unwrap();
    let h = s.execute("job.history", json!({}), Origin::Agent).unwrap();
    let fields = |i: usize| (&h["entries"][i]["again_of"], &h["entries"][i]["test_cut"]);
    assert_eq!(fields(0), (&json!("c-first"), &json!(true)));
    assert_eq!(fields(1), (&Value::Null, &Value::Null), "only where true");
    let all = registry::all();
    let history = all.iter().find(|c| c.id() == "job.history").unwrap();
    for field in ["again_of", "test_cut"] {
        assert!(history.description().contains(field), "{field}");
    }
}

/// [`ready`], with a finder that lists no plotter: no real USB port is
/// ever looked at.
fn ready_without_usb(dir: &tempfile::TempDir) -> Session {
    let profiles = ProfileStore::load(dir.path()).unwrap();
    let out = dir.path().join("output");
    std::fs::create_dir_all(&out).unwrap();
    let seeded = flatcraft_engine::machines::Machines::seeded(Some(out));
    flatcraft_engine::machines::Machines::update(dir.path(), &seeded, |_| {})
        .1
        .unwrap();
    let finder = std::sync::Arc::new(flatcraft_device::link::fake::FakeFinder::new(vec![]));
    let mut s = Session::with_finder(
        profiles,
        Preferences::default(),
        false,
        dir.path().to_path_buf(),
        finder,
    );
    run(
        &mut s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
    );
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    s
}

/// The kinds of the lines appended to the log since it held `before`.
fn appended_kinds(dir: &tempfile::TempDir, before: &str) -> Vec<(String, Value)> {
    let now = log_text(dir);
    assert!(now.starts_with(before), "the log was rewritten");
    now[before.len()..]
        .lines()
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            (v["kind"].as_str().unwrap_or_default().to_string(), v)
        })
        .collect()
}

#[test]
fn agents_only_add_notes_to_the_log() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready_without_usb(&dir);
    run(&mut s, "job.send", json!({}));
    // No command rates a cut: an agent cannot rate its own cut.
    for c in registry::all() {
        let schema = serde_json::to_value(c.params_schema()).unwrap().to_string();
        let id = c.id();
        assert!(
            !schema.contains("verdict")
                && !schema.contains("thumbs")
                && !schema.contains("\"rating\"")
                && !id.contains("outcome")
                && !id.contains("thumbs")
                && !id.contains("rating"),
            "{id} could rate a cut"
        );
        // Nor remove or restore a journal entry, pin a recipe or remove a
        // note.
        for word in [
            "remove_entr",
            "restore",
            "journal.remove",
            "recipe",
            "pin",
            "remove_note",
            "note_removed",
        ] {
            assert!(!id.contains(word), "{id} contains {word}");
        }
    }
    let before = log_text(&dir);
    let r = s.execute(
        "job.history",
        json!({ "rating": { "worked": true } }),
        Origin::Agent,
    );
    assert!(matches!(r, Err(CommandError::InvalidParams(_))), "{r:?}");
    // Nor can a file-writing command reach it.
    let log = dir.path().join(cutlog::FILE);
    let r = s.execute("project.save", json!({ "path": log }), Origin::Agent);
    assert!(matches!(r, Err(CommandError::Refused(_))), "{r:?}");
    let r = s.execute(
        "document.export",
        json!({ "path": log, "format": "svg", "scope": "all" }),
        Origin::Agent,
    );
    assert!(matches!(r, Err(CommandError::Refused(_))), "{r:?}");
    assert_eq!(log_text(&dir), before);

    // Every command as an agent, with no params: only a send adds lines,
    // and only cut lines.
    for c in registry::all() {
        let id = c.id();
        match id {
            // Later commands need the ready document.
            "document.close" => continue,
            // Slow, and they write no line.
            "job.simulate" | "job.compare_strategies" => continue,
            _ => {}
        }
        let before = log_text(&dir);
        let _ = s.execute(id, json!({}), Origin::Agent);
        for (kind, line) in appended_kinds(&dir, &before) {
            assert_eq!(kind, "cut", "{id} appended {line}");
        }
    }
    // journal.note adds one note line, by the agent.
    let before = log_text(&dir);
    s.execute("journal.note", json!({ "text": "x" }), Origin::Agent)
        .unwrap();
    let added = appended_kinds(&dir, &before);
    assert_eq!(added.len(), 1, "{added:?}");
    assert_eq!(added[0].0, "note");
    assert_eq!(added[0].1["by"], "agent");
}

#[test]
fn the_history_names_files_but_never_gives_absolute_paths() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(
        &mut s,
        "project.save",
        json!({ "path": dir.path().join("coasters.flatcraft") }),
    );
    run(&mut s, "job.send", json!({}));
    let h = s.execute("job.history", json!({}), Origin::Agent).unwrap();
    let e = &h["entries"][0];
    assert_eq!(e["path"], "coasters.flatcraft");
    let files = e["target"]["files"].as_array().unwrap();
    assert_eq!(files.len(), 3);
    for f in files {
        let f = f.as_str().unwrap();
        assert!(!f.contains('/') && !f.contains('\\'), "{f}");
    }
    let text = h.to_string();
    assert!(!text.contains(&dir.path().display().to_string()), "{text}");
}

#[test]
fn the_cached_log_sees_a_send_from_another_window() {
    let dir = tempfile::tempdir().unwrap();
    let mut a = ready(&dir);
    let mut b = ready(&dir);
    assert_eq!(a.cut_log().entries.len(), 0);
    run(&mut b, "job.send", json!({}));
    assert_eq!(a.cut_log().entries.len(), 1, "another session's send shows");
    run(&mut a, "job.send", json!({}));
    assert_eq!(b.cut_log().entries.len(), 2);
}

#[test]
fn agents_see_damaged_lines_without_their_content() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let mut text = log_text(&dir);
    text.push_str("{\"kind\":\"cut\",\"id\":\"x\",\"date\":7,\"document\":\"/Users/someone/secret/plan.flatcraft\"}\n");
    text.push_str("{\"kind\":\"nope\",\"path\":\"/Users/someone/secret\"}\n");
    std::fs::write(dir.path().join(cutlog::FILE), text).unwrap();
    let h = s.execute("job.history", json!({}), Origin::Agent).unwrap();
    let out = h.to_string();
    assert!(!out.contains("/Users/someone"), "{out}");
    assert_eq!(
        h["diagnostics"],
        json!([
            "cut-log.jsonl line 2 was skipped (damaged)",
            // A kind this version does not know: a newer FlatCraft's line.
            "cut-log.jsonl: 1 line from a newer FlatCraft was skipped"
        ])
    );
    // The window keeps the detailed reasons.
    assert_eq!(cutlog::read(dir.path()).diagnostics.len(), 2);
}

#[test]
fn the_entry_records_the_keep_mode_of_the_cut_objects() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [1], "keep": "stencil" }),
    );
    run(&mut s, "job.send", json!({}));
    let r = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": SQUARE.replace("x=\"20\"", "x=\"120\""), "name": "other" }),
    );
    let other = r["id"].as_u64().unwrap();
    run(&mut s, "job.send", json!({}));
    // A skipped object does not count.
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [other], "cut": false }),
    );
    run(&mut s, "job.send", json!({}));
    let log = cutlog::read(dir.path());
    let modes: Vec<Option<&str>> = log.entries.iter().map(|e| e.keep_mode.as_deref()).collect();
    assert_eq!(modes, [Some("stencil"), Some("mixed"), Some("stencil")]);
}

/// A log past the compaction size is made small before the next line:
/// rated cuts (also ones older than the newest 16 MB, which reading alone
/// would lose) and the newest cuts of each material survive.
#[test]
fn a_large_log_is_compacted_and_keeps_rated_and_recent_cuts() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let first = log_text(&dir);
    let template: Value = serde_json::from_str(first.lines().next().unwrap()).unwrap();
    let cut = |id: &str, material: &str| {
        let mut e = template.clone();
        e["id"] = json!(id);
        e["material_id"] = json!(material);
        e["document"] = json!("x".repeat(2000));
        format!("{e}\n")
    };
    let mut text = cut("old-rated", "adhesive-vinyl-permanent");
    // Rated down, then up again: the second line replaces the first.
    let mut down = result_line("old-1", Some("old-rated"), Some(0), 12);
    down["record"]["cut"][0]["result"] = json!("other");
    text.push_str(&format!("{down}\n"));
    text.push_str(&format!(
        "{}\n",
        result_line("old-2", Some("old-rated"), Some(0), 12)
    ));
    // A line of the old thumbs: compaction drops it.
    text.push_str(
        "{\"kind\":\"outcome\",\"entry\":\"old-rated\",\"verdict\":\"good\",\"date\":\"2026-01-02T00:00:00Z\"}\n",
    );
    for i in 0..10_000 {
        let material = if i % 2 == 0 {
            "adhesive-vinyl-permanent"
        } else {
            "cardstock-light"
        };
        text.push_str(&cut(&format!("c{i}"), material));
    }
    assert!(text.len() > 20 * 1024 * 1024, "{}", text.len());
    std::fs::write(dir.path().join(cutlog::FILE), &text).unwrap();
    assert!(
        cutlog::read(dir.path()).get("old-rated").is_none(),
        "past the newest 16 MB, reading alone loses it"
    );

    run(&mut s, "job.send", json!({}));

    let size = std::fs::metadata(dir.path().join(cutlog::FILE))
        .unwrap()
        .len();
    assert!(size < 5 * 1024 * 1024, "compacted to {size} bytes");
    let log = cutlog::read(dir.path());
    assert_eq!(log.diagnostics, Vec::<String>::new());
    let old = log.get("old-rated").expect("a rated cut survives");
    assert_eq!(old.rating.as_ref().unwrap().steps, [(0, CutResult::Worked)]);
    assert_eq!(log.records().len(), 1, "the superseded rating went");
    let file = log_text(&dir);
    assert!(!file.contains("\"outcome\""), "the old thumbs' line went");
    assert_eq!(
        log.last_good("adhesive-vinyl-permanent").unwrap().id,
        "old-rated"
    );
    let count = |m: &str| log.entries.iter().filter(|e| e.material_id == m).count();
    // At least the newest 500 per material; the oldest unrated cuts went.
    assert!(
        count("cardstock-light") >= 500,
        "{}",
        count("cardstock-light")
    );
    assert!(
        count("adhesive-vinyl-permanent") >= 502,
        "{}",
        count("adhesive-vinyl-permanent")
    );
    assert!(log.get("c9998").is_some() && log.get("c9999").is_some());
    assert!(log.get("c0").is_none(), "an old unrated cut is dropped");
    let vinyl = count("adhesive-vinyl-permanent");
    let history = run(
        &mut s,
        "job.history",
        json!({ "material_id": "adhesive-vinyl-permanent", "limit": 500 }),
    );
    assert_eq!(
        history["total"], vinyl,
        "job.history counts the rated old cut"
    );
}

// Result lines (own records).

fn result_line(id: &str, entry: Option<&str>, step: Option<u32>, force: u8) -> Value {
    let mut local = json!({
        "id": id, "machine_id": "m-1", "material": "adhesive-vinyl-permanent",
        "at": "2026-12-01T10:00:00Z",
    });
    if let Some(entry) = entry {
        local["entry"] = json!(entry);
    }
    if let Some(step) = step {
        local["step"] = json!(step);
    }
    json!({
        "kind": "result",
        "record": {
            "schema": 1, "app": "0.1.0", "type": "adhesive-vinyl-permanent",
            "machine": "silhouette-cameo-2", "blade": "silhouette-ratchet",
            "cut_intent": "kiss", "date": "2026-12", "origin": "send",
            "cut": [{ "speed": 5, "force": force, "passes": 1, "result": "worked" }],
        },
        "local": local,
    })
}

fn write_lines(dir: &tempfile::TempDir, lines: &[Value]) {
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(dir.path().join(cutlog::FILE), text).unwrap();
}

#[test]
fn result_lines_are_read_as_own_records() {
    let dir = tempfile::tempdir().unwrap();
    let line = result_line("r1", Some("e1"), Some(0), 12);
    assert_eq!(line["kind"], "result");
    write_lines(&dir, &[line]);
    let log = cutlog::read(dir.path());
    assert_eq!(log.diagnostics, Vec::<String>::new());
    assert_eq!(log.records().len(), 1);
    let r = &log.records()[0];
    assert_eq!(r.local.id, "r1");
    assert_eq!(r.local.entry.as_deref(), Some("e1"));
    assert_eq!(r.record.cut[0].force, 12);
    assert_eq!(r.record.type_id, "adhesive-vinyl-permanent");
}

#[test]
fn re_rating_replaces_the_earlier_result() {
    let dir = tempfile::tempdir().unwrap();
    write_lines(
        &dir,
        &[
            result_line("r1", Some("e"), Some(0), 10),
            result_line("other", Some("e"), Some(1), 9),
            result_line("r2", Some("e"), Some(0), 14),
        ],
    );
    let log = cutlog::read(dir.path());
    assert_eq!(log.records().len(), 2);
    let step0: Vec<_> = log
        .records()
        .iter()
        .filter(|r| r.local.step == Some(0))
        .collect();
    assert_eq!(step0.len(), 1);
    assert_eq!(step0[0].local.id, "r2");
    assert_eq!(step0[0].record.cut[0].force, 14);
}

#[test]
fn a_removed_result_is_dropped_with_its_pair() {
    let dir = tempfile::tempdir().unwrap();
    write_lines(
        &dir,
        &[
            result_line("r1", None, None, 10),
            result_line("r2", None, None, 11),
            json!({ "kind": "result_removed", "id": "r1" }),
        ],
    );
    let log = cutlog::read(dir.path());
    assert_eq!(log.diagnostics, Vec::<String>::new());
    let ids: Vec<_> = log.records().iter().map(|r| r.local.id.as_str()).collect();
    assert_eq!(ids, ["r2"]);
}

#[test]
fn a_damaged_result_line_is_skipped_and_the_rest_counts() {
    let dir = tempfile::tempdir().unwrap();
    let mut foreign = result_line("r2", None, None, 11);
    foreign["record"]["schema"] = json!(2);
    let good = result_line("r1", None, None, 10).to_string();
    let text = format!(
        "{good}\n{{\"kind\":\"result\",\"record\":{{\"sch\n{foreign}\n{}\n",
        result_line("r3", None, None, 12)
    );
    std::fs::write(dir.path().join(cutlog::FILE), text).unwrap();
    let log = cutlog::read(dir.path());
    let ids: Vec<_> = log.records().iter().map(|r| r.local.id.as_str()).collect();
    assert_eq!(ids, ["r1", "r3"]);
    assert_eq!(log.diagnostics.len(), 2, "{:?}", log.diagnostics);
    assert!(log.diagnostics[0].contains("line 2"));
    assert!(log.diagnostics[1].contains("line 3"));
}

#[test]
fn ladder_squares_are_found_through_logged_step_ladder() {
    let dir = tempfile::tempdir().unwrap();
    let strategy = serde_json::to_value(flatcraft_core::document::CutStrategy::default()).unwrap();
    let steps: Vec<Value> = (0..7)
        .map(|i| {
            json!({
                "name": "Square", "tool": "blade", "material_id": "adhesive-vinyl-permanent", "material": "Vinyl",
                "speed": 5, "force": 5 + i, "passes": 1, "state": "done",
                "blade": "silhouette-ratchet", "blade_depth": 2, "cut_intent": "kiss",
                "ladder": { "start_force": 5, "step": 1, "count": 7 },
            })
        })
        .collect();
    let entry = json!({
        "kind": "cut", "id": "e1", "date": "2026-12-01T10:00:00Z", "document": "d",
        "plotter_id": "p", "plotter": "P", "material_id": "adhesive-vinyl-permanent", "material": "Vinyl",
        "mat_id": "m", "mat": "M", "speed": 5, "force": 5, "passes": 1,
        "strategy": strategy,
        "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 1.0, "travel_mm": 1.0 },
        "target": { "kind": "usb" }, "steps": steps,
        "blade": "silhouette-ratchet", "blade_depth": 2, "cut_intent": "kiss",
    });
    write_lines(&dir, &[entry]);
    let log = cutlog::read(dir.path());
    assert_eq!(log.diagnostics, Vec::<String>::new());
    let e = log.get("e1").unwrap();
    assert_eq!(e.blade.as_deref(), Some("silhouette-ratchet"));
    let squares: Vec<(usize, u8)> = e
        .steps
        .iter()
        .enumerate()
        .filter_map(|(i, s)| s.ladder.map(|_| (i, s.force)))
        .collect();
    assert_eq!(squares.len(), 7);
    let ladder = e.steps[0].ladder.unwrap();
    assert_eq!(ladder.forces(), (5..=11).collect::<Vec<u8>>());
    for (i, force) in squares {
        assert_eq!(ladder.forces()[i], force);
        assert_eq!(e.steps[i].blade_depth, Some(2));
    }
}

#[test]
fn a_sent_force_ladder_logs_its_runs_with_the_ladder() {
    use flatcraft_core::test_pattern::Ladder;
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    let id = run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "force_ladder"] }),
    )["id"]
        .as_u64()
        .unwrap();
    let ladder = Ladder {
        start_force: 12,
        step: 2,
        count: 5,
    };
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "ladder": { "start_force": 12, "step": 2, "count": 5 } }),
    );
    run(&mut s, "job.send", json!({ "name": "ladder" }));
    let log = cutlog::read(dir.path());
    assert_eq!(log.diagnostics, Vec::<String>::new());
    let e = log.entries.last().unwrap();
    // The peel test first, without a ladder; then one run per force, each
    // with the ladder it belongs to.
    assert_eq!(e.steps.len(), 1 + 5, "{:?}", e.steps);
    assert_eq!(e.steps[0].ladder, None);
    let runs: Vec<_> = e.steps[1..].iter().collect();
    for (i, r) in runs.iter().enumerate() {
        assert_eq!(r.ladder, Some(ladder), "run {i}");
        assert_eq!(r.force, ladder.forces()[i], "run {i}");
        assert_eq!(r.blade.as_deref(), Some("silhouette-ratchet"));
        assert_eq!(r.blade_depth, e.steps[0].blade_depth);
        assert!(r.cut_intent.is_some());
    }
    assert!(e.blade_depth.is_some());
}

// A rating writes result lines.

/// The newest entry of the log.
fn newest(s: &Session) -> cutlog::CutEntry {
    s.cut_log().entries.last().unwrap().clone()
}

/// A second square at x = 120 in a new blade step; returns the step id.
fn second_step(s: &mut Session) -> u64 {
    let r = run(
        s,
        "object.import_svg",
        json!({ "svg": SQUARE.replace("x=\"20\"", "x=\"120\""), "name": "other" }),
    );
    let other = r["id"].as_u64().unwrap();
    run(s, "steps.add", json!({ "ids": [other] }))["id"]
        .as_u64()
        .unwrap()
}

#[test]
fn a_rating_record_keeps_every_fact() {
    let dir = tempfile::tempdir().unwrap();
    // A new blade went in: the record keeps the blade's age as a band.
    let out = dir.path().join("output");
    std::fs::create_dir_all(&out).unwrap();
    let mut seeded = flatcraft_engine::machines::Machines::seeded(Some(out));
    for m in &mut seeded.list {
        m.new_blade_at = Some("2026-01-01T00:00:00Z".into());
    }
    flatcraft_engine::machines::Machines::update(dir.path(), &seeded, |_| {})
        .1
        .unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    run(&mut s, "job.send", json!({}));
    let e = newest(&s);
    rate_all(&mut s, &e.id, true, "  clean edges ").unwrap();
    let log = s.cut_log();
    assert_eq!(log.records().len(), 1);
    let own = &log.records()[0];
    let r = &own.record;
    assert_eq!(r.schema, flatcraft_materials::SCHEMA);
    assert_eq!(r.app, env!("CARGO_PKG_VERSION"));
    assert_eq!(r.machine, "silhouette-cameo-2");
    assert_eq!(r.mapping, "2026-11-30");
    assert_eq!(r.blade, "silhouette-ratchet");
    assert_eq!(r.blade_depth, Some(2));
    assert_eq!(r.cut_intent, CutIntent::Through);
    assert_eq!(r.type_id, "copy-paper");
    assert_eq!(r.product, "");
    assert_eq!(r.reported_as, "Copy paper");
    assert_eq!(r.blade_age, BladeAge::Under10);
    assert_eq!(r.date, e.date[..7]);
    assert!(
        r.date.len() == 7 && r.date.as_bytes()[4] == b'-',
        "{}",
        r.date
    );
    assert_eq!(r.origin, RecordOrigin::Send);
    assert_eq!(r.cut.len(), 1);
    let step = &e.steps[0];
    assert_eq!(
        (r.cut[0].speed, r.cut[0].force, r.cut[0].passes),
        (step.speed, step.force, step.passes)
    );
    assert_eq!(r.cut[0].result, CutResult::Worked);
    assert_eq!(
        (r.cut[0].through.as_str(), r.cut[0].backing.as_str()),
        ("yes", "no")
    );
    // The local part: the person's machine, the entry and step, the time.
    let l = &own.local;
    assert_eq!(Some(&l.machine_id), e.machine_id.as_ref().map(|m| &m.0));
    assert!(l.machine_id.starts_with("m-"), "{}", l.machine_id);
    assert_eq!(l.material, "copy-paper");
    assert_eq!(l.entry.as_deref(), Some(e.id.as_str()));
    assert_eq!(l.step, Some(0));
    assert_eq!(l.note, "clean edges");
    assert!(l.at.ends_with('Z'), "{}", l.at);
    // The record part never names the person's machine.
    let text = serde_json::to_string(r).unwrap();
    assert!(!text.contains(&l.machine_id), "{text}");

    each_step_keeps_its_own_facts();
}

/// Each step's record keeps that step's own facts, never the first
/// step's: its blade, its blade depth (none when it had none), its cut
/// intent and its material, a product with its type.
fn each_step_keeps_its_own_facts() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    second_step(&mut s);
    run(&mut s, "job.send", json!({}));
    // Three steps: the first as sent, a second on a product with its own
    // blade, depth and an intent its type does not have, and a third with
    // no blade and no depth at all.
    let text = log_text(&dir);
    let mut e: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    assert_eq!(e["blade_depth"], json!(2), "the entry has the first depth");
    assert_eq!(e["cut_intent"], json!("through"), "and the first intent");
    let mut second = e["steps"][1].clone();
    second["material_id"] = json!("orafol-oracal-651-eu");
    second["material"] = json!("ORACAL 651");
    second["blade"] = json!("other-blade");
    second["blade_depth"] = json!(4);
    second["cut_intent"] = json!("through");
    let mut third = e["steps"][1].clone();
    let fields = third.as_object_mut().unwrap();
    fields.remove("blade");
    fields.remove("blade_depth");
    fields.remove("cut_intent");
    fields.insert("material_id".into(), json!("adhesive-vinyl-permanent"));
    fields.insert("material".into(), json!("Vinyl"));
    e["steps"] = json!([e["steps"][0].clone(), second, third]);
    std::fs::write(dir.path().join(cutlog::FILE), format!("{e}\n")).unwrap();
    let log = cutlog::read(dir.path());
    assert_eq!(log.diagnostics, Vec::<String>::new());
    let id = log.entries[0].id.clone();

    rate_all(&mut s, &id, true, "").unwrap();
    let log = s.cut_log();
    let records: Vec<_> = log.records().iter().map(|o| &o.record).collect();
    assert_eq!(records.len(), 3);
    // The first step: copy paper, a type, cut through.
    let r = records[0];
    assert_eq!((r.product.as_str(), r.type_id.as_str()), ("", "copy-paper"));
    assert_eq!(
        (r.blade.as_str(), r.blade_depth),
        ("silhouette-ratchet", Some(2))
    );
    assert_eq!(r.cut_intent, CutIntent::Through);
    // The second: the product gives its type; its own blade, depth and
    // intent (vinyl is a kiss cut by default).
    let r = records[1];
    assert_eq!(
        (r.product.as_str(), r.type_id.as_str()),
        ("orafol-oracal-651-eu", "adhesive-vinyl-permanent")
    );
    assert_eq!(r.reported_as, "ORACAL 651");
    assert_eq!((r.blade.as_str(), r.blade_depth), ("other-blade", Some(4)));
    assert_eq!(r.cut_intent, CutIntent::Through);
    // The third logged no blade and no depth: its record has none either,
    // and its intent is its material's, not the first step's.
    let r = records[2];
    assert_eq!((r.blade.as_str(), r.blade_depth), ("", None));
    assert_eq!(r.type_id, "adhesive-vinyl-permanent");
    assert_eq!(r.cut_intent, CutIntent::Kiss);
    assert_eq!(
        log.records()
            .iter()
            .map(|o| o.local.step)
            .collect::<Vec<_>>(),
        [Some(0), Some(1), Some(2)]
    );
}

#[test]
fn a_worked_rating_is_your_setting_at_the_very_next_resolve() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    let resolved = |s: &Session| {
        let doc = &s.doc().document;
        s.resolve_step(doc, doc.job.primary()).unwrap()
    };
    let before = resolved(&s);
    assert_eq!(before.source, ValueSource::Suggestion);
    assert_ne!(before.force, 12);
    run(&mut s, "job.send", json!({}));
    let id = newest(&s).id;
    rate_all(&mut s, &id, true, "").unwrap();
    let after = resolved(&s);
    assert_eq!(after.source, ValueSource::Setting);
    assert_eq!(after.force, 12);
}

#[test]
fn a_rating_on_an_export_machine_is_kept_but_never_fitted() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    run(&mut s, "job.send", json!({}));
    // The same cut, as if it went to the Cricut export.
    let text = log_text(&dir);
    let mut e: Value = serde_json::from_str(text.lines().next().unwrap()).unwrap();
    e["id"] = json!("cricut-1");
    e["plotter_id"] = json!("cricut-design-space-svg");
    e["plotter"] = json!("Cricut Design Space (SVG)");
    e["target"] = json!({ "kind": "usb" });
    std::fs::write(dir.path().join(cutlog::FILE), format!("{e}\n")).unwrap();
    assert_eq!(
        s.cut_log().to_rate("copy-paper").map(|e| e.id.as_str()),
        Some("cricut-1")
    );
    rate_all(&mut s, "cricut-1", true, "").unwrap();
    let log = s.cut_log();
    assert_eq!(log.records().len(), 1, "the rating is kept");
    assert_eq!(log.records()[0].record.machine, "");
    assert_eq!(log.records()[0].record.mapping, "");
    assert!(log.get("cricut-1").unwrap().rating.is_some());
    assert!(log.to_rate("copy-paper").is_none(), "no longer offered");
    let cameo = s.profiles.plotter("file-output-gpgl-cameo2").unwrap();
    let fit = s.suggestion("copy-paper", None, &cameo, None).unwrap();
    assert_eq!(
        (fit.counts.total, fit.counts.own),
        (0, 0),
        "no pool holds it"
    );
    // The same rating on the Cameo 2 counts.
    run(&mut s, "job.send", json!({}));
    let id = newest(&s).id;
    rate_all(&mut s, &id, true, "").unwrap();
    let fit = s.suggestion("copy-paper", None, &cameo, None).unwrap();
    assert_eq!(fit.counts.own, 1);
}

#[test]
fn a_rating_writes_one_line_per_blade_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    let two = second_step(&mut s);
    run(&mut s, "steps.set", json!({ "id": two, "force": 15 }));
    run(&mut s, "job.send", json!({}));
    let e = newest(&s);
    assert_eq!(e.steps.len(), 2);
    rate_all(&mut s, &e.id, true, "").unwrap();
    let log = s.cut_log();
    let lines: Vec<_> = log
        .records()
        .iter()
        .map(|r| (r.local.step, r.record.cut[0].force, r.record.cut[0].result))
        .collect();
    assert_eq!(
        lines,
        [
            (Some(0), 12, CutResult::Worked),
            (Some(1), 15, CutResult::Worked)
        ]
    );
    assert_eq!(
        results(&s, &e.id),
        [(0, CutResult::Worked), (1, CutResult::Worked)]
    );
    // Rated again: still one line per step.
    rate_all(&mut s, &e.id, true, "again").unwrap();
    assert_eq!(s.cut_log().records().len(), 2);
}

#[test]
fn something_else_writes_other_and_never_ends_a_setting() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let first = newest(&s).id;
    rate_all(&mut s, &first, true, "").unwrap();
    run(&mut s, "job.send", json!({}));
    let second = newest(&s).id;
    rate_all(&mut s, &second, false, "the mat slipped").unwrap();
    let log = s.cut_log();
    let down = log
        .records()
        .iter()
        .find(|r| r.local.entry.as_deref() == Some(second.as_str()))
        .unwrap();
    assert_eq!(down.record.cut[0].result, CutResult::Other);
    assert_eq!(down.record.cut[0].force, 12);
    let r = log.get(&second).unwrap().rating.as_ref().unwrap();
    assert_eq!(r.steps, [(0, CutResult::Other)]);
    assert_eq!(r.note, "the mat slipped");
    // "Other" never ends the setting the first cut made.
    let doc = &s.doc().document;
    let m = s.resolve_step(doc, doc.job.primary()).unwrap();
    assert_eq!((m.source, m.force), (ValueSource::Setting, 12));
}

#[test]
fn pen_steps_and_ladder_runs_get_no_line() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    // Step 1 draws with the pen, step 2 cuts.
    second_step(&mut s);
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    run(&mut s, "job.send", json!({}));
    let e = newest(&s);
    assert_eq!(e.steps[0].tool, flatcraft_core::document::Tool::Pen);
    rate_all(&mut s, &e.id, true, "").unwrap();
    let steps: Vec<_> = s.cut_log().records().iter().map(|r| r.local.step).collect();
    assert_eq!(steps, [Some(1)], "only the blade step");
    // The pen step cannot be rated with the two questions.
    assert_eq!(
        s.record_rating(&e.id, &[answer(0, true)], "", false),
        Err(PEN_NOT_RATED.to_string())
    );
    // A force ladder's runs are rated in its grid, never with the two
    // questions.
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["force_ladder"] }),
    );
    run(&mut s, "job.send", json!({ "name": "ladder" }));
    let ladder = newest(&s);
    let run_at = ladder
        .steps
        .iter()
        .position(|st| st.ladder.is_some())
        .unwrap();
    assert!(ladder.of_a_ladder(run_at));
    assert!(ladder.rateable().is_ok(), "a ladder can be rated");
    let before = log_text(&dir);
    assert!(
        s.record_rating(&ladder.id, &[answer(run_at as u32, true)], "", false)
            .is_err()
    );
    assert_eq!(log_text(&dir), before);
}

#[test]
fn pen_only_entries_are_never_offered_for_rating() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let older = newest(&s).id;
    // A pen-only job of the same material.
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    run(&mut s, "job.send", json!({}));
    let pen = newest(&s);
    assert_eq!(pen.rateable(), Err(PEN_NOT_RATED));
    let log = s.cut_log();
    assert_eq!(
        log.to_rate("adhesive-vinyl-permanent").unwrap().id,
        older,
        "the pen job is skipped"
    );
    let before = log_text(&dir);
    assert_eq!(
        rate_all(&mut s, &pen.id, true, ""),
        Err(PEN_NOT_RATED.to_string())
    );
    assert_eq!(log_text(&dir), before);
    // A force ladder is offered: its grid rates it.
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["force_ladder"] }),
    );
    run(&mut s, "job.send", json!({ "name": "ladder" }));
    let ladder = newest(&s);
    assert_eq!(ladder.rateable(), Ok(()));
    let log = s.cut_log();
    assert_eq!(
        log.to_rate(&ladder.material_id).map(|e| e.id.as_str()),
        Some(ladder.id.as_str())
    );
}

#[test]
fn old_verdict_lines_are_skipped_with_one_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let id = newest(&s).id;
    let mut text = log_text(&dir);
    for i in 0..12 {
        text.push_str(&format!(
            "{{\"kind\":\"outcome\",\"entry\":\"{id}\",\"verdict\":\"good\",\"note\":\"n{i}\",\"date\":\"2026-11-30T10:00:00Z\"}}\n"
        ));
    }
    std::fs::write(dir.path().join(cutlog::FILE), text).unwrap();
    let log = cutlog::read(dir.path());
    assert_eq!(log.diagnostics, ["12 old ratings were skipped"]);
    assert_eq!(log.plain_diagnostics, ["12 old ratings were skipped"]);
    assert_eq!(log.entries.len(), 1);
    assert_eq!(log.entries[0].rating, None, "not migrated");
    assert!(log.records().is_empty());
}

#[test]
fn one_old_verdict_line_is_one_rating() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let id = newest(&s).id;
    let mut text = log_text(&dir);
    text.push_str(&format!(
        "{{\"kind\":\"outcome\",\"entry\":\"{id}\",\"verdict\":\"good\",\"note\":\"\",\"date\":\"2026-11-30T10:00:00Z\"}}\n"
    ));
    std::fs::write(dir.path().join(cutlog::FILE), text).unwrap();
    let log = cutlog::read(dir.path());
    assert_eq!(log.diagnostics, ["1 old rating was skipped"]);
    assert_eq!(log.plain_diagnostics, ["1 old rating was skipped"]);
}

#[test]
fn last_good_is_the_newest_entry_with_a_worked_primary_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    let mut ids = Vec::new();
    for _ in 0..3 {
        run(&mut s, "job.send", json!({}));
        ids.push(newest(&s).id);
    }
    const M: &str = "adhesive-vinyl-permanent";
    assert!(s.cut_log().last_good(M).is_none());
    rate_all(&mut s, &ids[0], true, "").unwrap();
    rate_all(&mut s, &ids[1], false, "").unwrap();
    // The newest worked one; a cut rated other and an unrated cut are not.
    assert_eq!(s.cut_log().last_good(M).unwrap().id, ids[0]);
    rate_all(&mut s, &ids[1], true, "").unwrap();
    assert_eq!(s.cut_log().last_good(M).unwrap().id, ids[1]);
    // A job whose primary step is a pen is never the last good cut.
    second_step(&mut s);
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    run(&mut s, "job.send", json!({}));
    let pen_first = newest(&s).id;
    rate_all(&mut s, &pen_first, true, "").unwrap();
    assert_eq!(s.cut_log().last_good(M).unwrap().id, ids[1]);
}

/// Remove only hides a job: the knife cut its metres, so the machine's
/// metres since its new blade stay the same.
#[test]
fn a_removed_job_keeps_its_blade_metres() {
    use flatcraft_engine::machines::blade_cut_m;
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    let m = s.cut_log().entries[0].machine_id.clone().unwrap();
    s.mark_new_blade(&m, None).unwrap();
    run(&mut s, "job.send", json!({}));
    run(&mut s, "job.send", json!({}));
    let first = s.cut_log().entries[1].id.clone();
    let blade_m = |s: &Session| blade_cut_m(&s.cut_log(), s.machines.get(&m).unwrap(), None);
    let before = blade_m(&s).unwrap();
    assert!(before > 0.0);
    s.remove_cut_entries(std::slice::from_ref(&first)).unwrap();
    assert!(s.cut_log().get(&first).is_none());
    assert_eq!(blade_m(&s), Some(before));
}

#[test]
fn removing_or_restoring_no_entries_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    // A last line without its line end: a write would add one.
    let file = dir.path().join(cutlog::FILE);
    let text = log_text(&dir);
    std::fs::write(&file, text.trim_end()).unwrap();
    let before = std::fs::read_to_string(&file).unwrap();
    s.remove_cut_entries(&[]).unwrap();
    s.restore_cut_entries(&[]).unwrap();
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
}

// Recipe and note lines (0.3.0).

/// A line of the kind `kind` with the fields of `rest`.
fn kind_line(kind: &str, rest: Value) -> String {
    let mut v = rest;
    v["kind"] = json!(kind);
    v.to_string()
}

fn recipe(id: &str, name: &str) -> String {
    kind_line("recipe", json!({ "id": id, "name": name }))
}

fn recipe_removed(id: &str) -> String {
    kind_line("recipe_removed", json!({ "id": id }))
}

fn note(id: &str, note: &str, by: &str, text: &str) -> String {
    kind_line(
        "note",
        json!({ "id": id, "note": note, "at": "2026-12-18T10:00:00Z", "by": by, "text": text }),
    )
}

fn note_removed(id: &str, note: &str) -> String {
    kind_line("note_removed", json!({ "id": id, "note": note }))
}

fn write_text_lines(dir: &tempfile::TempDir, lines: &[String]) {
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(dir.path().join(cutlog::FILE), text).unwrap();
}

const ID_0_1_0: &str = "c-0001";
const ID_0_2_0: &str = "c-0002";

#[test]
fn the_0_1_0_and_0_2_0_shapes_load_next_to_every_new_line_kind() {
    let dir = tempfile::tempdir().unwrap();
    write_text_lines(
        &dir,
        &[
            LINE_0_1_0.to_string(),
            LINE_0_2_0.to_string(),
            recipe(ID_0_1_0, "Fox"),
            recipe_removed(ID_0_1_0),
            recipe(ID_0_1_0, "Fox again"),
            note(ID_0_2_0, "n1", "you", "Slow down on the curves"),
            note(ID_0_2_0, "n2", "agent", "Try force 14"),
            note_removed(ID_0_2_0, "n2"),
        ],
    );
    let log = cutlog::read(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(log.entries.len(), 2);
    assert_eq!(
        log.get(ID_0_1_0).unwrap().recipe.as_deref(),
        Some("Fox again")
    );
    assert!(log.get(ID_0_1_0).unwrap().notes.is_empty());
    assert_eq!(log.get(ID_0_2_0).unwrap().recipe, None);
    let notes = &log.get(ID_0_2_0).unwrap().notes;
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].note, "n1");
    assert_eq!(notes[0].by, cutlog::NoteBy::You);
    assert_eq!(notes[0].text, "Slow down on the curves");
    assert_eq!(notes[0].at, "2026-12-18T10:00:00Z");
    assert!(log.loose_notes.is_empty());
    // The written cut fields are as before.
    assert_eq!(log.entries[0].end, Some(JobEnd::Done));
    assert_eq!(log.entries[1].end, Some(JobEnd::Stopped));
}

#[test]
fn the_later_recipe_line_wins() {
    let dir = tempfile::tempdir().unwrap();
    write_text_lines(
        &dir,
        &[
            LINE_0_1_0.to_string(),
            recipe(ID_0_1_0, "A"),
            recipe_removed(ID_0_1_0),
            recipe(ID_0_1_0, "B"),
        ],
    );
    let log = cutlog::read(dir.path());
    assert_eq!(log.get(ID_0_1_0).unwrap().recipe.as_deref(), Some("B"));

    let dir = tempfile::tempdir().unwrap();
    write_text_lines(
        &dir,
        &[
            LINE_0_1_0.to_string(),
            recipe(ID_0_1_0, "A"),
            recipe_removed(ID_0_1_0),
        ],
    );
    let log = cutlog::read(dir.path());
    assert_eq!(log.get(ID_0_1_0).unwrap().recipe, None);
    // A recipe of an entry this read does not list is ignored.
    let dir = tempfile::tempdir().unwrap();
    write_text_lines(
        &dir,
        &[LINE_0_1_0.to_string(), recipe("elsewhere", "Ghost")],
    );
    let log = cutlog::read(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(log.entries.len(), 1);
    assert_eq!(log.entries[0].recipe, None);
}

#[test]
fn a_removed_note_is_left_out_and_the_others_stay_in_order() {
    let dir = tempfile::tempdir().unwrap();
    write_text_lines(
        &dir,
        &[
            LINE_0_1_0.to_string(),
            note(ID_0_1_0, "n1", "you", "one"),
            // A removal hides its note wherever it stands.
            note_removed(ID_0_1_0, "n3"),
            note(ID_0_1_0, "n2", "agent", "two"),
            note(ID_0_1_0, "n3", "you", "three"),
            note(ID_0_1_0, "n4", "you", "four"),
        ],
    );
    let log = cutlog::read(dir.path());
    let texts: Vec<&str> = log
        .get(ID_0_1_0)
        .unwrap()
        .notes
        .iter()
        .map(|n| n.text.as_str())
        .collect();
    assert_eq!(texts, ["one", "two", "four"]);
    assert_eq!(
        log.get(ID_0_1_0).unwrap().notes[1].by,
        cutlog::NoteBy::Agent
    );
}

#[test]
fn a_removed_entry_hides_its_recipe_and_notes_until_restored() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = ready(&dir);
    run(&mut s, "job.send", json!({}));
    run(&mut s, "job.send", json!({}));
    let id = s.cut_log().entries[0].id.clone();
    let mut text = log_text(&dir);
    for l in [recipe(&id, "Square"), note(&id, "n1", "you", "Nice")] {
        text.push_str(&l);
        text.push('\n');
    }
    std::fs::write(dir.path().join(cutlog::FILE), text).unwrap();
    assert_eq!(
        s.cut_log().get(&id).unwrap().recipe.as_deref(),
        Some("Square")
    );
    s.remove_cut_entries(std::slice::from_ref(&id)).unwrap();
    let log = s.cut_log();
    assert!(log.get(&id).is_none());
    assert!(
        log.entries
            .iter()
            .all(|e| e.recipe.is_none() && e.notes.is_empty())
    );
    assert!(log.loose_notes.is_empty(), "{:?}", log.loose_notes);
    // Its copy in the removed list keeps them, for Undo and Put back.
    assert_eq!(log.removed_entries[0].recipe.as_deref(), Some("Square"));
    assert_eq!(log.removed_entries[0].notes.len(), 1);
    s.restore_cut_entries(std::slice::from_ref(&id)).unwrap();
    let log = s.cut_log();
    let e = log.get(&id).unwrap();
    assert_eq!(e.recipe.as_deref(), Some("Square"));
    assert_eq!(e.notes.len(), 1);
    assert_eq!(e.notes[0].text, "Nice");
}

#[test]
fn unknown_kinds_are_skipped_with_one_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let sticker = r#"{"kind":"sticker","id":"x"}"#.to_string();
    write_text_lines(
        &dir,
        &[
            LINE_0_1_0.to_string(),
            sticker.clone(),
            sticker.clone(),
            sticker,
            LINE_0_2_0.to_string(),
        ],
    );
    let log = cutlog::read(dir.path());
    assert_eq!(log.entries.len(), 2);
    assert_eq!(
        log.plain_diagnostics,
        vec!["cut-log.jsonl: 3 lines from a newer FlatCraft were skipped".to_string()]
    );
    assert_eq!(log.diagnostics, log.plain_diagnostics);
    // A known kind with a broken shape is still a damaged line.
    let dir = tempfile::tempdir().unwrap();
    write_text_lines(
        &dir,
        &[
            LINE_0_1_0.to_string(),
            r#"{"kind":"sticker"}"#.to_string(),
            r#"{"kind":"recipe","id":"c-0001"}"#.to_string(),
        ],
    );
    let log = cutlog::read(dir.path());
    assert_eq!(
        log.plain_diagnostics,
        vec![
            "cut-log.jsonl line 3 was skipped (damaged)".to_string(),
            "cut-log.jsonl: 1 line from a newer FlatCraft was skipped".to_string(),
        ]
    );
}

#[test]
fn newer_lines_says_one_or_many() {
    assert_eq!(
        cutlog::newer_lines("cut-log.jsonl", 1),
        "cut-log.jsonl: 1 line from a newer FlatCraft was skipped"
    );
    assert_eq!(
        cutlog::newer_lines("journal/archive-2025.jsonl", 2),
        "journal/archive-2025.jsonl: 2 lines from a newer FlatCraft were skipped"
    );
}

/// A felt cut `id` on the plotter `plotter` with the cut intent `intent`,
/// sent at `date`, and a worked result of its step 0.
fn worked_felt(id: &str, plotter: &str, intent: Option<&str>, date: &str) -> [String; 2] {
    let mut cut: Value = serde_json::from_str(LINE_0_1_0).unwrap();
    cut["id"] = json!(id);
    cut["date"] = json!(date);
    cut["material_id"] = json!("felt");
    cut["plotter_id"] = json!(plotter);
    match intent {
        Some(i) => cut["cut_intent"] = json!(i),
        None => {
            cut.as_object_mut().unwrap().remove("cut_intent");
        }
    }
    let mut result = result_line(&format!("r-{id}"), Some(id), Some(0), 12);
    result["local"]["material"] = json!("felt");
    [cut.to_string(), result.to_string()]
}

/// The machine [`LINE_0_1_0`] names, a Cameo 2 on the preset `preset`, with
/// one more machine in the list.
fn on(preset: &str) -> cutlog::Here {
    let id = |id: &str| flatcraft_engine::machines::MachineId(id.into());
    cutlog::Here {
        machine: Some(id("m-0123456789abcdef")),
        others: [id("m-there")].into(),
        twin: false,
        presets: [preset.to_string()].into(),
        model: "silhouette-cameo-2".into(),
        language: cutlog::CutLanguage::Gpgl,
        file: false,
        speed: [1, 10],
        force: [1, 33],
        passes: [1, 20],
    }
}

/// Two machines of one preset: the newest good cut of the other one is not
/// one of this. An entry too old to name its machine counts, and so does one
/// of an HPGL cutter, whose results have no material machine.
#[test]
fn last_good_here_is_of_this_machine() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = Vec::new();
    for (id, machine, day) in [
        ("old", None, 1),
        ("mine", Some("m-0123456789abcdef"), 2),
        ("theirs", Some("m-there"), 3),
    ] {
        let date = format!("2026-12-0{day}T10:00:00Z");
        let [cut, result] = worked_felt(id, "cameo-2", None, &date);
        let mut cut: Value = serde_json::from_str(&cut).unwrap();
        cut.as_object_mut().unwrap().remove("machine_id");
        if let Some(m) = machine {
            cut["machine_id"] = json!(m);
        }
        lines.extend([cut.to_string(), result]);
    }
    let of = |lines: &[String]| {
        write_text_lines(&dir, lines);
        let log = cutlog::read(dir.path());
        assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
        log.last_good_here("felt", &on("cameo-2"), None)
            .map(|e| e.id.clone())
    };
    assert_eq!(of(&lines).as_deref(), Some("mine"));
    assert_eq!(of(&lines[..2]).as_deref(), Some("old"));
    assert_eq!(of(&lines[4..]), None);

    let mut result: Value = serde_json::from_str(&lines[3]).unwrap();
    result["record"]["machine"] = json!("");
    let mut cut: Value = serde_json::from_str(&lines[2]).unwrap();
    let export = [cut.to_string(), result.to_string()];
    assert_eq!(of(&export), None, "an export's values were the other app's");
    cut["language"] = json!("hpgl");
    let hpgl = [cut.to_string(), result.to_string()];
    assert_eq!(of(&hpgl), None, "another language");
    let log = cutlog::read(dir.path());
    let cutter = cutlog::Here {
        model: String::new(),
        language: cutlog::CutLanguage::Hpgl,
        // It gets no force, so its range counts for nothing.
        force: [30, 33],
        ..on("cameo-2")
    };
    let found = log.last_good_here("felt", &cutter, None);
    assert_eq!(found.unwrap().id, "mine");
}

/// The preset of the machine may be another one by now, also one that is
/// gone: a cut of this machine counts by its model. A cut of a machine that
/// is not in the list any more counts by its model, too.
#[test]
fn last_good_here_outlives_a_preset_and_a_machine() {
    let dir = tempfile::tempdir().unwrap();
    let cut_on = |machine: &str, preset: &str, model: &str| {
        let [cut, result] = worked_felt("a", preset, None, "2026-12-01T10:00:00Z");
        let mut cut: Value = serde_json::from_str(&cut).unwrap();
        cut["machine_id"] = json!(machine);
        cut["target"] = json!({ "kind": "usb" });
        let mut result: Value = serde_json::from_str(&result).unwrap();
        result["record"]["machine"] = json!(model);
        write_text_lines(&dir, &[cut.to_string(), result.to_string()]);
        let log = cutlog::read(dir.path());
        assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
        log
    };
    let (me, cameo) = ("m-0123456789abcdef", "silhouette-cameo-2");
    let found = |log: &cutlog::CutLog, here| log.last_good_here("felt", &here, None).is_some();
    assert!(found(&cut_on(me, "an-old-preset", cameo), on("mine")));
    assert!(!found(&cut_on(me, "an-old-preset", "cameo-4"), on("mine")));
    assert!(found(&cut_on("m-gone", "an-old-preset", cameo), on("mine")));
    assert!(!found(
        &cut_on("m-gone", "an-old-preset", "cameo-4"),
        on("mine")
    ));
    let file = cutlog::Here {
        file: true,
        ..on("mine")
    };
    assert!(
        !found(&cut_on("m-gone", "an-old-preset", cameo), file),
        "no file machine"
    );
    assert!(!found(&cut_on("m-there", "mine", cameo), on("mine")));
}

/// A cut of this machine comes before a newer one of a machine that is gone,
/// or of none, also when the preset does not take it now. An entry without a
/// machine may be of a second machine of this model: then it counts for none.
#[test]
fn last_good_here_takes_its_own_cut_first() {
    let dir = tempfile::tempdir().unwrap();
    let me = "m-0123456789abcdef";
    let id = |cuts: &[(&str, Option<&str>, u8, &str)], here: cutlog::Here| {
        let mut lines = Vec::new();
        for (n, (id, machine, force, intent)) in cuts.iter().enumerate() {
            let date = format!("2026-12-0{}T10:00:00Z", n + 1);
            let [cut, result] = worked_felt(id, "cameo-2", Some(intent), &date);
            let mut cut: Value = serde_json::from_str(&cut).unwrap();
            cut.as_object_mut().unwrap().remove("machine_id");
            if let Some(m) = machine {
                cut["machine_id"] = json!(m);
            }
            cut["force"] = json!(force);
            lines.extend([cut.to_string(), result]);
        }
        write_text_lines(&dir, &lines);
        let log = cutlog::read(dir.path());
        assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
        let kiss = Some(CutIntent::Kiss);
        log.last_good_here("felt", &here, kiss)
            .map(|e| e.id.clone())
    };
    let here = || on("cameo-2");
    let own = ("own", Some(me), 30, "kiss");
    let older = ("older", Some(me), 12, "kiss");
    let gone = ("gone", Some("m-gone"), 14, "kiss");
    let later = ("later", Some("m-gone-too"), 15, "kiss");
    let unnamed = ("unnamed", None, 16, "kiss");
    let there = ("there", Some("m-there"), 17, "kiss");
    let all = [older, own, gone, later, unnamed, there];
    assert_eq!(id(&all, here()).as_deref(), Some("own"));
    // Without one of its own: the newest that belongs to nobody.
    assert_eq!(id(&all[2..], here()).as_deref(), Some("unnamed"));
    assert_eq!(id(&[gone, later, there], here()).as_deref(), Some("later"));
    assert_eq!(id(&[there], here()), None);
    // Its preset takes less force now: an older one of its own, never a cut
    // of a machine that is gone.
    let gentle = || cutlog::Here {
        force: [1, 20],
        ..here()
    };
    assert_eq!(id(&all, gentle()).as_deref(), Some("older"));
    assert_eq!(id(&[own, gone, unnamed], gentle()), None);
    // Its own through cut says nothing about a kiss cut.
    let through = ("through", Some(me), 28, "through");
    assert_eq!(id(&[through, gone], here()).as_deref(), Some("gone"));
    // A second machine of this model is there.
    let twin = || cutlog::Here {
        twin: true,
        ..here()
    };
    assert_eq!(id(&all, twin()).as_deref(), Some("own"));
    assert_eq!(id(&[unnamed, there], twin()), None);
    assert_eq!(id(&[gone, unnamed], twin()).as_deref(), Some("gone"));
}

/// A value the preset does not take now is not offered: an older good cut
/// that fits is.
#[test]
fn last_good_here_fits_the_preset() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = Vec::new();
    for (id, force, day) in [("old", 12, 1), ("new", 30, 2)] {
        let date = format!("2026-12-0{day}T10:00:00Z");
        let [cut, result] = worked_felt(id, "cameo-2", None, &date);
        let mut cut: Value = serde_json::from_str(&cut).unwrap();
        cut["force"] = json!(force);
        lines.extend([cut.to_string(), result]);
    }
    write_text_lines(&dir, &lines);
    let log = cutlog::read(dir.path());
    let id = |here| {
        log.last_good_here("felt", &here, None)
            .map(|e| e.id.clone())
    };
    assert_eq!(id(on("cameo-2")).as_deref(), Some("new"));
    let gentle = cutlog::Here {
        force: [1, 20],
        ..on("cameo-2")
    };
    assert_eq!(id(gentle).as_deref(), Some("old"));
    let no_passes = cutlog::Here {
        passes: [2, 20],
        ..on("cameo-2")
    };
    assert_eq!(id(no_passes), None);
}

#[test]
fn last_good_here_needs_the_same_plotter() {
    let dir = tempfile::tempdir().unwrap();
    write_text_lines(
        &dir,
        &worked_felt("a", "cameo-2", Some("kiss"), "2026-12-01T10:00:00Z"),
    );
    let log = cutlog::read(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(log.last_good("felt").unwrap().id, "a");
    assert_eq!(
        log.last_good_here("felt", &on("cameo-2"), None).unwrap().id,
        "a"
    );
    assert!(
        log.last_good_here(
            "felt",
            &cutlog::Here {
                model: "cameo-4".into(),
                ..on("cameo-4")
            },
            None
        )
        .is_none()
    );
    assert!(log.last_good_here("vinyl", &on("cameo-2"), None).is_none());
}

#[test]
fn last_good_here_matches_the_cut_intent() {
    let dir = tempfile::tempdir().unwrap();
    let mut lines = Vec::new();
    lines.extend(worked_felt(
        "kiss",
        "cameo-2",
        Some("kiss"),
        "2026-12-01T10:00:00Z",
    ));
    lines.extend(worked_felt(
        "through",
        "cameo-2",
        Some("through"),
        "2026-12-02T10:00:00Z",
    ));
    write_text_lines(&dir, &lines);
    let log = cutlog::read(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    let of = |intent| {
        log.last_good_here("felt", &on("cameo-2"), intent)
            .map(|e| e.id.clone())
    };
    assert_eq!(of(Some(CutIntent::Kiss)).as_deref(), Some("kiss"));
    assert_eq!(of(Some(CutIntent::Through)).as_deref(), Some("through"));
    assert_eq!(of(None).as_deref(), Some("through"));

    // An entry without a cut intent matches any intent.
    let dir = tempfile::tempdir().unwrap();
    let mut lines = Vec::new();
    lines.extend(worked_felt(
        "kiss",
        "cameo-2",
        Some("kiss"),
        "2026-12-01T10:00:00Z",
    ));
    lines.extend(worked_felt(
        "plain",
        "cameo-2",
        None,
        "2026-12-02T10:00:00Z",
    ));
    write_text_lines(&dir, &lines);
    let log = cutlog::read(dir.path());
    let of = |intent| {
        log.last_good_here("felt", &on("cameo-2"), intent)
            .map(|e| e.id.clone())
    };
    assert_eq!(of(Some(CutIntent::Through)).as_deref(), Some("plain"));
    assert_eq!(of(Some(CutIntent::Kiss)).as_deref(), Some("plain"));
}
