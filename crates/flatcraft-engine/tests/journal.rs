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
