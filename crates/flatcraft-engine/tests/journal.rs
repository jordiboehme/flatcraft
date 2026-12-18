//! The whole journal: the cut log and the yearly archives that compaction
//! fills (`cutlog::read_all`), and rating an archived cut from the entry
//! the caller already loaded.

mod common;

use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_engine::cutlog::{self, CutEntry, CutLog, read_all};
use flatcraft_engine::materials::{Backing, StepAnswer, Through};
use flatcraft_engine::session::Session;
use flatcraft_materials::record::CutResult;
use serde_json::json;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="50" height="50"/></svg>"#;

/// A done File Output cut as 0.1.0 wrote it, the base of [`entry`].
const BASE: &str = r#"{"kind":"cut","id":"c-0001","date":"2026-12-10T10:00:00Z","document":"Fox","plotter_id":"file-output-gpgl-cameo2","plotter":"File Output (GPGL, Cameo 2)","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":1200,"toolpaths":3,"cut_mm":400.0,"travel_mm":120.0},"target":{"kind":"file","files":["/tmp/out/Fox.gpgl"]},"machine_id":"m-0123456789abcdef","machine":"File Output","end":{"state":"done"},"steps":[{"name":"Cut","tool":"blade","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","speed":5,"force":12,"passes":1,"state":"done","blade":"silhouette-ratchet","blade_depth":2,"cut_intent":"kiss","step_id":1,"material_type":"vinyl"}],"blade":"silhouette-ratchet","blade_depth":2,"cut_intent":"kiss","blade_cut_m":1.5}"#;

fn entry(id: &str, date: &str, material: &str) -> CutEntry {
    let mut e: CutEntry = serde_json::from_str(BASE).unwrap();
    e.id = id.into();
    e.date = date.into();
    e.material_id = material.into();
    e
}

/// The log line of `e`.
fn line_of(e: &CutEntry) -> String {
    let mut v = serde_json::to_value(e).unwrap();
    v["kind"] = "cut".into();
    serde_json::to_string(&v).unwrap()
}

fn cut_line(id: &str, date: &str, material: &str) -> String {
    line_of(&entry(id, date, material))
}

fn removed_line(id: &str) -> String {
    json!({ "kind": "entry_removed", "id": id }).to_string()
}

fn restored_line(id: &str) -> String {
    json!({ "kind": "entry_restored", "id": id }).to_string()
}

/// A worked result of the step `step` of the entry `entry`.
fn result_line(id: &str, entry: &str, step: u32) -> String {
    json!({
        "kind": "result",
        "record": {
            "schema": flatcraft_materials::SCHEMA, "app": "0.3.0", "type": "t",
            "machine": "m", "blade": "b", "cut_intent": "kiss", "date": "2026-12",
            "origin": "send",
            "cut": [{ "speed": 5, "force": 12, "passes": 1, "result": "worked" }],
        },
        "local": {
            "id": id, "machine_id": "m", "material": "adhesive-vinyl-permanent",
            "at": "2026-12-01T10:00:00Z", "entry": entry, "step": step,
        },
    })
    .to_string()
}

fn text(lines: &[String]) -> String {
    let mut t = String::new();
    for l in lines {
        t.push_str(l);
        t.push('\n');
    }
    t
}

fn write_log(dir: &std::path::Path, lines: &[String]) {
    std::fs::write(cutlog::path(dir), text(lines)).unwrap();
}

fn write_archive(dir: &std::path::Path, year: i32, lines: &[String]) {
    std::fs::create_dir_all(dir.join(cutlog::ARCHIVE_DIR)).unwrap();
    std::fs::write(cutlog::archive_path(dir, year), text(lines)).unwrap();
}

fn ids(log: &CutLog) -> Vec<&str> {
    log.entries.iter().map(|e| e.id.as_str()).collect()
}

const D2025: &str = "2025-06-01T10:00:00Z";
const D2026: &str = "2026-06-01T10:00:00Z";
const VINYL: &str = "adhesive-vinyl-permanent";
const PAPER: &str = "copy-paper";

