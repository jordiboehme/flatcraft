//! The whole journal: the cut log and the yearly archives that compaction
//! fills (`cutlog::read_all`), and rating an archived cut from the entry
//! the caller already loaded.

use crate::common;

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

fn recipe_line(id: &str, name: &str) -> String {
    json!({ "kind": "recipe", "id": id, "name": name }).to_string()
}

fn recipe_removed_line(id: &str) -> String {
    json!({ "kind": "recipe_removed", "id": id }).to_string()
}

fn note_line(id: &str, note: &str, text: &str) -> String {
    json!({
        "kind": "note", "id": id, "note": note, "at": "2026-12-18T10:00:00Z",
        "by": "you", "text": text,
    })
    .to_string()
}

fn note_removed_line(id: &str, note: &str) -> String {
    json!({ "kind": "note_removed", "id": id, "note": note }).to_string()
}

#[test]
fn a_rename_in_the_log_beats_the_archived_pin() {
    let dir = tempfile::tempdir().unwrap();
    write_archive(
        dir.path(),
        2026,
        &[cut_line("a", D2026, VINYL), recipe_line("a", "Old")],
    );
    write_log(dir.path(), &[recipe_line("a", "New")]);
    let log = read_all(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(log.get("a").unwrap().recipe.as_deref(), Some("New"));

    let dir = tempfile::tempdir().unwrap();
    write_archive(
        dir.path(),
        2026,
        &[cut_line("a", D2026, VINYL), recipe_line("a", "Old")],
    );
    write_log(dir.path(), &[recipe_removed_line("a")]);
    let log = read_all(dir.path());
    assert_eq!(log.get("a").unwrap().recipe, None);
}

#[test]
fn archived_notes_count_and_a_note_read_twice_is_one() {
    let dir = tempfile::tempdir().unwrap();
    // A crash between the archive write and the log rewrite left the
    // entry's lines in both files.
    let lines = [
        cut_line("a", D2026, VINYL),
        note_line("a", "n1", "one"),
        note_line("a", "n2", "two"),
    ];
    write_archive(dir.path(), 2026, &lines);
    let mut log_lines = lines.to_vec();
    log_lines.push(note_removed_line("a", "n2"));
    log_lines.push(note_line("a", "n3", "three"));
    write_log(dir.path(), &log_lines);
    let log = read_all(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    let texts: Vec<&str> = log
        .get("a")
        .unwrap()
        .notes
        .iter()
        .map(|n| n.text.as_str())
        .collect();
    assert_eq!(texts, ["one", "three"]);
}

#[test]
fn an_archive_line_of_a_newer_version_names_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let sticker = json!({ "kind": "sticker", "id": "a" }).to_string();
    write_archive(
        dir.path(),
        2025,
        &[
            cut_line("a", D2025, VINYL),
            sticker.clone(),
            sticker.clone(),
        ],
    );
    write_log(dir.path(), &[cut_line("c", D2026, VINYL), sticker]);
    let log = read_all(dir.path());
    assert_eq!(ids(&log), ["a", "c"]);
    assert_eq!(
        log.plain_diagnostics,
        [
            "journal/archive-2025.jsonl: 2 lines from a newer FlatCraft were skipped",
            "cut-log.jsonl: 1 line from a newer FlatCraft was skipped",
        ]
    );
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

// ---- filters, search and sort ----

use flatcraft_engine::journal::{self, EndKind, Filter, Kind, RatingKind, Sort, SortBy, When};

fn now() -> jiff::Timestamp {
    "2026-12-18T12:00:00Z".parse().unwrap()
}

fn tz() -> jiff::tz::TimeZone {
    jiff::tz::TimeZone::fixed(jiff::tz::offset(1))
}

fn pick(entries: &[CutEntry], f: &Filter, sort: Sort) -> Vec<String> {
    journal::select(entries, f, sort, now(), &tz())
        .into_iter()
        .map(|i| entries[i].id.clone())
        .collect()
}

fn all(entries: &[CutEntry], f: &Filter) -> Vec<String> {
    pick(entries, f, Sort::default())
}

fn rate(e: &mut CutEntry, steps: &[(u32, CutResult)], note: &str) {
    e.rating = Some(cutlog::EntryRating {
        steps: steps.to_vec(),
        note: note.into(),
    });
}

fn date(y: i16, m: i8, d: i8) -> jiff::civil::Date {
    jiff::civil::date(y, m, d)
}

fn ladder_step(step_id: u32, force: u8) -> cutlog::LoggedStep {
    let mut s = entry("x", "2026-12-10T10:00:00Z", VINYL).steps[0].clone();
    s.step_id = Some(step_id);
    s.force = force;
    s.ladder = Some(flatcraft_core::test_pattern::Ladder {
        start_force: 10,
        step: 2,
        count: 3,
    });
    s
}

#[test]
fn the_default_is_newest_first() {
    let es = [
        entry("a", "2026-12-10T10:00:00Z", VINYL),
        entry("b", "2026-12-12T10:00:00Z", VINYL),
        entry("c", "2026-12-11T10:00:00Z", VINYL),
    ];
    assert_eq!(all(&es, &Filter::default()), ["b", "c", "a"]);
}

#[test]
fn today_and_this_year_match_their_entries() {
    let es = [
        entry("today", "2026-12-18T09:00:00Z", VINYL),
        entry("march", "2026-03-01T10:00:00Z", VINYL),
        entry("last-year", "2025-12-31T10:00:00Z", VINYL),
    ];
    let when = |when| {
        all(
            &es,
            &Filter {
                when,
                ..Filter::default()
            },
        )
    };
    assert_eq!(when(When::Today), ["today"]);
    assert_eq!(when(When::ThisYear), ["today", "march"]);
}

#[test]
fn this_week_starts_on_monday() {
    // 2026-12-18 is a Friday; its week starts on Monday the 14th.
    let es = [
        entry("in", "2026-12-14T08:00:00Z", VINYL),
        // Sunday 23:00 at UTC+1.
        entry("out", "2026-12-13T22:00:00Z", VINYL),
        entry("sun", "2026-12-20T10:00:00Z", VINYL),
    ];
    let f = Filter {
        when: When::ThisWeek,
        ..Filter::default()
    };
    assert_eq!(all(&es, &f), ["sun", "in"]);
    let today = Filter {
        when: When::Today,
        ..Filter::default()
    };
    assert!(all(&es, &today).is_empty());
    let month = Filter {
        when: When::ThisMonth,
        ..Filter::default()
    };
    assert_eq!(all(&es, &month).len(), 3);
    let year = Filter {
        when: When::ThisYear,
        ..Filter::default()
    };
    assert_eq!(
        all(&[entry("old", "2025-12-31T10:00:00Z", VINYL)], &year).len(),
        0
    );
}

#[test]
fn a_date_range_holds_both_ends() {
    let es = [
        entry("before", "2026-12-09T22:00:00Z", VINYL),
        // 2026-12-10 00:30 local.
        entry("first", "2026-12-09T23:30:00Z", VINYL),
        // 2026-12-12 23:30 local.
        entry("last", "2026-12-12T22:30:00Z", VINYL),
        entry("after", "2026-12-12T23:30:00Z", VINYL),
    ];
    let f = Filter {
        when: When::Range {
            from: date(2026, 12, 10),
            to: date(2026, 12, 12),
        },
        ..Filter::default()
    };
    assert_eq!(all(&es, &f), ["last", "first"]);
}

#[test]
fn an_unreadable_date_matches_only_any_time() {
    let es = [entry("a", "yesterday", VINYL)];
    assert_eq!(all(&es, &Filter::default()), ["a"]);
    for when in [
        When::Today,
        When::ThisWeek,
        When::ThisMonth,
        When::ThisYear,
        When::Range {
            from: date(2020, 1, 1),
            to: date(2030, 1, 1),
        },
    ] {
        let f = Filter {
            when,
            ..Filter::default()
        };
        assert!(all(&es, &f).is_empty(), "{when:?}");
    }
}

#[test]
fn search_finds_document_material_machine_and_note() {
    let mut fox = entry("fox", "2026-12-10T10:00:00Z", VINYL);
    fox.document = "Red Fox".into();
    fox.material = "Vinyl".into();
    fox.steps[0].material = "Vinyl".into();
    let mut felt = entry("felt", "2026-12-11T10:00:00Z", VINYL);
    felt.document = "Badge".into();
    felt.steps[0].material = "Craft Felt".into();
    let mut cameo = entry("cameo", "2026-12-12T10:00:00Z", VINYL);
    cameo.machine = Some("Cameo 2 in the shed".into());
    cameo.document = "Plain".into();
    let mut note = entry("note", "2026-12-13T10:00:00Z", VINYL);
    note.document = "Other".into();
    rate(&mut note, &[(0, CutResult::TooDeep)], "Way too deep");
    let es = [fox, felt, cameo, note];
    let find = |t: &str| {
        all(
            &es,
            &Filter {
                text: t.into(),
                ..Filter::default()
            },
        )
    };
    assert_eq!(find("FOX"), ["fox"]);
    assert_eq!(find("felt"), ["felt"]);
    assert_eq!(find("cameo"), ["cameo"]);
    assert_eq!(find("too deep"), ["note"]);
    assert!(find("fox felt").is_empty());
    let mut both = es[0].clone();
    both.id = "both".into();
    both.steps[0].material = "Felt".into();
    assert_eq!(
        all(
            &[both],
            &Filter {
                text: "fox  felt".into(),
                ..Filter::default()
            }
        ),
        ["both"]
    );
    assert_eq!(find("  ").len(), 4);
}

#[test]
fn test_machine_jobs_need_developer() {
    let mut t = entry("t", "2026-12-10T10:00:00Z", VINYL);
    t.target = cutlog::Target::Test;
    let es = [t, entry("a", "2026-12-11T10:00:00Z", VINYL)];
    assert_eq!(all(&es, &Filter::default()), ["a"]);
    let dev = Filter {
        developer: true,
        ..Filter::default()
    };
    assert_eq!(all(&es, &dev), ["a", "t"]);
}

#[test]
fn rating_filters_split_good_and_not_good() {
    let mut worked = entry("worked", "2026-12-10T10:00:00Z", VINYL);
    rate(&mut worked, &[(0, CutResult::Worked)], "");
    let mut deep = entry("deep", "2026-12-11T10:00:00Z", VINYL);
    rate(&mut deep, &[(0, CutResult::TooDeep)], "");
    let mut lad = entry("ladder", "2026-12-12T10:00:00Z", VINYL);
    lad.steps = vec![ladder_step(1, 10), ladder_step(1, 12)];
    rate(&mut lad, &[(1, CutResult::Worked)], "");
    let plain = entry("plain", "2026-12-13T10:00:00Z", VINYL);
    let es = [worked, deep, lad, plain];
    let by = |k| {
        all(
            &es,
            &Filter {
                rating: Some(k),
                ..Filter::default()
            },
        )
    };
    assert_eq!(by(RatingKind::Rated), ["ladder", "deep", "worked"]);
    assert_eq!(by(RatingKind::NotRated), ["plain"]);
    assert_eq!(by(RatingKind::Good), ["worked"]);
    assert_eq!(by(RatingKind::NotGood), ["deep"]);
    assert_eq!(journal::good(&es[2]), None);
    assert_eq!(journal::good(&es[3]), None);
}

#[test]
fn calibration_is_its_own_kind() {
    let mut series = entry("series", "2026-12-10T10:00:00Z", VINYL);
    series.calibration = Some(cutlog::Calibration::OffsetSeries {
        offsets_mm: vec![0.1, 0.2],
    });
    let mut lad = entry("ladder", "2026-12-11T10:00:00Z", VINYL);
    lad.steps = vec![ladder_step(1, 10), ladder_step(1, 12)];
    let design = entry("design", "2026-12-12T10:00:00Z", VINYL);
    let mut mixed = entry("mixed", "2026-12-13T10:00:00Z", VINYL);
    mixed.steps.push(ladder_step(2, 10));
    assert_eq!(journal::kind(&mixed), Kind::Designs);
    let es = [series, lad, design, mixed];
    let by = |k| {
        all(
            &es,
            &Filter {
                kind: Some(k),
                ..Filter::default()
            },
        )
    };
    assert_eq!(by(Kind::Calibration), ["ladder", "series"]);
    assert_eq!(by(Kind::Designs), ["mixed", "design"]);
}

#[test]
fn machine_material_and_end_filters() {
    let mut a = entry("a", "2026-12-10T10:00:00Z", VINYL);
    a.end = Some(cutlog::JobEnd::Failed { reason: "x".into() });
    let mut b = entry("b", "2026-12-11T10:00:00Z", "paper");
    b.machine = None;
    b.plotter = "Cameo".into();
    b.steps[0].material_id = "felt".into();
    let es = [a, b];
    let f = |f: Filter| all(&es, &f);
    assert_eq!(journal::end_kind(&es[0]), EndKind::Failed);
    assert_eq!(
        f(Filter {
            end: Some(EndKind::Failed),
            ..Filter::default()
        }),
        ["a"]
    );
    assert_eq!(
        f(Filter {
            machine: Some("Cameo".into()),
            ..Filter::default()
        }),
        ["b"]
    );
    assert_eq!(
        f(Filter {
            material: Some("felt".into()),
            ..Filter::default()
        }),
        ["b"]
    );
    assert_eq!(journal::material_ids(&es[1]), ["paper", "felt"]);
}

#[test]
fn sort_by_each_column_and_back() {
    let mut a = entry("a", "2026-12-10T10:00:00Z", VINYL);
    a.document = "beta".into();
    a.end = Some(cutlog::JobEnd::CancelledAtPlotter);
    rate(&mut a, &[(0, CutResult::Worked)], "");
    let mut b = entry("b", "2026-12-11T10:00:00Z", VINYL);
    b.document = "Alpha".into();
    b.end = Some(cutlog::JobEnd::Stopped);
    rate(&mut b, &[(0, CutResult::Other)], "");
    let mut c = entry("c", "2026-12-12T10:00:00Z", VINYL);
    c.document = "gamma".into();
    c.end = Some(cutlog::JobEnd::Failed { reason: "x".into() });
    let mut d = entry("d", "2026-12-13T10:00:00Z", VINYL);
    d.document = "delta".into();
    let es = [a, b, c, d];
    let s = |by, descending| pick(&es, &Filter::default(), Sort { by, descending });
    assert_eq!(s(SortBy::Document, false), ["b", "a", "d", "c"]);
    assert_eq!(s(SortBy::Document, true), ["c", "d", "a", "b"]);
    assert_eq!(s(SortBy::End, false), ["d", "c", "b", "a"]);
    assert_eq!(s(SortBy::End, true), ["a", "b", "c", "d"]);
    // Not rated (newest first among ties), not good, worked.
    assert_eq!(s(SortBy::Rating, false), ["d", "c", "b", "a"]);
    assert_eq!(s(SortBy::Rating, true), ["a", "b", "d", "c"]);
    assert_eq!(s(SortBy::When, false), ["a", "b", "c", "d"]);
    // Ties keep date descending then id, in either direction.
    assert_eq!(s(SortBy::Machine, false), ["d", "c", "b", "a"]);
    assert_eq!(s(SortBy::Material, true), ["d", "c", "b", "a"]);
}

#[test]
fn an_entry_without_steps_counts_as_one_step() {
    let mut old = entry("old", "2026-12-10T10:00:00Z", VINYL);
    old.steps.clear();
    let steps = journal::logged_steps(&old);
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].force, old.force);
    assert_eq!(steps[0].speed, old.speed);
    assert_eq!(steps[0].name, "Cut");
    assert_eq!(steps[0].tool, flatcraft_core::document::Tool::Blade);
    assert_eq!(steps[0].blade_depth, old.blade_depth);
}

