//! What only the person does with the material data, in the window: the
//! rating of a cut and of a force ladder, "Save as my setting", "Add a
//! result", deleting and hiding results, the blade in a machine and its
//! new-blade mark, the picker's Recent and "Tried on this machine", and
//! "Narrow it down". None of it is a registry command
//! (`materials_commands::gui_only_actions_have_no_command`).

use crate::common;

use std::sync::Arc;

use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_core::test_pattern::Ladder;
use flatcraft_engine::cutlog::{self, CANCELLED_NOT_RATED, CutEntry, JobEnd};
use flatcraft_engine::machines::{Machine, MachineId, Machines, Remembered, blade_cut_m};
use flatcraft_engine::materials::{
    self, ADD_NEEDS_MACHINE, AddedResult, Backing, CutValues, HiddenPoint, NOTHING_TO_NARROW,
    NarrowWhy, SETTING_NEEDS_WORKED, StepAnswer, Through, classify, narrow_ladder,
    recent_materials, tried_here,
};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::mapping::Mapping;
use flatcraft_materials::record::{BladeAge, CutResult, OwnRecord, RecordOrigin};
use flatcraft_materials::setting::SettingState;
use flatcraft_materials::{Database, Materials, OwnLayer, Timestamp, ValueSource};
use serde_json::json;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="50" height="50"/></svg>"#;
const VINYL: &str = "adhesive-vinyl-permanent";
const PAPER: &str = "copy-paper";
const CAMEO: &str = "silhouette-cameo-2";
const RATCHET: &str = "silhouette-ratchet";

/// The File Output machine (a Cameo 2 to the material data) every test
/// session has.
fn machine(s: &Session) -> MachineId {
    s.machines
        .for_profile("file-output-gpgl-cameo2")
        .unwrap()
        .id
        .clone()
}

/// A square on File Output, cutting adhesive vinyl.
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

fn newest(s: &Session) -> CutEntry {
    s.cut_log().entries.last().unwrap().clone()
}

fn setting(s: &Session, material: &str) -> SettingState {
    s.your_setting(material, &machine(s), None)
}

fn active(s: &Session, material: &str) -> (u8, u8, u32, Option<u8>) {
    match setting(s, material) {
        SettingState::Active(x) => (x.speed, x.force, x.passes, x.blade_depth),
        other => panic!("expected a setting for {material}, got {other:?}"),
    }
}

/// The own records of the log, oldest first.
fn records(s: &Session) -> Vec<OwnRecord> {
    s.cut_log().records().to_vec()
}

fn this_month() -> String {
    cutlog::now()[..7].to_string()
}

fn answer(step: u32, through: Through, backing: Option<Backing>) -> StepAnswer {
    StepAnswer {
        step,
        through,
        backing,
        something_else: false,
        blade_depth: None,
    }
}

#[test]
fn the_rating_table() {
    use Backing as B;
    use Through::*;
    assert_eq!(classify(No, None, false), CutResult::TooShallow);
    assert_eq!(classify(Places, Some(B::No), false), CutResult::TooShallow);
    assert_eq!(classify(Places, Some(B::Yes), false), CutResult::Other);
    assert_eq!(classify(Yes, Some(B::No), false), CutResult::Worked);
    assert_eq!(classify(Yes, Some(B::Yes), false), CutResult::TooDeep);
    assert_eq!(classify(Yes, Some(B::No), true), CutResult::Other);
}

#[test]
fn save_as_my_setting_makes_the_setting() {
    let d = dirs();
    let mut s = ready(&d);
    let m = machine(&s);
    assert_eq!(setting(&s, PAPER), SettingState::None);
    let v = CutValues {
        speed: 4,
        force: 14,
        passes: 2,
        blade_depth: Some(3),
    };
    let id = s
        .save_as_my_setting(
            PAPER,
            &m,
            v,
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
        )
        .unwrap();
    assert_eq!(active(&s, PAPER), (4, 14, 2, Some(3)));
    // Every fact a later exporter needs, the person's machine only in the
    // local part, no entry and no step.
    let all = records(&s);
    assert_eq!(all.len(), 1);
    let (r, l) = (&all[0].record, &all[0].local);
    assert_eq!(l.id, id);
    assert_eq!(r.origin, RecordOrigin::Saved);
    assert_eq!(r.schema, flatcraft_materials::SCHEMA);
    assert_eq!(r.app, env!("CARGO_PKG_VERSION"));
    assert_eq!((r.product.as_str(), r.type_id.as_str()), ("", PAPER));
    assert_eq!(r.reported_as, "Copy paper");
    assert_eq!(
        (r.machine.as_str(), r.mapping.as_str()),
        (CAMEO, "2026-11-30")
    );
    assert_eq!((r.blade.as_str(), r.blade_depth), (RATCHET, Some(3)));
    assert_eq!(r.blade_age, BladeAge::Unknown);
    assert_eq!(r.cut_intent, CutIntent::Through);
    assert_eq!(r.date, this_month());
    assert_eq!(r.cut.len(), 1);
    let c = &r.cut[0];
    assert_eq!((c.speed, c.force, c.passes), (4, 14, 2));
    assert_eq!(c.result, CutResult::Worked);
    assert_eq!((c.through.as_str(), c.backing.as_str()), ("", ""));
    assert_eq!(l.machine_id, m.0);
    assert_eq!(l.material, PAPER);
    assert_eq!((l.entry.as_deref(), l.step), (None, None));
    assert!(l.at.parse::<Timestamp>().is_ok(), "{}", l.at);
    assert!(!serde_json::to_string(r).unwrap().contains(&m.0));
    // A job on copy paper cuts with it at once.
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    let doc = &s.doc().document;
    let p = s.resolve_step(doc, doc.job.primary()).unwrap();
    assert_eq!((p.source, p.speed, p.force), (ValueSource::Setting, 4, 14));
    // Values the plotter cannot cut are refused, and nothing is written.
    let too_hard = CutValues { force: 40, ..v };
    let e = s
        .save_as_my_setting(
            PAPER,
            &m,
            too_hard,
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
        )
        .unwrap_err();
    assert!(e.contains("force must be from 1 to 33"), "{e}");
    let too_deep = CutValues {
        blade_depth: Some(11),
        ..v
    };
    let e = s
        .save_as_my_setting(
            PAPER,
            &m,
            too_deep,
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
        )
        .unwrap_err();
    assert!(e.contains("blade depth must be from 1 to 10"), "{e}");
    assert!(
        s.save_as_my_setting(
            "nope",
            &m,
            v,
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false }
        )
        .is_err()
    );
    assert_eq!(records(&s).len(), 1);
}

