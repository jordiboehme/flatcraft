//! The Cameo 2 speed mapping and the time model must agree until real timings
//! replace the provisional numbers.

use flatcraft_materials::Database;
use flatcraft_materials::mapping::Mapping;

#[test]
fn cameo_2_speed_mapping_matches_the_time_model() {
    let m = Mapping::speed(
        Database::shipped().machines["silhouette-cameo-2"]
            .speed
            .as_ref()
            .unwrap(),
    )
    .unwrap();
    for s in [1u8, 5, 10] {
        assert!(
            (m.forward(f64::from(s)).value
                - flatcraft_sim::TimeModel::PROVISIONAL.mm_per_s_per_speed * f64::from(s))
            .abs()
                < 1e-9
        );
    }
}