#[test]
fn a_ladder_counts_once_in_logged_steps() {
    let mut e = entry("lad", "2026-12-10T10:00:00Z", VINYL);
    let plain = e.steps[0].clone();
    e.steps = vec![
        plain,
        ladder_step(2, 10),
        ladder_step(2, 12),
        ladder_step(2, 14),
    ];
    let steps = journal::logged_steps(&e);
    assert_eq!(steps.len(), 2);
    assert_eq!(steps[1].force, 10);
}

#[test]
fn a_0_1_0_entry_without_an_end_counts_as_done() {
    // 0.1.0 wrote no `end` and no `steps`, only for a send that finished.
    let mut v: serde_json::Value = serde_json::from_str(BASE).unwrap();
    v.as_object_mut().unwrap().remove("end");
    v.as_object_mut().unwrap().remove("steps");
    let e: CutEntry = serde_json::from_value(v).unwrap();
    assert!(e.end.is_none() && e.steps.is_empty());
    assert_eq!(journal::end_kind(&e), EndKind::Done);
    assert_eq!(
        journal::logged_steps(&e)[0].state,
        flatcraft_engine::jobs::StepState::Done
    );
    let by = |k| {
        all(
            std::slice::from_ref(&e),
            &Filter {
                end: Some(k),
                ..Filter::default()
            },
        )
    };
    assert_eq!(by(EndKind::Done), ["c-0001"]);
    assert!(by(EndKind::Failed).is_empty());
}

// ---- "Use these settings" ----

use flatcraft_core::document::StepId;

const SMALL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;

/// Adds a step after the active one and puts a new square into it.
fn step_with_square(s: &mut Session) -> u64 {
    let step = run(s, "steps.add", json!({}))["id"].as_u64().unwrap();
    let id = import_svg(s, "small", SMALL);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": 120.0, "y_mm": 120.0 }),
    );
    run(s, "object.set_step", json!({ "ids": [id], "step": step }));
    step
}