#[test]
fn a_worked_rating_becomes_the_setting_and_clears_equal_overrides_in_one_undo_step() {
    let d = dirs();
    let mut s = ready(&d);
    let first = u64::from(s.doc().document.job.primary().id.0);
    let other = import_svg(&mut s, "other", &SQUARE.replace("x=\"20\"", "x=\"120\""));
    let second = run(&mut s, "steps.add", json!({ "ids": [other] }))["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "job.set_material",
        json!({ "id": PAPER, "step": second }),
    );
    run(
        &mut s,
        "job.set_overrides",
        json!({ "step": first, "force": 12 }),
    );
    run(
        &mut s,
        "job.set_overrides",
        json!({ "step": second, "speed": 3, "force": 15 }),
    );
    let path = d.out.path().join("rated.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    run(&mut s, "job.send", json!({}));
    let e = newest(&s);
    assert_eq!(e.steps.len(), 2);
    assert_eq!(
        e.steps.iter().map(|st| st.step_id).collect::<Vec<_>>(),
        [Some(first as u32), Some(second as u32)],
        "freeze logs the document's step ids"
    );
    assert_eq!(e.steps[1].material_type, PAPER);
    // After the cut the person changed the second step's force by hand.
    run(
        &mut s,
        "job.set_overrides",
        json!({ "step": second, "force": 16 }),
    );
    let saved = s
        .record_rating(
            &e.id,
            &[
                answer(0, Through::Yes, Some(Backing::No)),
                answer(1, Through::Yes, Some(Backing::No)),
            ],
            "  crisp ",
            false,
        )
        .unwrap();
    assert!(saved.worked);
    assert_eq!(active(&s, VINYL).1, 12);
    assert_eq!(active(&s, PAPER).0, 3);
    assert_eq!(active(&s, PAPER).1, 15);
    // The overrides that still hold the rated values are gone; the force
    // changed by hand stays.
    let overrides = |s: &Session, id: u64| {
        let st = s
            .doc()
            .document
            .job
            .steps
            .iter()
            .find(|st| u64::from(st.id.0) == id)
            .unwrap()
            .clone();
        (st.speed, st.force, st.passes)
    };
    assert_eq!(overrides(&s, first), (None, None, None));
    assert_eq!(overrides(&s, second), (None, Some(16), None));
    assert!(s.doc().dirty);
    // Both steps come back with one undo.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(overrides(&s, first), (None, Some(12), None));
    assert_eq!(overrides(&s, second), (Some(3), Some(16), None));
    // The step resolves to the setting: the card shows "Your setting".
    run(&mut s, "edit.redo", json!({}));
    let doc = &s.doc().document;
    let p = s.resolve_step(doc, doc.job.primary()).unwrap();
    assert_eq!((p.source, p.force), (ValueSource::Setting, 12));
    // Every fact of the records: the answers, the step's own blade and
    // depth, the type, the month; the machine and time only locally.
    let all = records(&s);
    assert_eq!(all.len(), 2);
    for (i, own) in all.iter().enumerate() {
        let (r, l) = (&own.record, &own.local);
        let st = &e.steps[i];
        assert_eq!(r.origin, RecordOrigin::Send);
        assert_eq!(
            (r.machine.as_str(), r.mapping.as_str()),
            (CAMEO, "2026-11-30")
        );
        assert_eq!(r.blade, st.blade.clone().unwrap());
        assert_eq!(r.blade_depth, st.blade_depth);
        assert_eq!(r.blade_age, BladeAge::Unknown, "no new-blade mark");
        assert_eq!(r.date, e.date[..7]);
        assert_eq!(r.reported_as, st.material);
        let c = &r.cut[0];
        assert_eq!(
            (c.speed, c.force, c.passes),
            (st.speed, st.force, st.passes)
        );
        assert_eq!(c.result, CutResult::Worked);
        assert_eq!((c.through.as_str(), c.backing.as_str()), ("yes", "no"));
        assert_eq!(l.entry.as_deref(), Some(e.id.as_str()));
        assert_eq!(l.step, Some(i as u32));
        assert_eq!(l.machine_id, machine(&s).0);
        assert_eq!(l.note, "crisp");
    }
    assert_eq!(
        (all[0].record.type_id.as_str(), all[0].record.cut_intent),
        (VINYL, CutIntent::Kiss)
    );
    assert_eq!(
        (all[1].record.type_id.as_str(), all[1].record.cut_intent),
        (PAPER, CutIntent::Through)
    );
    // Rated again, too deep this time: it replaces the first rating, and
    // only "not asked" leaves the backing answer empty.
    let again = s
        .record_rating(
            &e.id,
            &[
                answer(0, Through::Yes, Some(Backing::Yes)),
                answer(1, Through::No, Some(Backing::Yes)),
            ],
            "",
            false,
        )
        .unwrap();
    assert!(!again.worked);
    let all = records(&s);
    assert_eq!(all.len(), 2);
    let cut = |i: usize| {
        let c = &all[i].record.cut[0];
        (c.result, c.through.clone(), c.backing.clone())
    };
    assert_eq!(cut(0), (CutResult::TooDeep, "yes".into(), "yes".into()));
    assert_eq!(cut(1), (CutResult::TooShallow, "no".into(), String::new()));
}

#[test]
fn a_rating_keeps_the_type_of_a_material_that_is_gone_and_refuses_a_job_that_did_not_finish() {
    let d = dirs();
    let mut s = ready(&d);
    let other = import_svg(&mut s, "other", &SQUARE.replace("x=\"20\"", "x=\"120\""));
    run(&mut s, "steps.add", json!({ "ids": [other] }));
    run(&mut s, "job.send", json!({}));
    // The first step's own material was deleted since: hand-made from the
    // logged entry.
    let file = d.config.path().join(cutlog::FILE);
    let mut e: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&file).unwrap().trim()).unwrap();
    e["steps"][0]["material_id"] = json!("own-glitter-0001");
    e["steps"][0]["material"] = json!("Glitter vinyl");
    std::fs::write(&file, format!("{e}\n")).unwrap();
    let id = e["id"].as_str().unwrap().to_string();
    let answers = [
        answer(0, Through::Yes, Some(Backing::No)),
        answer(1, Through::Yes, Some(Backing::No)),
    ];
    s.record_rating(&id, &answers, "", false).unwrap();
    let all = records(&s);
    assert_eq!(all.len(), 2, "one record per step");
    let first = all
        .iter()
        .find(|r| r.local.step == Some(0))
        .expect("the first step's record");
    let r = &first.record;
    assert_eq!((r.product.as_str(), r.type_id.as_str()), ("", VINYL));
    assert_eq!(r.cut_intent, CutIntent::Kiss);
    assert_eq!(first.local.material, "own-glitter-0001");
    // A job that did not finish is not rated at all.
    e["end"] = json!({ "state": "stopped" });
    std::fs::write(&file, format!("{e}\n")).unwrap();
    assert!(s.record_rating(&id, &answers, "", false).is_err());
    assert!(s.record_rating("nope", &answers, "", false).is_err());
}

#[test]
fn a_job_cancelled_on_the_plotter_is_never_rated() {
    let d = dirs();
    let mut s = ready(&d);
    run(&mut s, "job.send", json!({}));
    let done = newest(&s);
    // The same cut, done, is rateable: only the cancelled end refuses it.
    assert_eq!(done.rateable(), Ok(()));
    assert_eq!(
        s.cut_log().to_rate(VINYL).map(|e| e.id.clone()),
        Some(done.id.clone())
    );
    let file = d.config.path().join(cutlog::FILE);
    let mut e: serde_json::Value =
        serde_json::from_str(std::fs::read_to_string(&file).unwrap().trim()).unwrap();
    e["end"] = json!({ "state": "cancelled_at_plotter" });
    std::fs::write(&file, format!("{e}\n")).unwrap();
    let id = done.id.clone();
    let cancelled = newest(&s);
    assert_eq!(cancelled.end, Some(JobEnd::CancelledAtPlotter));
    assert_eq!(cancelled.rateable(), Err(CANCELLED_NOT_RATED));

    let answers = [answer(0, Through::Yes, Some(Backing::No))];
    assert_eq!(
        s.record_rating(&id, &answers, "", false).map(|_| ()),
        Err(CANCELLED_NOT_RATED.to_string())
    );
    assert_eq!(
        s.record_ladder(&id, 0, &[(12, Some(CutResult::Worked))], ""),
        Err(CANCELLED_NOT_RATED.to_string())
    );
    assert_eq!(newest(&s).rating, None, "nothing was rated");
    assert!(records(&s).is_empty(), "no result line was written");
    assert!(s.cut_log().to_rate(VINYL).is_none());
    // No registry command rates a cut, so an agent cannot rate it either
    // (`cut_log.rs`, `agents_cannot_write_the_log`).
}

