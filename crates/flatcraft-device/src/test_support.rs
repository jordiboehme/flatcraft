//! Helpers shared by the unit tests of this crate.

/// The seed of every property run in CI, as `CI_SEED` in
/// flatcraft-path's `tests/support/shapes.rs`: CI draws the same cases on
/// every run and every OS, so a red run is real and repeats. A failure
/// still writes its `cc` line to the `proptest-regressions` file, which
/// replays first.
pub(crate) const CI_SEED: u64 = 0x5eed_f1a7_c4af_7016;

/// The proptest settings of a CI property run of `cases` cases.
pub(crate) fn ci_config(cases: u32) -> proptest::test_runner::Config {
    proptest::test_runner::Config {
        cases,
        rng_seed: proptest::test_runner::RngSeed::Fixed(CI_SEED),
        ..proptest::test_runner::Config::default()
    }
}