fn step_row(s: &mut Session, id: u64) -> serde_json::Value {
    run(s, "steps.list", json!({}))["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id)
        .cloned()
        .unwrap()
}

/// `entry` with `n` copies of its logged step, named "Cut", "Cut 2", ...
fn entry_of_steps(n: usize) -> CutEntry {
    let mut e = entry("u-0001", "2026-12-10T10:00:00Z", VINYL);
    let first = e.steps[0].clone();
    e.steps = (0..n)
        .map(|i| {
            let mut st = first.clone();
            st.step_id = Some(i as u32 + 1);
            if i > 0 {
                st.name = format!("Cut {}", i + 1);
            }
            st
        })
        .collect();
    e
}

#[test]
fn use_plan_puts_each_logged_step_on_its_step() {
    let d = dirs();
    let mut s = ready(&d);
    let two = step_with_square(&mut s);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "speed": 3, "force": 15 }),
    );
    run(
        &mut s,
        "steps.set",
        json!({ "id": two, "material_id": PAPER, "speed": 4, "force": 9, "passes": 2 }),
    );
    run(&mut s, "job.send", json!({}));
    let e = s.cut_log().entries.last().unwrap().clone();
    assert_eq!(journal::logged_steps(&e).len(), 2);
    // The person changes the steps afterwards.
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "material_id": PAPER, "speed": 8 }),
    );
    run(&mut s, "steps.set", json!({ "id": two, "force": 20 }));
    let plan = journal::use_plan(&s, &e).unwrap();
    assert!(plan.left_out.is_empty(), "{:?}", plan.left_out);
    assert_eq!(plan.applied, 2);
    let items = plan.params["steps"].as_array().unwrap();
    assert_eq!(items[0]["id"], 1);
    assert_eq!(items[0]["material_id"], VINYL);
    assert_eq!(items[0]["speed"], 3);
    assert_eq!(items[0]["force"], 15);
    assert_eq!(items[1]["id"], two);
    assert_eq!(items[1]["material_id"], PAPER);
    assert_eq!(items[1]["passes"], 2);
    // steps.apply takes the plan as it is.
    let undo = s.doc().undo.undo_len();
    run(&mut s, "steps.apply", plan.params);
    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    let one = step_row(&mut s, 1);
    assert_eq!(
        (&one["material_id"], &one["speed"], &one["force"]),
        (&json!(VINYL), &json!(3), &json!(15))
    );
    let other = step_row(&mut s, two);
    assert_eq!(
        (
            &other["material_id"],
            &other["speed"],
            &other["force"],
            &other["passes"]
        ),
        (&json!(PAPER), &json!(4), &json!(9), &json!(2))
    );
}

#[test]
fn a_document_with_an_empty_step_matches_its_own_entry() {
    let d = dirs();
    let mut s = ready(&d);
    let empty = run(&mut s, "steps.add", json!({}))["id"].as_u64().unwrap();
    run(&mut s, "steps.show", json!({ "id": empty, "active": true }));
    let three = step_with_square(&mut s);
    let order: Vec<u64> = run(&mut s, "steps.list", json!({}))["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_u64().unwrap())
        .collect();
    assert_eq!(order, [1, empty, three]);
    run(&mut s, "steps.set", json!({ "id": three, "force": 7 }));
    assert_eq!(
        journal::cutting_steps(&s.doc().document),
        [StepId(1), StepId(three as u32)]
    );
    run(&mut s, "job.send", json!({}));
    let e = s.cut_log().entries.last().unwrap().clone();
    let plan = journal::use_plan(&s, &e).unwrap();
    let items = plan.params["steps"].as_array().unwrap();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0]["id"], 1);
    assert_eq!(items[1]["id"], three);
    assert_eq!(items[1]["force"], 7);
}

#[test]
fn use_plan_matches_by_position_without_step_ids() {
    let d = dirs();
    let mut s = ready(&d);
    // The document's one step is not step 1 any more.
    let two = step_with_square(&mut s);
    let first = s.doc().document.objects[0].id.0;
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [first], "step": two }),
    );
    run(&mut s, "steps.remove", json!({ "id": 1 }));
    let mut old = entry("old", "2026-12-10T10:00:00Z", VINYL);
    old.steps.clear();
    old.speed = 6;
    old.force = 14;
    old.passes = 2;
    let plan = journal::use_plan(&s, &old).unwrap();
    let items = plan.params["steps"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], two);
    assert_eq!(items[0]["material_id"], VINYL);
    assert_eq!(
        (&items[0]["speed"], &items[0]["force"], &items[0]["passes"]),
        (&json!(6), &json!(14), &json!(2))
    );
}

#[test]
fn a_different_step_count_says_why() {
    let d = dirs();
    let s = ready(&d);
    let e = entry_of_steps(2);
    assert_eq!(
        journal::use_plan(&s, &e).unwrap_err(),
        "This job had 2 steps and the open document has 1, so FlatCraft cannot tell which settings go where."
    );
}

#[test]
fn values_outside_the_plotters_range_are_left_out_and_named() {
    let d = dirs();
    let s = ready(&d);
    let mut e = entry_of_steps(1);
    e.steps[0].speed = 12;
    e.steps[0].passes = 3;
    let plan = journal::use_plan(&s, &e).unwrap();
    // The name is the logged step's: the document's step is "Step 1".
    assert_eq!(
        plan.left_out,
        ["speed 12 on step Cut (this plotter takes 1 to 10)"]
    );
    let item = &plan.params["steps"][0];
    assert!(item.get("speed").is_none(), "{item}");
    assert_eq!((&item["force"], &item["passes"]), (&json!(12), &json!(3)));
    let mut e = entry_of_steps(1);
    e.steps[0].force = 40;
    e.steps[0].passes = 99;
    let plan = journal::use_plan(&s, &e).unwrap();
    assert_eq!(
        plan.left_out,
        [
            "force 40 on step Cut (this plotter takes 1 to 33)",
            "passes 99 on step Cut (this plotter takes 1 to 20)"
        ]
    );
}

#[test]
fn a_missing_material_is_left_out_and_the_rest_applies() {
    let d = dirs();
    let s = ready(&d);
    let mut e = entry_of_steps(1);
    e.steps[0].material_id = "glitter-vinyl-gone".into();
    e.steps[0].material = "Glitter vinyl".into();
    let plan = journal::use_plan(&s, &e).unwrap();
    assert!(
        plan.left_out
            .contains(&"material Glitter vinyl (not there any more)".to_string()),
        "{:?}",
        plan.left_out
    );
    let item = &plan.params["steps"][0];
    assert!(item.get("material_id").is_none(), "{item}");
    assert_eq!((&item["speed"], &item["force"]), (&json!(5), &json!(12)));
    assert_eq!(plan.applied, 1);
}

#[test]
fn the_blade_setting_goes_only_where_the_step_has_one() {
    let d = dirs();
    let mut s = ready(&d);
    let two = step_with_square(&mut s);
    run(&mut s, "steps.set", json!({ "id": 1, "blade_setting": 5 }));
    let blade = "silhouette-ratchet";
    assert!(s.materials.data.blade(blade).is_some());
    let mut e = entry_of_steps(2);
    e.steps[0].blade_depth = Some(3);
    e.steps[1].blade_depth = Some(4);
    let plan = journal::use_plan(&s, &e).unwrap();
    assert!(plan.left_out.is_empty(), "{:?}", plan.left_out);
    assert_eq!(plan.params["steps"][0]["blade_setting"], 3);
    assert!(plan.params["steps"][1].get("blade_setting").is_none());

    // A pen step takes no blade setting.
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    run(&mut s, "steps.set", json!({ "id": 1, "blade_setting": 5 }));
    assert_eq!(step_row(&mut s, 1)["blade_setting"], 5);
    let plan = journal::use_plan(&s, &e).unwrap();
    assert!(plan.params["steps"][0].get("blade_setting").is_none());
    // Only the blade's speed and force are named.
    assert!(
        matches!(&plan.left_out[..], [l] if l.starts_with("speed and force on step")),
        "{:?}",
        plan.left_out
    );
    assert_eq!(plan.params["steps"][1]["id"], two);
}

#[test]
fn use_plan_leaves_hpgl_speed_and_force_alone() {
    let d = dirs();
    let s = ready(&d);
    let mut e = entry_of_steps(1);
    e.language = cutlog::CutLanguage::Hpgl;
    e.hpgl_speed = Some(20);
    e.steps[0].passes = 2;
    let plan = journal::use_plan(&s, &e).unwrap();
    let item = &plan.params["steps"][0];
    assert_eq!(item["material_id"], VINYL);
    assert_eq!(item["passes"], 2);
    assert!(item.get("speed").is_none(), "{item}");
    assert!(item.get("force").is_none(), "{item}");
    assert!(
        plan.left_out
            .contains(&"speed and force on step Cut (set on the cutter's panel)".to_string()),
        "{:?}",
        plan.left_out
    );
}