/// A document holding only a force ladder of copy paper, `ladder`, on File
/// Output; sent. Returns the entry and the index of the ladder's first run.
fn cut_a_ladder(s: &mut Session, ladder: Option<Ladder>, narrow: bool) -> (CutEntry, u32) {
    let added = run(
        s,
        "materials.force_ladder",
        json!({ "id": PAPER, "narrow": narrow }),
    );
    if let Some(l) = ladder {
        run(
            s,
            "object.set_test_pattern",
            json!({ "id": added["id"], "ladder": { "start_force": l.start_force, "step": l.step, "count": l.count } }),
        );
    }
    let step = added["step"].as_u64().unwrap() as u32;
    run(s, "job.send", json!({}));
    let e = newest(s);
    let first = e
        .steps
        .iter()
        .position(|st| st.step_id == Some(step) && st.ladder.is_some())
        .unwrap() as u32;
    (e, first)
}

fn ladder_session(d: &Dirs) -> Session {
    let mut s = session(d);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    s
}

#[test]
fn ladder_squares_are_one_record_and_skips_are_not_stored() {
    let d = dirs();
    let mut s = ladder_session(&d);
    let l = Ladder {
        start_force: 4,
        step: 2,
        count: 7,
    };
    let (e, first) = cut_a_ladder(&mut s, Some(l), false);
    // The empty first step was left out: the ladder's first run is step 0.
    assert_eq!(first, 0);
    use CutResult::*;
    let squares = [
        (4, Some(TooShallow)),
        (6, None),
        (8, Some(TooShallow)),
        (10, Some(Worked)),
        (12, None),
        (14, Some(Worked)),
        (16, Some(TooDeep)),
    ];
    s.record_ladder(&e.id, first, &squares, "").unwrap();
    let all = records(&s);
    assert_eq!(all.len(), 1);
    let (r, loc) = (&all[0].record, &all[0].local);
    assert_eq!(r.origin, RecordOrigin::Ladder);
    assert_eq!(
        (loc.entry.as_deref(), loc.step),
        (Some(e.id.as_str()), Some(0))
    );
    let run0 = &e.steps[0];
    assert_eq!(
        (r.blade.as_str(), r.blade_depth),
        (RATCHET, run0.blade_depth)
    );
    assert_eq!(
        (r.type_id.as_str(), r.cut_intent),
        (PAPER, CutIntent::Through)
    );
    assert_eq!(
        (r.machine.as_str(), r.mapping.as_str()),
        (CAMEO, "2026-11-30")
    );
    assert_eq!(r.date, e.date[..7]);
    let cuts: Vec<_> = r
        .cut
        .iter()
        .map(|c| (c.force, c.result, c.through.as_str(), c.backing.as_str()))
        .collect();
    assert_eq!(
        cuts,
        [
            (4, TooShallow, "no", ""),
            (8, TooShallow, "no", ""),
            (10, Worked, "yes", "no"),
            (14, Worked, "yes", "no"),
            (16, TooDeep, "yes", "yes"),
        ]
    );
    assert!(
        r.cut
            .iter()
            .all(|c| c.speed == run0.speed && c.passes == run0.passes)
    );
    // A worked square feeds the fit, but makes no setting, and a ladder
    // whose first run is step 0 is no "last good cut".
    assert_eq!(setting(&s, PAPER), SettingState::None);
    assert!(s.cut_log().last_good(PAPER).is_none());
    // Rated again: it replaces the earlier record.
    s.record_ladder(&e.id, first, &[(10, Some(Worked))], "")
        .unwrap();
    let all = records(&s);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].record.cut.len(), 1);
    // A force the ladder has not, a run that is not its first, a step
    // that is no ladder and nothing rated are refused.
    assert!(
        s.record_ladder(&e.id, first, &[(5, Some(Worked))], "")
            .is_err()
    );
    assert!(
        s.record_ladder(&e.id, first + 1, &[(10, Some(Worked))], "")
            .is_err()
    );
    assert!(s.record_ladder(&e.id, first, &[(10, None)], "").is_err());
    // The ladder's runs cannot be rated with the two questions.
    let block = answer(first, Through::Yes, Some(Backing::No));
    assert!(s.record_rating(&e.id, &[block], "", false).is_err());
}

#[test]
fn added_results_feed_the_fit_only_and_also_save_makes_a_setting() {
    let d = dirs();
    let mut s = ready(&d);
    let m = machine(&s);
    let cameo = s.profiles.plotter("file-output-gpgl-cameo2").unwrap();
    let before = s.suggestion(PAPER, Some(&m), &cameo, None).unwrap();
    let added = AddedResult {
        material: PAPER.into(),
        machine: m.clone(),
        blade: None,
        blade_depth: Some(2),
        speed: 5,
        force: 12,
        passes: 1,
        through: Through::Yes,
        backing: Some(Backing::No),
        month: "2026-10".into(),
        also_my_setting: false,
    };
    s.add_result(added.clone()).unwrap();
    assert_eq!(setting(&s, PAPER), SettingState::None, "no setting");
    let after = s.suggestion(PAPER, Some(&m), &cameo, None).unwrap();
    assert_eq!(after.counts.own, before.counts.own + 1, "it feeds the fit");
    let all = records(&s);
    let (r, l) = (&all[0].record, &all[0].local);
    assert_eq!(r.origin, RecordOrigin::Added);
    assert_eq!(r.date, "2026-10");
    assert_eq!(
        (r.machine.as_str(), r.mapping.as_str()),
        (CAMEO, "2026-11-30")
    );
    assert_eq!((r.blade.as_str(), r.blade_depth), (RATCHET, Some(2)));
    assert_eq!(r.blade_age, BladeAge::Unknown);
    assert_eq!(
        (r.type_id.as_str(), r.cut_intent),
        (PAPER, CutIntent::Through)
    );
    let c = &r.cut[0];
    assert_eq!((c.speed, c.force, c.passes), (5, 12, 1));
    assert_eq!(c.result, CutResult::Worked);
    assert_eq!((c.through.as_str(), c.backing.as_str()), ("yes", "no"));
    assert_eq!(
        (l.machine_id.as_str(), l.entry.as_deref()),
        (m.0.as_str(), None)
    );
    // "Also save as my setting" writes a second, saved record.
    s.add_result(AddedResult {
        force: 13,
        also_my_setting: true,
        ..added.clone()
    })
    .unwrap();
    let all = records(&s);
    assert_eq!(all.len(), 3);
    assert_eq!(all[2].record.origin, RecordOrigin::Saved);
    assert_eq!(all[2].record.date, "2026-10");
    assert_eq!(
        all[2].local.same_cut_as.as_deref(),
        Some(all[1].local.id.as_str())
    );
    assert_eq!(active(&s, PAPER), (5, 13, 1, Some(2)));
    // One cut, two records: the fit sees it once.
    let own = |s: &Session| {
        s.suggestion(PAPER, Some(&m), &cameo, None)
            .unwrap()
            .counts
            .own
    };
    assert_eq!(own(&s), before.counts.own + 2, "two cuts, not three");
    let forces = |s: &Session| {
        let d = materials::detail(s, PAPER, Some(&m)).unwrap();
        let mut f: Vec<u8> = d
            .cuts
            .iter()
            .filter(|c| c.own)
            .map(|c| c.raw.force)
            .collect();
        f.sort();
        f
    };
    assert_eq!(forces(&s), [12, 13]);
    // A cut that did not work is no setting; a bad month and values out of
    // range are refused.
    let shallow = AddedResult {
        through: Through::No,
        backing: None,
        also_my_setting: true,
        ..added.clone()
    };
    assert_eq!(s.add_result(shallow), Err(SETTING_NEEDS_WORKED.into()));
    for month in ["2026-13", "Oct 2026", "2026-1"] {
        let bad = AddedResult {
            month: month.into(),
            ..added.clone()
        };
        assert!(s.add_result(bad).is_err(), "{month}");
    }
    let fast = AddedResult {
        speed: 11,
        ..added.clone()
    };
    assert!(s.add_result(fast).is_err());
    // The blade depth is checked like the rest: the ratchet blade has
    // depths 1 to 10.
    for depth in [0, 11] {
        let deep = AddedResult {
            blade_depth: Some(depth),
            ..added.clone()
        };
        assert!(s.add_result(deep).unwrap_err().contains("from 1 to 10"));
    }
    assert_eq!(records(&s).len(), 3);
    // Without the added record the saved one carries the cut.
    let added_id = records(&s)[1].local.id.clone();
    s.remove_result(&added_id).unwrap();
    assert_eq!(own(&s), before.counts.own + 2);
    assert_eq!(forces(&s), [12, 13]);
}

