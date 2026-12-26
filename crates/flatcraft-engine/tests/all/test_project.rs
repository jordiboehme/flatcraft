//! A test cut when the open document has no room (`test_project`): the
//! room per test, the new project that takes the test, and how its rating
//! reaches the open design.

use crate::common;

use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_core::document::{MAX_STEPS, Mirror, StepColour, StepId, Tool};
use flatcraft_core::test_pattern::PatternTest;
use flatcraft_engine::cutlog::CutEntry;
use flatcraft_engine::machines::{self, MachineId, MachineKind};
use flatcraft_engine::materials::{self, LADDER_NEEDS_MACHINE};
use flatcraft_engine::session::{CommandError, Session};
use flatcraft_engine::test_project::{MatTest, TestRoom, open, open_from_home, room, room_for};
use flatcraft_materials::ValueSource;
use flatcraft_materials::record::CutResult;
use flatcraft_materials::setting::SettingState;
use kurbo::Vec2;
use serde_json::json;

const PAPER: &str = "copy-paper";

/// A design `w` x `h` mm in the corner of the 24 inch mat, on File Output,
/// in copy paper.
fn design(d: &Dirs, w: f64, h: f64) -> Session {
    let mut s = session(d);
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="610mm" viewBox="0 0 300 610"><rect x="6" y="6" width="{w}" height="{h}"/></svg>"#
    );
    import_svg(&mut s, "design", &svg);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    run(&mut s, "job.set_media", json!({ "id": "mat-12x24" }));
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    s
}

fn full(d: &Dirs) -> Session {
    design(d, 285.0, 590.0)
}

fn ladder() -> MatTest {
    MatTest::Ladder {
        material: PAPER.into(),
        machine: None,
        narrow: false,
    }
}

/// All an edit or a click would change in the design, document 0.
fn look(s: &Session) -> (u64, u64, String, usize, usize, bool) {
    let d = &s.docs[0];
    (
        d.id(),
        d.revision(),
        serde_json::to_string(&d.document).unwrap(),
        d.selection.len(),
        d.undo.undo_len(),
        d.dirty,
    )
}

#[test]
fn room_is_per_test() {
    let d = dirs();
    let s = design(&d, 50.0, 50.0);
    assert_eq!(room(&s, &MatTest::Peel), Ok(TestRoom::Here));
    assert_eq!(room(&s, &ladder()), Ok(TestRoom::Here));
    // A strip for the peel test only.
    let d = dirs();
    let s = design(&d, 225.0, 590.0);
    assert_eq!(room(&s, &MatTest::Peel), Ok(TestRoom::Here));
    assert_eq!(room(&s, &ladder()), Ok(TestRoom::NewProject));
    let d = dirs();
    let s = full(&d);
    assert_eq!(room(&s, &MatTest::Peel), Ok(TestRoom::NewProject));
    assert_eq!(room(&s, &ladder()), Ok(TestRoom::NewProject));
    // What does not fit on the empty mat fits in no new project either.
    let job = &s.doc().document.job;
    let plotter = s.profiles.plotter(&job.plotter_id).unwrap();
    assert_eq!(
        room_for(&plotter, job, &[], Vec2::new(400.0, 20.0)),
        TestRoom::Nowhere
    );
}

/// The check answers as the command does, right up to the edge.
#[test]
fn the_ladder_room_is_the_commands() {
    for w in [150.0, 165.0, 180.0, 195.0, 210.0] {
        let d = dirs();
        let mut s = design(&d, w, 590.0);
        let here = room(&s, &ladder()) == Ok(TestRoom::Here);
        let added = s.execute(
            "materials.force_ladder",
            json!({ "id": PAPER }),
            flatcraft_engine::Origin::User,
        );
        assert_eq!(here, added.is_ok(), "{w}");
    }
}