/// A pen's speed and force are none for a knife, and the other way round.
#[test]
fn use_plan_leaves_speed_and_force_of_the_other_tool_out() {
    use flatcraft_core::document::Tool;
    let d = dirs();
    let s = ready(&d);
    let mut e = entry_of_steps(1);
    e.steps[0].tool = Tool::Pen;
    let plan = journal::use_plan(&s, &e).unwrap();
    let item = &plan.params["steps"][0];
    assert_eq!(item["material_id"], VINYL);
    assert!(item.get("passes").is_some(), "{item}");
    assert!(item.get("speed").is_none(), "{item}");
    assert!(item.get("force").is_none(), "{item}");
    assert_eq!(
        plan.left_out,
        [
            "speed and force on step Cut (the job drew it with a pen, this design cuts it with a blade)"
        ]
    );
    let mut s = ready(&d);
    let pen = serde_json::json!({ "id": 1, "tool": "pen" });
    s.execute("steps.set", pen, Origin::User).unwrap();
    let plan = journal::use_plan(&s, &entry_of_steps(1)).unwrap();
    assert_eq!(
        plan.left_out,
        [
            "speed and force on step Cut (the job cut it with a blade, this design draws it with a pen)"
        ]
    );
}

/// Force, speed, passes and cap setting of one blade do not carry over to
/// A setting left on a step from a blade with a cap is not turned for one
/// without, or the whole of the settings would be refused.
#[test]
fn use_plan_turns_no_cap_the_blade_does_not_have() {
    use flatcraft_engine::machine_tools::NewTool;
    let d = dirs();
    let mut s = ready(&d);
    run(&mut s, "steps.set", json!({ "id": 1, "blade_setting": 5 }));
    let to = s.destination(s.doc().id()).unwrap();
    let machine = to.machine_id().unwrap().clone();
    let new = NewTool::Blade {
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 0.4,
        name: "Flock".into(),
    };
    let flock = s.add_tool(&machine, new, None).unwrap();
    s.doc_mut().document.job.steps[0].tool_id = Some(flock.clone());
    let mut e = entry_of_steps(1);
    e.machine_id = Some(machine);
    e.steps[0].blade = Some(flock);
    e.steps[0].blade_depth = Some(3);
    let plan = journal::use_plan(&s, &e).unwrap();
    assert!(plan.params["steps"][0].get("blade_setting").is_none());
    run(&mut s, "steps.apply", plan.params);
}

/// another.
#[test]
fn use_plan_leaves_the_values_of_another_blade_out() {
    use flatcraft_engine::machine_tools::NewTool;
    let d = dirs();
    let mut s = ready(&d);
    run(&mut s, "steps.set", json!({ "id": 1, "blade_setting": 5 }));
    let to = s.destination(s.doc().id()).unwrap();
    let machine = to.machine_id().unwrap().clone();
    let new = NewTool::Blade {
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 0.4,
        name: "Flock".into(),
    };
    let flock = s.add_tool(&machine, new, None).unwrap();
    let ratchet = s.blade_name(Some(&machine), "silhouette-ratchet");
    let mut e = entry_of_steps(1);
    e.machine_id = Some(machine.clone());
    e.steps[0].blade = Some("silhouette-ratchet".into());
    e.steps[0].blade_depth = Some(3);
    e.steps[0].passes = 2;
    let pick = |s: &mut Session, id: &str| {
        s.doc_mut().document.job.steps[0].tool_id = Some(id.into());
    };
    let left = |was: &str, now: &str, what: &str| {
        [format!(
            "{what} on step Cut (the job cut with {was}, this step cuts with {now})"
        )]
    };
    let all = "speed, force, passes and blade setting";
    let nothing = |plan: &journal::UsePlan| {
        let item = &plan.params["steps"][0];
        for value in ["speed", "force", "passes", "blade_setting"] {
            assert!(item.get(value).is_none(), "{value}: {item}");
        }
        assert_eq!(item["material_id"], VINYL);
    };

    // The same blade: all of it goes back.
    let plan = journal::use_plan(&s, &e).unwrap();
    assert!(plan.left_out.is_empty(), "{:?}", plan.left_out);
    assert_eq!(plan.params["steps"][0]["blade_setting"], 3);
    assert_eq!(plan.params["steps"][0]["force"], 12);
    assert_eq!(plan.params["steps"][0]["passes"], 2);

    // Flock has no cap, so no blade setting is left out for it.
    let rest = "speed, force and passes";
    pick(&mut s, &flock);
    let plan = journal::use_plan(&s, &e).unwrap();
    nothing(&plan);
    assert_eq!(plan.left_out, left(&ratchet, "Flock", rest));

    // The other way round, with a step that has a cap setting.
    e.steps[0].blade = Some(flock.clone());
    let plan = journal::use_plan(&s, &e).unwrap();
    assert!(plan.left_out.is_empty(), "{:?}", plan.left_out);
    pick(&mut s, "silhouette-ratchet");
    let plan = journal::use_plan(&s, &e).unwrap();
    nothing(&plan);
    assert_eq!(plan.left_out, left("Flock", &ratchet, all));

    // An HPGL job never puts speed and force back: only the rest is named.
    e.language = cutlog::CutLanguage::Hpgl;
    let plan = journal::use_plan(&s, &e).unwrap();
    nothing(&plan);
    assert_eq!(plan.left_out.len(), 2);
    assert_eq!(
        plan.left_out[1..],
        left("Flock", &ratchet, "passes and blade setting")
    );
    e.language = cutlog::CutLanguage::Gpgl;

    // And with a step that has none.
    s.doc_mut().document.job.steps[0].blade_setting = None;
    let plan = journal::use_plan(&s, &e).unwrap();
    nothing(&plan);
    assert_eq!(plan.left_out, left("Flock", &ratchet, rest));

    // A blade that was removed has a name for people, not its id.
    s.remove_tool(&machine, &flock).unwrap();
    let plan = journal::use_plan(&s, &e).unwrap();
    nothing(&plan);
    assert_eq!(plan.left_out, left("a blade you removed", &ratchet, rest));

    // Two blades of one name on two machines: the name alone tells nothing.
    let info = s.profiles.plotters().into_iter();
    let info = info.clone().find(|p| p.id == "file-output-gpgl-cameo2");
    let other = s.machines.add(&info.unwrap(), false);
    s.machines.save(d.config.path()).unwrap();
    let [theirs, ours] = [&other, &machine].map(|m| {
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.4,
            name: "Flock".into(),
        };
        s.add_tool(m, new, None).unwrap()
    });
    e.machine_id = Some(other);
    e.steps[0].blade = Some(theirs);
    pick(&mut s, &ours);
    let plan = journal::use_plan(&s, &e).unwrap();
    nothing(&plan);
    assert_eq!(
        plan.left_out,
        left("a blade of another machine", "Flock", rest)
    );
}

/// The force of a ladder's first square is no setting of the job.
#[test]
fn use_plan_leaves_the_force_of_a_ladder_out() {
    let d = dirs();
    let s = ready(&d);
    let mut e = entry_of_steps(1);
    e.steps[0].speed = 3;
    e.steps[0].ladder = Some(flatcraft_core::test_pattern::Ladder {
        start_force: 5,
        step: 2,
        count: 3,
    });
    let plan = journal::use_plan(&s, &e).unwrap();
    let item = &plan.params["steps"][0];
    assert_eq!(item["speed"], 3);
    assert!(item.get("force").is_none(), "{item}");
    assert_eq!(
        plan.left_out,
        ["force on step Cut (a force ladder tries several, so there is no one force to put back)"]
    );
}

#[test]
fn a_test_machine_job_can_be_used() {
    let d = dirs();
    let s = ready(&d);
    let mut e = entry_of_steps(1);
    e.target = cutlog::Target::Test;
    assert_eq!(journal::use_plan(&s, &e).unwrap().applied, 1);
}

// ------------------------------------------------------- journal.list

use flatcraft_engine::session::{CommandError, Origin};

fn journal_list(
    s: &mut Session,
    params: serde_json::Value,
) -> Result<serde_json::Value, CommandError> {
    s.execute("journal.list", params, Origin::Agent)
}

fn listed(v: &serde_json::Value) -> Vec<String> {
    v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["id"].as_str().unwrap().to_string())
        .collect()
}

fn invalid(r: Result<serde_json::Value, CommandError>) -> String {
    match r {
        Err(CommandError::InvalidParams(m)) => m,
        other => panic!("expected InvalidParams, got {other:?}"),
    }
}

#[test]
fn journal_list_reads_the_log_and_the_archives_newest_first() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = session(&d);
    write_archive(dir, 2025, &[cut_line("a", D2025, VINYL)]);
    write_log(
        dir,
        &[
            cut_line("b", D2026, VINYL),
            cut_line("c", "2026-12-10T12:00:00Z", VINYL),
        ],
    );
    let v = journal_list(&mut s, json!({})).unwrap();
    assert_eq!(v["total"], 3);
    assert_eq!(listed(&v), ["c", "b", "a"]);
    assert_eq!(v["diagnostics"], json!([]));
    let c = &v["entries"][0];
    // Exactly these keys: a leaked or renamed key fails here.
    let keys: std::collections::BTreeSet<&str> =
        c.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "date",
            "document",
            "end",
            "file_name",
            "id",
            "language",
            "machine",
            "material",
            "notes",
            "path",
            "plotter",
            "rating",
            "recipe",
            "steps",
            "unsaved_changes",
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(c["date"], "2026-12-10T12:00:00Z");
    assert_eq!(c["document"], "Fox");
    assert_eq!(c["machine"], "File Output");
    assert_eq!(c["plotter"], "File Output (GPGL, Cameo 2)");
    assert_eq!(c["material"], "Adhesive vinyl");
    assert_eq!(c["end"], "done");
    assert_eq!(c["rating"], serde_json::Value::Null);
    assert_eq!(c["unsaved_changes"], false);
    assert_eq!(
        c["steps"],
        json!([{
            "name": "Cut", "tool": "blade", "material": "Adhesive vinyl",
            "blade": "silhouette-ratchet", "blade_depth": 2, "speed": 5,
            "force": 12, "passes": 1, "state": "done",
        }])
    );
}

