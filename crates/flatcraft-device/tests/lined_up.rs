//! From the value of a mat and the value of a plotter to the start of the
//! grid and the area a job may use. Every number is made up.

use std::fs;

use flatcraft_device::gpgl::emit::mat_code;
use flatcraft_device::gpgl::quantize::to_device;
use flatcraft_device::gpgl::{CutSettings, DevPoint, EmitError, EmitPath, GeometryKind, emit_job};
use flatcraft_device::lining_up::{Check, shipped_problems};
use flatcraft_device::*;
use kurbo::{Point, Rect};
use tempfile::{TempDir, tempdir};

const CAMEO: &str = "silhouette-cameo-2";
const CAMEO_1: &str = "silhouette-cameo-1";
const MAT: &str = "mat-12x12";
const ACME: &str = "mat:acme-12x12";
const BOLT: &str = "mat:bolt-12x12";
const ROLL: &str = "no-mat";

/// A mat with a printed zero, one without, and two measured plotters.
const VALUES: &str = r#"
[[mat]]
id = "acme-12x12"
maker = "Acme"
name = "Acme 12x12"
size_in = [12, 12]
zero = { at = [12.0, 14.5], measured = { by = "Test", on = "2026-01-02", times = 3 } }

[[mat]]
id = "bolt-12x12"
maker = "Bolt"
name = "Bolt 12x12"
size_in = [12, 12]

[plotter.silhouette-cameo-1]
zero = { at = [11.4, 14.8], measured = { by = "Test", on = "2026-01-02", times = 10 } }

[plotter.silhouette-cameo-2]
zero = { at = [11.4, 14.8], measured = { by = "Test", on = "2026-01-02", times = 10 } }
"#;

fn store(shipped: &str) -> (TempDir, ProfileStore) {
    let d = tempdir().unwrap();
    let s = ProfileStore::load_with(d.path(), shipped).unwrap();
    (d, s)
}

fn typed(at: [f64; 2]) -> OwnValue {
    OwnValue {
        at: Some(at),
        from: ValueFrom::Typed,
        on: "2026-02-03".into(),
    }
}

fn removed() -> OwnValue {
    OwnValue {
        at: None,
        ..typed([0.0; 2])
    }
}

fn own(at: [f64; 2]) -> PlotterZero {
    PlotterZero {
        own: Some(typed(at)),
        check: None,
    }
}

fn check(plotter_mm: [f64; 2], mat_id: &str, mat_mm: [f64; 2]) -> Check {
    Check {
        plotter_mm,
        mat_id: mat_id.into(),
        mat_mm,
        on: String::new(),
    }
}

fn mat_of<'a>(p: &'a PlotterProfile, id: &str) -> &'a Media {
    let m = p.media.iter().find(|m| m.id == id);
    m.unwrap_or_else(|| panic!("{} has no {id}", p.id))
}

/// `plotter` lined up with `zero`.
fn lined(s: &ProfileStore, plotter: &str, zero: Option<&PlotterZero>) -> PlotterProfile {
    s.lined_up(s.plotter(plotter).unwrap(), zero)
}

/// Its mat `id`.
fn lined_mat(s: &ProfileStore, plotter: &str, id: &str, zero: Option<&PlotterZero>) -> Media {
    mat_of(&lined(s, plotter, zero), id).clone()
}

fn origin(m: &Media) -> [f64; 2] {
    [m.grid.origin_x_mm, m.grid.origin_y_mm]
}

#[track_caller]
fn near(got: [f64; 2], want: [f64; 2]) {
    let off = (0..2).any(|i| (got[i] - want[i]).abs() > 1e-9);
    assert!(!off, "{got:?} is not {want:?}");
}

#[track_caller]
fn area_is(got: Rect, x: [f64; 2], y: [f64; 2]) {
    near([got.x0, got.x1], x);
    near([got.y0, got.y1], y);
}

/// `m` with the free edge `mm`, as after a check.
fn with_edge(m: &Media, mm: f64) -> Media {
    Media {
        free_edge_mm: Some(mm),
        ..m.clone()
    }
}

/// The bytes of one line from `from` to `to`.
fn line(p: &PlotterProfile, mat: &str, from: Point, to: Point) -> Result<Vec<u8>, EmitError> {
    let path = EmitPath {
        points: vec![from, to],
        note: "line".into(),
        speeds: Vec::new(),
    };
    let settings = CutSettings {
        speed: 5,
        force: 10,
        track_enhancing: false,
    };
    emit_job(&[path], GeometryKind::Tip, p, mat, &settings).map(|j| j.bytes)
}

#[test]
fn mat_12_plotter_11_4_moves_0_6() {
    let (_d, s) = store(VALUES);
    let plain = s.plotter(CAMEO).unwrap();
    let p = lined(&s, CAMEO, None);
    let m = mat_of(&p, ACME);
    near(origin(m), [0.6, -0.3]);
    // 20 units per mm: 12 to the right, 6 up.
    let at = Point::new(50.0, 50.0);
    assert_eq!(to_device(at, &plain, mat_of(&plain, ACME)).x, 1000);
    assert_eq!(to_device(at, &p, m), DevPoint { y: 994, x: 1012 });
    let lies = m.lies.unwrap();
    assert!(lies.is_lined_up());
    assert_eq!(lies.plotter_mm, Some([11.4, 14.8]));
    assert_eq!(lies.mat_mm, Some([12.0, 14.5]));

    // The machine's own value goes first, also for the simulator and a file.
    for plotter in [
        CAMEO,
        "simulator:silhouette-cameo-2",
        "file-output-gpgl-cameo2",
    ] {
        near(origin(&lined_mat(&s, plotter, ACME, None)), [0.6, -0.3]);
        let zero = own([14.0, 14.5]);
        let m = lined_mat(&s, plotter, ACME, Some(&zero));
        near(origin(&m), [-2.0, 0.0]);
        let v = s.plotter_value(plotter, Some(&zero)).unwrap();
        assert_eq!((v.at, v.from), ([14.0, 14.5], ValueFrom::Typed));
    }
    // An export is left alone.
    let export = s.plotter("cricut-design-space-svg").unwrap();
    let zero = own([14.0, 14.0]);
    assert_eq!(s.lined_up(export.clone(), Some(&zero)), export);
}

