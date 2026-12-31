//! The zero of a plotter, kept with its machine. Every number is made up.

use flatcraft_device::lining_up::Check;
use flatcraft_device::{OwnValue, PlotterZero, ProfileStore, ValueFrom};
use flatcraft_engine::machines::{FILE_NAME, Machines};

/// As FlatCraft 0.1.0 wrote it.
const OLD: &str = r#"[[machine]]
id = "m-0123456789abcdef"
name = "Cameo"
profile_id = "silhouette-cameo-2"
blade = "autoblade"
new_blade_at = "2026-12-10T10:00:00Z"

[machine.remembered]
last_used = "2026-12-10T10:00:00Z"
mat_id = "mat-12x12"
"#;

#[test]
fn a_machines_file_of_0_1_0_loads_without_a_zero() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join(FILE_NAME), OLD).unwrap();
    let mut m = Machines::read(d.path()).unwrap();
    assert_eq!(m.list[0].name, "Cameo");
    assert_eq!(m.list[0].zero, PlotterZero::default());
    let text = |m: &Machines| {
        m.save(d.path()).unwrap();
        std::fs::read_to_string(d.path().join(FILE_NAME)).unwrap()
    };
    assert!(!text(&m).contains("zero"), "an empty one is not written");

    let zero = PlotterZero {
        own: Some(OwnValue {
            at: Some([11.4, 14.8]),
            from: ValueFrom::Measured,
            on: "2026-02-03".into(),
        }),
        check: Some(Check {
            plotter_mm: [11.4, 14.8],
            mat_id: "mat-12x12".into(),
            mat_mm: [12.0, 14.5],
            on: "2026-02-03".into(),
        }),
    };
    // Each part alone, too, and a value that was removed.
    let removed = OwnValue {
        at: None,
        from: ValueFrom::Typed,
        on: String::new(),
    };
    for (own, check) in [
        (zero.own.clone(), zero.check.clone()),
        (zero.own.clone(), None),
        (None, zero.check.clone()),
        (Some(removed), None),
    ] {
        m.list[0].zero = PlotterZero { own, check };
        assert!(text(&m).contains("zero"));
        assert_eq!(Machines::read(d.path()).unwrap(), m);
    }
}

/// What a machine holds is what the presets take.
#[test]
fn the_zero_of_a_machine_moves_the_grid_of_its_preset() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join(FILE_NAME), OLD).unwrap();
    let mut machine = Machines::read(d.path()).unwrap().list.remove(0);
    let mut s = ProfileStore::load_with(d.path(), "").unwrap();
    let typed = |at| OwnValue {
        at: Some(at),
        from: ValueFrom::Typed,
        on: String::new(),
    };
    let plain = s.plotter(&machine.profile_id).unwrap();
    let zero = flatcraft_device::MatField::Zero;
    s.set_mat_value(&plain.media[0], zero, Some(typed([12.0, 14.5])))
        .unwrap();
    let without = s.lined_up(plain.clone(), Some(&machine.zero));
    assert_eq!(without.media[0].grid, plain.media[0].grid);
    machine.zero.own = Some(typed([11.4, 14.8]));
    let grid = s.lined_up(plain, Some(&machine.zero)).media[0].grid;
    assert!((grid.origin_x_mm - 0.6).abs() < 1e-9);
    assert!((grid.origin_y_mm + 0.3).abs() < 1e-9);
}