#[test]
fn the_peel_test_takes_the_job_and_the_steps_values() {
    let d = dirs();
    let mut s = full(&d);
    run(&mut s, "job.set_mirror", json!({ "mirror": "layout" }));
    {
        // The active step is the second one.
        let added = run(&mut s, "steps.add", json!({}));
        let step = added["id"].as_u64().unwrap();
        run(
            &mut s,
            "job.set_overrides",
            json!({ "step": step, "speed": 3, "force": 14, "passes": 2 }),
        );
        let doc = &mut s.doc_mut().document;
        let id = StepId(step as u32);
        doc.step_view.active = id;
        let st = doc.job.step_mut(id).unwrap();
        st.blade_setting = Some(4);
        st.tool = Tool::Pen;
        // A material of another computer.
        st.material_id = "own-from-elsewhere".into();
        st.material_type = PAPER.into();
        st.material_name = "Dad's paper".into();
    }
    let before = look(&s);
    let made = open(&mut s, &MatTest::Peel).unwrap();
    assert_eq!(look(&s), before, "the design is as it was");
    assert_eq!(s.docs.len(), 2);
    assert_eq!(s.doc().id(), made.doc_id);
    assert_eq!(made.material, "Copy paper", "what it is here");
    let doc = &s.doc().document;
    assert_eq!(doc.job.plotter_id, "file-output-gpgl-cameo2");
    assert_eq!(doc.job.media_id, "mat-12x24");
    assert_eq!(doc.job.mirror, Some(Mirror::Layout));
    assert_eq!(doc.job.steps.len(), 1);
    let st = doc.job.primary();
    assert_eq!(
        (
            st.material_id.as_str(),
            st.material_type.as_str(),
            st.material_name.as_str()
        ),
        ("own-from-elsewhere", PAPER, "Dad's paper")
    );
    assert_eq!(
        (st.tool, st.blade_setting, st.speed, st.force, st.passes),
        (Tool::Pen, Some(4), Some(3), Some(14), Some(2))
    );
    assert_eq!(doc.objects.len(), 1);
    let o = &doc.objects[0];
    assert_eq!((o.id, o.step), (made.object, st.id));
    let tests = &o.test_pattern.as_ref().unwrap().tests;
    assert!(tests.len() == 1 && tests.contains(&PatternTest::Peel));
    assert!(s.doc().selection.iter().eq([&made.object]));
    assert_eq!(s.doc().undo.undo_len(), 1, "only the test can be undone");
}

#[test]
fn the_ladder_takes_the_job_but_no_overrides() {
    let d = dirs();
    let mut s = full(&d);
    run(
        &mut s,
        "job.set_overrides",
        json!({ "speed": 3, "force": 14, "passes": 2 }),
    );
    let before = look(&s);
    let made = open(&mut s, &ladder()).unwrap();
    assert_eq!(look(&s), before);
    let doc = &s.doc().document;
    assert_eq!(doc.job.media_id, "mat-12x24");
    assert_eq!(doc.objects.len(), 1);
    only_the_ladder(&s, made.object.0);
    let st = s.doc().document.job.primary();
    assert_eq!(st.material_id, PAPER);
    assert_eq!((st.speed, st.force, st.passes), (None, None, None));
}

/// One step, the ladder's, active, also after Undo.
fn only_the_ladder(s: &Session, object: u64) {
    let doc = &s.doc().document;
    let names: Vec<_> = doc.job.steps.iter().map(|st| st.name.as_str()).collect();
    assert_eq!(names, [materials::LADDER_STEP]);
    let st = doc.job.primary();
    assert_eq!(doc.active_step(), st.id);
    assert_eq!(st.colour, StepColour::default());
    assert_eq!(doc.objects.len(), 1);
    assert_eq!((doc.objects[0].id.0, doc.objects[0].step), (object, st.id));
    assert!(s.doc().dirty, "closing it asks");
    assert!(!s.doc().undo.can_undo(), "no way back to an empty step");
}

#[test]
fn undo_leaves_the_ladder_project_whole() {
    let d = dirs();
    let mut s = full(&d);
    let made = open(&mut s, &ladder()).unwrap();
    let _ = s.execute("edit.undo", json!({}), flatcraft_engine::Origin::User);
    only_the_ladder(&s, made.object.0);
}

