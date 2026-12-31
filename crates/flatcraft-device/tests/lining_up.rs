//! The mats of the brands in every plotter that takes their size, and the
//! measured values of mats and plotters. Every number is made up.

use std::fs;
use std::path::Path;

use flatcraft_device::gpgl::{CutSettings, EmitPath, GeometryKind, emit_job};
use flatcraft_device::lining_up::{SHIPPED, Value, shipped_problems};
use flatcraft_device::*;
use kurbo::Point;
use tempfile::{TempDir, tempdir};

const CAMEO: &str = "silhouette-cameo-2";
const FIELDS: [MatField; 4] = MatField::ALL;

/// A made-up maker in four sizes, one of them measured, and a second maker.
const ACME: &str = r#"
[[mat]]
id = "acme-12x12"
maker = "Acme"
name = "Acme 12x12"
size_in = [12, 12]
zero = { at = [12.0, 14.5], measured = { by = "Test", on = "2026-01-02", times = 3 } }
grid = { at = [250.0, 260.0], measured = { by = "Test", on = "2026-01-02", times = 3 } }
glue = { at = [200.0, 300.0], measured = { by = "Test", on = "2026-01-02", times = 3 } }
outline = { at = [400.0, 500.0], measured = { by = "Test", on = "2026-01-02", times = 3 } }

[[mat]]
id = "acme-12x24"
maker = "Acme"
name = "Acme 12x24"
size_in = [12, 24]

[[mat]]
id = "acme-15x15"
maker = "Acme"
name = "Acme 15x15"
size_in = [15, 15]

[[mat]]
id = "acme-24x24"
maker = "Acme"
name = "Acme 24x24"
size_in = [24, 24]

[[mat]]
id = "bolt-12x12"
maker = "Bolt"
name = "Bolt 12x12"
size_in = [12, 12]

[plotter.silhouette-cameo-2]
zero = { at = [11.4, 14.8], measured = { by = "Test", on = "2026-01-02", times = 10 } }
"#;

fn acme() -> (TempDir, ProfileStore) {
    let d = tempdir().unwrap();
    let s = ProfileStore::load_with(d.path(), ACME).unwrap();
    (d, s)
}

fn again(d: &TempDir) -> ProfileStore {
    ProfileStore::load_with(d.path(), ACME).unwrap()
}

fn mat(s: &ProfileStore, plotter: &str, id: &str) -> Media {
    let p = s.plotter(plotter).unwrap();
    let m = p.media.iter().find(|m| m.id == id);
    m.unwrap_or_else(|| panic!("{plotter} has no {id}")).clone()
}

fn ids(s: &ProfileStore, plotter: &str) -> Vec<String> {
    let p = s.plotter(plotter).unwrap();
    p.media.into_iter().map(|m| m.id).collect()
}

fn at(v: Option<Value>) -> Option<[f64; 2]> {
    v.map(|v| v.at)
}

fn typed(at: [f64; 2]) -> Option<OwnValue> {
    Some(OwnValue {
        at: Some(at),
        from: ValueFrom::Typed,
        on: "2026-02-03".into(),
    })
}

fn removed() -> Option<OwnValue> {
    Some(OwnValue {
        at: None,
        from: ValueFrom::Typed,
        on: "2026-02-03".into(),
    })
}

fn own_mat(name: &str, size_in: [f64; 2]) -> MatType {
    MatType {
        id: String::new(),
        maker: "Garage".into(),
        name: name.into(),
        size_in,
        zero_mm: None,
        grid_mm: None,
        glue_mm: None,
        outline_mm: None,
    }
}

