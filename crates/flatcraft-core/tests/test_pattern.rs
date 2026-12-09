use std::collections::BTreeSet;

use flatcraft_core::document::{Document, JobSettings, Object, Source};
use flatcraft_core::test_pattern::{Ladder, PatternSize, PatternTest, Preset, TestPattern};

use PatternTest::*;

fn set(tests: &[PatternTest]) -> BTreeSet<PatternTest> {
    tests.iter().copied().collect()
}

#[test]
fn numbers_are_fixed() {
    assert_eq!(
        PatternTest::ALL.map(PatternTest::number),
        [1, 2, 3, 4, 5, 5, 6, 7, 8, 9, 10]
    );
    assert_eq!(PatternTest::RulerX.label(), "5 Ruler across");
    assert_eq!(PatternTest::RulerY.label(), "5 Ruler along the feed");
    assert_eq!(PatternTest::Peel.label(), "1 Peel test");
    for t in PatternTest::ALL {
        assert_eq!(PatternTest::from_key(t.key()), Some(t));
    }
    assert_eq!(PatternTest::from_key("nope"), None);
    let turning: Vec<_> = PatternTest::ALL
        .into_iter()
        .filter(|t| t.may_turn())
        .collect();
    assert_eq!(turning, [Peel, Offset, Circles, SCurve]);
}

#[test]
fn presets_match_the_spec() {
    let quick = set(&[Peel, Offset, Details, Mirror, RulerX, Tips]);
    assert_eq!(Preset::QuickCheck.tests(false), quick);
    assert_eq!(Preset::QuickCheck.tests(true), quick);
    let mut all: BTreeSet<_> = PatternTest::ALL.into_iter().collect();
    assert_eq!(Preset::Everything.tests(true), all);
    all.remove(&ForceLadder);
    assert_eq!(Preset::Everything.tests(false), all);
    assert_eq!(Preset::ForceOnly.tests(false), set(&[Peel]));
    assert_eq!(Preset::ForceOnly.tests(true), set(&[Peel, ForceLadder]));
    assert_eq!(Preset::PeelTest.tests(false), set(&[Peel]));
    assert_eq!(Preset::PeelTest.tests(true), set(&[Peel]));
    assert_eq!(Preset::PeelTest.name(), "Peel test");
    assert_eq!(
        Preset::ALL,
        [
            Preset::PeelTest,
            Preset::QuickCheck,
            Preset::Everything,
            Preset::ForceOnly
        ]
    );
}

#[test]
fn matching_names_the_preset_or_none() {
    assert_eq!(
        Preset::matching(&Preset::QuickCheck.tests(false), false),
        Some(Preset::QuickCheck)
    );
    assert_eq!(Preset::matching(&set(&[Peel, Circles]), false), None);
    // While the ladder waits, Force only gives the peel test alone: the
    // Peel test preset is the one marked.
    assert_eq!(
        Preset::matching(&set(&[Peel]), false),
        Some(Preset::PeelTest)
    );
    assert_eq!(
        Preset::matching(&set(&[Peel, ForceLadder]), true),
        Some(Preset::ForceOnly)
    );
}

#[test]
fn ladder_forces_and_limits() {
    let l = Ladder {
        start_force: 12,
        step: 2,
        count: 5,
    };
    assert_eq!(l.forces(), [12, 14, 16, 18, 20]);
    let msg = Ladder {
        start_force: 30,
        step: 2,
        count: 5,
    }
    .check([1, 33])
    .unwrap_err();
    assert!(msg.contains("38") && msg.contains("33"), "{msg}");
    assert!(
        Ladder {
            start_force: 1,
            step: 1,
            count: 8
        }
        .check([1, 33])
        .is_err()
    );
    assert!(
        Ladder {
            start_force: 1,
            step: 0,
            count: 3
        }
        .check([1, 33])
        .is_err()
    );
    assert!(
        Ladder {
            start_force: 1,
            step: 1,
            count: 2
        }
        .check([1, 33])
        .is_ok()
    );
}

#[test]
fn default_ladder_stays_inside() {
    assert_eq!(Ladder::default_for(3, [1, 33]).start_force, 1);
    let top = |l: Ladder| *l.forces().last().unwrap();
    assert!(top(Ladder::default_for(33, [1, 33])) <= 33);
    let mid = Ladder::default_for(20, [1, 33]);
    assert_eq!((mid.start_force, mid.step, mid.count), (16, 2, 5));
}

#[test]
fn pattern_round_trips_in_project_json() {
    let mut doc = Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"));
    let id = doc.add(
        "Test pattern".into(),
        Source::Svg {
            name: "test-pattern.svg".into(),
            bytes: std::sync::Arc::from(Vec::new()),
        },
        Vec::new(),
    );
    doc.get_mut(id).unwrap().test_pattern = Some(TestPattern {
        tests: Preset::QuickCheck.tests(false),
        size: PatternSize::Width(294.8),
        ladder: Ladder::default_for(10, [1, 33]),
    });
    let object = doc.get(id).unwrap().clone();
    let json = serde_json::to_value(&object).unwrap();
    assert_eq!(
        json["test_pattern"]["size"],
        serde_json::json!({"width_mm": 294.8})
    );
    let back: Object = serde_json::from_value(json).unwrap();
    assert_eq!(back.test_pattern, object.test_pattern);

    let mut plain = object;
    plain.test_pattern = None;
    let json = serde_json::to_value(&plain).unwrap();
    assert!(json.get("test_pattern").is_none());
}

