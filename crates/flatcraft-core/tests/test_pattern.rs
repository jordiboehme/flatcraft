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
}

#[test]
fn matching_names_the_preset_or_none() {
    assert_eq!(
        Preset::matching(&Preset::QuickCheck.tests(false), false),
        Some(Preset::QuickCheck)
    );
    assert_eq!(Preset::matching(&set(&[Peel, Circles]), false), None);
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
    let mut doc = Document::new(JobSettings {
        plotter_id: "cameo2".into(),
        material_id: "cardstock".into(),
        media_id: "a4".into(),
        speed: Some(5),
        force: None,
        passes: Some(1),
        strategy: Default::default(),
        weed: Default::default(),
    });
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