fn write(dir: &Path, file: &str, text: &str) {
    let path = dir.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn a_mat_of_a_brand_is_in_every_plotter_that_takes_its_size() {
    let (_d, mut s) = acme();
    // The Cameo 1 grid is a little smaller than the mat, and so are those
    // of the wide plotters.
    for (plotter, mats) in [
        (CAMEO, &["12x12", "12x24"][..]),
        ("simulator:silhouette-cameo-2", &["12x12", "12x24"]),
        ("file-output-gpgl-cameo2", &["12x12", "12x24"]),
        ("silhouette-cameo-1", &["12x12", "12x24"]),
        ("cricut-design-space-svg", &["12x12", "12x24"]),
        ("silhouette-cameo-4-plus", &["15x15"]),
        ("silhouette-cameo-4-pro", &["24x24"]),
        ("silhouette-cameo-pro-mk2", &["24x24"]),
    ] {
        let there: Vec<String> = ids(&s, plotter)
            .into_iter()
            .filter(|id| id.starts_with("mat:acme"))
            .collect();
        let want: Vec<String> = mats.iter().map(|m| format!("mat:acme-{m}")).collect();
        assert_eq!(there, want, "{plotter}");
    }
    // Behind the mats and the roll of the preset, so the first mat stays.
    let list = ids(&s, CAMEO);
    assert_eq!(list[..3], ["mat-12x12", "mat-12x24", "no-mat"]);

    // An own mat, too, at once.
    let before = s.revision();
    let id = s
        .save_own_mat(own_mat("Old faithful", [12.0, 12.0]))
        .unwrap();
    assert!(s.revision() > before);
    assert_eq!(id, "own-old-faithful");
    for plotter in [CAMEO, "silhouette-cameo-5"] {
        let m = mat(&s, plotter, "mat:own-old-faithful");
        assert_eq!(m.name, "Old faithful");
    }
    s.delete_own_mat(&id).unwrap();
    assert!(!ids(&s, CAMEO).contains(&"mat:own-old-faithful".to_string()));
}

#[test]
fn a_plotter_without_that_size_does_not_list_it() {
    let (_d, s) = acme();
    for plotter in [
        "silhouette-portrait-3",
        "jinka-xl-pro-721",
        "file-output-hpgl",
    ] {
        assert!(
            ids(&s, plotter).iter().all(|id| catalogue_id(id).is_none()),
            "{plotter}"
        );
    }
    assert!(!ids(&s, CAMEO).contains(&"mat:acme-24x24".to_string()));
    assert!(!ids(&s, "silhouette-cameo-4-plus").contains(&"mat:acme-12x12".to_string()));
}

#[test]
fn a_brand_mat_without_a_value_is_its_host_mat_but_for_name_and_id() {
    // The plotter has a value, the mats have none.
    let without: Vec<&str> = (ACME.lines())
        .filter(|l| !(l.contains("measured") && l.contains("times = 3")))
        .collect();
    let d = tempdir().unwrap();
    let s = ProfileStore::load_with(d.path(), &without.join("\n")).unwrap();
    let path = EmitPath {
        points: [(10., 10.), (30., 10.), (30., 30.), (10., 10.)]
            .into_iter()
            .map(Point::from)
            .collect(),
        note: "shape".into(),
        speeds: Vec::new(),
    };
    let settings = CutSettings {
        speed: 5,
        force: 10,
        track_enhancing: false,
    };
    let bytes = |p: &PlotterProfile, mat: &str| {
        let paths = std::slice::from_ref(&path);
        let job = emit_job(paths, GeometryKind::Tip, p, mat, &settings);
        job.unwrap().bytes
    };
    let mut compared = 0;
    let presets = s.plotters().into_iter().chain(s.developer_plotters());
    for info in presets {
        let p = s.lined_up(s.plotter(&info.id).unwrap(), None);
        for m in p.media.iter().filter(|m| m.id.starts_with("mat:")) {
            assert!(FIELDS.iter().all(|f| s.mat_value(m, *f).is_none()));
            let host_id = m.id.replace("mat:acme", "mat").replace("mat:bolt", "mat");
            let host = p.media.iter().find(|h| h.id == host_id).unwrap();
            assert_ne!(m.name, host.name);
            let as_host = Media {
                id: host.id.clone(),
                name: host.name.clone(),
                color: host.color,
                ..m.clone()
            };
            assert_eq!(as_host, *host, "{}: {}", info.id, m.id);
            if matches!(p.protocol, Protocol::Gpgl { .. }) {
                let same = bytes(&p, &m.id) == bytes(&p, &host.id);
                assert!(same, "{}: {}", info.id, m.id);
                compared += 1;
            }
        }
    }
    assert!(compared > 10, "only {compared} compared");

    // With a value it is cut elsewhere, so the comparison can fail.
    let (_d, s) = acme();
    let p = s.lined_up(s.plotter(CAMEO).unwrap(), None);
    assert_ne!(bytes(&p, "mat:acme-12x12"), bytes(&p, "mat-12x12"));
    assert_eq!(bytes(&p, "mat:bolt-12x12"), bytes(&p, "mat-12x12"));
}

#[test]
fn a_brand_mat_does_not_take_the_colour_of_its_host() {
    let (_d, mut s) = acme();
    let mut mine = s.plotter(CAMEO).unwrap();
    mine.id = "mine".into();
    mine.name = "Mine".into();
    mine.media[0].color = Some([1, 2, 3]);
    s.save_user_plotter(&mine, CAMEO).unwrap();
    assert_eq!(mat(&s, "mine", "mat-12x12").color, Some([1, 2, 3]));
    assert_eq!(mat(&s, "mine", "mat:acme-12x12").color, None);
}

#[test]
fn a_saved_preset_never_holds_catalogue_mats() {
    let (d, mut s) = acme();
    let mut mine = s.plotter(CAMEO).unwrap();
    assert!(mine.media.iter().any(|m| m.id == "mat:acme-12x12"));
    mine.id = "mine".into();
    mine.name = "Mine".into();
    s.save_user_plotter(&mine, CAMEO).unwrap();
    let mut whole = mine.clone();
    whole.id = "whole".into();
    whole.name = "Whole".into();
    s.save_whole_plotter(&whole).unwrap();
    for id in ["mine", "whole"] {
        let text = fs::read_to_string(d.path().join(format!("plotters/{id}.toml"))).unwrap();
        assert!(!text.contains("mat:") && !text.contains("Acme"), "{text}");
        let edited = s.plotter_unchecked(id).unwrap();
        assert!(edited.media.iter().all(|m| catalogue_id(&m.id).is_none()));
        assert!(ids(&s, id).contains(&"mat:acme-12x12".to_string()));
    }
    let sim = s.plotter_unchecked("simulator:mine").unwrap();
    assert!(sim.media.iter().all(|m| catalogue_id(&m.id).is_none()));
    assert!(s.modified_plotter_fields("mine").is_empty());
}

#[test]
fn own_goes_before_shipped_and_removed_means_none() {
    let (d, mut s) = acme();
    let acme = mat(&s, CAMEO, "mat:acme-12x12");
    assert_eq!(
        s.mat_value(&acme, MatField::Zero),
        Some(Value {
            at: [12.0, 14.5],
            from: ValueFrom::Shipped,
            on: Some("2026-01-02".into()),
            of_mat: None,
        })
    );
    let before = s.revision();
    s.set_mat_value(&acme, MatField::Zero, typed([11.4, 14.8]))
        .unwrap();
    assert!(s.revision() > before);
    let own = Value {
        at: [11.4, 14.8],
        from: ValueFrom::Typed,
        on: Some("2026-02-03".into()),
        of_mat: None,
    };
    assert_eq!(s.mat_value(&acme, MatField::Zero), Some(own.clone()));
    assert_eq!(
        at(s.shipped_mat_value(&acme, MatField::Zero)),
        Some([12.0, 14.5])
    );
    // The same in every plotter and after a restart.
    let s2 = again(&d);
    let other = mat(&s2, "silhouette-cameo-1", "mat:acme-12x12");
    assert_eq!(s2.mat_value(&other, MatField::Zero), Some(own));

    s.set_mat_value(&acme, MatField::Zero, removed()).unwrap();
    for s in [&s, &again(&d)] {
        assert_eq!(s.mat_value(&acme, MatField::Zero), None);
        assert_eq!(s.own_mat_value(&acme, MatField::Zero).unwrap().at, None);
    }
    // A mat without any value says so.
    let bolt = mat(&s, CAMEO, "mat:bolt-12x12");
    for f in FIELDS {
        assert_eq!(s.mat_value(&bolt, f), None);
    }
}

#[test]
fn a_mat_of_a_preset_has_one_value_per_id_and_size() {
    let (d, mut s) = acme();
    let mut mine = s.plotter(CAMEO).unwrap();
    mine.id = "mine".into();
    mine.name = "Mine".into();
    mine.media[0].height_mm = 500.0;
    s.save_user_plotter(&mine, CAMEO).unwrap();

    let plain = mat(&s, CAMEO, "mat-12x12");
    s.set_mat_value(&plain, MatField::Zero, typed([12.0, 14.5]))
        .unwrap();
    let s = again(&d);
    let zero = |plotter, id| at(s.mat_value(&mat(&s, plotter, id), MatField::Zero));
    assert_eq!(zero("silhouette-cameo-5", "mat-12x12"), Some([12.0, 14.5]));
    assert_eq!(zero("mine", "mat-12x12"), None, "another size, another mat");
    assert_eq!(zero(CAMEO, "mat-12x24"), None);
    // A mat of a brand is the same mat, also on a host of another size.
    assert_eq!(zero("mine", "mat:acme-12x12"), Some([12.0, 14.5]));
    let mut s = s;
    let on_mine = mat(&s, "mine", "mat:acme-12x12");
    s.set_mat_value(&on_mine, MatField::Zero, typed([14.0, 14.0]))
        .unwrap();
    let on_cameo = mat(&s, CAMEO, "mat:acme-12x12");
    assert_eq!(
        at(s.mat_value(&on_cameo, MatField::Zero)),
        Some([14.0, 14.0])
    );
}

#[test]
fn back_to_the_shipped_value() {
    let (d, mut s) = acme();
    let acme = mat(&s, CAMEO, "mat:acme-12x12");
    for f in FIELDS {
        let shipped = s.mat_value(&acme, f).unwrap();
        assert_eq!(shipped.from, ValueFrom::Shipped);
        let mine = shipped.at.map(|v| v - 1.0);
        for change in [typed(mine), removed()] {
            s.set_mat_value(&acme, f, change).unwrap();
            assert_ne!(s.mat_value(&acme, f), Some(shipped.clone()), "{f:?}");
            s.set_mat_value(&acme, f, None).unwrap();
            assert_eq!(s.mat_value(&acme, f), Some(shipped.clone()), "{f:?}");
            assert_eq!(s.own_mat_value(&acme, f), None);
        }
    }
    let text = fs::read_to_string(d.path().join(MATS_FILE)).unwrap();
    assert!(!text.contains("acme"), "nothing is left behind: {text}");
}

#[test]
fn the_sizes_of_a_shipped_mat_can_be_changed() {
    let (d, mut s) = acme();
    let acme = mat(&s, CAMEO, "mat:acme-12x12");
    // Glue that ends before the grid is the limit, past it the grid is.
    assert_eq!(s.mat_hold_mm(&acme), Some([200.0, 260.0]));
    s.set_mat_value(&acme, MatField::Grid, typed([210.0, 220.0]))
        .unwrap();
    s.set_mat_value(&acme, MatField::Glue, typed([240.0, 190.0]))
        .unwrap();
    s.set_mat_value(&acme, MatField::Outline, typed([600.0, 700.0]))
        .unwrap();
    let mut s = again(&d);
    for (f, want) in [
        (MatField::Grid, [210.0, 220.0]),
        (MatField::Glue, [240.0, 190.0]),
        (MatField::Outline, [600.0, 700.0]),
    ] {
        let v = s.mat_value(&acme, f).unwrap();
        assert_eq!((v.at, v.from), (want, ValueFrom::Typed));
    }
    assert_eq!(s.mat_hold_mm(&acme), Some([210.0, 190.0]));
    let zero = s.mat_value(&acme, MatField::Zero).unwrap();
    assert_eq!(
        zero.from,
        ValueFrom::Shipped,
        "the others keep their source"
    );

    // Without a measured grid that of the preset counts.
    s.set_mat_value(&acme, MatField::Grid, removed()).unwrap();
    assert_eq!(s.mat_hold_mm(&acme), Some([240.0, 190.0]));
    s.set_mat_value(&acme, MatField::Glue, removed()).unwrap();
    assert_eq!(s.mat_hold_mm(&acme), None);
}

#[test]
fn the_maker_stands_in_only_when_its_sizes_agree() {
    let (_d, mut s) = acme();
    let wide = mat(&s, "silhouette-cameo-4-plus", "mat:acme-15x15");
    let v = s.mat_value(&wide, MatField::Zero).unwrap();
    assert_eq!((v.at, v.from), ([12.0, 14.5], ValueFrom::ShippedForMaker));
    // The sizes themselves differ by nature.
    for f in &FIELDS[1..] {
        assert_eq!(s.mat_value(&wide, *f), None);
    }

    let with = |zero: &str| {
        let line = "size_in = [12, 24]";
        let measured = "measured = { by = \"Test\", on = \"2026-01-02\", times = 1 }";
        let text = ACME.replace(
            line,
            &format!("{line}\nzero = {{ at = {zero}, {measured} }}"),
        );
        let d = tempdir().unwrap();
        let s = ProfileStore::load_with(d.path(), &text).unwrap();
        s.mat_value(&wide, MatField::Zero).map(|v| v.at)
    };
    assert_eq!(with("[12.0, 14.8]"), Some([12.0, 14.5]));
    assert_eq!(with("[11.4, 14.5]"), None, "0.6 mm apart sideways");
    assert_eq!(with("[12.0, 14.0]"), Some([12.0, 14.5]), "just 0.5 mm");
    assert_eq!(with("[12.0, 12.0]"), None);

    // The maker of an own mat is a plain name.
    let id = s
        .save_own_mat(MatType {
            maker: "Acme".into(),
            ..own_mat("Copycat", [12.0, 12.0])
        })
        .unwrap();
    let copycat = mat(&s, CAMEO, &format!("mat:{id}"));
    assert_eq!(s.mat_value(&copycat, MatField::Zero), None);
}

#[test]
fn a_copy_of_a_preset_has_the_value_of_its_plotter() {
    let (_d, mut s) = acme();
    let mut mine = s.plotter(CAMEO).unwrap();
    mine.id = "mine".into();
    mine.name = "Mine".into();
    s.save_user_plotter(&mine, CAMEO).unwrap();
    let mut save = |id: &str, parent: &str, change: &dyn Fn(&mut PlotterProfile)| {
        let mut p = mine.clone();
        p.id = id.into();
        p.name = id.into();
        change(&mut p);
        s.save_user_plotter(&p, parent).unwrap();
    };
    save("copy-of-mine", "mine", &|_| ());
    save("other-usb", "mine", &|p| {
        p.transport = TransportSpec::Usb { vid: 1, pid: 2 };
    });
    save("other-language", "mine", &|p| {
        p.protocol = Protocol::Gpgl {
            dialect: GpglDialect::Cameo4Plus,
        };
    });
    for id in [
        CAMEO,
        "simulator:silhouette-cameo-2",
        "file-output-gpgl-cameo2",
        "test-machine",
        "mine",
        "simulator:mine",
        "copy-of-mine",
    ] {
        let v = s
            .shipped_plotter_value(id)
            .unwrap_or_else(|| panic!("{id}"));
        assert_eq!((v.at, v.from), ([11.4, 14.8], ValueFrom::Shipped), "{id}");
    }
    for id in [
        "other-usb",
        "other-language",
        "silhouette-cameo-3",
        "cricut-design-space-svg",
        "nope",
    ] {
        assert_eq!(s.shipped_plotter_value(id), None, "{id}");
    }
}

#[test]
fn a_zero_outside_the_mat_is_refused() {
    let (d, mut s) = acme();
    let acme = mat(&s, CAMEO, "mat:acme-12x12");
    let bolt = mat(&s, CAMEO, "mat:bolt-12x12");
    let roll = mat(&s, CAMEO, "no-mat");
    let why = |s: &mut ProfileStore, m: &Media, f, v| {
        let e = s.set_mat_value(m, f, v).unwrap_err();
        assert!(matches!(e, ProfileError::Mat { .. }));
        e.to_string()
    };
    use MatField::{Glue, Grid, Outline, Zero};
    for (m, f, v, says) in [
        (&acme, Zero, [400.0, 14.5], "400.0 x 500.0"),
        // Without a known outline the nominal size counts.
        (&bolt, Zero, [12.0, 305.0], "304.8 x 304.8"),
        (&acme, Zero, [-0.1, 14.5], "negative"),
        (&acme, Zero, [f64::NAN, 14.5], "two numbers"),
        (&acme, Grid, [f64::INFINITY, 260.0], "two numbers"),
        (&acme, Grid, [0.0, 260.0], "above 0"),
        (&acme, Glue, [200.0, -1.0], "above 0"),
        (&acme, Outline, [12.0, 500.0], "printed zero"),
        // 12.0 + 250.0 is more than 255.0.
        (&acme, Outline, [255.0, 500.0], "262.0 x 274.5"),
        (&acme, Grid, [388.1, 260.0], "must end on the mat"),
        (&roll, Zero, [12.0, 14.5], "roll"),
    ] {
        let text = why(&mut s, m, f, typed(v));
        assert!(text.contains(says), "{f:?} {v:?}: {text}");
        assert!(text.contains(&m.name), "{text}");
    }
    let shipped = Some(OwnValue {
        at: Some([12.0, 14.5]),
        from: ValueFrom::Shipped,
        on: String::new(),
    });
    why(&mut s, &acme, Zero, shipped);
    assert!(!d.path().join(MATS_FILE).exists(), "nothing was written");
    assert_eq!(s.revision(), 0);
    // A grid may end beyond the nominal size: nobody measured the mat.
    s.set_mat_value(&bolt, Zero, typed([12.0, 14.5])).unwrap();
    s.set_mat_value(&bolt, Grid, typed([700.0, 700.0])).unwrap();
}

#[test]
fn an_own_mat_needs_a_free_name_and_a_size() {
    let (d, mut s) = acme();
    let id = s.save_own_mat(own_mat("Mine", [12.0, 12.0])).unwrap();
    for (name, size, says) in [
        ("  ", [12.0, 12.0], "needs a name"),
        (" mine ", [12.0, 24.0], "already"),
        ("ACME 12x12", [12.0, 12.0], "already"),
        ("Mat 12x12", [12.0, 12.0], "already"),
        ("Fine", [0.0, 12.0], "above 0"),
        ("Fine", [12.0, 4_000_000.0], "not supported"),
        ("Fine", [-4.5, 12.0], "above 0"),
        ("Fine", [f64::NAN, 12.0], "two numbers"),
        ("Fine", [4.5, f64::INFINITY], "two numbers"),
    ] {
        let e = s.save_own_mat(own_mat(name, size)).unwrap_err().to_string();
        assert!(e.contains(says), "{name}: {e}");
    }
    let far = MatType {
        zero_mm: Some([12.0, 400.0]),
        ..own_mat("Far", [12.0, 12.0])
    };
    assert!(s.save_own_mat(far).is_err());
    let shipped = s.mat_types()[0].clone();
    assert!(s.save_own_mat(shipped.clone()).is_err());
    assert!(s.delete_own_mat(&shipped.id).is_err());

    // A changed mat keeps the source and the day of what did not change.
    let media = mat(&s, CAMEO, &format!("mat:{id}"));
    let measured = OwnValue {
        at: Some([12.0, 14.5]),
        from: ValueFrom::Measured,
        on: "2026-02-03".into(),
    };
    s.set_mat_value(&media, MatField::Zero, Some(measured.clone()))
        .unwrap();
    let mut t = s.mat_types().into_iter().find(|t| t.id == id).unwrap();
    assert!(t.is_own());
    assert_eq!(t.zero_mm, Some([12.0, 14.5]));
    t.name = "Mine, renamed".into();
    t.outline_mm = Some([400.0, 500.0]);
    assert_eq!(s.save_own_mat(t.clone()).unwrap(), id, "the id stays");
    let s2 = again(&d);
    assert_eq!(s2.own_mat_value(&media, MatField::Zero), Some(&measured));
    let outline = s2.mat_value(&media, MatField::Outline).unwrap();
    assert_eq!((outline.from, outline.on), (ValueFrom::Typed, None));
    assert_eq!(s2.mat_types().last(), Some(&t));

    // Names without a letter for an id, and the values go with the mat.
    assert_eq!(
        s.save_own_mat(own_mat("垫子", [12.0, 12.0])).unwrap(),
        "own-mat"
    );
    assert_eq!(
        s.save_own_mat(own_mat("毯", [12.0, 12.0])).unwrap(),
        "own-mat-2"
    );
    s.delete_own_mat(&id).unwrap();
    assert_eq!(s.mat_value(&media, MatField::Zero), None);
    assert!(
        s.set_mat_value(&media, MatField::Zero, typed([12.0, 14.5]))
            .is_err()
    );
}

#[test]
fn a_broken_mats_file_is_named_and_kept() {
    for text in [
        "[[value",
        "[[value]]\nmat = \"mat:acme-12x12\"\nzero = { at = [nan, 1.0], from = \"typed\" }\n",
        "[[value]]\nmat = \"mat:acme-12x12\"\nzero = { at = [12.0, 14.5], from = \"shipped\" }\n",
        "[[mat]]\nid = \"acme-12x12\"\nname = \"No own id\"\nsize_in = [12, 12]\n",
        "from_a_newer_flatcraft = 1\n",
        "[[value]]\nmat = \"mat:acme-12x12\"\nzero = { at = [12.0, 14.5], from = \"typed\", on = \"soon\" }\n",
        "[[mat]]\nid = \"own-x\"\nname = \"X\"\nsize_in = [nan, 12]\n",
    ] {
        let d = tempdir().unwrap();
        write(d.path(), MATS_FILE, text);
        let mut s = again(&d);
        let [found] = s.diagnostics() else {
            panic!("{text}: {:?}", s.diagnostics());
        };
        assert_eq!(found.path, d.path().join(MATS_FILE));
        assert_eq!(found.id, None);
        // The rest works, with the shipped values.
        let acme = mat(&s, CAMEO, "mat:acme-12x12");
        assert_eq!(at(s.mat_value(&acme, MatField::Zero)), Some([12.0, 14.5]));
        let e = s.set_mat_value(&acme, MatField::Zero, None).unwrap_err();
        assert!(e.to_string().contains("can't be read"), "{e}");
        assert!(s.save_own_mat(own_mat("Mine", [12.0, 12.0])).is_err());
        assert_eq!(fs::read_to_string(d.path().join(MATS_FILE)).unwrap(), text);

        // Once it is gone it goes on, with the same shipped values.
        fs::remove_file(d.path().join(MATS_FILE)).unwrap();
        s.reload().unwrap();
        assert!(s.diagnostics().is_empty());
        s.set_mat_value(&acme, MatField::Zero, typed([14.0, 14.0]))
            .unwrap();
        s.reload().unwrap();
        assert_eq!(at(s.mat_value(&acme, MatField::Zero)), Some([14.0, 14.0]));
    }
}

/// A profiles folder as 0.1.0 left it: presets of the person that list a
/// mat of their own and hide one, and notes. There was no mats file.
#[test]
fn a_profiles_folder_of_0_1_0_loads() {
    let d = tempdir().unwrap();
    let old = r#"id = "old"
name = "Old"
inherits = "silhouette-cameo-2"
scale_x = 1.01
media = [
  { id = "my-mat", name = "My mat", kind = "Mat", width_mm = 304.8, height_mm = 330.2, calibrated = true, grid = { origin_x_mm = 1.0, origin_y_mm = 2.0, width_mm = 300.0, height_mm = 304.8 } },
  { id = "no-mat", name = "No mat", kind = "NoMat", width_mm = 304.8, height_mm = 3000.0, calibrated = false, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 3000.0 } },
  { id = "mat-12x24", hidden = true },
]
"#;
    write(d.path(), "plotters/old.toml", old);
    write(
        d.path(),
        PRESET_NOTES_FILE,
        "[plotters]\nsilhouette-cameo-2 = \"Mine\"\n",
    );
    let shipped = ProfileStore::load(d.path()).unwrap();
    assert!(shipped.diagnostics().is_empty());
    assert_eq!(
        shipped.plotter(CAMEO).unwrap().notes.as_deref(),
        Some("Mine")
    );
    let own = shipped.plotter_unchecked("old").unwrap();
    let grid = own.media.iter().find(|m| m.id == "my-mat").unwrap().grid;
    assert_eq!([grid.origin_x_mm, grid.origin_y_mm], [1.0, 2.0]);

    // With mats of a brand the mats of the preset stay as they are.
    let s = again(&d);
    let p = s.plotter("old").unwrap();
    assert_eq!(p.media[..own.media.len()], own.media[..]);
    assert!(p.media.iter().any(|m| m.id == "mat:acme-12x12"));
    assert!(!p.media.iter().any(|m| m.id == "mat:acme-12x24"));
    assert!(!d.path().join(MATS_FILE).exists(), "loading writes nothing");
    assert_eq!(
        fs::read_to_string(d.path().join("plotters/old.toml")).unwrap(),
        old
    );
}