/// With no suggestion the engine sets the ladder's speed; the new project
/// keeps it.
#[test]
fn the_ladder_step_is_the_one_the_command_makes() {
    let d = dirs();
    let mut s = full(&d);
    let made = open(&mut s, &ladder()).unwrap();
    let alone = s.doc().document.job.primary().clone();
    assert_eq!(s.doc().id(), made.doc_id);
    run(&mut s, "document.new", json!({}));
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    run(&mut s, "materials.force_ladder", json!({ "id": PAPER }));
    let last = s.doc().document.job.steps.last().unwrap();
    assert_eq!(
        (alone.speed, alone.tool, alone.blade_setting),
        (last.speed, last.tool, last.blade_setting)
    );
}

/// The label of a material that is not on this computer stays on the
/// ladder's step, and the rating still reaches the design.
#[test]
fn a_missing_material_keeps_its_label_and_learns() {
    let d = dirs();
    let mut s = full(&d);
    let st = s.doc_mut().document.job.primary_mut();
    st.material_id = "own-from-elsewhere".into();
    st.material_type = PAPER.into();
    st.material_name = "Dad's paper".into();
    let force = |s: &Session| {
        let doc = &s.docs[0].document;
        s.resolve_step(doc, doc.job.primary()).unwrap().force
    };
    let before = force(&s);
    let made = open(&mut s, &ladder()).unwrap();
    let st = s.doc().document.job.primary();
    assert_eq!(
        (
            st.material_id.as_str(),
            st.material_type.as_str(),
            st.material_name.as_str()
        ),
        ("own-from-elsewhere", PAPER, "Dad's paper")
    );
    cut_and_rate(&mut s, made.object.0);
    assert!(force(&s) > before, "{before} -> {}", force(&s));
}

/// The design's Mirror answer goes along for the same material: iron-on is
/// not asked about again. Another material asks for itself.
#[test]
fn the_ladder_keeps_the_mirror_answer() {
    let d = dirs();
    let mut s = full(&d);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl" }),
    );
    run(&mut s, "job.set_mirror", json!({ "mirror": "layout" }));
    let iron_on = MatTest::Ladder {
        material: "heat-transfer-vinyl".into(),
        machine: None,
        narrow: false,
    };
    open(&mut s, &iron_on).unwrap();
    assert_eq!(s.doc().document.job.mirror, Some(Mirror::Layout));
    run(&mut s, "document.switch", json!({ "index": 0 }));
    open(&mut s, &ladder()).unwrap();
    assert_eq!(s.doc().document.job.mirror, None);
}

/// From Home the untouched document that is open takes the ladder, or a
/// new one does; a failure leaves either as it was.
#[test]
fn a_ladder_from_home_is_alone_too() {
    let d = dirs();
    let mut s = session(&d);
    let id = s.doc().id();
    let machine = s.machines.for_profile("file-output-gpgl-cameo2").unwrap();
    let test = |material: &str| MatTest::Ladder {
        material: material.into(),
        machine: Some(machine.id.clone()),
        narrow: false,
    };
    let (good, bad) = (test(PAPER), test("nope"));
    assert!(open_from_home(&mut s, &bad).is_err());
    assert!(s.doc().is_pristine());
    let made = open_from_home(&mut s, &good).unwrap();
    assert_eq!((made.doc_id, s.docs.len()), (id, 1), "the open one");
    only_the_ladder(&s, made.object.0);
    assert!(open_from_home(&mut s, &bad).is_err());
    assert_eq!((s.docs.len(), s.active), (1, 0));
    let made = open_from_home(&mut s, &good).unwrap();
    assert_eq!(s.docs.len(), 2, "a new one");
    only_the_ladder(&s, made.object.0);
}

/// Whatever fails, no new project stays and the design is still active.
#[test]
fn a_failure_leaves_nothing_behind() {
    let d = dirs();
    let mut s = full(&d);
    // Another document before the failing one, so the active index counts.
    run(&mut s, "document.new", json!({}));
    run(&mut s, "document.switch", json!({ "index": 0 }));
    // The new project takes the plotter that is gone, so its test is refused.
    s.docs[0].document.job.plotter_id = "gone".into();
    let before = look(&s);
    assert!(open(&mut s, &MatTest::Peel).is_err());
    assert_eq!(s.docs.len(), 2);
    assert_eq!(s.active, 0);
    assert_eq!(look(&s), before);
}