#[test]
fn plotter_14_mat_12_loses_2_mm_left() {
    let (_d, s) = store(VALUES);
    let p = lined(&s, CAMEO, Some(&own([14.0, 14.5])));
    let m = mat_of(&p, ACME);
    near(origin(m), [-2.0, 0.0]);
    area_is(with_edge(m, 0.0).usable(), [2.0, 304.8], [0.0, 304.8]);
    area_is(m.usable(), [5.0, 299.8], [5.0, 299.8]);
    // The area ends where the plotter does.
    let to = Point::new(20.0, 20.0);
    line(&p, ACME, Point::new(2.0, 0.0), to).unwrap();
    let e = line(&p, ACME, Point::new(1.9, 0.0), to).unwrap_err();
    assert!(matches!(e, EmitError::CoordinateOutOfRange { .. }), "{e}");
}

#[test]
fn plotter_11_4_mat_12_loses_nothing_left_and_0_6_right() {
    let (_d, s) = store(VALUES);
    let p = lined(&s, CAMEO, Some(&own([11.4, 14.5])));
    let m = mat_of(&p, ACME);
    area_is(with_edge(m, 0.0).usable(), [0.0, 304.2], [0.0, 304.8]);
    area_is(m.usable(), [5.0, 299.8], [5.0, 299.8]);
    let from = Point::new(20.0, 20.0);
    line(&p, ACME, from, Point::new(304.2, 20.0)).unwrap();
    assert!(line(&p, ACME, from, Point::new(304.3, 20.0)).is_err());

    // The roll says how wide this plotter cuts, not its larger mat.
    let wide = "silhouette-cameo-4-plus";
    let (_d, mut s) = store("");
    let mat = mat_of(&s.plotter(wide).unwrap(), "mat-15x15").clone();
    s.set_mat_value(&mat, MatField::Zero, Some(typed([12.0, 14.5])))
        .unwrap();
    let m = lined_mat(&s, wide, "mat-15x15", Some(&own([11.4, 14.5])));
    assert_eq!(m.lies.unwrap().reach_mm, [372.0, 381.0]);
    near([with_edge(&m, 0.0).usable().x1, 0.0], [371.4, 0.0]);
}

#[test]
fn both_signs_top_and_bottom() {
    let (_d, s) = store(VALUES);
    // The mat goes on for 25.4 mm below its grid, so only a large move
    // reaches the end.
    let m = lined_mat(&s, CAMEO, ACME, Some(&own([12.0, 14.8])));
    near(origin(&m), [0.0, -0.3]);
    area_is(with_edge(&m, 0.0).usable(), [0.0, 304.8], [0.3, 304.8]);
    let m = lined_mat(&s, CAMEO, ACME, Some(&own([12.0, -14.0])));
    near(origin(&m), [0.0, 28.5]);
    area_is(with_edge(&m, 0.0).usable(), [0.0, 304.8], [0.0, 301.7]);
    // Both at once, past the free edge.
    let m = lined_mat(&s, CAMEO, ACME, Some(&own([-14.0, 28.5])));
    area_is(m.usable(), [5.0, 278.8], [14.0, 299.8]);
}

#[test]
fn the_grid_size_and_the_mat_code_stay() {
    let (_d, mut s) = store("");
    let mut seen = 0;
    for info in s.plotters() {
        let plain = s.plotter(&info.id).unwrap();
        let Protocol::Gpgl { dialect } = plain.protocol else {
            continue;
        };
        for m in plain.media.iter().filter(|m| !m.is_roll()) {
            for (field, at) in [
                (MatField::Zero, [12.0, 14.5]),
                (MatField::Glue, [200.0, 200.0]),
            ] {
                s.set_mat_value(m, field, Some(typed(at))).unwrap();
            }
            let now = lined_mat(&s, &info.id, &m.id, Some(&own([14.0, 14.0])));
            near(origin(&now), [-2.0, 0.5]);
            let size = |m: &Media| [m.width_mm, m.height_mm, m.grid.width_mm, m.grid.height_mm];
            assert_eq!(size(&now), size(m));
            assert_eq!(mat_code(&now), mat_code(m));
            // A Cameo 1 or 2 is sent no code.
            if dialect != GpglDialect::Cameo12 {
                assert!(mat_code(m).is_ok());
                seen += 1;
            }
        }
    }
    assert!(seen > 10, "only {seen}");
}

#[test]
fn a_mirrored_plotter_moves_the_same_way() {
    let (_d, s) = store(VALUES);
    for (mirror_x, mirror_y) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut plain = s.plotter(CAMEO).unwrap();
        plain.axis = AxisMapping { mirror_x, mirror_y };
        let p = s.lined_up(plain.clone(), None);
        // On the mat every cut lies 0.6 mm further right and 0.3 mm up.
        let at = Point::new(50.0, 50.0);
        let moved = Point::new(50.6, 49.7);
        let want = to_device(moved, &plain, mat_of(&plain, ACME));
        assert_eq!(to_device(at, &p, mat_of(&p, ACME)), want);
    }
}

/// What 0.6.0 answered for the area, written out.
fn area_of_0_6_0(m: &Media, roll_width_mm: Option<f64>) -> Rect {
    let width = match roll_width_mm {
        Some(w) if m.kind == MediaKind::Roll && w.is_finite() => {
            w.clamp(f64::min(10.0, m.grid.width_mm), m.grid.width_mm)
        }
        _ => m.grid.width_mm,
    };
    let inset = if m.calibrated { 0.0 } else { 5.0 };
    Rect::new(inset, inset, width - inset, m.grid.height_mm - inset)
}

