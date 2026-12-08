use std::path::Path;

use flatcraft_materials::Database;
use flatcraft_materials::mapping::{Clip, Inverse, Mapping, clip_text};
use flatcraft_materials::model::{Anchor, AxisFile};
use proptest::prelude::*;

fn db() -> Database {
    Database::from_dir(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tree")).unwrap()
}

fn cameo_force() -> Mapping {
    Mapping::force(
        Database::shipped().machines["silhouette-cameo-2"]
            .force
            .as_ref()
            .unwrap(),
    )
    .unwrap()
}

fn force_axis(points: &[(u8, f64)], range: [u8; 2]) -> AxisFile {
    AxisFile {
        word: "force".into(),
        range,
        anchors: points
            .iter()
            .map(|&(value, g)| Anchor {
                value,
                grams: Some(g),
                mm_s: None,
            })
            .collect(),
        source: "test".into(),
    }
}

#[test]
fn forward_passes_through_every_anchor() {
    let m = cameo_force();
    for (v, g) in [(1.0, 7.0), (16.0, 112.0), (33.0, 231.0)] {
        let t = m.forward(v);
        assert!((t.value - g).abs() < 1e-9);
        assert!(!t.extrapolated);
    }
}

#[test]
fn cameo_2_force_is_seven_grams_per_unit() {
    let m = cameo_force();
    for v in 1..=33 {
        assert!((m.forward(f64::from(v)).value - 7.0 * f64::from(v)).abs() < 1e-9);
    }
}

#[test]
fn inverse_of_forward_is_identity_at_whole_units() {
    let shipped = Database::shipped();
    let fixture = db();
    let machines = [
        &shipped.machines["silhouette-cameo-2"],
        &fixture.machines["fixture-plotter"],
    ];
    for machine in machines {
        let mut maps = vec![Mapping::force(machine.force.as_ref().unwrap()).unwrap()];
        maps.push(Mapping::speed(machine.speed.as_ref().unwrap()).unwrap());
        for m in maps {
            for u in m.range[0]..=m.range[1] {
                let inv = m.inverse(m.forward(f64::from(u)).value);
                assert_eq!(
                    inv,
                    Inverse {
                        unit: u,
                        clip: None
                    },
                    "unit {u}"
                );
            }
        }
    }
}

#[test]
fn extrapolation_is_flagged() {
    let m = Mapping::force(&force_axis(&[(5, 35.0), (16, 112.0), (33, 231.0)], [1, 33])).unwrap();
    let t = m.forward(2.0);
    assert!(t.extrapolated);
    assert!((t.value - 14.0).abs() < 1e-9);
    assert!(!m.forward(5.0).extrapolated);
}

#[test]
fn clip_above_names_the_top() {
    let m = cameo_force();
    let inv = m.inverse(260.0);
    assert_eq!(
        inv,
        Inverse {
            unit: 33,
            clip: Some(Clip::Above {
                wants: 260.0,
                top: 231.0
            })
        }
    );
    assert_eq!(
        clip_text(&inv.clip.unwrap(), "Cameo 2", "force", m.range),
        "This wants about 260 g. The Cameo 2 tops out near 231 g at force 33. Try 2 passes."
    );
}

#[test]
fn clip_below_names_the_bottom() {
    let m = cameo_force();
    let inv = m.inverse(3.0);
    assert_eq!(inv.unit, 1);
    assert_eq!(
        clip_text(&inv.clip.unwrap(), "Cameo 2", "force", m.range),
        "This wants less than the lightest touch of this machine (about 7 g). Use a shallower blade setting."
    );
}

#[test]
fn unit_floor_picks_the_largest_unit_not_above() {
    let shipped = Database::shipped();
    let m = Mapping::speed(
        shipped.machines["silhouette-cameo-2"]
            .speed
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(m.unit_floor(55.0), 5);
    assert_eq!(m.unit_floor(50.0), 5);
    assert_eq!(m.unit_floor(5.0), 1);
    assert_eq!(m.unit_floor(1000.0), 10);
}

#[test]
fn invalid_anchors_are_refused() {
    assert!(Mapping::force(&force_axis(&[(1, 7.0), (33, 231.0)], [1, 33])).is_err());
    assert!(Mapping::force(&force_axis(&[(1, 7.0), (16, 112.0), (16, 120.0)], [1, 33])).is_err());
    assert!(Mapping::force(&force_axis(&[(1, 7.0), (16, 112.0), (33, 100.0)], [1, 33])).is_err());
    assert!(Mapping::force(&force_axis(&[(1, 7.0), (16, 112.0), (40, 231.0)], [1, 33])).is_err());
    assert!(Mapping::force(&force_axis(&[(1, 0.0), (16, 112.0), (33, 231.0)], [1, 33])).is_err());
    // A speed mapping needs mm_s, not grams.
    assert!(Mapping::speed(&force_axis(&[(1, 7.0), (16, 112.0), (33, 231.0)], [1, 33])).is_err());
}

proptest! {
    #[test]
    fn forward_is_monotone_on_random_anchors(
        units in proptest::collection::btree_set(1u8..=60, 3..8),
        steps in proptest::collection::vec(0.5f64..80.0, 8),
    ) {
        let units: Vec<u8> = units.into_iter().collect();
        let mut g = 1.0;
        let points: Vec<(u8, f64)> = units
            .iter()
            .zip(&steps)
            .map(|(&u, s)| { g += s; (u, g) })
            .collect();
        let m = Mapping::force(&force_axis(&points, [1, 60])).unwrap();
        let first = f64::from(units[0]);
        let last = f64::from(*units.last().unwrap());
        let mut prev = m.forward(first).value;
        let mut v = first;
        while v < last {
            v = (v + 0.1).min(last);
            let cur = m.forward(v).value;
            prop_assert!(cur >= prev - 1e-9, "fell at {v}: {prev} -> {cur}");
            let next_anchor = m.anchors.iter().find(|a| a.0 >= v - 1e-12).unwrap().1;
            prop_assert!(cur <= next_anchor + 1e-9);
            prev = cur;
        }
    }
}

#[test]
fn extrapolation_below_the_first_anchor_stays_positive_and_rising() {
    // The outer slope (15.3 g per unit) would reach below zero at unit 1.
    let m = Mapping::force(&force_axis(
        &[(10, 20.0), (16, 112.0), (33, 231.0)],
        [1, 33],
    ))
    .unwrap();
    let mut prev = 0.0;
    for i in 10..=100 {
        let t = m.forward(f64::from(i) / 10.0);
        assert!(t.value > prev, "not rising at {i}");
        assert!(i >= 100 || t.extrapolated);
        prev = t.value;
    }
    assert!(m.forward(1.0).value > 0.0);
    for u in 1..=33 {
        let inv = m.inverse(m.forward(f64::from(u)).value);
        assert_eq!(
            inv,
            Inverse {
                unit: u,
                clip: None
            },
            "unit {u}"
        );
    }
    let Clip::Below { bottom, .. } = m.inverse(0.5).clip.unwrap() else {
        panic!("expected a Below clip")
    };
    assert!(bottom > 0.0);
}