#[test]
fn every_shipped_value_says_when_it_was_measured() {
    assert_eq!(shipped_problems(SHIPPED), Vec::<String>::new());
    assert_eq!(shipped_problems(ACME), Vec::<String>::new());

    let line = ", measured = { by = \"Test\", on = \"2026-01-02\", times = 3 }";
    let found = |text: &str| shipped_problems(text).join("\n");
    // Each field of a mat, and the plotter, one at a time.
    for (start, says) in [
        ("zero = { at = [12.0, 14.5]", "the printed zero"),
        ("grid = { at = [250.0, 260.0]", "the printed grid"),
        ("glue = { at = [200.0, 300.0]", "the glue"),
        ("outline = { at = [400.0, 500.0]", "the whole mat"),
    ] {
        let text = ACME.replace(&format!("{start}{line}"), start);
        assert_ne!(text, ACME);
        let want = format!("mat 'acme-12x12': {says} does not say when it was measured");
        assert_eq!(found(&text), want);
    }
    let plotter = ACME.replace(
        ", measured = { by = \"Test\", on = \"2026-01-02\", times = 10 }",
        "",
    );
    assert_eq!(
        found(&plotter),
        "plotter 'silhouette-cameo-2': the zero does not say when it was measured"
    );
    for (from, to, says) in [
        ("on = \"2026-01-02\"", "on = \"soon\"", "YYYY-MM-DD"),
        ("by = \"Test\"", "by = \"\"", "who"),
        ("times = 3", "times = 0", "0 times"),
        ("[12.0, 14.5]", "[900.0, 14.5]", "must lie on the mat"),
        ("id = \"bolt-12x12\"", "id = \"own-12x12\"", "no 'own-'"),
        ("id = \"bolt-12x12\"", "id = \"acme-12x12\"", "has the id"),
        ("plotter.silhouette-cameo-2", "plotter.nope", "no such"),
        (
            "plotter.silhouette-cameo-2",
            "plotter.file-output-gpgl-cameo2",
            "no plotter model",
        ),
        ("maker = \"Bolt\"", "maker = \"ACME\"", "'ACME' and 'Acme'"),
        (
            "maker = \"Bolt\"",
            "maker = \"Ac me \"",
            "'Ac me ' and 'Acme'",
        ),
    ] {
        let text = found(&ACME.replace(from, to));
        assert!(text.contains(says), "{to}: {text}");
    }
}