#[test]
fn without_a_value_every_area_is_that_of_0_6_0() {
    let (_d, s) = store("");
    let mut seen = [0, 0];
    for info in s.plotters().into_iter().chain(s.developer_plotters()) {
        let plain = s.plotter(&info.id).unwrap();
        let p = s.lined_up(plain.clone(), Some(&PlotterZero::default()));
        assert_eq!(p, plain, "{}", info.id);
        for calibrated in [false, true] {
            let mut p = p.clone();
            for i in 0..p.media.len() {
                p.media[i].calibrated = calibrated;
                let m = &p.media[i];
                for w in [None, Some(4.0), Some(200.0), Some(1e6), Some(f64::NAN)] {
                    let want = area_of_0_6_0(m, w);
                    assert_eq!(p.cutting_area_for(&m.id, w), Some(want), "{}", info.id);
                }
                assert_eq!(m.usable(), area_of_0_6_0(m, None));
                seen[usize::from(m.is_roll())] += 1;
            }
        }
    }
    assert!(seen[0] > 40 && seen[1] > 40, "{seen:?}");

    // A mat too small for the free edge, also with values that end nothing.
    let mut tiny = mat_of(&s.plotter(CAMEO).unwrap(), MAT).clone();
    tiny.grid.width_mm = 8.0;
    tiny.grid.height_mm = 9.0;
    let want = area_of_0_6_0(&tiny, None);
    assert_eq!(tiny.usable(), want);
    let lies = Lies {
        plotter_mm: Some([14.0, 14.0]),
        mat_mm: None,
        outline_mm: None,
        hold_mm: None,
        reach_mm: [304.8, 330.2],
    };
    for hold_mm in [None, Some([200.0, 200.0])] {
        tiny.lies = Some(Lies { hold_mm, ..lies });
        assert_eq!(tiny.usable(), want);
        tiny.validate_lined_up().unwrap();
    }
}

/// A second call changes nothing, whatever the first one knew.
#[test]
fn lining_up_twice_is_lining_up_once() {
    let (_d, mut s) = store(VALUES);
    copy(&mut s, "mine", Some(CAMEO), start_at(3.0, 2.0));
    copy(&mut s, "ticked", Some(CAMEO), |p| {
        p.media[0].calibrated = true
    });
    let gone = PlotterZero {
        own: Some(removed()),
        check: None,
    };
    let checked = PlotterZero {
        own: None,
        check: Some(check([11.4, 14.8], ACME, [12.0, 14.5])),
    };
    // On the Cameo 3 only the brand mat gets any `lies`.
    for preset in [
        CAMEO,
        CAMEO_1,
        "silhouette-cameo-3",
        "simulator:mine",
        "mine",
        "ticked",
    ] {
        for zero in [None, Some(&own([14.0, 14.0])), Some(&gone), Some(&checked)] {
            let once = lined(&s, preset, zero);
            assert_eq!(s.lined_up(once.clone(), zero), once, "{preset} {zero:?}");
            // A stored job keeps its old place, whatever was set since.
            let later = own([12.0, 12.0]);
            assert_eq!(s.lined_up(once.clone(), Some(&later)), once, "{preset}");
            let plain = s.plotter(preset).unwrap();
            for (m, was) in once.media.iter().zip(&plain.media) {
                let same = s.origin_by_hand(preset, m) == s.origin_by_hand(preset, was);
                assert!(same, "{preset} {}", m.id);
            }
        }
    }
    let m = lined_mat(&s, CAMEO, ACME, None);
    assert!(!s.origin_by_hand(CAMEO, &m));
}

#[test]
fn one_value_alone_changes_nothing() {
    let same = |s: &ProfileStore, plotter: &str, id: &str, zero: Option<&PlotterZero>| {
        let plain = mat_of(&s.plotter(plotter).unwrap(), id).clone();
        let m = lined_mat(s, plotter, id, zero);
        assert_eq!(m.grid, plain.grid, "{plotter} {id}");
        assert_eq!(m.usable(), plain.usable(), "{plotter} {id}");
        assert_eq!(m.free_edge_mm, None);
        assert!(!m.lies.is_some_and(|l| l.is_lined_up()));
    };
    let (_d, s) = store(VALUES);
    // The plotter alone, shipped and own, and far off.
    same(&s, CAMEO, BOLT, None);
    same(&s, CAMEO, BOLT, Some(&own([14.0, 14.0])));
    same(&s, CAMEO, BOLT, Some(&own([-200.0, 200.0])));
    // The mat alone, and a plotter whose value was removed.
    same(&s, "silhouette-cameo-3", ACME, None);
    let gone = PlotterZero {
        own: Some(removed()),
        check: None,
    };
    same(&s, CAMEO, ACME, Some(&gone));
    assert_eq!(s.plotter_value(CAMEO, Some(&gone)), None);
}

/// The plotter has a shipped value, but nobody measured the plain mats.
#[test]
fn a_plain_mat_nobody_measured_cuts_as_in_0_6_0() {
    let (_d, s) = store(VALUES);
    for plotter in [CAMEO_1, CAMEO] {
        let plain = s.plotter(plotter).unwrap();
        let p = lined(&s, plotter, Some(&PlotterZero::default()));
        for id in [MAT, "mat-12x24", ROLL] {
            let (was, is) = (mat_of(&plain, id), mat_of(&p, id));
            assert_eq!(is.grid, was.grid);
            assert_eq!(is.usable(), area_of_0_6_0(was, None));
            assert_eq!(is.validate_lined_up(), is.validate());
            let (from, to) = (Point::new(5.0, 5.0), Point::new(60.0, 70.0));
            let bytes = line(&p, id, from, to).unwrap();
            assert_eq!(bytes, line(&plain, id, from, to).unwrap());
        }
    }
}

/// Saves a copy of `parent` with `change` as the preset `id`.
fn copy(
    s: &mut ProfileStore,
    id: &str,
    parent: Option<&str>,
    change: impl Fn(&mut PlotterProfile),
) {
    let mut p = s.plotter(parent.unwrap_or(CAMEO)).unwrap();
    p.id = id.into();
    p.name = id.into();
    change(&mut p);
    match parent {
        Some(parent) => s.save_user_plotter(&p, parent).unwrap(),
        None => s.save_whole_plotter(&p).unwrap(),
    }
}

fn start_at(x: f64, y: f64) -> impl Fn(&mut PlotterProfile) {
    move |p| {
        p.media[0].grid.origin_x_mm = x;
        p.media[0].grid.origin_y_mm = y;
        p.media[0].grid.width_mm = 290.0;
    }
}