#[test]
fn add_result_is_refused_for_an_export_machine() {
    let d = dirs();
    let mut s = ready(&d);
    let cricut = MachineId("m-00000000c41c0700".into());
    s.machines.list.push(Machine {
        id: cricut.clone(),
        name: "Cricut".into(),
        profile_id: "cricut-design-space-svg".into(),
        save_to: None,
        remembered: Remembered::default(),
        job_files: None,
        blade: None,
        new_blade_at: None,
        tools: Vec::new(),
        pen_in: None,
        serial: None,
        needs_reset: false,
        eject: None,
        zero: Default::default(),
    });
    let r = AddedResult {
        material: PAPER.into(),
        machine: cricut.clone(),
        blade: None,
        blade_depth: None,
        speed: 5,
        force: 12,
        passes: 1,
        through: Through::Yes,
        backing: Some(Backing::No),
        month: "2026-10".into(),
        also_my_setting: false,
    };
    assert_eq!(s.add_result(r), Err(ADD_NEEDS_MACHINE.into()));
    let v = CutValues {
        speed: 5,
        force: 12,
        passes: 1,
        blade_depth: None,
    };
    assert_eq!(
        s.save_as_my_setting(
            PAPER,
            &cricut,
            v,
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false }
        ),
        Err(ADD_NEEDS_MACHINE.into())
    );
    assert_eq!(setting(&s, PAPER), SettingState::None);
    assert!(s.your_setting(PAPER, &cricut, None) == SettingState::None);
    assert!(records(&s).is_empty());
}

#[test]
fn leaving_the_setting_record_out_of_the_fit_keeps_it_and_deleting_ends_it() {
    let d = dirs();
    let mut s = ready(&d);
    let m = machine(&s);
    let v = CutValues {
        speed: 5,
        force: 11,
        passes: 1,
        blade_depth: Some(2),
    };
    let id = s
        .save_as_my_setting(
            PAPER,
            &m,
            v,
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
        )
        .unwrap();
    let cameo = s.profiles.plotter("file-output-gpgl-cameo2").unwrap();
    let own_count = |s: &Session| {
        s.suggestion(PAPER, Some(&m), &cameo, None)
            .unwrap()
            .counts
            .own
    };
    assert_eq!(own_count(&s), 1);
    let revision = s.materials.revision;
    let point = HiddenPoint::Own {
        record_id: id.clone(),
        cut: 0,
    };
    s.set_hidden(point.clone(), true).unwrap();
    assert!(s.materials.revision > revision);
    assert!(s.materials.data.own.hidden.own.contains(&(id.clone(), 0)));
    assert!(
        OwnLayer::load(d.config.path())
            .hidden
            .own
            .contains(&(id.clone(), 0)),
        "hidden.toml holds it"
    );
    assert_eq!(active(&s, PAPER).1, 11, "hidden, but still the setting");
    let detail = materials::detail(&s, PAPER, Some(&m)).unwrap();
    assert_eq!(detail.hidden, 1, "hidden points stay in the count");
    s.set_hidden(point, false).unwrap();
    assert!(s.materials.data.own.hidden.own.is_empty());
    // Points that are not there are refused.
    let gone = HiddenPoint::Own {
        record_id: id.clone(),
        cut: 1,
    };
    assert!(s.set_hidden(gone, true).is_err());
    let report = HiddenPoint::Report {
        file_id: "no/such/report".into(),
        cut: 0,
    };
    assert!(s.set_hidden(report, true).is_err());
    // Deleting the record ends the setting.
    s.remove_result(&id).unwrap();
    assert_eq!(setting(&s, PAPER), SettingState::None);
    assert!(records(&s).is_empty());
    assert!(
        std::fs::read_to_string(d.config.path().join(cutlog::FILE))
            .unwrap()
            .contains("\"result_removed\"")
    );
    // A rating of a cut is not deleted: it is rated again.
    run(&mut s, "job.send", json!({}));
    let e = newest(&s);
    s.record_rating(
        &e.id,
        &[answer(0, Through::Yes, Some(Backing::No))],
        "",
        false,
    )
    .unwrap();
    let rated = records(&s)[0].local.id.clone();
    assert!(s.remove_result(&rated).is_err());
    assert!(s.remove_result("nope").is_err());
}

#[test]
fn the_new_blade_mark_starts_the_blade_age_again() {
    let d = dirs();
    let mut s = ready(&d);
    let m = machine(&s);
    let blade_m = |s: &Session| blade_cut_m(&s.cut_log(), s.machines.get(&m).unwrap(), None);
    assert_eq!(blade_m(&s), None, "no mark yet: the age is not known");
    s.mark_new_blade(&m, None).unwrap();
    let mark = s.machines.get(&m).unwrap().new_blade_at.clone().unwrap();
    assert!(mark.parse::<Timestamp>().is_ok(), "{mark}");
    let stored = Machines::read(d.config.path()).unwrap();
    assert_eq!(
        stored.get(&m).unwrap().new_blade_at.as_deref(),
        Some(mark.as_str())
    );
    assert_eq!(blade_m(&s), Some(0.0));
    run(&mut s, "job.send", json!({}));
    let first = newest(&s);
    assert!(blade_m(&s).unwrap() > 0.0);
    // The rating's tick: the cut keeps the age it had, the blade is new.
    run(&mut s, "job.send", json!({}));
    let second = newest(&s);
    assert!(second.blade_cut_m.unwrap() > 0.0);
    s.record_rating(
        &second.id,
        &[answer(0, Through::Yes, Some(Backing::No))],
        "",
        true,
    )
    .unwrap();
    assert_eq!(records(&s)[0].record.blade_age, BladeAge::Under10);
    assert_eq!(blade_m(&s), Some(0.0));
    assert!(first.blade_cut_m.is_some());
    let unknown = MachineId("m-gone".into());
    assert!(s.mark_new_blade(&unknown, None).is_err());
    // A mark that cannot be noted after the rating was written: the rating
    // is saved, with a warning.
    run(&mut s, "job.send", json!({}));
    let third = newest(&s);
    s.machines.list.retain(|x| x.id != m);
    let saved = s
        .record_rating(
            &third.id,
            &[answer(0, Through::Yes, Some(Backing::No))],
            "",
            true,
        )
        .unwrap();
    assert!(saved.worked);
    assert_eq!(
        saved.warning.as_deref(),
        Some("The new blade was not noted: That machine is gone.")
    );
    assert!(
        records(&s)
            .iter()
            .any(|r| r.local.entry.as_deref() == Some(third.id.as_str()))
    );
}