/// A person may have written a mat with such an id into a preset. It is a
/// mat of that preset, not one of the catalogue.
#[test]
fn a_mat_of_a_preset_may_have_an_id_like_the_catalogue() {
    let d = tempdir().unwrap();
    let mats = r#"id = "hand"
name = "Hand"
inherits = "silhouette-cameo-2"
media = [
  { id = "mat:mine", name = "By hand", width_mm = 700.0, height_mm = 800.0 },
  { id = "mat:bolt-12x12", name = "Also by hand", width_mm = 700.0, height_mm = 800.0 },
]
"#;
    write(d.path(), "plotters/hand.toml", mats);
    let mut s = again(&d);
    let mut p = s.plotter("hand").unwrap();
    p.scale_x = 1.01;
    s.save_user_plotter(&p, CAMEO).unwrap();
    let mut whole = p.clone();
    whole.scale_x = 1.02;
    let check = |s: &ProfileStore, scale: f64| {
        let kept = s.plotter_unchecked("hand").unwrap();
        assert_eq!(kept.scale_x, scale);
        let like: Vec<&str> = (kept.media.iter())
            .filter(|m| catalogue_id(&m.id).is_some())
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(like, ["By hand", "Also by hand"], "and no mat of Acme");
    };
    check(&again(&d), 1.01);
    s.save_whole_plotter(&whole).unwrap();
    check(&again(&d), 1.02);

    // Under a new id, too, renamed or not, but no mat of the catalogue.
    for (id, parent) in [("new", Some(CAMEO)), ("new-whole", None)] {
        let mut new = p.clone();
        new.id = id.into();
        new.name = id.into();
        match parent {
            Some(parent) => s.save_user_plotter(&new, parent).unwrap(),
            None => s.save_whole_plotter(&new).unwrap(),
        }
        let kept = again(&d).plotter_unchecked(id).unwrap();
        let like: Vec<&str> = (kept.media.iter())
            .filter(|m| catalogue_id(&m.id).is_some())
            .map(|m| m.name.as_str())
            .collect();
        assert_eq!(like, ["By hand", "Also by hand"], "{id}");
    }
    let mut plain = s.plotter(CAMEO).unwrap();
    plain.id = "plain".into();
    plain.name = "Plain".into();
    s.save_whole_plotter(&plain).unwrap();
    let kept = s.plotter_unchecked("plain").unwrap();
    assert!(kept.media.iter().all(|m| catalogue_id(&m.id).is_none()));

    // A copy takes the mat along, and a value belongs to its size, too.
    let mut copy = p.clone();
    copy.id = "copy".into();
    copy.name = "Copy".into();
    let i = copy.media.iter().position(|m| m.id == "mat:mine").unwrap();
    copy.media[i].height_mm = 900.0;
    copy.media[i].grid.height_mm = 900.0;
    s.save_user_plotter(&copy, CAMEO).unwrap();
    let mine = mat(&s, "hand", "mat:mine");
    s.set_mat_value(&mine, MatField::Zero, typed([12.0, 14.5]))
        .unwrap();
    let s = again(&d);
    assert!(s.diagnostics().is_empty(), "{:?}", s.diagnostics());
    assert_eq!(at(s.mat_value(&mine, MatField::Zero)), Some([12.0, 14.5]));
    let other = mat(&s, "copy", "mat:mine");
    assert_eq!(s.mat_value(&other, MatField::Zero), None);
}