#[test]
fn an_origin_set_by_hand_counts_until_the_machine_has_a_value() {
    let (_d, mut s) = store(VALUES);
    copy(&mut s, "mine", Some(CAMEO), start_at(3.0, 2.0));
    copy(&mut s, "of-mine", Some("mine"), |_| ());
    copy(&mut s, "ticked", Some(CAMEO), |p| {
        p.media[0].calibrated = true
    });
    copy(&mut s, "plain", Some(CAMEO), |_| ());
    copy(&mut s, "alone", None, start_at(3.0, 2.0));
    copy(&mut s, "alone-at-0", None, |_| ());
    let mat = mat_of(&s.plotter(CAMEO).unwrap(), MAT).clone();
    s.set_mat_value(&mat, MatField::Zero, Some(typed([12.0, 14.5])))
        .unwrap();
    let zero = own([14.0, 14.0]);
    // The brand mat of that size is cut from the same start in 0.6.0.
    for id in [MAT, ACME] {
        for (preset, start) in [
            ("mine", [3.0, 2.0]),
            ("of-mine", [3.0, 2.0]),
            ("simulator:mine", [3.0, 2.0]),
            ("ticked", [0.0, 0.0]),
            ("alone", [3.0, 2.0]),
        ] {
            let plain = mat_of(&s.plotter(preset).unwrap(), id).clone();
            assert!(s.origin_by_hand(preset, &plain), "{preset} {id}");
            let m = lined_mat(&s, preset, id, None);
            assert_eq!(origin(&m), start, "{preset} {id}");
            assert_eq!(m.usable(), plain.usable(), "{preset} {id}");
            assert_eq!(m.lies.unwrap().plotter_mm, None, "it is not used");
            // Removed is no value either: the start by hand still counts.
            let gone = PlotterZero {
                own: Some(removed()),
                check: None,
            };
            let m = lined_mat(&s, preset, id, Some(&gone));
            assert_eq!(origin(&m), start, "{preset} {id}");
            let m = lined_mat(&s, preset, id, Some(&zero));
            near(origin(&m), [-2.0, 0.5]);
        }
        for (preset, start) in [("plain", [0.6, -0.3]), ("alone-at-0", [0.0, 0.0])] {
            let plain = mat_of(&s.plotter(preset).unwrap(), id).clone();
            assert!(!s.origin_by_hand(preset, &plain), "{preset} {id}");
            near(origin(&lined_mat(&s, preset, id, None)), start);
        }
    }
}

#[test]
fn the_shipped_origin_of_the_cameo_1_is_not_set_by_hand() {
    let (_d, mut s) = store(VALUES);
    copy(&mut s, "mine", Some(CAMEO_1), |p| p.scale_x = 1.01);
    copy(&mut s, "at-0", Some(CAMEO_1), start_at(0.0, 0.0));
    for preset in [CAMEO_1, "mine"] {
        let plain = mat_of(&s.plotter(preset).unwrap(), ACME).clone();
        assert_eq!(origin(&plain), [9.0, 1.0]);
        assert!(!s.origin_by_hand(preset, &plain));
        // Mat minus plotter, the 9 and 1 mm do not come on top.
        near(origin(&lined_mat(&s, preset, ACME, None)), [0.6, -0.3]);
        assert_eq!(origin(&lined_mat(&s, preset, BOLT, None)), [9.0, 1.0]);
    }
    // There 0 is the start somebody set.
    assert_eq!(origin(&lined_mat(&s, "at-0", ACME, None)), [0.0, 0.0]);
}

#[test]
fn a_check_counts_only_for_its_values() {
    let (_d, mut s) = store(VALUES);
    let bolt = mat_of(&s.plotter(CAMEO).unwrap(), BOLT).clone();
    let acme = mat_of(&s.plotter(CAMEO).unwrap(), ACME).clone();
    let edge = |s: &ProfileStore, id: &str, zero: &PlotterZero| {
        lined_mat(s, CAMEO, id, Some(zero)).free_edge_mm
    };
    let checked = Some(CHECKED_FREE_EDGE_MM);
    let mut zero = PlotterZero {
        own: None,
        check: Some(Check {
            plotter_mm: [11.4, 14.8],
            mat_id: ACME.into(),
            mat_mm: [12.0, 14.5],
            on: "2026-02-03".into(),
        }),
    };
    assert_eq!(edge(&s, ACME, &zero), checked);
    assert_eq!(edge(&s, ACME, &PlotterZero::default()), None);
    // For every mat with a value, but only for those.
    assert_eq!(edge(&s, BOLT, &zero), None);
    s.set_mat_value(&bolt, MatField::Zero, Some(typed([14.0, 14.0])))
        .unwrap();
    assert_eq!(edge(&s, BOLT, &zero), checked);

    // The same numbers typed in are the same values.
    for (at, want) in [
        ([11.4, 14.8], checked),
        ([11.4009, 14.7991], checked),
        ([11.4011, 14.8], None),
        ([11.4, 14.7989], None),
    ] {
        zero.own = Some(typed(at));
        for id in [ACME, BOLT] {
            assert_eq!(edge(&s, id, &zero), want, "{at:?}");
        }
    }
    zero.own = Some(removed());
    assert_eq!(edge(&s, ACME, &zero), None);
    zero.own = None;

    // Another value of the mat it was done on ends it for all of them,
    // one of another mat does not.
    s.set_mat_value(&bolt, MatField::Zero, Some(typed([12.0, 12.0])))
        .unwrap();
    assert_eq!(edge(&s, ACME, &zero), checked);
    for change in [typed([12.0, 14.0]), removed()] {
        s.set_mat_value(&acme, MatField::Zero, Some(change))
            .unwrap();
        assert_eq!(edge(&s, ACME, &zero), None);
        assert_eq!(edge(&s, BOLT, &zero), None);
    }
    s.set_mat_value(&acme, MatField::Zero, None).unwrap();
    assert_eq!(edge(&s, BOLT, &zero), checked);
    // So does a new shipped value, and a mat that is gone.
    let (_d, new) = store(&VALUES.replace("[11.4, 14.8]", "[14.0, 14.8]"));
    assert_eq!(edge(&new, ACME, &zero), None);
    zero.check.as_mut().unwrap().mat_id = "mat:gone".into();
    assert_eq!(edge(&s, ACME, &zero), None);
}

/// The constant is 5 mm until it is measured, so the area is checked with
/// another number.
#[test]
fn the_free_edge_of_a_mat_shapes_its_area() {
    let (_d, s) = store(VALUES);
    let m = lined_mat(&s, CAMEO, ACME, Some(&own([12.0, 14.5])));
    area_is(with_edge(&m, 2.0).usable(), [2.0, 302.8], [2.0, 302.8]);
}