#[test]
fn a_second_blade_can_be_picked_only_from_the_machine_file() {
    let d = dirs();
    let mut s = ready(&d);
    let m = machine(&s);
    // A Cameo 2 that takes two blades.
    let mut db = (*Database::shipped()).clone();
    db.machines
        .get_mut(CAMEO)
        .unwrap()
        .blades
        .push("silhouette-premium".into());
    let own = s.materials.data.own.clone();
    s.replace_materials(Materials::new(vec![Arc::new(db)], own));
    assert!(s.put_tool_in(&m, "kitchen-knife").is_err());
    assert_eq!(s.machines.get(&m).unwrap().blade, None);
    assert_eq!(s.machine_blade(&m).as_deref(), Some(RATCHET));
    let v = CutValues {
        speed: 5,
        force: 9,
        passes: 1,
        blade_depth: Some(1),
    };
    s.save_as_my_setting(
        VINYL,
        &m,
        v,
        flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
    )
    .unwrap();
    assert_eq!(active(&s, VINYL).1, 9);
    // The other blade: the setting was made with the ratchet blade, so it
    // is no setting for this one, and the job resolves without it.
    s.put_tool_in(&m, "silhouette-premium").unwrap();
    assert_eq!(
        Machines::read(d.config.path())
            .unwrap()
            .get(&m)
            .unwrap()
            .blade
            .as_deref(),
        Some("silhouette-premium")
    );
    assert_eq!(setting(&s, VINYL), SettingState::None);
    let resolved = |s: &Session| {
        let doc = &s.doc().document;
        s.resolve_step(doc, doc.job.primary()).unwrap().source
    };
    assert_ne!(resolved(&s), ValueSource::Setting);
    // A setting saved now names that blade. Nothing is known about vinyl
    // with it, so the person typed the force.
    s.save_as_my_setting(
        VINYL,
        &m,
        CutValues { force: 7, ..v },
        flatcraft_engine::materials::SaveFrom::Job { force_typed: true },
    )
    .unwrap();
    assert_eq!(records(&s)[1].record.blade, "silhouette-premium");
    assert_eq!(active(&s, VINYL).1, 7);
    // The ratchet blade back in: its own setting again.
    s.put_tool_in(&m, RATCHET).unwrap();
    assert_eq!(active(&s, VINYL).1, 9);
    assert_eq!(resolved(&s), ValueSource::Setting);
}

#[test]
fn recent_lists_five_distinct_materials_newest_first() {
    let d = dirs();
    // An own product linked to ORACAL 651 (EU): it counts as that one.
    let own = d.config.path().join(flatcraft_materials::own::OWN_DIR);
    std::fs::create_dir_all(own.join("products")).unwrap();
    std::fs::write(
        own.join("products/own-oracal-1a2b.toml"),
        "id = \"own-oracal-1a2b\"\ntype = \"adhesive-vinyl-permanent\"\nbrand = \"Orafol\"\nproduct = \"Oracal 651\"\nregion = \"EU\"\n",
    )
    .unwrap();
    std::fs::write(
        own.join("links.toml"),
        "own-oracal-1a2b = \"orafol-oracal-651-eu\"\n",
    )
    .unwrap();
    let mut s = ready(&d);
    assert!(recent_materials(&s, 5).is_empty());
    for id in [
        "own-oracal-1a2b",
        PAPER,
        "vellum",
        "kraft-paper",
        "cardstock-light",
        "cardstock-heavy",
        PAPER,
    ] {
        run(&mut s, "job.set_material", json!({ "id": id }));
        run(&mut s, "job.send", json!({}));
    }
    assert_eq!(
        recent_materials(&s, 5),
        [
            PAPER,
            "cardstock-heavy",
            "cardstock-light",
            "kraft-paper",
            "vellum"
        ]
    );
    assert_eq!(
        recent_materials(&s, 10).last().map(String::as_str),
        Some("orafol-oracal-651-eu"),
        "a linked own product is its shipped one"
    );
    // The picker's "cut before" reads the same: the shipped product was
    // cut, as the own one.
    assert!(
        s.cut_log()
            .has_cut(&s.materials.data, "orafol-oracal-651-eu")
    );
    // "Tried on this machine": own worked cuts here, newest first.
    let m = machine(&s);
    assert!(tried_here(&s, &m).is_empty());
    let v = CutValues {
        speed: 5,
        force: 9,
        passes: 1,
        blade_depth: Some(1),
    };
    s.save_as_my_setting(
        "own-oracal-1a2b",
        &m,
        v,
        flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
    )
    .unwrap();
    s.save_as_my_setting(
        "vellum",
        &m,
        v,
        flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
    )
    .unwrap();
    assert_eq!(tried_here(&s, &m), ["vellum", "orafol-oracal-651-eu"]);
    let other = MachineId("m-0000000000000002".into());
    assert!(tried_here(&s, &other).is_empty());
    // A newer cut of the own product on another machine does not move it
    // up here: the order is this machine's.
    let mut twin = s.machines.get(&m).unwrap().clone();
    twin.id = other.clone();
    twin.name = "Second Cameo".into();
    s.machines.list.push(twin);
    s.save_as_my_setting(
        "own-oracal-1a2b",
        &other,
        v,
        flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
    )
    .unwrap();
    assert_eq!(tried_here(&s, &m), ["vellum", "orafol-oracal-651-eu"]);
    assert_eq!(tried_here(&s, &other), ["orafol-oracal-651-eu"]);
}

#[test]
fn narrow_it_down_after_a_rated_wide_ladder() {
    let d = dirs();
    let mut s = ladder_session(&d);
    let m = machine(&s);
    // Nothing to narrow before a ladder is rated.
    assert_eq!(narrow_ladder(&s, PAPER, &m), Err(NarrowWhy::NoRatedLadder));
    assert_eq!(narrow_ladder(&s, "nope", &m), Err(NarrowWhy::NoData));
    let refused = s
        .execute(
            "materials.force_ladder",
            json!({ "id": PAPER, "narrow": true }),
            Origin::User,
        )
        .unwrap_err();
    assert_eq!(refused, CommandError::Refused(NOTHING_TO_NARROW.into()));
    let wide = Ladder {
        start_force: 1,
        step: 2,
        count: 7,
    };
    let (e, first) = cut_a_ladder(&mut s, Some(wide), false);
    use CutResult::*;
    let squares = [
        (1, Some(TooShallow)),
        (3, Some(TooShallow)),
        (5, Some(Worked)),
        (7, Some(Worked)),
        (9, Some(Worked)),
        (11, Some(Worked)),
        (13, Some(Worked)),
    ];
    s.record_ladder(&e.id, first, &squares, "").unwrap();
    let cameo = s.profiles.plotter("file-output-gpgl-cameo2").unwrap();
    let sug = s.suggestion(PAPER, Some(&m), &cameo, None).unwrap();
    assert!(sug.wide, "{sug:?}");
    // Step 1 around the edge the cuts say less about.
    let edges = sug.edges;
    let edge = if edges.s_l >= edges.s_u {
        edges.m_l
    } else {
        edges.m_u
    };
    let machine_file = s.materials.data.machine(CAMEO).unwrap();
    let force = Mapping::force(machine_file.force.as_ref().unwrap()).unwrap();
    let unit = force.inverse(edge.exp()).unit;
    let narrow = narrow_ladder(&s, PAPER, &m).expect("a ladder to narrow it down");
    assert_eq!((narrow.step, narrow.count), (1, 7), "{narrow:?}");
    assert!(narrow.forces().contains(&unit), "{narrow:?} around {unit}");
    // The command adds exactly that ladder. Rated, that edge is known
    // well; then the other edge is the less certain one, and once it was
    // narrowed too there is nothing left to narrow.
    let (e2, first2) = cut_a_ladder(&mut s, None, true);
    assert_eq!(e2.steps[first2 as usize].ladder, Some(narrow));
    let upper = edge == edges.m_u;
    assert!(upper, "the cuts said nothing about too deep: {edges:?}");
    let squares = |l: Ladder, edge_unit: u8, upper: bool| -> Vec<(u8, Option<CutResult>)> {
        l.forces()
            .into_iter()
            .map(|f| {
                let r = match (upper, f < edge_unit) {
                    (true, true) | (false, false) => Worked,
                    (true, false) => TooDeep,
                    (false, true) => TooShallow,
                };
                (f, Some(r))
            })
            .collect()
    };
    s.record_ladder(&e2.id, first2, &squares(narrow, unit, true), "")
        .unwrap();
    let sug = s.suggestion(PAPER, Some(&m), &cameo, None).unwrap();
    assert!(sug.edges.s_l > sug.edges.s_u, "{:?}", sug.edges);
    let lower = force.inverse(sug.edges.m_l.exp()).unit;
    let second = narrow_ladder(&s, PAPER, &m).expect("the lower edge next");
    assert_eq!(second.step, 1);
    assert!(
        second.forces().contains(&lower),
        "{second:?} around {lower}"
    );
    let (e3, first3) = cut_a_ladder(&mut s, None, true);
    assert_eq!(e3.steps[first3 as usize].ladder, Some(second));
    s.record_ladder(&e3.id, first3, &squares(second, lower, false), "")
        .unwrap();
    assert_eq!(narrow_ladder(&s, PAPER, &m), Err(NarrowWhy::EdgeNarrowed));
}