#[test]
fn other_refusals_make_no_project() {
    // A full job.
    let d = dirs();
    let mut s = full(&d);
    for _ in 1..MAX_STEPS {
        run(&mut s, "steps.add", json!({}));
    }
    let full_job = Err(CommandError::Refused(
        flatcraft_engine::steps::TOO_MANY.into(),
    ));
    assert_eq!(room(&s, &ladder()), full_job);
    assert!(open(&mut s, &ladder()).is_err());
    assert_eq!(s.docs.len(), 1);
    // A machine of another plotter.
    let other = MatTest::Ladder {
        material: PAPER.into(),
        machine: Some(MachineId("m-gone".into())),
        narrow: false,
    };
    assert!(open(&mut s, &other).is_err());
    assert_eq!(s.docs.len(), 1);
    // An export machine.
    let d = dirs();
    let mut s = full(&d);
    let export = s
        .profiles
        .plotters()
        .into_iter()
        .map(|p| p.id)
        .find(|id| {
            let p = s.profiles.plotter(id).unwrap();
            machines::kind(&p) == MachineKind::Export
        })
        .expect("an export plotter");
    run(&mut s, "job.set_plotter", json!({ "id": export }));
    assert_eq!(
        room(&s, &ladder()),
        Err(CommandError::Refused(LADDER_NEEDS_MACHINE.into()))
    );
    assert!(open(&mut s, &ladder()).is_err());
    assert_eq!(s.docs.len(), 1);
}

/// Cuts the ladder `object` and rates it: it works from force 20 on.
fn cut_and_rate(s: &mut Session, object: u64) {
    // A ladder far from the first guess, so the fit has to move.
    run(
        s,
        "object.set_test_pattern",
        json!({ "id": object, "ladder": { "start_force": 14, "step": 2, "count": 7 } }),
    );
    run(s, "job.send", json!({}));
    let e: CutEntry = s.cut_log().entries.last().unwrap().clone();
    let first = e.steps.iter().position(|st| st.ladder.is_some()).unwrap() as u32;
    let squares: Vec<(u8, Option<CutResult>)> = (14u8..=26)
        .step_by(2)
        .map(|f| {
            let r = if f < 20 {
                CutResult::TooShallow
            } else {
                CutResult::Worked
            };
            (f, Some(r))
        })
        .collect();
    s.record_ladder(&e.id, first, &squares, "").unwrap();
}

/// The rating of a ladder cut in the new project reaches the open design
/// without a click: a step without own values resolves the new
/// suggestion, and a step with overrides keeps them.
#[test]
fn a_rated_ladder_reaches_the_open_design() {
    let d = dirs();
    let mut s = full(&d);
    // A second step of the design with values set by hand.
    let by_hand = run(&mut s, "steps.add", json!({}))["id"].as_u64().unwrap();
    run(
        &mut s,
        "job.set_overrides",
        json!({ "step": by_hand, "speed": 2, "force": 30, "passes": 3 }),
    );
    let values = |s: &Session| {
        let doc = &s.docs[0].document;
        let m = s.resolve_step(doc, doc.job.primary()).unwrap();
        (m.force, m.source)
    };
    let before = values(&s);
    let design = look(&s);
    let made = open(&mut s, &ladder()).unwrap();
    cut_and_rate(&mut s, made.object.0);
    let after = values(&s);
    assert!(after.0 > before.0, "{before:?} -> {after:?}");
    assert_ne!(after.1, ValueSource::Override);
    assert_eq!(look(&s), design, "no edit of the design");
    // It is the suggestion that moved, not "Your setting".
    let machine = s
        .machines
        .for_profile("file-output-gpgl-cameo2")
        .unwrap()
        .id
        .clone();
    assert_eq!(s.your_setting(PAPER, &machine, None), SettingState::None);
    let plotter = s.profiles.plotter("file-output-gpgl-cameo2").unwrap();
    let suggested = s.suggestion(PAPER, None, &plotter, None).unwrap();
    assert_eq!(after.0, suggested.force);
    let hand = s.docs[0].document.job.steps.last().unwrap();
    assert_eq!(
        (hand.speed, hand.force, hand.passes),
        (Some(2), Some(30), Some(3))
    );
}