#[test]
fn calibrated_by_hand_keeps_no_free_edge() {
    let (_d, mut s) = store(VALUES);
    copy(&mut s, "ticked", Some(CAMEO), |p| {
        p.media[0].calibrated = true
    });
    let mat = mat_of(&s.plotter(CAMEO).unwrap(), MAT).clone();
    s.set_mat_value(&mat, MatField::Zero, Some(typed([12.0, 14.5])))
        .unwrap();
    // The brand mat has the tick of its host.
    for id in [MAT, ACME] {
        let edge = |zero: Option<&PlotterZero>| {
            let m = lined_mat(&s, "ticked", id, zero);
            // The start of the area where the plotter ends nothing.
            match m.free_edge_mm {
                Some(mm) => (mm, "set"),
                None => (m.usable().x0.min(m.usable().y0), "tick"),
            }
        };
        assert_eq!(edge(None), (0.0, "tick"));
        for (at, want) in [
            ([12.0, 14.5], (0.0, "tick")),
            ([11.96, 14.54], (0.0, "tick")),
            ([11.95, 14.5], (0.0, "tick")),
            ([11.94, 14.5], (UNCALIBRATED_MARGIN_MM, "set")),
            ([12.0, 14.56], (UNCALIBRATED_MARGIN_MM, "set")),
            ([14.0, 14.0], (UNCALIBRATED_MARGIN_MM, "set")),
        ] {
            let mut zero = own(at);
            assert_eq!(edge(Some(&zero)), want, "{at:?}");
            // With a check the edge is that of every checked mat, but a
            // mat that did not move keeps its tick.
            zero.check = Some(check(at, id, [12.0, 14.5]));
            let now = edge(Some(&zero));
            assert_eq!(now.1, want.1, "{at:?}");
            if now.1 == "set" {
                assert_eq!(now.0, CHECKED_FREE_EDGE_MM);
            }
        }
    }
}

#[test]
fn a_check_on_a_mat_that_is_not_moved_does_not_count() {
    let (_d, mut s) = store(VALUES);
    copy(&mut s, "mine", Some(CAMEO), start_at(3.0, 2.0));
    let mine = mat_of(&s.plotter("mine").unwrap(), "mat-12x24").clone();
    s.set_mat_value(&mine, MatField::Zero, Some(typed([12.0, 14.5])))
        .unwrap();
    // The 12x24 follows the shipped value, the 12x12 its start by hand.
    let mut zero = PlotterZero {
        own: None,
        check: Some(check([11.4, 14.8], ACME, [12.0, 14.5])),
    };
    let edge = |zero: &PlotterZero| lined_mat(&s, "mine", "mat-12x24", Some(zero)).free_edge_mm;
    assert_eq!(edge(&zero), None);
    zero.check = Some(check([11.4, 14.8], "mat-12x24", [12.0, 14.5]));
    assert_eq!(edge(&zero), Some(CHECKED_FREE_EDGE_MM));
    // With a value of the machine the 12x12 is moved, too.
    zero.own = Some(typed([11.4, 14.8]));
    zero.check = Some(check([11.4, 14.8], ACME, [12.0, 14.5]));
    assert_eq!(edge(&zero), Some(CHECKED_FREE_EDGE_MM));
}

/// A machines file is never refused for its zero, so a bad one can get here.
#[test]
fn an_unusable_machine_value_is_a_value_that_is_not_there() {
    let (_d, mut s) = store(VALUES);
    copy(&mut s, "mine", Some(CAMEO), start_at(3.0, 2.0));
    let bad = [
        [f64::NAN, 14.5],
        [12.0, f64::INFINITY],
        [900.0, 14.5],
        [12.0, -900.0],
    ];
    for at in bad {
        let zero = own(at);
        assert!(zero.validate(&s.plotter(CAMEO).unwrap()).is_err());
        assert_eq!(
            s.plotter_value(CAMEO, Some(&zero)),
            s.plotter_value(CAMEO, None)
        );
        for preset in [CAMEO, "mine", "silhouette-cameo-3"] {
            let without = lined(&s, preset, None);
            assert_eq!(lined(&s, preset, Some(&zero)), without, "{preset} {at:?}");
        }
    }
}

#[test]
fn a_roll_keeps_origin_and_area() {
    let (_d, s) = store(VALUES);
    let mut zero = own([14.0, 14.0]);
    zero.check = Some(Check {
        plotter_mm: [14.0, 14.0],
        mat_id: ACME.into(),
        mat_mm: [12.0, 14.5],
        on: String::new(),
    });
    for plotter in [CAMEO_1, CAMEO, "jinka-xl-pro-721"] {
        let plain = s.plotter(plotter).unwrap();
        let p = lined(&s, plotter, Some(&zero));
        let id = if plotter.starts_with("jinka") {
            "roll"
        } else {
            ROLL
        };
        let (was, is) = (mat_of(&plain, id), mat_of(&p, id));
        let lies = is.lies.unwrap();
        assert_eq!(lies.plotter_mm, Some([14.0, 14.0]));
        assert_eq!(lies.mat_mm, None);
        let but_for_lies = Media {
            lies: None,
            ..is.clone()
        };
        assert_eq!(but_for_lies, *was);
        for w in [None, Some(200.0)] {
            assert_eq!(p.cutting_area_for(id, w), plain.cutting_area_for(id, w));
        }
        is.validate_lined_up().unwrap();
        assert_eq!(with_edge(is, 1.0).usable(), was.usable());
        if plotter != "jinka-xl-pro-721" {
            let (from, to) = (Point::new(5.0, 5.0), Point::new(60.0, 70.0));
            assert_eq!(line(&p, id, from, to), line(&plain, id, from, to));
        }
    }
}