/// A worked rating clears equal overrides only where the rated values are
/// still the setting: not on a step that cuts another material now, not
/// while another blade is in the machine. A blade depth outside the
/// blade's range is refused.
#[test]
fn a_worked_rating_keeps_overrides_of_another_material_or_blade() {
    let d = dirs();
    let mut s = ready(&d);
    let m = machine(&s);
    let mut db = (*Database::shipped()).clone();
    db.machines
        .get_mut(CAMEO)
        .unwrap()
        .blades
        .push("silhouette-premium".into());
    let own = s.materials.data.own.clone();
    s.replace_materials(Materials::new(vec![Arc::new(db)], own));
    run(&mut s, "job.set_overrides", json!({ "force": 12 }));
    let path = d.out.path().join("guard.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    run(&mut s, "job.send", json!({}));
    let e = newest(&s);
    let worked = [answer(0, Through::Yes, Some(Backing::No))];
    let force = |s: &Session| s.doc().document.job.primary().force;
    // Another material now, with force 12 set again by hand.
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    run(&mut s, "job.set_overrides", json!({ "force": 12 }));
    s.record_rating(&e.id, &worked, "", false).unwrap();
    assert_eq!(force(&s), Some(12));
    // The vinyl again, but another blade in the machine.
    run(&mut s, "job.set_material", json!({ "id": VINYL }));
    run(&mut s, "job.set_overrides", json!({ "force": 12 }));
    s.put_tool_in(&m, "silhouette-premium").unwrap();
    s.record_rating(&e.id, &worked, "", false).unwrap();
    assert_eq!(force(&s), Some(12));
    // The ratchet blade back: the override goes.
    s.put_tool_in(&m, RATCHET).unwrap();
    s.record_rating(&e.id, &worked, "", false).unwrap();
    assert_eq!(force(&s), None);
    // A depth the ratchet blade does not have is refused.
    let deep = StepAnswer {
        blade_depth: Some(12),
        ..worked[0]
    };
    let err = s.record_rating(&e.id, &[deep], "", false).unwrap_err();
    assert!(err.contains("from 1 to 10"), "{err}");
}

/// An own type nobody knows anything about: no start values on any
/// machine, so FlatCraft has only the plotter's lowest values for it.
fn mystery_foil(s: &mut Session, d: &Dirs) -> &'static str {
    let types = d
        .config
        .path()
        .join(flatcraft_materials::own::OWN_DIR)
        .join("types");
    std::fs::create_dir_all(&types).unwrap();
    std::fs::write(
        types.join("own-mystery-foil.toml"),
        "id = \"own-mystery-foil\"\nname = \"Mystery foil\"\ngroup = \"other\"\n\
         cut_intent = \"kiss\"\nbacking = true\ncut_from_back = false\nmat_tack = \"light\"\n\
         overcut_mm = 0.5\ncorner_mode = \"Arc\"\ntrack_enhancing = false\n\
         reverse_alternate_passes = false\ntips = \"\"\n",
    )
    .unwrap();
    s.reload_materials();
    "own-mystery-foil"
}

/// Task 7 carry: "Save as my setting" never keeps values FlatCraft made
/// up. Without any data on the machine it takes the job's values only
/// when the person typed the force; the engine refuses it, not only the
/// dimmed button.
#[test]
fn save_as_my_setting_refuses_invented_values() {
    let d = dirs();
    let mut s = ready(&d);
    let m = machine(&s);
    let foil = mystery_foil(&mut s, &d);
    let v = CutValues {
        speed: 1,
        force: 1,
        passes: 1,
        blade_depth: None,
    };
    let job = |force_typed| materials::SaveFrom::Job { force_typed };
    assert_eq!(
        s.save_as_my_setting(foil, &m, v, job(false)),
        Err(materials::NOTHING_TO_SAVE.to_string())
    );
    assert!(records(&s).is_empty(), "nothing written");
    assert!(!materials::NOTHING_TO_SAVE.contains('\u{2014}'));
    // A force the person typed is theirs.
    let typed = CutValues { force: 9, ..v };
    s.save_as_my_setting(foil, &m, typed, job(true)).unwrap();
    assert_eq!(active(&s, foil).1, 9);
    // A material with data saves the job's values as they are.
    s.save_as_my_setting(PAPER, &m, CutValues { force: 12, ..v }, job(false))
        .unwrap();
    assert_eq!(active(&s, PAPER).1, 12);
}

/// Ruling "one cut counts once": a rated ladder square saved as the
/// setting is the same cut as the square, so the fit counts it once.
#[test]
fn a_saved_ladder_square_counts_once_in_the_fit() {
    let d = dirs();
    let mut s = ladder_session(&d);
    let (e, first) = cut_a_ladder(&mut s, None, false);
    let forces: Vec<u8> = e
        .steps
        .iter()
        .filter(|st| st.ladder.is_some())
        .map(|st| st.force)
        .collect();
    let squares: Vec<(u8, Option<CutResult>)> = forces
        .iter()
        .map(|f| (*f, Some(CutResult::Worked)))
        .collect();
    s.record_ladder(&e.id, first, &squares, "").unwrap();
    let m = machine(&s);
    let cameo = s.profiles.plotter("file-output-gpgl-cameo2").unwrap();
    let before = s.suggestion(PAPER, Some(&m), &cameo, None).unwrap();
    let ladder = records(&s)[0].local.id.clone();
    let square = &e.steps[first as usize];
    let v = CutValues {
        speed: square.speed,
        force: square.force,
        passes: square.passes,
        blade_depth: square.blade_depth,
    };
    s.save_as_my_setting(
        PAPER,
        &m,
        v,
        materials::SaveFrom::Cut {
            record: ladder.clone(),
        },
    )
    .unwrap();
    assert_eq!(active(&s, PAPER).1, square.force, "it is the setting");
    let saved = records(&s).into_iter().last().unwrap();
    assert_eq!(saved.local.same_cut_as.as_deref(), Some(ladder.as_str()));
    let after = s.suggestion(PAPER, Some(&m), &cameo, None).unwrap();
    assert_eq!(after.counts.own, before.counts.own, "counted once");
}

