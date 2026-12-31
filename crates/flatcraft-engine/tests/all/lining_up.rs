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

/// A newer FlatCraft or a hand may have written it: the machines still load.
#[test]
fn the_zero_of_a_machine_never_hides_the_machines() {
    let d = tempfile::tempdir().unwrap();
    let read = |zero: &str| {
        std::fs::write(d.path().join(FILE_NAME), format!("{OLD}\n{zero}")).unwrap();
        let m = Machines::read(d.path()).unwrap_or_else(|e| panic!("{zero}: {e}"));
        assert_eq!(m.list[0].name, "Cameo");
        m.list[0].zero.clone()
    };
    let own = |from, on: &str| {
        let at = Some([11.4, 14.8]);
        let on = on.into();
        Some(OwnValue { at, from, on })
    };
    let good = r#"
[machine.zero]
new = 1
[machine.zero.own]
at = [11.4, 14.8]
from = "measured"
on = "2026-02-03"
new = { a = 1 }
[machine.zero.check]
plotter_mm = [11.4, 14.8]
mat_id = "mat-12x12"
mat_mm = [12, 14.5]
on = "2026-02-03"
new = "x"
"#;
    let zero = read(good);
    assert_eq!(zero.own, own(ValueFrom::Measured, "2026-02-03"));
    let check = zero.check.unwrap();
    assert_eq!(
        (check.mat_id.as_str(), check.mat_mm),
        ("mat-12x12", [12.0, 14.5])
    );
    for from in ["from = \"by_laser\"", "from = 3", "from = \"shipped\"", ""] {
        let zero = read(&good.replace("from = \"measured\"", from));
        assert_eq!(zero.own, own(ValueFrom::Typed, "2026-02-03"), "{from}");
        assert!(zero.check.is_some());
    }
    // Without `at` the value was removed. One that is no pair of numbers is
    // none at all, and the shipped one counts.
    let removed = read("[machine.zero.own]\nfrom = \"typed\"\n");
    assert_eq!(removed.own.unwrap().at, None);
    for at in ["\"far\"", "[1.0]", "[1.0, 2.0, 3.0]", "[1.0, \"x\"]"] {
        let zero = read(&good.replace("at = [11.4, 14.8]\nfrom", &format!("at = {at}\nfrom")));
        assert_eq!(zero.own, None, "{at}");
    }
    for zero in [
        "[machine.zero]\nown = 3\ncheck = [1]\n",
        "[machine.zero.check]\nmat_id = \"mat-12x12\"\n",
        "[machine.zero.check]\nplotter_mm = [1, 2]\nmat_id = 3\nmat_mm = [1, 2]\n",
    ] {
        assert!(read(zero).is_empty(), "{zero}");
    }
    let old = OLD.replace("name = \"Cameo\"", "name = \"Cameo\"\nzero = 7");
    std::fs::write(d.path().join(FILE_NAME), old).unwrap();
    assert!(Machines::read(d.path()).unwrap().list[0].zero.is_empty());

    // The file of the mats stays strict.
    let mats = d.path().join(flatcraft_device::MATS_FILE);
    let value = |rest: &str| {
        format!("[[value]]\nmat = \"mat:x\"\nzero = {{ at = [12.0, 14.5], {rest} }}\n")
    };
    for (rest, problems) in [
        ("from = \"typed\"", 0),
        ("from = \"typed\", new = 1", 1),
        ("from = \"by_laser\"", 1),
    ] {
        std::fs::write(&mats, value(rest)).unwrap();
        let s = ProfileStore::load_with(d.path(), "").unwrap();
        assert_eq!(s.diagnostics().len(), problems, "{rest}");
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