#[test]
fn a_smaller_grid_or_glue_ends_the_area_earlier() {
    let (_d, mut s) = store(VALUES);
    let bolt = mat_of(&s.plotter(CAMEO).unwrap(), BOLT).clone();
    let acme = mat_of(&s.plotter(CAMEO).unwrap(), ACME).clone();
    let mut set = |m: &Media, field, at: Option<[f64; 2]>| {
        s.set_mat_value(m, field, at.map(typed)).unwrap();
        let p = lined(&s, CAMEO, Some(&own([14.0, 14.5])));
        let now = mat_of(&p, &m.id).clone();
        let line = line(&p, &m.id, Point::new(10.0, 10.0), Point::new(20.0, 20.0));
        assert_eq!(p.cutting_area_for(&m.id, None), Some(now.usable()));
        (now, line.unwrap())
    };
    let (_, bytes) = set(&bolt, MatField::Glue, None);
    // Also on a mat without a zero, whose start stays.
    for (field, at, x1, y1) in [
        (MatField::Glue, [200.0, 400.0], 195.0, 299.8),
        (MatField::Grid, [250.0, 210.0], 195.0, 205.0),
        (MatField::Glue, [400.0, 400.0], 245.0, 205.0),
        (MatField::Grid, [400.0, 400.0], 299.8, 299.8),
    ] {
        let (m, now) = set(&bolt, field, Some(at));
        assert_eq!(origin(&m), [0.0, 0.0]);
        area_is(m.usable(), [5.0, x1], [5.0, y1]);
        assert_eq!(m.grid, bolt.grid);
        assert_eq!(now, bytes, "it shapes no byte");
    }
    // From the printed zero, whatever the move.
    let (m, _) = set(&acme, MatField::Glue, Some([200.0, 210.0]));
    near(origin(&m), [-2.0, 0.0]);
    assert_eq!(m.lies.unwrap().hold_mm, Some([200.0, 210.0]));
    area_is(with_edge(&m, 0.0).usable(), [2.0, 200.0], [0.0, 210.0]);
}

#[test]
fn an_area_without_room_is_refused_with_why() {
    let (_d, mut s) = store(VALUES);
    let m = lined_mat(&s, CAMEO, ACME, None);
    assert!(m.validate().is_err(), "a preset never starts above 0");
    m.validate_lined_up().unwrap();
    // A positive move alone lets the grid stick out.
    let m = lined_mat(&s, CAMEO, ACME, Some(&own([11.4, 14.5])));
    assert!(m.validate().is_err());
    m.validate_lined_up().unwrap();

    let why = |m: &Media| {
        let e = m.validate_lined_up().unwrap_err();
        assert_eq!(e.id, m.id);
        (e.field, e.to_string())
    };
    for (at, field, says) in [
        ([-300.0, 14.5], MediaField::OriginX, "from left to right"),
        ([12.0, 330.0], MediaField::OriginY, "from top to bottom"),
        ([12.0, -320.0], MediaField::OriginY, "from top to bottom"),
    ] {
        let m = lined_mat(&s, CAMEO, ACME, Some(&own(at)));
        let (at_field, text) = why(&m);
        assert_eq!(at_field, field, "{at:?}: {text}");
        assert!(text.contains(says), "{at:?}: {text}");
        let names_it = text.contains(&format!(
            "zero of the plotter lies {:.1} x {:.1}",
            at[0], at[1]
        ));
        assert!(names_it, "{text}");
        let r = m.usable();
        assert!(r.width() >= 0.0 && r.height() >= 0.0, "{at:?}: {r:?}");
        assert!(r.width() * r.height() == 0.0);
    }
    let mut edge = lined_mat(&s, CAMEO, ACME, None);
    edge.grid.origin_x_mm = -302.0;
    assert_eq!(why(&edge).0, MediaField::OriginX);
    assert_eq!(edge.usable().width(), 0.0);
    // Glue too small for the free edge on both sides.
    let bolt = mat_of(&s.plotter(CAMEO).unwrap(), BOLT).clone();
    s.set_mat_value(&bolt, MatField::Glue, Some(typed([9.0, 200.0])))
        .unwrap();
    let m = lined_mat(&s, CAMEO, BOLT, None);
    assert_eq!(why(&m).0, MediaField::OriginX);
    assert_eq!(m.usable().width(), 0.0);

    // What `validate` refuses for other reasons stays refused, and what a
    // stored file could hold.
    let good = lined_mat(&s, CAMEO, ACME, None);
    let with = |change: &dyn Fn(&mut Media)| {
        let mut m = good.clone();
        change(&mut m);
        why(&m)
    };
    assert_eq!(with(&|m| m.width_mm = 0.0).0, MediaField::Width);
    assert_eq!(with(&|m| m.grid.height_mm = -1.0).0, MediaField::GridHeight);
    assert_eq!(with(&|m| m.mat_code = Some(5)).0, MediaField::MatCode);
    with(&|m| m.free_edge_mm = Some(f64::NAN));
    with(&|m| m.free_edge_mm = Some(-1.0));
    with(&|m| m.lies.as_mut().unwrap().reach_mm[1] = f64::NAN);
    let bad_zero = |m: &mut Media| {
        m.lies.as_mut().unwrap().plotter_mm = Some([f64::NAN, 0.0]);
        m.grid.origin_x_mm = f64::NAN;
    };
    assert!(with(&bad_zero).1.contains("zero of the plotter"));
    // Further than the mat goes the emitter would refuse a cut.
    with(&|m| m.lies.as_mut().unwrap().reach_mm[0] = 304.9);
    with(&|m| m.lies.as_mut().unwrap().reach_mm[1] = 330.3);
    // Without both values nothing moved the mat: the rules of a preset.
    for change in [
        |m: &mut Media| m.lies = None,
        |m: &mut Media| m.lies.as_mut().unwrap().mat_mm = None,
        |m: &mut Media| m.lies.as_mut().unwrap().plotter_mm = None,
    ] {
        assert_eq!(with(&change).0, MediaField::OriginY);
        let sticks_out = with(&|m| {
            change(m);
            m.grid.origin_y_mm = 0.0;
        });
        assert_eq!(sticks_out.0, MediaField::GridWidth);
    }
    // A roll is never moved, so nothing is allowed there.
    let mut roll = lined_mat(&s, CAMEO, ROLL, None);
    roll.grid.origin_x_mm = -1.0;
    assert_eq!(why(&roll).0, MediaField::OriginX);
}