/// Rating the ladder again replaces its record, and a square saved as
/// your setting still names it: that cut still counts once in the fit.
#[test]
fn a_re_rated_ladder_keeps_its_saved_square_counted_once() {
    let d = dirs();
    let mut s = ladder_session(&d);
    let (e, first) = cut_a_ladder(&mut s, None, false);
    let squares: Vec<(u8, Option<CutResult>)> = e
        .steps
        .iter()
        .filter(|st| st.ladder.is_some())
        .map(|st| (st.force, Some(CutResult::Worked)))
        .collect();
    s.record_ladder(&e.id, first, &squares, "").unwrap();
    let m = machine(&s);
    let cameo = s.profiles.plotter("file-output-gpgl-cameo2").unwrap();
    let before = s.suggestion(PAPER, Some(&m), &cameo, None).unwrap();
    let ladder = records(&s)[0].local.id.clone();
    let square = &e.steps[first as usize];
    let v = CutValues {
        speed: square.speed,
        force: square.force,
        passes: square.passes,
        blade_depth: square.blade_depth,
    };
    s.save_as_my_setting(PAPER, &m, v, materials::SaveFrom::Cut { record: ladder })
        .unwrap();
    // The same squares rated again, with a note this time.
    s.record_ladder(&e.id, first, &squares, "second look")
        .unwrap();
    let all = records(&s);
    let rated = all
        .iter()
        .find(|r| r.record.origin == RecordOrigin::Ladder)
        .expect("the ladder's record");
    assert_eq!(rated.local.note, "second look", "the new rating");
    let saved = all
        .iter()
        .find(|r| r.record.origin == RecordOrigin::Saved)
        .expect("the saved square");
    assert_eq!(
        saved.local.same_cut_as.as_deref(),
        Some(rated.local.id.as_str()),
        "it still names the ladder's record"
    );
    let after = s.suggestion(PAPER, Some(&m), &cameo, None).unwrap();
    assert_eq!(after.counts.own, before.counts.own, "counted once");
}

/// The rest of a step that cut a force ladder (the pattern's other lines)
/// is rated in the ladder's grid, never with the two questions: the
/// dialog never asks about it, and the engine refuses it too.
#[test]
fn the_rest_of_a_ladder_step_takes_no_two_questions() {
    let d = dirs();
    let mut s = ladder_session(&d);
    let (mut e, first) = cut_a_ladder(&mut s, None, false);
    // The same job with the pattern's other lines in a step before the
    // runs, as a pattern with more than the ladder cuts it.
    let mut rest = e.steps[first as usize].clone();
    rest.ladder = None;
    e.steps.insert(first as usize, rest);
    e.id = "with-the-rest".into();
    cutlog::append(d.config.path(), &e).unwrap();
    assert!(e.of_a_ladder(first as usize));
    let block = answer(first, Through::Yes, Some(Backing::No));
    assert_eq!(
        s.record_rating(&e.id, &[block], "", false),
        Err(materials::LADDER_STEP_NOT_RATED.into())
    );
    assert!(records(&s).is_empty(), "nothing saved");
    // Its runs are rated in the grid, from the first one.
    s.record_ladder(
        &e.id,
        first + 1,
        &[(e.steps[first as usize + 1].force, Some(CutResult::Worked))],
        "",
    )
    .unwrap();
}

/// A re-rated ladder keeps its record id, but its cut list can change.
/// A square left out of the fit stays left out, at its new place, and a
/// square that is skipped now takes its hide with it.
#[test]
fn a_re_rated_ladder_keeps_its_hidden_squares() {
    let d = dirs();
    let mut s = ladder_session(&d);
    let (e, first) = cut_a_ladder(&mut s, None, false);
    let forces: Vec<u8> = e
        .steps
        .iter()
        .filter(|st| st.ladder.is_some())
        .map(|st| st.force)
        .collect();
    assert!(forces.len() >= 4, "{forces:?}");
    let all: Vec<(u8, Option<CutResult>)> = forces
        .iter()
        .map(|f| (*f, Some(CutResult::Worked)))
        .collect();
    s.record_ladder(&e.id, first, &all, "").unwrap();
    let id = records(&s)[0].local.id.clone();
    let hide = |s: &mut Session, cut| {
        let point = HiddenPoint::Own {
            record_id: id.clone(),
            cut,
        };
        s.set_hidden(point, true).unwrap();
    };
    // The first square and the third one are left out of the fit.
    hide(&mut s, 0);
    hide(&mut s, 2);
    // Rated again with the first square skipped: the third is cut 1 now.
    let mut again = all.clone();
    again[0].1 = None;
    s.record_ladder(&e.id, first, &again, "").unwrap();
    let rated = records(&s)
        .into_iter()
        .find(|r| r.record.origin == RecordOrigin::Ladder)
        .unwrap();
    assert_eq!(rated.local.id, id, "the same record");
    assert_eq!(rated.record.cut[1].force, forces[2]);
    let hidden: Vec<(String, usize)> = s.materials.data.own.hidden.own.iter().cloned().collect();
    assert_eq!(hidden, [(id.clone(), 1)], "the hide follows its square");
}

/// A cut log entry's rating lists the result of each rated step: a block
/// of the two questions at its own step, and each rated ladder square at
/// the run of its force; skipped squares give nothing.
#[test]
fn an_entry_rating_lists_each_rated_step_and_square() {
    let d = dirs();
    let mut s = ladder_session(&d);
    import_svg(&mut s, "square", SQUARE);
    let (e, first) = cut_a_ladder(&mut s, None, false);
    let block = (0..e.steps.len())
        .find(|i| !e.of_a_ladder(*i) && e.steps[*i].tool == flatcraft_core::document::Tool::Blade)
        .expect("the square's step") as u32;
    let runs: Vec<(u32, u8)> = e
        .steps
        .iter()
        .enumerate()
        .filter(|(_, st)| st.ladder.is_some())
        .map(|(i, st)| (i as u32, st.force))
        .collect();
    assert!(runs.len() >= 3);
    s.record_rating(
        &e.id,
        &[answer(block, Through::Yes, Some(Backing::Yes))],
        "",
        false,
    )
    .unwrap();
    s.record_ladder(
        &e.id,
        first,
        &[
            (runs[0].1, Some(CutResult::TooShallow)),
            (runs[1].1, None),
            (runs[2].1, Some(CutResult::Worked)),
        ],
        "squares look fine",
    )
    .unwrap();
    let log = s.cut_log();
    let r = log.get(&e.id).unwrap().rating.clone().unwrap();
    let mut want = vec![
        (block, CutResult::TooDeep),
        (runs[0].0, CutResult::TooShallow),
        (runs[2].0, CutResult::Worked),
    ];
    want.sort_by_key(|(i, _)| *i);
    assert_eq!(r.steps, want);
    assert_eq!(r.note, "squares look fine");
    // The square's step was rated, so the Job card recalls this cut.
    assert_eq!(
        log.last_time(PAPER).map(|x| x.id.as_str()),
        Some(e.id.as_str())
    );
}