#[test]
fn journal_list_gives_the_end_and_the_rating() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = session(&d);
    let mut stopped = entry("s", "2026-12-11T12:00:00Z", VINYL);
    stopped.end = Some(cutlog::JobEnd::CancelledAtPlotter);
    let mut old = entry("o", "2026-12-10T12:00:00Z", VINYL);
    old.end = None;
    old.unsaved_changes = true;
    write_log(
        dir,
        &[line_of(&old), line_of(&stopped), result_line("r1", "o", 0)],
    );
    let v = journal_list(&mut s, json!({})).unwrap();
    assert_eq!(listed(&v), ["s", "o"]);
    assert_eq!(v["entries"][0]["end"], "cancelled_at_plotter");
    // An entry without an end (0.1.0) counts as done, as in the Journal.
    assert_eq!(v["entries"][1]["end"], "done");
    assert_eq!(v["entries"][1]["unsaved_changes"], true);
    assert_eq!(
        v["entries"][1]["rating"],
        json!({ "steps": [{ "step": 0, "result": "worked" }], "note": "" })
    );
}

#[test]
fn journal_list_filters_by_date_machine_material_and_text() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = session(&d);
    let mut a = entry("a", "2026-12-01T12:00:00Z", VINYL);
    a.document = "Owl".into();
    let mut b = entry("b", "2026-12-10T12:00:00Z", "paper");
    b.machine = None;
    b.machine_id = None;
    b.plotter = "Cameo".into();
    b.material = "Paper".into();
    b.steps[0].material_id = "felt".into();
    b.steps[0].material = "Craft felt".into();
    b.document = "Bat".into();
    let c = entry("c", "2026-12-15T12:00:00Z", VINYL);
    write_log(dir, &[line_of(&a), line_of(&b), line_of(&c)]);
    let ids = |s: &mut Session, p| listed(&journal_list(s, p).unwrap());
    assert_eq!(ids(&mut s, json!({"from": "2026-12-10"})), ["c", "b"]);
    assert_eq!(ids(&mut s, json!({"to": "2026-12-10"})), ["b", "a"]);
    assert_eq!(
        ids(&mut s, json!({"from": "2026-12-10", "to": "2026-12-10"})),
        ["b"]
    );
    // A machine by name or by id, in any case; the plotter stands in
    // for a missing machine name.
    assert_eq!(ids(&mut s, json!({"machine": "cameo"})), ["b"]);
    assert_eq!(ids(&mut s, json!({"machine": "file output"})), ["c", "a"]);
    assert_eq!(
        ids(&mut s, json!({"machine": "M-0123456789ABCDEF"})),
        ["c", "a"]
    );
    // A material by id or name, the entry's or a step's.
    assert_eq!(ids(&mut s, json!({"material": "felt"})), ["b"]);
    assert_eq!(ids(&mut s, json!({"material": "craft FELT"})), ["b"]);
    assert_eq!(
        ids(&mut s, json!({"material": "adhesive vinyl"})),
        ["c", "a"]
    );
    assert_eq!(ids(&mut s, json!({"text": "fox"})), ["c"]);
    let v = journal_list(&mut s, json!({"text": "owl", "machine": "nope"})).unwrap();
    assert_eq!(v["total"], 0);
    assert_eq!(listed(&v), Vec::<String>::new());
}

#[test]
fn journal_list_finds_a_renamed_machine_by_its_name_now() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = session(&d);
    let machine = s.machines.list[0].clone();
    let mut a = entry("a", "2026-12-10T12:00:00Z", VINYL);
    a.machine_id = Some(machine.id.clone());
    a.machine = Some("The old name".into());
    let mut b = entry("b", D2026, VINYL);
    b.machine = Some("Another one".into());
    write_log(dir, &[line_of(&a), line_of(&b)]);
    let name = machine.name.to_uppercase();
    let v = journal_list(&mut s, json!({ "machine": name })).unwrap();
    assert_eq!(listed(&v), ["a"]);
    assert_eq!(v["entries"][0]["machine"], "The old name");
}

#[test]
fn journal_list_pages() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = session(&d);
    write_log(
        dir,
        &[
            cut_line("a", "2026-12-01T12:00:00Z", VINYL),
            cut_line("b", "2026-12-02T12:00:00Z", VINYL),
            cut_line("c", "2026-12-03T12:00:00Z", VINYL),
        ],
    );
    let v = journal_list(&mut s, json!({"limit": 1, "offset": 1})).unwrap();
    assert_eq!(v["total"], 3);
    assert_eq!(listed(&v), ["b"]);
    let v = journal_list(&mut s, json!({"offset": 5})).unwrap();
    assert_eq!(v["total"], 3);
    assert_eq!(listed(&v), Vec::<String>::new());
    let m = invalid(journal_list(&mut s, json!({"limit": 201})));
    assert_eq!(m, "limit must be 1 to 200");
    invalid(journal_list(&mut s, json!({"limit": 0})));
    invalid(journal_list(&mut s, json!({"page": 2})));
}

#[test]
fn journal_list_refuses_a_bad_date() {
    let d = dirs();
    let mut s = session(&d);
    assert_eq!(
        invalid(journal_list(&mut s, json!({"from": "18.12.2026"}))),
        "from must be a date like 2026-12-18"
    );
    assert_eq!(
        invalid(journal_list(&mut s, json!({"to": "yesterday"}))),
        "to must be a date like 2026-12-18"
    );
    assert_eq!(
        invalid(journal_list(
            &mut s,
            json!({"from": "2026-12-18", "to": "2026-12-17"})
        )),
        "to is before from"
    );
}

#[test]
fn journal_list_gives_the_full_path_and_the_file_name() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = session(&d);
    let mut a = entry("a", "2026-12-11T12:00:00Z", VINYL);
    a.path = Some(dir.join("Fox.flatcraft"));
    let mut b = entry("b", "2026-12-10T12:00:00Z", VINYL);
    b.path = None;
    write_log(dir, &[line_of(&b), line_of(&a)]);
    let v = journal_list(&mut s, json!({})).unwrap();
    assert_eq!(
        v["entries"][0]["path"],
        dir.join("Fox.flatcraft").display().to_string()
    );
    assert_eq!(v["entries"][0]["file_name"], "Fox.flatcraft");
    // A design sent without a file.
    assert_eq!(v["entries"][1]["path"], serde_json::Value::Null);
    assert_eq!(v["entries"][1]["file_name"], serde_json::Value::Null);
}

#[test]
fn journal_list_gives_hpgl_speed_and_no_force() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = session(&d);
    let mut h = entry("h", "2026-12-12T12:00:00Z", VINYL);
    h.language = cutlog::CutLanguage::Hpgl;
    h.hpgl_speed = Some(20);
    let mut n = entry("n", "2026-12-11T12:00:00Z", VINYL);
    n.language = cutlog::CutLanguage::Hpgl;
    n.hpgl_speed = None;
    let g = entry("g", "2026-12-10T12:00:00Z", VINYL);
    write_log(dir, &[line_of(&g), line_of(&n), line_of(&h)]);
    let v = journal_list(&mut s, json!({})).unwrap();
    assert_eq!(listed(&v), ["h", "n", "g"]);
    let (h, n, g) = (&v["entries"][0], &v["entries"][1], &v["entries"][2]);
    assert_eq!(h["language"], "hpgl");
    assert_eq!(h["steps"][0]["speed"], 20);
    assert_eq!(h["steps"][0]["force"], serde_json::Value::Null);
    assert_eq!(n["language"], "hpgl");
    assert_eq!(n["steps"][0]["speed"], serde_json::Value::Null);
    assert_eq!(n["steps"][0]["force"], serde_json::Value::Null);
    assert_eq!(g["language"], "gpgl");
    assert_eq!(g["steps"][0]["speed"], 5);
    assert_eq!(g["steps"][0]["force"], 12);
}

#[test]
fn journal_list_leaves_out_removed_and_test_jobs() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = session(&d);
    let mut t = entry("t", "2026-12-12T12:00:00Z", VINYL);
    t.target = cutlog::Target::Test;
    write_log(
        dir,
        &[
            cut_line("a", "2026-12-10T12:00:00Z", VINYL),
            cut_line("r", "2026-12-11T12:00:00Z", VINYL),
            line_of(&t),
            removed_line("r"),
        ],
    );
    let v = journal_list(&mut s, json!({})).unwrap();
    assert_eq!(listed(&v), ["a"]);
    assert_eq!(v["total"], 1);
    s.prefs.developer = true;
    let v = journal_list(&mut s, json!({})).unwrap();
    assert_eq!(listed(&v), ["t", "a"]);
}