#[test]
fn a_plotter_value_far_off_is_refused_with_why() {
    let (_d, s) = store(VALUES);
    let p = s.plotter(CAMEO).unwrap();
    let check_own = |v: OwnValue| {
        let zero = PlotterZero {
            own: Some(v),
            check: None,
        };
        zero.validate(&p)
    };
    PlotterZero::default().validate(&p).unwrap();
    check_own(removed()).unwrap();
    // The longest mat is 304.8 x 635.0.
    for at in [[11.4, 14.8], [-11.4, -14.8], [304.8, 635.0], [0.0, -635.0]] {
        check_own(typed(at)).unwrap();
    }
    for (at, says) in [
        ([f64::NAN, 14.8], "two numbers"),
        ([11.4, f64::NEG_INFINITY], "two numbers"),
        ([304.9, 14.8], "304.8"),
        ([-304.9, 14.8], "304.8"),
        ([11.4, 635.1], "635.0"),
    ] {
        let e = check_own(typed(at)).unwrap_err();
        assert!(e.contains(says) && e.contains("zero of the plotter"), "{e}");
    }
    let shipped = OwnValue {
        from: ValueFrom::Shipped,
        ..typed([11.4, 14.8])
    };
    assert!(
        check_own(shipped)
            .unwrap_err()
            .contains("typed in or measured")
    );
    let some_day = OwnValue {
        on: "soon".into(),
        ..typed([11.4, 14.8])
    };
    assert!(check_own(some_day).unwrap_err().contains("YYYY-MM-DD"));
    for (on, good) in [("", true), ("2026-02-03", true), ("soon", false)] {
        let zero = PlotterZero {
            own: None,
            check: Some(Check {
                plotter_mm: [11.4, 14.8],
                mat_id: ACME.into(),
                mat_mm: [12.0, 14.5],
                on: on.into(),
            }),
        };
        assert_eq!(zero.validate(&p).is_ok(), good, "{on}");
    }
    // A plotter for rolls only counts the roll.
    let jinka = s.plotter("jinka-xl-pro-721").unwrap();
    own([500.0, 14.8]).validate(&jinka).unwrap();
    assert!(own([581.0, 14.8]).validate(&jinka).is_err());

    // The same for a shipped one.
    let with = |at: &str| shipped_problems(&VALUES.replace("[11.4, 14.8]", at));
    assert_eq!(with("[-11.4, 14.8]"), Vec::<String>::new());
    assert_eq!(with("[900.0, 14.8]").len(), 2);
}

#[test]
fn a_preset_file_never_holds_where_a_mat_lies() {
    let (d, mut s) = store(VALUES);
    copy(&mut s, "mine", Some(CAMEO), start_at(3.0, 2.0));
    let file = |id: &str| fs::read_to_string(d.path().join(format!("plotters/{id}.toml"))).unwrap();
    let before = file("mine");
    let mut p = s.plotter("mine").unwrap();
    let lies = lined(&s, CAMEO, None).media[0].lies;
    assert!(lies.is_some());
    for m in &mut p.media {
        m.lies = lies;
        m.free_edge_mm = Some(5.0);
    }
    s.save_user_plotter(&p, CAMEO).unwrap();
    assert_eq!(file("mine"), before);
    p.id = "whole".into();
    s.save_whole_plotter(&p).unwrap();
    let text = file("whole");
    assert!(!text.contains("lies") && !text.contains("free_edge"));

    // Written in by hand they do not count.
    let from = "calibrated = false";
    assert!(text.contains(from));
    let by_hand = text.replace(
        from,
        "calibrated = false\nfree_edge_mm = 0.0\nlies = { reach_mm = [100.0, 100.0], hold_mm = [50.0, 50.0] }",
    );
    fs::write(d.path().join("plotters/whole.toml"), by_hand).unwrap();
    let s = ProfileStore::load_with(d.path(), VALUES).unwrap();
    for p in [
        s.plotter("whole").unwrap(),
        s.plotter_unchecked("whole").unwrap(),
    ] {
        for m in &p.media {
            assert_eq!((m.free_edge_mm, m.lies), (None, None), "{}", m.id);
        }
    }
}

/// Stored jobs keep the mat as it lay.
#[test]
fn a_mat_keeps_how_it_lies_in_a_file() {
    let (_d, s) = store(VALUES);
    let m = with_edge(&lined_mat(&s, CAMEO, ACME, None), 5.0);
    let back: Media = toml::from_str(&toml::to_string(&m).unwrap()).unwrap();
    assert_eq!(back, m);
    let plain = mat_of(&s.plotter(CAMEO).unwrap(), ACME).clone();
    let text = toml::to_string(&plain).unwrap();
    assert!(!text.contains("lies") && !text.contains("free_edge"));
}

// ------------------------------- the plain mat and the maker of its plotter

/// [`VALUES`] where Acme sells the mats of the Cameo 2, with all fields of
/// the mat measured, and a size nobody measured.
fn with_maker() -> String {
    let line = ", measured = { by = \"Test\", on = \"2026-01-02\", times = 3 } }";
    let zero = format!("zero = {{ at = [12.0, 14.5]{line}");
    let more = format!(
        "{zero}\ngrid = {{ at = [290.0, 280.0]{line}\nglue = {{ at = [300.0, 270.0]{line}\noutline = {{ at = [330.0, 350.0]{line}\n\n[[mat]]\nid = \"acme-12x24\"\nmaker = \"Acme\"\nname = \"Acme 12x24\"\nsize_in = [12, 24]"
    );
    let text = VALUES.replace(&zero, &more).replace(
        "[plotter.silhouette-cameo-2]",
        "[plotter.silhouette-cameo-2]\nmats = \"Acme\"",
    );
    assert_ne!(text, VALUES);
    text
}