#[test]
fn the_zero_of_the_maker_counts_for_the_other_sizes() {
    let (_d, mut s) = acme();
    let wide = mat(&s, "silhouette-cameo-4-plus", "mat:acme-15x15");
    s.set_mat_value(&wide, MatField::Outline, typed([390.0, 900.0]))
        .unwrap();
    let e = s
        .set_mat_value(&wide, MatField::Grid, typed([380.0, 100.0]))
        .unwrap_err();
    assert!(e.to_string().contains("392.0 x 114.5"), "{e}");
    s.set_mat_value(&wide, MatField::Grid, typed([370.0, 100.0]))
        .unwrap();

    // The same in the shipped file.
    let line = "size_in = [15, 15]";
    let m = "measured = { by = \"Test\", on = \"2026-01-02\", times = 1 }";
    let sizes = format!(
        "{line}\ngrid = {{ at = [380.0, 100.0], {m} }}\noutline = {{ at = [390.0, 900.0], {m} }}"
    );
    let found = shipped_problems(&ACME.replace(line, &sizes)).join("\n");
    assert!(found.contains("392.0 x 114.5"), "{found}");
}

#[test]
fn the_day_of_a_value_is_a_day_or_empty() {
    let (_d, mut s) = acme();
    let acme = mat(&s, CAMEO, "mat:acme-12x12");
    let with = |on: &str| {
        Some(OwnValue {
            at: Some([12.0, 14.5]),
            from: ValueFrom::Measured,
            on: on.into(),
        })
    };
    for on in [
        "soon",
        "2026-2-3",
        "03.02.2026",
        "2026-13-01",
        "2026-02-00",
        " ",
    ] {
        let e = s.set_mat_value(&acme, MatField::Zero, with(on));
        let e = e.expect_err(on).to_string();
        assert!(e.contains("YYYY-MM-DD"), "{on}: {e}");
    }
    for on in ["", "2026-02-03"] {
        s.set_mat_value(&acme, MatField::Zero, with(on)).unwrap();
        let day = s.mat_value(&acme, MatField::Zero).unwrap().on;
        assert_eq!(day.unwrap_or_default(), on);
    }
}