#[test]
fn read_all_joins_the_archives_and_the_log_oldest_first() {
    let dir = tempfile::tempdir().unwrap();
    write_archive(dir.path(), 2026, &[cut_line("b", D2026, VINYL)]);
    write_archive(dir.path(), 2025, &[cut_line("a", D2025, VINYL)]);
    write_log(dir.path(), &[cut_line("c", D2026, VINYL)]);
    let log = read_all(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(ids(&log), ["a", "b", "c"]);
    // The log alone, as before.
    assert_eq!(ids(&cutlog::read(dir.path())), ["c"]);
}

#[test]
fn an_entry_in_both_an_archive_and_the_log_shows_once() {
    let dir = tempfile::tempdir().unwrap();
    let mut old = entry("a", D2026, VINYL);
    old.document = "Old".into();
    let mut new = old.clone();
    new.document = "New".into();
    write_archive(dir.path(), 2026, &[line_of(&old)]);
    write_log(dir.path(), &[line_of(&new)]);
    let log = read_all(dir.path());
    assert_eq!(ids(&log), ["a"]);
    assert_eq!(log.entries[0].document, "New");

    // A retried compaction wrote the same lines twice.
    let dir = tempfile::tempdir().unwrap();
    write_archive(
        dir.path(),
        2026,
        &[
            cut_line("a", D2026, VINYL),
            cut_line("b", D2026, VINYL),
            cut_line("a", D2026, VINYL),
        ],
    );
    let log = read_all(dir.path());
    assert_eq!(ids(&log), ["b", "a"]);
}

#[test]
fn a_restore_in_the_log_beats_a_removal_in_an_archive() {
    let dir = tempfile::tempdir().unwrap();
    write_archive(
        dir.path(),
        2026,
        &[cut_line("a", D2026, VINYL), removed_line("a")],
    );
    write_log(dir.path(), &[restored_line("a")]);
    let log = read_all(dir.path());
    assert_eq!(ids(&log), ["a"]);
    assert!(log.removed.is_empty() && log.removed_entries.is_empty());

    let dir = tempfile::tempdir().unwrap();
    write_archive(
        dir.path(),
        2026,
        &[cut_line("a", D2026, VINYL), restored_line("a")],
    );
    write_log(dir.path(), &[removed_line("a")]);
    let log = read_all(dir.path());
    assert!(log.entries.is_empty());
    assert!(log.removed.contains("a"));
    assert_eq!(log.removed_entries.len(), 1);
}

#[test]
fn an_archived_entry_gets_its_rating_from_the_log() {
    let dir = tempfile::tempdir().unwrap();
    write_archive(dir.path(), 2025, &[cut_line("a", D2025, VINYL)]);
    write_log(dir.path(), &[result_line("r", "a", 0)]);
    let log = read_all(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(
        log.entries[0].rating.as_ref().map(|r| r.steps.clone()),
        Some(vec![(0, CutResult::Worked)])
    );
}

/// About 17 MB of cuts, each with a 100 KB document name, `<prefix>0`
/// first.
fn big(prefix: &str) -> Vec<String> {
    (0..170)
        .map(|i| {
            let mut e = entry(&format!("{prefix}{i}"), D2025, VINYL);
            e.document = "x".repeat(100_000);
            line_of(&e)
        })
        .collect()
}

#[test]
fn archives_have_no_read_cap() {
    let dir = tempfile::tempdir().unwrap();
    write_archive(dir.path(), 2025, &big("a"));
    assert!(
        std::fs::metadata(cutlog::archive_path(dir.path(), 2025))
            .unwrap()
            .len()
            > 16 << 20
    );
    let log = read_all(dir.path());
    assert_eq!(log.entries.first().map(|e| e.id.as_str()), Some("a0"));
    assert_eq!(log.entries.len(), 170);
}

#[test]
fn read_all_reads_a_log_above_the_read_cap() {
    let dir = tempfile::tempdir().unwrap();
    write_log(dir.path(), &big("l"));
    assert!(std::fs::metadata(cutlog::path(dir.path())).unwrap().len() > 16 << 20);
    assert_eq!(
        read_all(dir.path()).entries.first().map(|e| e.id.as_str()),
        Some("l0")
    );
    assert!(cutlog::read(dir.path()).get("l0").is_none());
}

#[test]
fn a_damaged_archive_line_names_its_file() {
    let dir = tempfile::tempdir().unwrap();
    write_archive(
        dir.path(),
        2025,
        &[
            cut_line("a", D2025, VINYL),
            "this is not json".into(),
            cut_line("b", D2025, VINYL),
        ],
    );
    write_log(dir.path(), &[cut_line("c", D2026, VINYL)]);
    let log = read_all(dir.path());
    assert_eq!(ids(&log), ["a", "b", "c"]);
    assert_eq!(
        log.plain_diagnostics.len(),
        1,
        "{:?}",
        log.plain_diagnostics
    );
    assert!(
        log.plain_diagnostics
            .iter()
            .any(|d| d == "journal/archive-2025.jsonl line 2 was skipped (damaged)"),
        "{:?}",
        log.plain_diagnostics
    );
    assert_eq!(log.diagnostics.len(), 1);
    assert!(
        log.diagnostics[0].starts_with("journal/archive-2025.jsonl line 2 was skipped:"),
        "{:?}",
        log.diagnostics
    );
}

fn answer(step: u32) -> StepAnswer {
    StepAnswer {
        step,
        through: Through::Yes,
        backing: Some(Backing::No),
        something_else: false,
        blade_depth: None,
    }
}

/// Moves the log's cut line of `id` into the archive of its year.
fn archive_by_hand(dir: &std::path::Path, id: &str) {
    let log = std::fs::read_to_string(cutlog::path(dir)).unwrap();
    let (moved, kept): (Vec<&str>, Vec<&str>) = log
        .lines()
        .partition(|l| l.contains(&format!("\"id\":\"{id}\"")) && l.contains("\"kind\":\"cut\""));
    assert_eq!(moved.len(), 1);
    let e: CutEntry = serde_json::from_str(moved[0]).unwrap();
    let year: i32 = e.date[..4].parse().unwrap();
    std::fs::create_dir_all(dir.join(cutlog::ARCHIVE_DIR)).unwrap();
    let mut archive = std::fs::read_to_string(cutlog::archive_path(dir, year)).unwrap_or_default();
    archive.push_str(moved[0]);
    archive.push('\n');
    std::fs::write(cutlog::archive_path(dir, year), archive).unwrap();
    let kept: Vec<String> = kept.into_iter().map(str::to_string).collect();
    std::fs::write(cutlog::path(dir), text(&kept)).unwrap();
}

fn ready(d: &Dirs) -> Session {
    let mut s = session(d);
    import_svg(&mut s, "square", SQUARE);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    run(&mut s, "job.set_material", json!({ "id": VINYL }));
    s
}

#[test]
fn an_archived_cut_can_be_rated_from_the_loaded_entry() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = ready(&d);
    run(&mut s, "job.send", json!({}));
    let id = s.cut_log().entries.last().unwrap().id.clone();
    archive_by_hand(dir, &id);
    assert!(s.cut_log().get(&id).is_none());
    assert_eq!(
        s.record_rating(&id, &[answer(0)], "", false)
            .err()
            .as_deref(),
        Some(format!("The cut log has no cut {id}.").as_str())
    );
    let e = read_all(dir).get(&id).unwrap().clone();
    s.record_rating_loaded(&e, &[answer(0)], "", false).unwrap();
    assert_eq!(
        read_all(dir)
            .get(&id)
            .unwrap()
            .rating
            .as_ref()
            .map(|r| r.steps.clone()),
        Some(vec![(0, CutResult::Worked)])
    );

    // A force ladder, sent and archived, rated from its loaded entry.
    let added = run(
        &mut s,
        "materials.force_ladder",
        json!({ "id": PAPER, "narrow": false }),
    );
    let step = added["step"].as_u64().unwrap() as u32;
    run(&mut s, "job.send", json!({}));
    let ladder = s.cut_log().entries.last().unwrap().clone();
    let first = ladder
        .steps
        .iter()
        .position(|st| st.step_id == Some(step) && st.ladder.is_some())
        .unwrap() as u32;
    let force = ladder.steps[first as usize].force;
    archive_by_hand(dir, &ladder.id);
    assert!(
        s.record_ladder(&ladder.id, first, &[(force, Some(CutResult::Worked))], "")
            .is_err()
    );
    let loaded = read_all(dir).get(&ladder.id).unwrap().clone();
    s.record_ladder_loaded(&loaded, first, &[(force, Some(CutResult::Worked))], "")
        .unwrap();
    let rated = read_all(dir).get(&ladder.id).unwrap().clone();
    assert_eq!(
        rated.rating.map(|r| r.steps),
        Some(vec![(first, CutResult::Worked)])
    );

    // A removed archived entry is refused.
    s.remove_cut_entries(std::slice::from_ref(&id)).unwrap();
    assert_eq!(
        s.record_rating_loaded(&e, &[answer(0)], "", false)
            .err()
            .as_deref(),
        Some("That job was removed from the journal.")
    );
}

#[test]
fn an_unreadable_journal_folder_gives_a_diagnostic() {
    let d = dirs();
    let dir = d.config.path();
    write_log(dir, &[cut_line("c-0001", "2026-12-10T10:00:00Z", VINYL)]);
    // No folder is no problem.
    let log = read_all(dir);
    assert!(log.diagnostics.is_empty() && log.plain_diagnostics.is_empty());
    // A plain file where the folder should be cannot be listed.
    std::fs::write(dir.join(cutlog::ARCHIVE_DIR), "x").unwrap();
    let log = read_all(dir);
    assert_eq!(ids(&log), ["c-0001"]);
    assert_eq!(
        log.plain_diagnostics,
        ["The journal folder could not be read, so older jobs are missing."]
    );
    assert_eq!(log.diagnostics.len(), 1);
}

#[test]
fn a_stale_loaded_copy_rates_the_logs_copy() {
    let d = dirs();
    let mut s = ready(&d);
    run(&mut s, "job.send", json!({}));
    let id = s.cut_log().entries.last().unwrap().id.clone();
    let mut stale = s.cut_log().get(&id).unwrap().clone();
    // The loaded copy is out of date: it says the job did not finish.
    stale.end = Some(cutlog::JobEnd::Stopped);
    s.record_rating_loaded(&stale, &[answer(0)], "", false)
        .unwrap();
    assert_eq!(
        s.cut_log()
            .get(&id)
            .unwrap()
            .rating
            .as_ref()
            .map(|r| r.steps.clone()),
        Some(vec![(0, CutResult::Worked)])
    );
}