#[test]
fn the_plain_mat_takes_the_value_of_the_maker_of_its_plotter() {
    let (_d, s) = store(&with_maker());
    let plain = s.plotter(CAMEO).unwrap();
    let p = lined(&s, CAMEO, None);
    let m = mat_of(&p, MAT);
    near(origin(m), [0.6, -0.3]);
    assert_eq!(m.lies, mat_of(&p, ACME).lies, "as the mat by its name");
    let lies = m.lies.unwrap();
    assert_eq!(lies.hold_mm, Some([290.0, 270.0]));
    assert_eq!(lies.outline_mm, Some([330.0, 350.0]));
    // The free edge stays, and so do the name, the size and the mat code.
    area_is(m.usable(), [5.0, 285.0], [5.0, 265.0]);
    let was = mat_of(&plain, MAT);
    assert_eq!((&m.name, m.width_mm), (&was.name, was.width_mm));

    // Its source is told apart from a value of this very mat.
    let v = s.mat_value_on(CAMEO, was, MatField::Zero).unwrap();
    assert_eq!((v.at, v.from), ([12.0, 14.5], ValueFrom::Shipped));
    assert_eq!(v.of_mat.as_deref(), Some("acme-12x12"));
    let brand = mat_of(&plain, ACME);
    let v = s.mat_value_on(CAMEO, brand, MatField::Zero).unwrap();
    assert_eq!(v.of_mat, None);
    // A size nobody measured has the zero of its maker, and no sizes.
    let long = mat_of(&plain, "mat-12x24");
    let v = s.mat_value_on(CAMEO, long, MatField::Zero).unwrap();
    assert_eq!(v.from, ValueFrom::ShippedForMaker);
    assert_eq!(v.of_mat.as_deref(), Some("acme-12x24"));
    assert_eq!(s.mat_value_on(CAMEO, long, MatField::Glue), None);
    near(origin(mat_of(&p, "mat-12x24")), [0.6, -0.3]);
    // A roll and another maker's mat take nothing from it.
    assert_eq!(mat_of(&p, ROLL).grid, mat_of(&plain, ROLL).grid);
    assert_eq!(mat_of(&p, BOLT).grid, mat_of(&plain, BOLT).grid);
    let roll = mat_of(&plain, ROLL);
    assert_eq!(s.mat_value_on(CAMEO, roll, MatField::Zero), None);
}

#[test]
fn the_maker_is_found_as_the_value_of_the_plotter_is() {
    let (_d, mut s) = store(&with_maker());
    copy(&mut s, "mine", Some(CAMEO), |_| ());
    for preset in [
        "mine",
        "simulator:silhouette-cameo-2",
        "file-output-gpgl-cameo2",
    ] {
        near(origin(&lined_mat(&s, preset, MAT, None)), [0.6, -0.3]);
    }
    // The Cameo 1 has a value and no word on who makes its mats.
    let p = lined(&s, CAMEO_1, None);
    let plain = s.plotter(CAMEO_1).unwrap();
    assert_eq!(mat_of(&p, MAT).grid, mat_of(&plain, MAT).grid);
    near(origin(mat_of(&p, ACME)), [0.6, -0.3]);
}

#[test]
fn the_plain_mat_moves_only_when_both_are_measured() {
    let zero = "zero = { at = [11.4, 14.8], measured = { by = \"Test\", on = \"2026-01-02\", times = 10 } }";
    let no_plotter = with_maker().replace(&format!("mats = \"Acme\"\n{zero}"), "mats = \"Acme\"");
    let no_mat = with_maker().replace(
        "zero = { at = [12.0, 14.5], measured = { by = \"Test\", on = \"2026-01-02\", times = 3 } }",
        "",
    );
    for text in [&no_plotter, &no_mat] {
        assert_ne!(*text, with_maker());
        let (_d, s) = store(text);
        let plain = s.plotter(CAMEO).unwrap();
        let m = lined_mat(&s, CAMEO, MAT, None);
        let was = mat_of(&plain, MAT);
        assert_eq!(m.grid, was.grid);
        // Not even the measured sizes of the maker's mat take room away.
        assert_eq!(m.usable(), was.usable());
    }
    // With the value of the machine both are there.
    let (_d, s) = store(&no_plotter);
    let m = lined_mat(&s, CAMEO, MAT, Some(&own([14.0, 14.5])));
    near(origin(&m), [-2.0, 0.0]);
}

#[test]
fn what_the_person_set_goes_before_the_value_of_the_maker() {
    let (_d, mut s) = store(&with_maker());
    let mat = mat_of(&s.plotter(CAMEO).unwrap(), MAT).clone();
    s.set_mat_value(&mat, MatField::Zero, Some(typed([14.0, 14.8])))
        .unwrap();
    near(origin(&lined_mat(&s, CAMEO, MAT, None)), [2.6, 0.0]);
    let v = s.mat_value_on(CAMEO, &mat, MatField::Zero).unwrap();
    assert_eq!((v.from, v.of_mat), (ValueFrom::Typed, None));
    // Removed: as in 0.6.0.
    s.set_mat_value(&mat, MatField::Zero, Some(removed()))
        .unwrap();
    let m = lined_mat(&s, CAMEO, MAT, None);
    assert_eq!((m.grid, m.usable()), (mat.grid, mat.usable()));
    assert_eq!(s.mat_value_on(CAMEO, &mat, MatField::Zero), None);
    let shipped = s.shipped_mat_value_on(CAMEO, &mat, MatField::Zero);
    assert_eq!(shipped.unwrap().at, [12.0, 14.5]);
    s.set_mat_value(&mat, MatField::Zero, None).unwrap();
    near(origin(&lined_mat(&s, CAMEO, MAT, None)), [0.6, -0.3]);

    // A start of the grid set by hand, with all the room it had.
    copy(&mut s, "mine", Some(CAMEO), start_at(3.0, 2.0));
    let saved = mat_of(&s.plotter("mine").unwrap(), MAT).clone();
    let m = lined_mat(&s, "mine", MAT, None);
    assert_eq!((m.grid, m.usable()), (saved.grid, saved.usable()));
    // A mat the person added is not the one the maker sells.
    copy(&mut s, "added", Some(CAMEO), |p| {
        let mut more = p.media[0].clone();
        more.id = "green".into();
        more.name = "Green".into();
        p.media.push(more);
    });
    let added = mat_of(&s.plotter("added").unwrap(), "green").clone();
    let m = lined_mat(&s, "added", "green", None);
    assert_eq!((m.grid, m.usable()), (added.grid, added.usable()));
    near(origin(&lined_mat(&s, "added", MAT, None)), [0.6, -0.3]);
}

#[test]
fn a_shipped_maker_nobody_knows_is_named() {
    assert_eq!(shipped_problems(&with_maker()), Vec::<String>::new());
    let text = with_maker().replace("mats = \"Acme\"", "mats = \"Nobody\"");
    assert_eq!(
        shipped_problems(&text),
        ["plotter 'silhouette-cameo-2': no mat here is made by 'Nobody'"]
    );
}

#[test]
fn a_check_on_the_plain_mat_counts() {
    let (_d, s) = store(&with_maker());
    let zero = PlotterZero {
        own: Some(typed([11.4, 14.8])),
        check: Some(check([11.4, 14.8], MAT, [12.0, 14.5])),
    };
    let m = lined_mat(&s, CAMEO, MAT, Some(&zero));
    assert!(m.free_edge_mm.is_some());
}