/// A folder in the place of the file: it cannot be read and not be written
/// over, on every system.
#[test]
fn a_mats_file_that_cannot_be_read_is_named() {
    let d = tempdir().unwrap();
    write(d.path(), "mats.toml/keep.txt", "mine");
    let mut s = again(&d);
    assert_eq!(s.diagnostics().len(), 1);
    assert_eq!(s.diagnostics()[0].path, d.path().join(MATS_FILE));
    let acme = mat(&s, CAMEO, "mat:acme-12x12");
    let e = s
        .set_mat_value(&acme, MatField::Zero, removed())
        .unwrap_err();
    assert!(e.to_string().contains("can't be read"), "{e}");
    assert!(d.path().join("mats.toml/keep.txt").exists());
}

#[test]
fn a_write_that_fails_changes_nothing() {
    let (d, mut s) = acme();
    let id = s.save_own_mat(own_mat("Mine", [12.0, 12.0])).unwrap();
    let acme = mat(&s, CAMEO, "mat:acme-12x12");
    s.set_mat_value(&acme, MatField::Zero, typed([14.0, 14.0]))
        .unwrap();
    // Since the store was loaded, a folder took the place of the file.
    fs::remove_file(d.path().join(MATS_FILE)).unwrap();
    write(d.path(), "mats.toml/keep.txt", "mine");
    let (before, types) = (s.revision(), s.mat_types());
    let io = |e: ProfileError| assert!(matches!(e, ProfileError::Io { .. }), "{e}");
    io(s.set_mat_value(&acme, MatField::Zero, None).unwrap_err());
    io(s.save_own_mat(own_mat("Second", [12.0, 12.0])).unwrap_err());
    io(s.delete_own_mat(&id).unwrap_err());
    assert_eq!(s.revision(), before);
    assert_eq!(s.mat_types(), types);
    assert_eq!(at(s.mat_value(&acme, MatField::Zero)), Some([14.0, 14.0]));
}