#[test]
fn journal_list_writes_nothing() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = session(&d);
    write_archive(dir, 2025, &[cut_line("a", D2025, VINYL)]);
    write_log(
        dir,
        &[
            cut_line("b", D2026, VINYL),
            removed_line("b"),
            "{damaged".into(),
        ],
    );
    let files = |dir: &std::path::Path| -> Vec<(std::path::PathBuf, Vec<u8>)> {
        let mut out = Vec::new();
        let mut todo = vec![dir.to_path_buf()];
        while let Some(d) = todo.pop() {
            for e in std::fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    todo.push(p);
                } else {
                    out.push((p.clone(), std::fs::read(&p).unwrap()));
                }
            }
        }
        out.sort();
        out
    };
    let before = files(dir);
    for origin in [Origin::Agent, Origin::User] {
        let v = s.execute("journal.list", json!({}), origin).unwrap();
        assert_eq!(listed(&v), ["a"]);
        assert_eq!(v["diagnostics"].as_array().unwrap().len(), 1, "{v}");
    }
    assert_eq!(files(dir), before);
}

// ---- recipes and notes ----

use flatcraft_engine::cutlog::NoteBy;
use flatcraft_engine::session::{
    MAX_NOTE_CHARS, MAX_NOTES_PER_JOB, MAX_RECIPE_NAME_CHARS, NoteTarget, OwnedNoteTarget,
};

/// A session over a log of `lines`.
fn over(d: &Dirs, lines: &[String]) -> Session {
    write_log(d.config.path(), lines);
    session(d)
}

fn logged(s: &Session, id: &str) -> CutEntry {
    s.cut_log().get(id).unwrap().clone()
}

fn note_texts(e: &CutEntry) -> Vec<&str> {
    e.notes.iter().map(|n| n.text.as_str()).collect()
}

#[test]
fn pin_rename_and_unpin_a_recipe() {
    let d = dirs();
    let mut s = over(&d, &[cut_line("a", D2026, VINYL)]);
    let e = logged(&s, "a");
    assert_eq!(e.recipe, None);
    s.pin_recipe(&e, "Fox").unwrap();
    assert_eq!(logged(&s, "a").recipe.as_deref(), Some("Fox"));
    s.pin_recipe(&e, "  Fox big ").unwrap();
    assert_eq!(logged(&s, "a").recipe.as_deref(), Some("Fox big"));
    s.unpin_recipe(&e).unwrap();
    assert_eq!(logged(&s, "a").recipe, None);
    assert!(s.cut_log().diagnostics.is_empty());
}

#[test]
fn a_recipe_needs_a_name() {
    let d = dirs();
    let mut s = over(&d, &[cut_line("a", D2026, VINYL)]);
    let e = logged(&s, "a");
    assert_eq!(
        s.pin_recipe(&e, "  ").err().as_deref(),
        Some("Give the recipe a name.")
    );
    assert_eq!(
        s.pin_recipe(&e, "\n\r\n").err().as_deref(),
        Some("Give the recipe a name.")
    );
    assert_eq!(
        s.pin_recipe(&e, &"x".repeat(MAX_RECIPE_NAME_CHARS + 1))
            .err()
            .as_deref(),
        Some("A recipe name can be at most 80 characters.")
    );
    assert_eq!(logged(&s, "a").recipe, None, "nothing was written");
    // Characters, not bytes.
    let long = "ä".repeat(MAX_RECIPE_NAME_CHARS);
    s.pin_recipe(&e, &long).unwrap();
    assert_eq!(logged(&s, "a").recipe.as_deref(), Some(long.as_str()));
    s.pin_recipe(&e, "a\nb\r\nc").unwrap();
    assert_eq!(logged(&s, "a").recipe.as_deref(), Some("a b c"));
}

#[test]
fn an_archived_job_can_be_pinned_and_noted() {
    let d = dirs();
    let dir = d.config.path();
    write_archive(dir, 2026, &[cut_line("a", D2026, VINYL)]);
    let mut s = over(&d, &[cut_line("b", D2026, VINYL)]);
    assert!(s.cut_log().get("a").is_none());
    let e = read_all(dir).get("a").unwrap().clone();
    s.pin_recipe(&e, "Old fox").unwrap();
    let n = s
        .add_journal_note(NoteTarget::Entry(&e), "Still good", NoteBy::You)
        .unwrap();
    let a = read_all(dir).get("a").unwrap().clone();
    assert_eq!(a.recipe.as_deref(), Some("Old fox"));
    assert_eq!(a.notes, vec![n.clone()]);
    // Its note can be removed from the loaded copy too.
    s.remove_journal_note(&a, &n.note).unwrap();
    assert!(read_all(dir).get("a").unwrap().notes.is_empty());
}

#[test]
fn notes_keep_who_wrote_them_and_their_order() {
    let d = dirs();
    let mut s = over(&d, &[cut_line("a", D2026, VINYL)]);
    let e = logged(&s, "a");
    let one = s
        .add_journal_note(NoteTarget::Entry(&e), "  One  ", NoteBy::You)
        .unwrap();
    let two = s
        .add_journal_note(NoteTarget::Entry(&e), "Two\nlines", NoteBy::Agent)
        .unwrap();
    assert_eq!((one.text.as_str(), one.by), ("One", NoteBy::You));
    assert_eq!((two.text.as_str(), two.by), ("Two\nlines", NoteBy::Agent));
    assert_ne!(one.note, two.note);
    assert!(one.at.parse::<jiff::Timestamp>().is_ok(), "{}", one.at);
    let a = logged(&s, "a");
    assert_eq!(a.notes, vec![one.clone(), two.clone()]);

    // Removed, from the copy the window holds (an agent's note too).
    s.remove_journal_note(&e, &two.note).unwrap();
    assert_eq!(note_texts(&logged(&s, "a")), ["One"]);
    assert_eq!(
        s.remove_journal_note(&e, &two.note).err().as_deref(),
        Some("That note is not there any more.")
    );
    assert_eq!(
        s.remove_journal_note(&e, "nope").err().as_deref(),
        Some("That note is not there any more.")
    );
}

/// The window asks whether a note is gone before it removes it: a
/// second quick Remove says nothing, any other refusal still shows.
#[test]
fn a_note_is_gone_only_from_a_job_still_in_the_journal() {
    let d = dirs();
    let dir = d.config.path();
    write_archive(dir, 2025, &[cut_line("old", D2025, VINYL)]);
    let mut s = over(
        &d,
        &[
            cut_line("a", D2026, VINYL),
            note_line("a", "n1", "kept"),
            cut_line("b", D2026, VINYL),
            note_line("b", "n2", "gone soon"),
            removed_line("b"),
        ],
    );
    let a = logged(&s, "a");
    assert!(!s.note_gone(&a, "n1"));
    assert!(s.note_gone(&a, "nope"));
    // The log's copy counts, not the stale one the caller holds.
    s.remove_journal_note(&a, "n1").unwrap();
    assert!(s.note_gone(&a, "n1"));
    // A removed job: not "gone", the removal shows as the refusal.
    let b = entry("b", D2026, VINYL);
    assert!(!s.note_gone(&b, "n2"));
    assert!(s.remove_journal_note(&b, "n2").is_err());
    // An archived copy the caller holds.
    let old = read_all(dir).get("old").unwrap().clone();
    let n = s
        .add_journal_note(NoteTarget::Entry(&old), "Still good", NoteBy::You)
        .unwrap();
    let old = read_all(dir).get("old").unwrap().clone();
    assert!(!s.note_gone(&old, &n.note));
}

#[test]
fn too_many_notes_names_the_limit() {
    assert_eq!(
        flatcraft_engine::session::TOO_MANY_NOTES,
        format!("This job has {MAX_NOTES_PER_JOB} notes already. That is the most one job takes.")
    );
}

#[test]
fn a_note_needs_words_and_has_a_limit() {
    let d = dirs();
    let mut s = over(&d, &[cut_line("a", D2026, VINYL)]);
    let e = logged(&s, "a");
    for empty in ["", "  \n\t "] {
        assert_eq!(
            s.add_journal_note(NoteTarget::Entry(&e), empty, NoteBy::You)
                .err()
                .as_deref(),
            Some("Write a few words first.")
        );
    }
    assert_eq!(
        s.add_journal_note(
            NoteTarget::Entry(&e),
            &"x".repeat(MAX_NOTE_CHARS + 1),
            NoteBy::You
        )
        .err()
        .as_deref(),
        Some("A note can be at most 1000 characters.")
    );
    assert!(logged(&s, "a").notes.is_empty(), "nothing was written");
    let long = "ü".repeat(MAX_NOTE_CHARS);
    s.add_journal_note(NoteTarget::Entry(&e), &long, NoteBy::You)
        .unwrap();
    assert_eq!(note_texts(&logged(&s, "a")), [long.as_str()]);
}

