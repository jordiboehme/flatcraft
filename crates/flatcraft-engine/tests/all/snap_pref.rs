use flatcraft_engine::prefs::{Preferences, SnapPrefs};

#[test]
fn a_new_install_snaps_to_everything_at_8_px() {
    let p = Preferences::default().snap;
    assert!(p.on);
    let t = p.targets;
    assert!(
        t.grid
            && t.object_centres
            && t.object_edges
            && t.mat_edges
            && t.equal_spacing
            && t.matching_sizes
    );
    assert_eq!(p.distance(), 8.0);
}

#[test]
fn snap_choices_round_trip_and_master_off_keeps_them() {
    let dir = tempfile::tempdir().unwrap();
    let mut p = Preferences::default();
    p.snap.on = false;
    p.snap.targets.grid = false;
    p.snap.distance_px = 12.0;
    p.save(dir.path()).unwrap();
    let back = Preferences::load(dir.path()).snap;
    assert_eq!(back, p.snap);
}

#[test]
fn a_file_without_snap_gets_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("preferences.toml"), "auto_reload = true\n").unwrap();
    assert_eq!(Preferences::load(dir.path()).snap, SnapPrefs::default());
}

#[test]
fn the_distance_stays_in_its_range() {
    for (v, want) in [(0.0, 2.0), (100.0, 20.0), (f64::NAN, 8.0), (9.0, 9.0)] {
        let p = SnapPrefs {
            distance_px: v,
            ..SnapPrefs::default()
        };
        assert_eq!(p.distance(), want, "{v}");
    }
}