#[test]
fn half_inches_are_sizes_too() {
    let (d, mut s) = acme();
    let id = s
        .save_own_mat(own_mat("Slim 4.5 x 12", [4.5, 12.0]))
        .unwrap();
    assert_eq!(id, "own-slim-4.5-x-12");
    s.save_own_mat(own_mat("Plain", [12.0, 12.0])).unwrap();
    let text = fs::read_to_string(d.path().join(MATS_FILE)).unwrap();
    let flat: String = text.split_whitespace().collect();
    assert!(flat.contains("size_in=[4.5,12"), "{text}");
    assert!(!text.contains("12.0"), "whole sizes stay whole: {text}");
    let s = again(&d);
    assert!(s.diagnostics().is_empty(), "{:?}", s.diagnostics());
    let shown: Vec<String> = s.mat_types().iter().map(MatType::size_text).collect();
    assert_eq!(
        shown,
        [
            "12 x 12", "12 x 24", "15 x 15", "24 x 24", "12 x 12", "4.5 x 12", "12 x 12"
        ]
    );
    let slim = ACME.replace("bolt-12x12", "bolt-8.5x12");
    assert_eq!(
        shipped_problems(&slim.replace(
            "Bolt 12x12\"\nsize_in = [12, 12]",
            "Bolt\"\nsize_in = [8.5, 12]"
        )),
        Vec::<String>::new()
    );
}