#[test]
fn a_job_takes_at_most_100_notes() {
    let d = dirs();
    let mut lines = vec![cut_line("a", D2026, VINYL)];
    for i in 0..MAX_NOTES_PER_JOB {
        lines.push(note_line("a", &format!("n{i}"), "x"));
    }
    let mut s = over(&d, &lines);
    let e = logged(&s, "a");
    assert_eq!(e.notes.len(), 100);
    let full = "This job has 100 notes already. That is the most one job takes.";
    assert_eq!(
        s.add_journal_note(NoteTarget::Entry(&e), "one more", NoteBy::You)
            .err()
            .as_deref(),
        Some(full)
    );
    // A removed note makes room again.
    s.remove_journal_note(&e, "n0").unwrap();
    s.add_journal_note(NoteTarget::Entry(&e), "one more", NoteBy::Agent)
        .unwrap();
    assert_eq!(logged(&s, "a").notes.len(), 100);
    // The log's copy counts, not a stale one the caller holds.
    assert_eq!(
        s.add_journal_note(NoteTarget::Entry(&e), "too many", NoteBy::You)
            .err()
            .as_deref(),
        Some(full)
    );
}

#[test]
fn a_removed_job_takes_no_note() {
    let d = dirs();
    let dir = d.config.path();
    // One removed in the log, one archived and removed in the log.
    write_archive(dir, 2025, &[cut_line("old", D2025, VINYL)]);
    let mut s = over(
        &d,
        &[
            cut_line("a", D2026, VINYL),
            note_line("a", "n1", "kept"),
            removed_line("a"),
            removed_line("old"),
        ],
    );
    let gone = "That job was removed from the journal.";
    for e in [entry("a", D2026, VINYL), entry("old", D2025, VINYL)] {
        assert_eq!(
            s.add_journal_note(NoteTarget::Entry(&e), "hi", NoteBy::You)
                .err()
                .as_deref(),
            Some(gone)
        );
        assert_eq!(s.pin_recipe(&e, "Fox").err().as_deref(), Some(gone));
        assert_eq!(s.unpin_recipe(&e).err().as_deref(), Some(gone));
        assert_eq!(s.remove_journal_note(&e, "n1").err().as_deref(), Some(gone));
        assert_eq!(s.note_entry(&e.id).err().as_deref(), Some(gone));
    }
    let lines = std::fs::read_to_string(cutlog::path(dir)).unwrap();
    assert_eq!(lines.lines().count(), 4, "nothing was written");
}

#[test]
fn note_entry_finds_the_log_and_leaves_archives_to_the_caller() {
    let d = dirs();
    let dir = d.config.path();
    write_archive(dir, 2025, &[cut_line("old", D2025, VINYL)]);
    let s = over(&d, &[cut_line("a", D2026, VINYL)]);
    match s.note_entry("a") {
        Ok(Some(OwnedNoteTarget::Entry(e))) => assert_eq!(e.id, "a"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(s.note_entry("old"), Ok(None)));
    assert!(matches!(s.note_entry("nope"), Ok(None)));
}

#[test]
fn without_a_job_the_note_goes_to_the_newest_logged_job() {
    let d = dirs();
    let s = over(&d, &[]);
    assert!(s.note_target().is_none(), "an empty log has no target");
    let d = dirs();
    // The file order is not the date order.
    let s = over(
        &d,
        &[
            cut_line("late", "2026-12-10T10:00:00Z", VINYL),
            cut_line("early", "2026-12-01T10:00:00Z", VINYL),
        ],
    );
    match s.note_target() {
        Some(OwnedNoteTarget::Entry(e)) => assert_eq!(e.id, "late"),
        other => panic!("{other:?}"),
    }
    let t = s.note_target().unwrap();
    assert!(matches!(t.as_target(), NoteTarget::Entry(e) if e.id == "late"));
}

#[test]
fn search_finds_notes_and_recipe_names() {
    let mut pinned = entry("pinned", "2026-12-10T10:00:00Z", VINYL);
    pinned.document = "Plain".into();
    pinned.recipe = Some("Felt fox".into());
    let mut noted = entry("noted", "2026-12-11T10:00:00Z", VINYL);
    noted.document = "Other".into();
    for (i, t) in ["Corners lifted", "Slower next time"].iter().enumerate() {
        noted.notes.push(cutlog::JournalNote {
            note: format!("n{i}"),
            at: "2026-12-11T11:00:00Z".into(),
            by: NoteBy::Agent,
            text: (*t).into(),
        });
    }
    let mut plain = entry("plain", "2026-12-12T10:00:00Z", VINYL);
    plain.document = "Badge".into();
    let es = [pinned, noted, plain];
    let find = |t: &str| {
        all(
            &es,
            &Filter {
                text: t.into(),
                ..Filter::default()
            },
        )
    };
    assert_eq!(find("FOX"), ["pinned"]);
    assert_eq!(find("lifted"), ["noted"]);
    assert_eq!(find("lifted slower"), ["noted"], "words of different notes");
    assert!(find("fox lifted").is_empty());
}

fn pinned(id: &str, date: &str, document: &str, recipe: Option<&str>) -> CutEntry {
    let mut e = entry(id, date, VINYL);
    e.document = document.into();
    e.recipe = recipe.map(str::to_string);
    e
}

#[test]
fn recipes_sit_at_the_top_in_every_sort() {
    let es = [
        pinned("a", "2026-12-01T10:00:00Z", "Zeta", Some("Z")),
        pinned("b", "2026-12-02T10:00:00Z", "Alpha", None),
        pinned("c", "2026-12-03T10:00:00Z", "Mid", Some("M")),
        pinned("d", "2026-12-04T10:00:00Z", "Beta", None),
    ];
    let f = Filter::default();
    let by = |by, descending| Sort { by, descending };
    assert_eq!(
        pick(&es, &f, by(SortBy::Document, false)),
        ["c", "a", "b", "d"]
    );
    assert_eq!(
        pick(&es, &f, by(SortBy::Document, true)),
        ["a", "c", "d", "b"]
    );
    assert_eq!(pick(&es, &f, by(SortBy::When, true)), ["c", "a", "d", "b"]);
    assert_eq!(pick(&es, &f, by(SortBy::When, false)), ["a", "c", "b", "d"]);
}

#[test]
fn the_recipes_filter_keeps_only_recipes() {
    let es = [
        pinned("a", "2026-12-01T10:00:00Z", "Zeta", Some("Z")),
        pinned("b", "2026-12-02T10:00:00Z", "Alpha", None),
        pinned("c", "2026-12-03T10:00:00Z", "Mid", Some("M")),
    ];
    let only = Filter {
        recipes_only: true,
        ..Filter::default()
    };
    assert_eq!(all(&es, &only), ["c", "a"]);
    assert_eq!(all(&es, &Filter::default()), ["c", "a", "b"]);
}

#[test]
fn a_stale_copy_of_an_archived_job_still_counts_the_logs_notes() {
    let d = dirs();
    let dir = d.config.path();
    write_archive(dir, 2026, &[cut_line("a", D2026, VINYL)]);
    // The copy was loaded before the notes were written to the log.
    let stale = read_all(dir).get("a").unwrap().clone();
    let mut lines = vec![cut_line("b", D2026, VINYL)];
    for i in 0..MAX_NOTES_PER_JOB {
        lines.push(note_line("a", &format!("n{i}"), "x"));
    }
    let mut s = over(&d, &lines);
    assert!(stale.notes.is_empty());
    assert_eq!(
        s.add_journal_note(NoteTarget::Entry(&stale), "one more", NoteBy::Agent)
            .err()
            .as_deref(),
        Some("This job has 100 notes already. That is the most one job takes.")
    );
    assert_eq!(read_all(dir).get("a").unwrap().notes.len(), 100);
}

#[test]
fn two_writers_with_one_archived_copy_never_pass_100_notes() {
    let d = dirs();
    let dir = d.config.path();
    // 50 notes in the archive, 49 in the log: 99 in all.
    let mut archived = vec![cut_line("a", D2026, VINYL)];
    for i in 0..50 {
        archived.push(note_line("a", &format!("a{i}"), "x"));
    }
    write_archive(dir, 2026, &archived);
    let mut lines = vec![cut_line("b", D2026, VINYL)];
    for i in 0..49 {
        lines.push(note_line("a", &format!("l{i}"), "x"));
    }
    let mut s = over(&d, &lines);
    // Two writers loaded the same copy before either wrote.
    let copy = read_all(dir).get("a").unwrap().clone();
    assert_eq!(copy.notes.len(), 99);
    s.add_journal_note(NoteTarget::Entry(&copy), "first", NoteBy::You)
        .unwrap();
    assert_eq!(
        s.add_journal_note(NoteTarget::Entry(&copy), "second", NoteBy::Agent)
            .err()
            .as_deref(),
        Some("This job has 100 notes already. That is the most one job takes.")
    );
    assert_eq!(read_all(dir).get("a").unwrap().notes.len(), 100);
}

fn line_count(dir: &std::path::Path) -> usize {
    std::fs::read_to_string(cutlog::path(dir))
        .unwrap()
        .lines()
        .count()
}

#[test]
fn a_pin_that_changes_nothing_writes_nothing() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = over(&d, &[cut_line("a", D2026, VINYL)]);
    let e = logged(&s, "a");
    // No recipe: taking the pin off writes no line.
    s.unpin_recipe(&e).unwrap();
    assert_eq!(line_count(dir), 1);
    s.pin_recipe(&e, "Fox").unwrap();
    assert_eq!(line_count(dir), 2);
    // The same name (after the trim) writes no line, from a stale copy too.
    s.pin_recipe(&e, " Fox ").unwrap();
    s.pin_recipe(&logged(&s, "a"), "Fox").unwrap();
    assert_eq!(line_count(dir), 2);
    s.pin_recipe(&e, "Fox 2").unwrap();
    assert_eq!(line_count(dir), 3);
    s.unpin_recipe(&e).unwrap();
    assert_eq!(line_count(dir), 4);
    s.unpin_recipe(&e).unwrap();
    assert_eq!(line_count(dir), 4);
    assert_eq!(logged(&s, "a").recipe, None);
}