/// An export to another app's file can be rated, but the other app set
/// its values: a Worked rating is no setting, never the "last good cut"
/// and leaves the document's values set by hand alone.
#[test]
fn a_worked_export_rating_changes_no_setting_and_no_override() {
    let d = dirs();
    // A Cricut export machine that saves into the out folder, next to
    // File Output.
    let mut m = Machines::seeded(Some(d.out.path().to_path_buf()));
    let preset = flatcraft_device::PresetInfo {
        id: "cricut-design-space-svg".into(),
        name: "Cricut".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let cricut = m.add(&preset, true);
    let export = m.list.iter_mut().find(|x| x.id == cricut).unwrap();
    export.save_to = Some(flatcraft_engine::machines::SaveTo::Remember(Some(
        d.out.path().to_path_buf(),
    )));
    m.save(d.config.path()).unwrap();
    let profiles = flatcraft_device::ProfileStore::load(d.config.path()).unwrap();
    let mut s = Session::new(
        profiles,
        flatcraft_engine::prefs::Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    );
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_material", json!({ "id": VINYL }));
    let first = u64::from(s.doc().document.job.primary().id.0);
    run(
        &mut s,
        "job.set_overrides",
        json!({ "step": first, "force": 21 }),
    );
    let path = d.out.path().join("export.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    run(&mut s, "job.send", json!({ "machine_id": cricut.0 }));
    let e = newest(&s);
    assert_eq!(e.plotter_id, "cricut-design-space-svg");
    let saved = s
        .record_rating(
            &e.id,
            &[answer(0, Through::Yes, Some(Backing::No))],
            "",
            false,
        )
        .unwrap();
    assert!(!saved.worked, "an export is no setting");
    assert_eq!(records(&s).len(), 1, "the rating is kept in the log");
    assert_eq!(setting(&s, VINYL), SettingState::None);
    assert!(
        s.cut_log().last_good(VINYL).is_none(),
        "never the last good cut"
    );
    let force = s.doc().document.job.primary().force;
    assert_eq!(force, Some(21), "the force set by hand stays");
}

/// A session on a user HPGL File Output preset that FlatCraft knows as a
/// Cameo 2 and that sends `VS{vs}` (none for `None`), cutting vinyl.
fn hpgl_ready(d: &Dirs, vs: Option<u16>) -> Session {
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let speed = vs.map_or_else(String::new, |v| format!(", speed = {v}"));
    std::fs::write(
        plotters.join("hp.toml"),
        format!(
            "id = \"hp\"\nname = \"HP\"\ninherits = \"file-output-hpgl\"\nmaterial_machine = \"{CAMEO}\"\nprotocol = {{ Hpgl = {{ variant = \"Plain\"{speed} }} }}\n"
        ),
    )
    .unwrap();
    let profiles = flatcraft_device::ProfileStore::load(d.config.path()).unwrap();
    let mut machines = Machines::seeded(Some(d.out.path().to_path_buf()));
    machines.list[0].profile_id = "hp".into();
    machines.save(d.config.path()).unwrap();
    let mut s = Session::new(
        profiles,
        flatcraft_engine::prefs::Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    );
    run(&mut s, "job.set_plotter", json!({ "id": "hp" }));
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_material", json!({ "id": VINYL }));
    s
}

/// Ruling X2: an HPGL job never sent its force, and its speed only as the
/// preset's VS (another unit than the 1-10 scale). A Worked rating keeps
/// the logged values in its record and leaves the force and speed set by
/// hand in the document (the passes override goes), but the record is no
/// "Your setting": the setting is the 1-10 speed and force.
#[test]
fn an_hpgl_worked_cut_sets_neither_force_nor_speed() {
    for vs in [None, Some(20)] {
        let d = dirs();
        let mut s = hpgl_ready(&d, vs);
        run(
            &mut s,
            "job.set_overrides",
            json!({ "speed": 4, "force": 12, "passes": 2 }),
        );
        let path = d.out.path().join("hp.flatcraft");
        run(&mut s, "project.save", json!({ "path": path }));
        run(&mut s, "job.send", json!({ "name": "hp" }));
        let e = newest(&s);
        assert_eq!(e.language, cutlog::CutLanguage::Hpgl);
        assert_eq!(e.hpgl_speed, vs);
        let saved = s
            .record_rating(
                &e.id,
                &[answer(0, Through::Yes, Some(Backing::No))],
                "",
                false,
            )
            .unwrap();
        assert!(!saved.worked, "an hpgl cut is no setting (vs {vs:?})");
        // The record keeps what was logged.
        let r = records(&s);
        assert_eq!(r.len(), 1);
        assert_eq!(
            (r[0].record.cut[0].speed, r[0].record.cut[0].force),
            (4, 12)
        );
        assert_eq!(r[0].record.cut[0].passes, 2);
        // It is no setting, so it clears no override.
        let st = s.doc().document.job.primary().clone();
        assert_eq!(
            (st.speed, st.force, st.passes),
            (Some(4), Some(12), Some(2)),
            "vs {vs:?}"
        );
        // No setting from it.
        let m = s.machines.list[0].id.clone();
        assert_eq!(
            s.your_setting(VINYL, &m, None),
            SettingState::None,
            "vs {vs:?}"
        );
    }
}

/// A new session on the saved config, with the first machine on `profile`.
fn reopen_on(d: &Dirs, profile: &str) -> Session {
    let mut ms = Machines::load(d.config.path());
    ms.list[0].profile_id = profile.into();
    ms.save(d.config.path()).unwrap();
    let profiles = flatcraft_device::ProfileStore::load(d.config.path()).unwrap();
    Session::new(
        profiles,
        flatcraft_engine::prefs::Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    )
}

/// A GPGL Worked cut is the setting; a later HPGL Worked cut of the same
/// material, machine and blade, and a later HPGL Too deep one, neither
/// replace nor end it.
#[test]
fn an_hpgl_cut_neither_makes_nor_ends_the_gpgl_setting() {
    let d = dirs();
    // The hp preset is written; the machine cuts GPGL first.
    drop(hpgl_ready(&d, Some(20)));
    let mut s = reopen_on(&d, "file-output-gpgl-cameo2");
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_material", json!({ "id": VINYL }));
    run(
        &mut s,
        "job.set_overrides",
        json!({ "speed": 4, "force": 12, "passes": 1 }),
    );
    run(&mut s, "job.send", json!({ "name": "gpgl" }));
    let e = newest(&s);
    assert_eq!(e.language, cutlog::CutLanguage::Gpgl);
    let worked = [answer(0, Through::Yes, Some(Backing::No))];
    s.record_rating(&e.id, &worked, "", false).unwrap();
    let gpgl = active(&s, VINYL);
    assert_eq!((gpgl.0, gpgl.1, gpgl.2), (4, 12, 1));

    // The same machine now writes HPGL.
    let machine_id = s.machines.list[0].id.clone();
    drop(s);
    let mut s = reopen_on(&d, "hp");
    assert_eq!(s.machines.list[0].id, machine_id);
    run(&mut s, "job.set_plotter", json!({ "id": "hp" }));
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_material", json!({ "id": VINYL }));
    run(
        &mut s,
        "job.set_overrides",
        json!({ "speed": 6, "force": 20, "passes": 2 }),
    );
    run(&mut s, "job.send", json!({ "name": "hp" }));
    let h = newest(&s);
    assert_eq!(h.language, cutlog::CutLanguage::Hpgl);
    s.record_rating(&h.id, &worked, "", false).unwrap();
    let SettingState::Active(x) = s.your_setting(VINYL, &machine_id, None) else {
        panic!("the GPGL setting is gone")
    };
    assert_eq!((x.speed, x.force, x.passes), (4, 12, 1));
    // An HPGL Too deep at the setting's speed, force and passes does not
    // end it either.
    run(
        &mut s,
        "job.set_overrides",
        json!({ "speed": 4, "force": 12, "passes": 1 }),
    );
    run(&mut s, "job.send", json!({ "name": "hp2" }));
    let deep = newest(&s);
    s.record_rating(
        &deep.id,
        &[answer(0, Through::Yes, Some(Backing::Yes))],
        "",
        false,
    )
    .unwrap();
    match s.your_setting(VINYL, &machine_id, None) {
        SettingState::Active(x) => assert_eq!((x.speed, x.force, x.passes), (4, 12, 1)),
        other => panic!("the GPGL setting ended: {other:?}"),
    }
}

/// Rating a ladder again moves its hidden squares, but never over a
/// `hidden.toml` that cannot be read.
#[test]
fn a_re_rated_ladder_leaves_an_unreadable_hidden_file_alone() {
    let d = dirs();
    let mut s = ladder_session(&d);
    let (e, first) = cut_a_ladder(&mut s, None, false);
    let mut runs: Vec<(u8, Option<CutResult>)> = e
        .steps
        .iter()
        .filter(|st| st.ladder.is_some())
        .map(|st| (st.force, Some(CutResult::Worked)))
        .collect();
    s.record_ladder(&e.id, first, &runs, "").unwrap();
    let record_id = records(&s)[0].local.id.clone();
    s.set_hidden(HiddenPoint::Own { record_id, cut: 2 }, true)
        .unwrap();
    let file = d.config.path().join("materials/own/hidden.toml");
    std::fs::write(&file, "[[own]]\nid = \n").unwrap();
    runs[0].1 = None;
    let said = s.record_ladder(&e.id, first, &runs, "").unwrap();
    assert!(said.is_some_and(|w| w.contains("hidden.toml")));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "[[own]]\nid = \n");
}