fn lad(start_force: u8, step: u8, count: u8) -> Ladder {
    Ladder {
        start_force,
        step,
        count,
    }
}

#[test]
fn ladder_edges_are_refused_or_accepted() {
    assert!(lad(0, 1, 2).check([1, 33]).is_err());
    assert!(lad(34, 1, 2).check([1, 33]).is_err());
    assert!(lad(25, 2, 5).check([1, 33]).is_ok());
    assert!(lad(26, 2, 5).check([1, 33]).is_err());
    assert!(lad(5, 1, 0).check([1, 33]).is_err());
}

#[test]
fn default_ladder_always_passes_check() {
    for lo in 1..=40u8 {
        for hi in (lo + 1)..=40u8 {
            for material in lo..=hi {
                let l = Ladder::default_for(material, [lo, hi]);
                assert_eq!(
                    l.check([lo, hi]),
                    Ok(()),
                    "{lo}..{hi} material {material}: {l:?}"
                );
            }
        }
    }
}

#[test]
fn keys_and_ladder_round_trip_in_json() {
    assert_eq!(
        serde_json::to_value(SCurve).unwrap(),
        serde_json::json!("s_curve")
    );
    for t in PatternTest::ALL {
        assert_eq!(serde_json::to_value(t).unwrap(), serde_json::json!(t.key()));
        let back: PatternTest = serde_json::from_value(serde_json::json!(t.key())).unwrap();
        assert_eq!(back, t);
    }
    let l = lad(12, 2, 5);
    let v = serde_json::to_value(l).unwrap();
    assert_eq!(
        v,
        serde_json::json!({"start_force": 12, "step": 2, "count": 5})
    );
    assert_eq!(serde_json::from_value::<Ladder>(v).unwrap(), l);
}

#[test]
fn a_project_with_a_broken_pattern_is_refused() {
    use flatcraft_core::project::{self, ProjectError};
    let mut doc = Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"));
    let id = doc.add(
        "Test pattern".into(),
        Source::Svg {
            name: "test-pattern.svg".into(),
            bytes: std::sync::Arc::from(b"<svg/>".to_vec()),
        },
        Vec::new(),
    );
    doc.get_mut(id).unwrap().test_pattern = Some(TestPattern {
        tests: Preset::QuickCheck.tests(false),
        size: PatternSize::Width(294.8),
        ladder: Ladder::default_for(10, [1, 33]),
    });
    let archive = project::to_archive(&doc, None).unwrap();
    // As saved, it opens.
    project::load_report_bytes(&archive.to_bytes().unwrap()).unwrap();
    type Edit = fn(&mut serde_json::Value);
    let broken = |edit: Edit| {
        let mut a = project::to_archive(&doc, None).unwrap();
        edit(&mut a.project["objects"][0]["test_pattern"]);
        project::load_report_bytes(&a.to_bytes().unwrap()).unwrap_err()
    };
    // The force ladder opens: it is cut, one run per force.
    let mut a = project::to_archive(&doc, None).unwrap();
    a.project["objects"][0]["test_pattern"]["tests"] = serde_json::json!(["peel", "force_ladder"]);
    project::load_report_bytes(&a.to_bytes().unwrap()).unwrap();
    let cases: [(Edit, &str); 3] = [
        (|p| p["tests"] = serde_json::json!([]), "holds no tests"),
        (|p| p["ladder"]["count"] = 9.into(), "2 to 7"),
        (|p| p["ladder"]["step"] = 0.into(), "1 to 10"),
    ];
    for (edit, says) in cases {
        let e = broken(edit);
        assert!(matches!(e, ProjectError::BadPattern { .. }), "{e:?}");
        let text = e.to_string();
        assert!(
            text.starts_with("The project file is not valid: the test pattern 'Test pattern'"),
            "{text}"
        );
        assert!(text.contains(says), "{text}");
        assert!(!text.contains('\u{2014}'), "{text}");
    }
}

#[test]
fn ladder_around_fits_the_range() {
    let l = |start_force, step, count| Ladder {
        start_force,
        step,
        count,
    };
    assert_eq!(Ladder::around(8, 1, [1, 33]), l(5, 1, 7));
    assert_eq!(Ladder::around(2, 1, [1, 33]), l(1, 1, 7));
    assert_eq!(Ladder::around(24, 3, [1, 33]), l(15, 3, 7));
    assert_eq!(Ladder::around(33, 2, [1, 33]), l(21, 2, 7));
    assert_eq!(Ladder::around(10, 10, [1, 33]), l(1, 10, 4));
    // What it gives always passes the plotter's check.
    for (u, st) in [(8, 1), (2, 1), (24, 3), (33, 2), (10, 10)] {
        assert!(Ladder::around(u, st, [1, 33]).check([1, 33]).is_ok());
    }
}