// ------------------------------------------------------- journal.note

fn journal_note(
    s: &mut Session,
    params: serde_json::Value,
    origin: Origin,
) -> Result<serde_json::Value, CommandError> {
    s.execute("journal.note", params, origin)
}

#[test]
fn journal_note_goes_to_the_newest_job_without_an_entry_id() {
    let d = dirs();
    let mut s = ready(&d);
    let first = run(&mut s, "job.send", json!({}));
    let second = run(&mut s, "job.send", json!({}));
    assert_ne!(first["cut_log_entry"], second["cut_log_entry"]);
    let v = journal_note(&mut s, json!({ "text": " Corners lifted " }), Origin::Agent).unwrap();
    assert_eq!(v["entry_id"], second["cut_log_entry"]);
    assert_eq!(v["job_id"], second["job_id"]);
    assert_eq!(v["by"], "agent");
    assert_eq!(v["text"], "Corners lifted");
    let id = second["cut_log_entry"].as_str().unwrap();
    assert_eq!(v["document"], logged(&s, id).document.as_str());
    assert!(v["note_id"].as_str().is_some_and(|n| !n.is_empty()));
    assert!(v["at"].as_str().unwrap().parse::<jiff::Timestamp>().is_ok());
    let keys: std::collections::BTreeSet<&str> =
        v.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "at", "by", "document", "entry_id", "job_id", "note_id", "text"
        ]
        .into_iter()
        .collect()
    );
    let v = journal_note(&mut s, json!({ "text": "Mine" }), Origin::User).unwrap();
    assert_eq!(v["by"], "you");
    let notes = logged(&s, id).notes;
    assert_eq!(
        notes
            .iter()
            .map(|n| (n.by, n.text.as_str()))
            .collect::<Vec<_>>(),
        [(NoteBy::Agent, "Corners lifted"), (NoteBy::You, "Mine")]
    );
}

#[test]
fn journal_note_with_an_entry_id_reaches_an_archived_job() {
    let d = dirs();
    let dir = d.config.path();
    write_archive(dir, 2025, &[cut_line("old", D2025, VINYL)]);
    let mut s = over(&d, &[cut_line("b", D2026, VINYL)]);
    let v = journal_note(
        &mut s,
        json!({ "entry_id": "old", "text": "Still sharp" }),
        Origin::Agent,
    )
    .unwrap();
    assert_eq!(v["entry_id"], "old");
    assert_eq!(v["document"], "Fox");
    assert_eq!(v["job_id"], serde_json::Value::Null);
    let old = read_all(dir).get("old").unwrap().clone();
    assert_eq!(note_texts(&old), ["Still sharp"]);
    assert_eq!(old.notes[0].by, NoteBy::Agent);
    // One in the log is found too.
    let v = journal_note(
        &mut s,
        json!({ "entry_id": "b", "text": "Fine" }),
        Origin::Agent,
    )
    .unwrap();
    assert_eq!(v["entry_id"], "b");
    assert_eq!(note_texts(&logged(&s, "b")), ["Fine"]);
}

#[test]
fn journal_note_without_a_job_goes_to_the_newest_logged_job() {
    let d = dirs();
    let mut s = over(
        &d,
        &[
            cut_line("late", "2026-12-10T10:00:00Z", VINYL),
            cut_line("early", "2026-12-01T10:00:00Z", VINYL),
        ],
    );
    let v = journal_note(&mut s, json!({ "text": "Later on" }), Origin::Agent).unwrap();
    assert_eq!(v["entry_id"], "late");
    assert_eq!(v["job_id"], serde_json::Value::Null);
    assert_eq!(note_texts(&logged(&s, "late")), ["Later on"]);

    let d = dirs();
    let mut s = over(&d, &[]);
    assert_eq!(
        invalid(journal_note(&mut s, json!({ "text": "x" }), Origin::Agent)),
        "No job to note yet: send one first, or pass entry_id from journal.list."
    );
}

#[test]
fn journal_note_refuses_empty_long_and_unknown() {
    let d = dirs();
    let dir = d.config.path();
    write_archive(dir, 2025, &[cut_line("old", D2025, VINYL)]);
    let mut s = over(
        &d,
        &[
            cut_line("a", D2026, VINYL),
            cut_line("gone", D2026, VINYL),
            removed_line("gone"),
        ],
    );
    let before = std::fs::read(cutlog::path(dir)).unwrap();
    let long = "x".repeat(MAX_NOTE_CHARS + 1);
    let cases = [
        (json!({ "text": "  " }), "Write a few words first."),
        (
            json!({ "text": long }),
            "A note can be at most 1000 characters.",
        ),
        (
            json!({ "entry_id": "old", "text": "" }),
            "Write a few words first.",
        ),
        (
            json!({ "entry_id": "nope", "text": "hi" }),
            "That job is not in the journal.",
        ),
        (
            json!({ "entry_id": "gone", "text": "hi" }),
            "That job was removed from the journal.",
        ),
        (json!({}), ""),
        (json!({ "entry_id": 5, "text": "hi" }), ""),
    ];
    for (params, want) in cases {
        let got = invalid(journal_note(&mut s, params.clone(), Origin::Agent));
        if !want.is_empty() {
            assert_eq!(got, want, "{params}");
        }
    }
    assert_eq!(std::fs::read(cutlog::path(dir)).unwrap(), before);
}

#[test]
fn journal_note_has_no_by_parameter() {
    let d = dirs();
    let dir = d.config.path();
    let mut s = over(&d, &[cut_line("a", D2026, VINYL)]);
    let before = std::fs::read(cutlog::path(dir)).unwrap();
    invalid(journal_note(
        &mut s,
        json!({ "text": "x", "by": "you" }),
        Origin::Agent,
    ));
    assert_eq!(std::fs::read(cutlog::path(dir)).unwrap(), before);
}

#[test]
fn journal_list_returns_notes_and_the_recipe() {
    let d = dirs();
    let mut s = over(
        &d,
        &[
            cut_line("a", D2026, VINYL),
            cut_line("b", "2026-12-10T10:00:00Z", VINYL),
        ],
    );
    s.pin_recipe(&logged(&s, "a"), "Fox again").unwrap();
    journal_note(
        &mut s,
        json!({ "entry_id": "a", "text": "Corners lifted" }),
        Origin::Agent,
    )
    .unwrap();
    let v = journal_list(&mut s, json!({})).unwrap();
    // The recipe sits at the top.
    assert_eq!(listed(&v), ["a", "b"]);
    assert_eq!(v["entries"][0]["recipe"], "Fox again");
    assert_eq!(v["entries"][0]["notes"][0]["by"], "agent");
    assert_eq!(v["entries"][0]["notes"][0]["text"], "Corners lifted");
    let note = v["entries"][0]["notes"][0].as_object().unwrap();
    let keys: Vec<&str> = note.keys().map(String::as_str).collect();
    assert_eq!(keys, ["at", "by", "text"]);
    assert_eq!(v["entries"][1]["recipe"], serde_json::Value::Null);
    assert_eq!(v["entries"][1]["notes"], json!([]));
}

#[test]
fn a_stale_archived_copy_still_pins_and_unpins() {
    let d = dirs();
    let dir = d.config.path();
    write_archive(dir, 2026, &[cut_line("a", D2026, VINYL)]);
    // Loaded with no recipe; then the log pins it.
    let stale = read_all(dir).get("a").unwrap().clone();
    let mut s = over(&d, &[cut_line("b", D2026, VINYL), recipe_line("a", "Fox")]);
    s.unpin_recipe(&stale).unwrap();
    assert_eq!(read_all(dir).get("a").unwrap().recipe, None);
    // Loaded with the recipe; then the log takes it off.
    s.pin_recipe(&stale, "Fox").unwrap();
    let pinned = read_all(dir).get("a").unwrap().clone();
    assert_eq!(pinned.recipe.as_deref(), Some("Fox"));
    s.unpin_recipe(&pinned).unwrap();
    assert_eq!(read_all(dir).get("a").unwrap().recipe, None);
    s.pin_recipe(&pinned, "Fox").unwrap();
    assert_eq!(
        read_all(dir).get("a").unwrap().recipe.as_deref(),
        Some("Fox")
    );
}