/// Sizes half an inch apart are close together, and some plotters cut a
/// little less than their mat: still every mat has one size.
#[test]
fn every_mat_has_only_the_size_it_has() {
    let sizes = [4.5, 11.5, 12.0, 12.5, 14.5, 15.0, 15.5, 23.5, 24.0, 24.5];
    let mut text = String::new();
    for w in sizes {
        for h in sizes {
            text += &format!(
                "[[mat]]\nid = \"t-{w}x{h}\"\nmaker = \"T\"\nname = \"T {w}x{h}\"\nsize_in = [{w}, {h}]\n"
            );
        }
    }
    let d = tempdir().unwrap();
    // A plotter with mats of 11.5 inches: on the edge, with a border, and
    // one as wide as a 12 inch mat but not as high.
    let half = r#"id = "half"
name = "Half"
inherits = "silhouette-cameo-2"
media = [
  { id = "mat-12x12", name = "A", width_mm = 292.1, height_mm = 292.1 },
  { id = "mat-12x24", name = "B", width_mm = 304.8, height_mm = 330.2, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 292.1 } },
  { id = "b", name = "C", width_mm = 320.0, height_mm = 330.0, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 292.1, height_mm = 304.8 } },
]
"#;
    write(d.path(), "plotters/half.toml", half);
    let s = ProfileStore::load_with(d.path(), &text).unwrap();
    for (plotter, want) in [
        (CAMEO, &["12x12", "12x24"][..]),
        ("silhouette-cameo-1", &["12x12", "12x24"]),
        ("silhouette-cameo-4-plus", &["15x15"]),
        ("silhouette-cameo-4-pro", &["24x24"]),
        ("silhouette-cameo-pro-mk2", &["24x24"]),
        ("half", &["11.5x11.5", "11.5x12", "12x11.5"]),
    ] {
        let found: Vec<String> = ids(&s, plotter)
            .iter()
            .filter_map(|id| id.strip_prefix("mat:t-").map(str::to_string))
            .collect();
        assert_eq!(found, want, "{plotter}");
    }
}
