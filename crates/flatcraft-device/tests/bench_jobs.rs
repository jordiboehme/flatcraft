//! The job builders of the Cameo 2 corner-speed bench tool
//! (`examples/cameo_bench.rs`, research file
//! `docs/protocol/research/corner-speed-cutters.md` section 6.1).

mod bench;

use bench::{
    Area, BIG_PASSES, BIG_QUARTERS, BIG_R, BIG_TOL, Cmd, HOST_OFFSET_MM, Header, JOBS, Options,
    Sheet, T9_ROWS, T9_X, T10_OFFSETS, T10_SIDE, Tool, big_circle_points, build, emit,
    t10_row3_tiles, t10_tiles,
};
use flatcraft_device::gpgl::check_safe;

const HEAD_TAIL: &str = "FY1\x03FN0\x03TB50,0\x03\\0,0\x03Z6096,6096\x03L0\x03FE0,0\x03FF0,0,0\x03";

fn default() -> Options {
    Options::default()
}

/// Every `M` and `D` point of a job in device units `(y, x)`, and the
/// number of points of each `D`.
fn motion(bytes: &[u8]) -> (Vec<(i64, i64)>, Vec<usize>) {
    let mut points = Vec::new();
    let mut per_d = Vec::new();
    for cmd in bytes.split(|b| *b == 0x03) {
        let Some(first) = cmd.first() else { continue };
        if *first != b'M' && *first != b'D' {
            continue;
        }
        let text = std::str::from_utf8(&cmd[1..]).unwrap();
        let nums: Vec<i64> = text.split(',').map(|n| n.parse().unwrap()).collect();
        assert_eq!(nums.len() % 2, 0, "odd coordinate count in {text}");
        if *first == b'D' {
            per_d.push(nums.len() / 2);
        }
        for p in nums.chunks(2) {
            points.push((p[0], p[1]));
        }
    }
    (points, per_d)
}

fn commands(bytes: &[u8]) -> Vec<String> {
    bytes
        .strip_prefix(b"\x1b\x04")
        .unwrap()
        .split(|b| *b == 0x03)
        .filter(|c| !c.is_empty())
        .map(|c| String::from_utf8(c.to_vec()).unwrap())
        .collect()
}

#[test]
fn t1_matches_section_6_1() {
    let job = build("t1", &default()).unwrap();
    let want = format!(
        "\x1b\x04!1\x03FX10\x03FC0\x03{HEAD_TAIL}M400,300\x03D400,3900\x03!10\x03M600,300\x03D600,3900\x03H\x03"
    );
    assert_eq!(String::from_utf8(job.bytes).unwrap(), want);
}

#[test]
fn t3_matches_section_6_1() {
    let job = build("t3", &default()).unwrap();
    let want = format!(
        "\x1b\x04!10\x03FX10\x03FC0\x03{HEAD_TAIL}M800,300\x03D800,2100\x03!1\x03D800,3900\x03H\x03"
    );
    assert_eq!(String::from_utf8(job.bytes).unwrap(), want);
}

#[test]
fn the_blade_sends_fc18_and_its_own_force() {
    let job = build(
        "t1",
        &Options {
            tool: Some(Tool::Blade),
            force: None,
        },
    )
    .unwrap();
    let c = commands(&job.bytes);
    assert_eq!(&c[..3], ["!1", "FX10", "FC18"]);
    let job = build(
        "t1",
        &Options {
            tool: Some(Tool::Pen),
            force: Some(7),
        },
    )
    .unwrap();
    let c = commands(&job.bytes);
    assert_eq!(&c[..3], ["!1", "FX7", "FC0"]);
}

#[test]
fn every_job_builds_passes_the_safety_check_and_stays_on_the_mat() {
    assert!(JOBS.len() >= 25, "only {} jobs", JOBS.len());
    for spec in JOBS {
        let job = build(spec.name, &default()).unwrap_or_else(|e| panic!("{}: {e}", spec.name));
        check_safe(&job.bytes).unwrap_or_else(|e| panic!("{}: {e}", spec.name));
        assert!(job.bytes.starts_with(b"\x1b\x04"), "{}", spec.name);
        assert!(job.bytes.ends_with(b"H\x03"), "{}", spec.name);
        let c = commands(&job.bytes);
        assert_eq!(c.iter().filter(|c| *c == "H").count(), 1, "{}", spec.name);
        for forbidden in ["FB", "TB72", "FG"] {
            assert!(!c.iter().any(|c| c.starts_with(forbidden)), "{}", spec.name);
        }
        let (points, per_d) = motion(&job.bytes);
        assert!(points.len() >= 2, "{}", spec.name);
        let area = job.area;
        for (y, x) in &points {
            for v in [*y, *x] {
                assert!(
                    (200..=5800).contains(&v),
                    "{}: {v} off 10..290 mm",
                    spec.name
                );
            }
            // Inside the job's own area as written in the checklist.
            let (xm, ym) = (*x as f64 / 20.0, *y as f64 / 20.0);
            assert!(
                xm >= area.x0 && xm <= area.x1 && ym >= area.y0 && ym <= area.y1,
                "{}: point ({xm}, {ym}) outside its area {area:?}",
                spec.name
            );
        }
        // Never a zero-length move: no two points in a row are the same.
        for w in points.windows(2) {
            assert_ne!(w[0], w[1], "{}: repeated point", spec.name);
        }
        let one_per_d = matches!(spec.name, "t4" | "t4-ctrl-a");
        for n in per_d {
            assert!((1..=16).contains(&n), "{}: a D with {n} points", spec.name);
            if one_per_d {
                assert_eq!(n, 1, "{}", spec.name);
            }
        }
        // The blade jobs take the blade, the others the pen. A job that
        // fixes its FC sends that one.
        let fc = match (spec.fc_fixed, spec.default_tool) {
            (Some(fc), _) => format!("FC{fc}"),
            (None, Tool::Blade) => "FC18".into(),
            (None, Tool::Pen) => "FC0".into(),
        };
        assert_eq!(c[2], fc, "{}", spec.name);
    }
}

#[test]
fn job_names_are_unique_and_t2_and_t7_have_no_job() {
    let mut names: Vec<_> = JOBS.iter().map(|s| s.name).collect();
    names.sort_unstable();
    let n = names.len();
    names.dedup();
    assert_eq!(names.len(), n);
    for name in ["t2", "t7"] {
        assert!(build(name, &default()).is_err());
    }
}

#[test]
fn no_two_jobs_of_one_sheet_cut_on_top_of_each_other() {
    let areas: Vec<(&str, Sheet, Area)> = JOBS
        .iter()
        .map(|s| (s.name, s.sheet, build(s.name, &default()).unwrap().area))
        .collect();
    for (i, (a, sa, ra)) in areas.iter().enumerate() {
        for (b, sb, rb) in &areas[i + 1..] {
            let apart =
                sa != sb || ra.x1 < rb.x0 || rb.x1 < ra.x0 || ra.y1 < rb.y0 || rb.y1 < ra.y0;
            assert!(apart, "{a} {ra:?} overlaps {b} {rb:?}");
        }
    }
}

#[test]
fn the_controls_differ_from_t1_only_as_section_6_1_says() {
    let speeds = |name: &str| -> Vec<String> {
        commands(&build(name, &default()).unwrap().bytes)
            .into_iter()
            .filter(|c| c.starts_with('!'))
            .collect()
    };
    assert_eq!(speeds("t1"), ["!1", "!10"]);
    assert_eq!(speeds("t1-ctrl-a-slow"), ["!1"]);
    assert_eq!(speeds("t1-ctrl-a-fast"), ["!10"]);
    assert_eq!(speeds("t1-ctrl-b"), ["!10", "!1"]);
    assert_eq!(speeds("t3-ctrl"), ["!10"]);
    let (_, per_d) = motion(&build("t3-ctrl", &default()).unwrap().bytes);
    assert_eq!(per_d, [1, 1], "T3 control keeps the line split in two D");
}

#[test]
fn t4_and_its_controls() {
    let t4 = commands(&build("t4", &default()).unwrap().bytes);
    let body: Vec<_> = t4.iter().skip_while(|c| !c.starts_with('M')).collect();
    assert_eq!(body.len(), 1 + 180 + 1);
    for pair in body[1..181].chunks(2) {
        assert_eq!(pair[0], "!10");
        assert!(pair[1].starts_with('D'));
    }
    let (_, d) = motion(&build("t4-ctrl-a", &default()).unwrap().bytes);
    assert_eq!(d, vec![1; 90]);
    let (p, d) = motion(&build("t4-ctrl-b", &default()).unwrap().bytes);
    assert_eq!((p.len(), d), (2, vec![1]));
    let (p, d) = motion(&build("t4-ctrl-c", &default()).unwrap().bytes);
    assert_eq!(p.len(), 91);
    assert_eq!(d, [16, 16, 16, 16, 16, 10]);
    // All four are the same 200 mm line.
    for name in ["t4", "t4-ctrl-a", "t4-ctrl-b", "t4-ctrl-c"] {
        let (p, _) = motion(&build(name, &default()).unwrap().bytes);
        let (first, last) = (p[0], *p.last().unwrap());
        assert_eq!(first.0, last.0, "{name}");
        assert_eq!(last.1 - first.1, 3600, "{name}");
    }
}

#[test]
fn t5_speed_changes_sit_around_the_corner_segments() {
    let speeds_only = |name: &str| -> Vec<String> {
        commands(&build(name, &default()).unwrap().bytes)
            .into_iter()
            .filter(|c| c.starts_with('!'))
            .collect()
    };
    // Three squares, four corners each.
    assert_eq!(speeds_only("t5-a"), ["!10"]);
    assert_eq!(speeds_only("t5-ref"), ["!2"]);
    let b = speeds_only("t5-b");
    assert_eq!(b.len(), 1 + 3 * 4 * 2);
    let c = speeds_only("t5-c");
    assert_eq!(c.len(), 1 + 3 * 4 * 2);
    // In (c) each `!2` stands before a D of 1 mm that ends at a corner.
    let cmds = commands(&build("t5-c", &default()).unwrap().bytes);
    let mut seen = 0;
    for (i, cmd) in cmds.iter().enumerate() {
        if cmd == "!2" {
            seen += 1;
            let before = cmds[..i]
                .iter()
                .rev()
                .find(|c| c.starts_with('D') || c.starts_with('M'));
            let after = &cmds[i + 1];
            assert!(after.starts_with('D'));
            assert_eq!(cmds[i + 2], "!10");
            let end = |c: &str| -> (i64, i64) {
                let n: Vec<i64> = c[1..].split(',').map(|v| v.parse().unwrap()).collect();
                (n[n.len() - 2], n[n.len() - 1])
            };
            let (a, b) = (end(before.unwrap()), end(after));
            let len = (a.0 - b.0).abs() + (a.1 - b.1).abs();
            assert_eq!(len, 20, "a 1 mm corner segment");
        }
    }
    assert_eq!(seen, 12);
    // T5 is the blade on vinyl: the tool is fixed.
    assert!(
        build(
            "t5-a",
            &Options {
                tool: Some(Tool::Pen),
                force: None
            }
        )
        .is_err()
    );
    assert!(
        build(
            "t5-a",
            &Options {
                tool: None,
                force: Some(12)
            }
        )
        .is_ok()
    );
}

#[test]
fn t6_circles_are_closed_start_right_and_keep_the_tolerance() {
    for (name, r, h) in [
        ("t6-r2-s10", 2.0, 0.01),
        ("t6-r2-s3", 2.0, 0.01),
        ("t6-r5-s10", 5.0, 0.01),
        ("t6-r5-s3", 5.0, 0.01),
        ("t6-r20-s10", 20.0, 0.01),
        ("t6-r20-s3", 20.0, 0.01),
        ("t6-r2-s10-tol05", 2.0, 0.05),
        ("t6-r2-s3-tol05", 2.0, 0.05),
    ] {
        let job = build(name, &default()).unwrap();
        let mm = &job.points_mm;
        let (first, last) = (mm[0], *mm.last().unwrap());
        assert_eq!(first, last, "{name}: not closed");
        let cx = mm.iter().map(|p| p.0).sum::<f64>() / mm.len() as f64;
        let cy = mm.iter().map(|p| p.1).sum::<f64>() / mm.len() as f64;
        let max_x = mm.iter().map(|p| p.0).fold(f64::MIN, f64::max);
        assert!(
            (first.0 - max_x).abs() < 1e-9,
            "{name}: does not start at the rightmost point"
        );
        assert!((first.1 - cy).abs() < 0.2, "{name}");
        // Sagitta of every chord within the tolerance.
        for w in mm.windows(2) {
            let half = ((w[0].0 - w[1].0).hypot(w[0].1 - w[1].1)) / 2.0;
            let sag = r - (r * r - half * half).sqrt();
            assert!(sag <= h + 1e-9, "{name}: sagitta {sag}");
        }
        let n = mm.len() - 1;
        let want = (std::f64::consts::TAU / (2.0 * (1.0 - h / r).acos())).ceil() as usize;
        assert_eq!(n, want, "{name}");
        assert!((cx - first.0 + r).abs() < 0.2, "{name}");
        let speed = if name.contains("-s10") { "!10" } else { "!3" };
        assert_eq!(commands(&job.bytes)[0], speed, "{name}");
    }
    let pre = commands(&build("t6-prefill", &default()).unwrap().bytes);
    let speeds: Vec<_> = pre.iter().filter(|c| c.starts_with('!')).collect();
    assert_eq!(speeds, ["!1", "!10"]);
    let (p, _) = motion(&build("t6-prefill", &default()).unwrap().bytes);
    assert_eq!(
        (p[0], p[1]),
        ((2800, 300), (2800, 3700)),
        "the 250 mm line at !1"
    );
}

#[test]
fn t8_changes_the_force_between_paths() {
    let forces = |name: &str| -> Vec<String> {
        commands(&build(name, &default()).unwrap().bytes)
            .into_iter()
            .filter(|c| c.starts_with("FX") || c.starts_with("FC"))
            .collect()
    };
    assert_eq!(forces("t8"), ["FX5", "FC18", "FX20"]);
    assert_eq!(forces("t8-ctrl"), ["FX20", "FC18", "FX5"]);
    assert!(
        build(
            "t8",
            &Options {
                tool: None,
                force: Some(9)
            }
        )
        .is_err()
    );
    assert!(
        build(
            "t8",
            &Options {
                tool: Some(Tool::Pen),
                force: None
            }
        )
        .is_err()
    );
}

#[test]
fn out_of_range_is_an_error_never_a_clamp() {
    for force in [0, 34] {
        assert!(
            build(
                "t1",
                &Options {
                    tool: None,
                    force: Some(force)
                }
            )
            .is_err(),
            "{force}"
        );
    }
    for ok in [1, 33] {
        assert!(
            build(
                "t1",
                &Options {
                    tool: None,
                    force: Some(ok)
                }
            )
            .is_ok(),
            "{ok}"
        );
    }
    let header = |speed, force, fc| Header { speed, force, fc };
    let line = [Cmd::Move((20.0, 20.0)), Cmd::Draw(vec![(30.0, 20.0)])];
    assert!(emit(header(5, 10, 0), &line).is_ok());
    assert!(emit(header(0, 10, 0), &line).is_err());
    assert!(emit(header(11, 10, 0), &line).is_err());
    assert!(emit(header(5, 0, 0), &line).is_err());
    assert!(emit(header(5, 10, 101), &line).is_err());
    let mut mid = line.to_vec();
    mid.insert(1, Cmd::Speed(11));
    assert!(emit(header(5, 10, 0), &mid).is_err());
    let mut mid = line.to_vec();
    mid.insert(1, Cmd::Force(34));
    assert!(emit(header(5, 10, 0), &mid).is_err());
    for off in [(9.9, 20.0), (20.0, 290.1), (300.0, 20.0)] {
        let cmds = [Cmd::Move((20.0, 20.0)), Cmd::Draw(vec![off])];
        assert!(emit(header(5, 10, 0), &cmds).is_err(), "{off:?}");
    }
    // A D over 16 points is refused.
    let many: Vec<_> = (1..=17).map(|i| (20.0 + f64::from(i), 20.0)).collect();
    assert!(
        emit(
            header(5, 10, 0),
            &[Cmd::Move((20.0, 20.0)), Cmd::Draw(many)]
        )
        .is_err()
    );
}

#[test]
fn unknown_job_is_an_error() {
    assert!(build("t99", &default()).is_err());
}

#[test]
fn the_big_circles_come_first_and_change_speed_where_jordi_asked() {
    assert_eq!(JOBS[0].name, "circle-passes");
    assert_eq!(JOBS[1].name, "circle-quarters");
    let pts = big_circle_points((80.0, 150.0));
    let n = pts.len() - 1;
    assert_eq!(n % 4, 0);
    assert_eq!(pts[0], pts[n]);
    for w in pts.windows(2) {
        let half = (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1) / 2.0;
        assert!(BIG_R - (BIG_R * BIG_R - half * half).sqrt() <= BIG_TOL + 1e-9);
    }
    for (name, passes) in [
        ("circle-passes", &BIG_PASSES[..]),
        ("circle-quarters", &BIG_QUARTERS[..]),
    ] {
        let job = build(name, &default()).unwrap();
        check_safe(&job.bytes).unwrap();
        let cmds = commands(&job.bytes);
        assert_eq!(cmds[2], "FC0", "{name}: pen");
        let want: Vec<String> = passes
            .iter()
            .flat_map(|p| p.iter())
            .map(|s| format!("!{s}"))
            .collect();
        let got: Vec<String> = cmds
            .iter()
            .filter(|c| c.starts_with('!'))
            .cloned()
            .collect();
        assert_eq!(got, want, "{name}");
        // One M only: the passes join without a lift.
        assert_eq!(
            cmds.iter().filter(|c| c.starts_with('M')).count(),
            1,
            "{name}"
        );
        // Each speed change sits right after a D that ends at the start
        // (passes) or at a quarter point (quarters).
        let (points, _) = motion(&job.bytes);
        assert_eq!(points.len(), 1 + passes.len() * n, "{name}");
        let body: Vec<&String> = cmds.iter().skip_while(|c| !c.starts_with('M')).collect();
        let mut drawn = 0usize;
        for c in &body[1..] {
            if c.starts_with('D') {
                drawn += c.split(',').count() / 2;
            } else if c.starts_with('!') {
                let parts = passes[0].len();
                assert_eq!(drawn % (n / parts), 0, "{name}: a ! off a change point");
            }
        }
        assert!(job.model_s < job.model_first_only_s || name == "circle-quarters");
    }
    let p = build("circle-passes", &default()).unwrap();
    let lap = std::f64::consts::TAU * BIG_R;
    let every: f64 = [1.0, 10.0, 3.0, 8.0, 5.0, 10.0, 1.0, 10.0]
        .iter()
        .map(|s| lap / (10.0 * s))
        .sum();
    assert!((p.model_s - every).abs() < 0.5, "{} vs {every}", p.model_s);
    assert!((p.model_first_only_s - 8.0 * lap / 10.0).abs() < 0.5);
}

/// The commands of a job without its `M` and `D` (their places differ
/// from band to band).
fn no_motion(name: &str, opts: &Options) -> Vec<String> {
    commands(&build(name, opts).unwrap().bytes)
        .into_iter()
        .map(|c| match c.chars().next() {
            Some('M') => "M".into(),
            Some('D') => format!("D{}", c.split(',').count() / 2),
            _ => c,
        })
        .collect()
}

#[test]
fn t5_c_fc0_is_t5_c_with_fc0() {
    let fc18 = no_motion("t5-c", &default());
    let fc0 = no_motion("t5-c-fc0", &default());
    assert_eq!(fc18.len(), fc0.len());
    for (i, (a, b)) in fc18.iter().zip(&fc0).enumerate() {
        if i == 2 {
            assert_eq!((a.as_str(), b.as_str()), ("FC18", "FC0"));
        } else {
            assert_eq!(a, b, "command {i}");
        }
    }
    // The same squares, only in another place.
    let shape = |name: &str| {
        let (p, _) = motion(&build(name, &default()).unwrap().bytes);
        let (y0, x0) = p[0];
        p.iter().map(|(y, x)| (y - y0, x - x0)).collect::<Vec<_>>()
    };
    assert_eq!(shape("t5-c"), shape("t5-c-fc0"));
    // FC0 whatever the tool option says; the pen is refused, the force is free.
    let blade = build(
        "t5-c-fc0",
        &Options {
            tool: Some(Tool::Blade),
            force: Some(8),
        },
    )
    .unwrap();
    assert_eq!(commands(&blade.bytes)[1..3], ["FX8", "FC0"]);
    assert!(
        build(
            "t5-c-fc0",
            &Options {
                tool: Some(Tool::Pen),
                force: None
            }
        )
        .is_err()
    );
}

#[test]
fn t5_c_one_has_one_speed_pair_at_its_first_corner() {
    let job = build("t5-c-one", &default()).unwrap();
    let c = commands(&job.bytes);
    assert_eq!(c[2], "FC18");
    let speeds: Vec<_> = c.iter().filter(|c| c.starts_with('!')).collect();
    assert_eq!(speeds, ["!10", "!2", "!10"]);
    assert_eq!(
        c.iter().filter(|c| c.starts_with('M')).count(),
        1,
        "one square"
    );
    let body: Vec<_> = c.iter().skip_while(|c| !c.starts_with('M')).collect();
    // M, D to 1 mm before the first corner, !2, D to the corner, !10, D rest, H.
    assert_eq!(body.len(), 7);
    assert_eq!((body[2].as_str(), body[4].as_str()), ("!2", "!10"));
    let pt = |c: &str| -> (i64, i64) {
        let n: Vec<i64> = c[1..].split(',').map(|v| v.parse().unwrap()).collect();
        (n[n.len() - 2], n[n.len() - 1])
    };
    let (before, corner) = (pt(body[1]), pt(body[3]));
    assert_eq!(
        (corner.0 - before.0).abs() + (corner.1 - before.1).abs(),
        20
    );
    // The rest of the square closes it: 3 corners and the start.
    assert_eq!(body[5].split(',').count() / 2, 4);
    assert_eq!(pt(body[5]), pt(body[0]));
}

#[test]
fn t6_dense_is_far_larger_than_what_arrives_before_the_cut() {
    for (name, speed) in [("t6-dense", "!10"), ("t6-dense-s3", "!3")] {
        let job = build(name, &default()).unwrap();
        let n = job.bytes.len();
        assert!((15_000..=20_000).contains(&n), "{name}: {n} bytes");
        let c = commands(&job.bytes);
        assert_eq!(c[0], speed, "{name}");
        assert_eq!(c[2], "FC18", "{name}: blade");
        assert_eq!(c.iter().filter(|c| c.starts_with('!')).count(), 1, "{name}");
        let circles = c.iter().filter(|c| c.starts_with('M')).count();
        assert!(circles >= 40, "{name}: {circles} circles");
        // Every circle is r 2 mm at 0.01 mm and closed.
        let pts = &job.points_mm;
        let per = pts.len() / circles;
        assert_eq!(per * circles, pts.len());
        for circle in pts.chunks(per) {
            assert_eq!(circle[0], *circle.last().unwrap());
            for w in circle.windows(2) {
                let half = (w[0].0 - w[1].0).hypot(w[0].1 - w[1].1) / 2.0;
                assert!(2.0 - (4.0 - half * half).sqrt() <= 0.01 + 1e-9);
            }
        }
        // The intake takes longer than the model cut at speed 10.
        if name == "t6-dense" {
            assert!(job.intake_s() > job.model_s, "{name}");
        }
    }
}

/// Paper is an A4 sheet at the top left of the mat, vinyl a piece of about
/// 12 x 16 cm there. Every point of a job lies on what it is cut on.
#[test]
fn every_job_lies_on_its_paper_or_vinyl() {
    for spec in JOBS {
        let job = build(spec.name, &default()).unwrap();
        let (x1, y1) = match spec.sheet {
            Sheet::Paper(_) => (200.0, 287.0),
            Sheet::Vinyl(_) => (110.0, 150.0),
        };
        let a = job.area;
        assert!(
            a.x0 >= 10.0 && a.y0 >= 10.0 && a.x1 <= x1 && a.y1 <= y1,
            "{}: area {a:?} is off its {:?}",
            spec.name,
            spec.sheet
        );
        for (x, y) in &job.points_mm {
            assert!(
                (10.0..=x1).contains(x) && (10.0..=y1).contains(y),
                "{}: ({x}, {y})",
                spec.name
            );
        }
        let vinyl = ["t5", "t8", "t9", "t10", "t11"]
            .iter()
            .any(|p| spec.name.starts_with(p));
        assert_eq!(
            matches!(spec.sheet, Sheet::Vinyl(_)),
            vinyl,
            "{}",
            spec.name
        );
    }
}

#[test]
fn t9_host_squares_come_from_flatcraft_s_own_knife_stage() {
    let job = |n: &str| build(n, &default()).unwrap();
    let (a, b, r) = (job("t9-host-a"), job("t9-host-b"), job("t9-host-ref"));
    for j in [&a, &b, &r] {
        let c = commands(&j.bytes);
        assert_eq!(c[2], "FC0", "{}: host compensation sends FC0", j.spec.name);
        assert_eq!(j.spec.sheet, Sheet::Vinyl(2), "{}", j.spec.name);
        assert_eq!(
            c.iter().filter(|c| c.starts_with('M')).count(),
            2,
            "two squares"
        );
    }
    let speeds = |j: &bench::BenchJob| -> Vec<String> {
        commands(&j.bytes)
            .into_iter()
            .filter(|c| c.starts_with('!'))
            .collect()
    };
    assert_eq!(speeds(&a), ["!10"]);
    assert_eq!(speeds(&r), ["!2"]);
    // b: !2 right before each corner arc, !10 right after: 8 per square.
    let sb = speeds(&b);
    assert_eq!(sb.len(), 1 + 2 * 8);
    for (i, s) in sb[1..].iter().enumerate() {
        assert_eq!(s, if i % 2 == 0 { "!2" } else { "!10" });
    }
    // The same axis path in a, b and ref (only the D split and the speeds
    // differ), moved to its own row.
    let shape = |j: &bench::BenchJob| {
        let (p, _) = motion(&j.bytes);
        let (y0, x0) = p[0];
        p.iter().map(|(y, x)| (y - y0, x - x0)).collect::<Vec<_>>()
    };
    assert_eq!(shape(&a), shape(&b));
    assert_eq!(shape(&a), shape(&r));
    // Every point between !2 and !10 in b lies on a corner arc: about the
    // offset (0.25 mm, 5 units) from a corner of a square.
    let corners: Vec<(i64, i64)> = T9_X
        .iter()
        .flat_map(|x| {
            let y = T9_ROWS[1];
            [(y, *x), (y, x + 20.0), (y + 20.0, x + 20.0), (y + 20.0, *x)]
        })
        .map(|(y, x)| ((y * 20.0).round() as i64, (x * 20.0).round() as i64))
        .collect();
    let cmds = commands(&b.bytes);
    let mut slow = false;
    let mut arc_points = 0;
    for c in &cmds {
        match c.as_str() {
            "!2" => slow = true,
            "!10" => slow = false,
            d if d.starts_with('D') && slow => {
                let n: Vec<i64> = d[1..].split(',').map(|v| v.parse().unwrap()).collect();
                for p in n.chunks(2) {
                    let near = corners
                        .iter()
                        .map(|c| (((p[0] - c.0).pow(2) + (p[1] - c.1).pow(2)) as f64).sqrt());
                    let dist = near.fold(f64::MAX, f64::min);
                    assert!(
                        (dist - 5.0).abs() <= 1.5,
                        "arc point {p:?} is {dist} units off"
                    );
                    arc_points += 1;
                }
            }
            _ => {}
        }
    }
    assert!(arc_points >= 8 * 4, "{arc_points}");
    // Overcut 0.5 mm along the first edge, the axis the offset beyond it:
    // each square ends 0.75 mm past its start corner, on the first edge.
    let (p, _) = motion(&a.bytes);
    let units = |mm: f64| (mm * 20.0).round() as i64;
    let y = T9_ROWS[0];
    for x in T9_X {
        let end = (units(y + 0.5 + HOST_OFFSET_MM), units(x));
        assert!(p.contains(&end), "no overcut end {end:?} in {p:?}");
    }
    assert!(
        build(
            "t9-host-a",
            &Options {
                tool: Some(Tool::Pen),
                force: None
            }
        )
        .is_err()
    );
}

#[test]
fn t10_offset_tiles_each_have_their_own_offset() {
    let job = build("t10-offsets", &default()).unwrap();
    let c = commands(&job.bytes);
    assert_eq!(c[2], "FC0");
    assert_eq!(job.spec.sheet, Sheet::Vinyl(3));
    assert_eq!(
        c.iter().filter(|c| c.starts_with('!')).collect::<Vec<_>>(),
        ["!10"]
    );
    assert_eq!(c.iter().filter(|c| c.starts_with('M')).count(), 6);
    assert_eq!(T10_OFFSETS, [0.15, 0.20, 0.25, 0.30, 0.35, 0.40]);
    // The map: 2 rows of 3, left to right, top to bottom, in offset order,
    // at least 5 mm apart.
    let tiles = t10_tiles();
    assert_eq!(tiles.len(), 6);
    for (i, t) in tiles.iter().enumerate() {
        assert_eq!((t.row, t.col), (i / 3 + 1, i % 3 + 1));
        assert_eq!(t.offset_mm, T10_OFFSETS[i]);
    }
    for w in tiles.windows(2) {
        if w[0].row == w[1].row {
            assert!(w[1].x - (w[0].x + T10_SIDE) >= 5.0);
        }
    }
    assert!(tiles[3].y - (tiles[0].y + T10_SIDE) >= 5.0);
    // Each tile ends its overcut 0.5 mm past its start corner along the
    // first edge, with the axis its own offset beyond it.
    let (p, _) = motion(&job.bytes);
    let units = |mm: f64| (mm * 20.0).round() as i64;
    for t in &tiles {
        let end = (units(t.y + 0.5 + t.offset_mm), units(t.x));
        assert!(p.contains(&end), "tile {t:?}: no overcut end {end:?}");
    }
    // The map is in the print notes.
    assert_eq!(job.notes.len(), 7);
    assert!(job.notes[1].contains("row 1, column 1") && job.notes[1].contains("0.15 mm"));
    assert!(job.notes[6].contains("row 2, column 3") && job.notes[6].contains("0.40 mm"));
}

/// The third row lies under the six tiles that are cut already: nothing of
/// it touches them.
#[test]
fn t10_row3_leaves_the_first_six_tiles_alone() {
    let first = build("t10-offsets", &default()).unwrap();
    let job = build("t10-offsets-row3", &default()).unwrap();
    let c = commands(&job.bytes);
    assert_eq!(c[2], "FC0");
    assert_eq!(c.iter().filter(|c| c.starts_with('M')).count(), 3);
    assert_eq!(job.spec.sheet, first.spec.sheet);
    let tiles = t10_row3_tiles();
    assert_eq!(
        tiles.iter().map(|t| t.offset_mm).collect::<Vec<_>>(),
        [0.45, 0.50, 0.55]
    );
    for (t, above) in tiles.iter().zip(&t10_tiles()[3..]) {
        assert_eq!((t.row, t.col, t.x), (3, above.col, above.x));
        assert!(t.y - (above.y + T10_SIDE) >= 5.0);
    }
    let low = first.points_mm.iter().map(|p| p.1).fold(f64::MIN, f64::max);
    let high = job.points_mm.iter().map(|p| p.1).fold(f64::MAX, f64::min);
    assert!(high - low >= 5.0, "{low} to {high}");
    let (p, _) = motion(&job.bytes);
    let units = |mm: f64| (mm * 20.0).round() as i64;
    for t in &tiles {
        let end = (units(t.y + 0.5 + t.offset_mm), units(t.x));
        assert!(p.contains(&end), "tile {t:?}: no overcut end {end:?}");
    }
    assert!(job.notes[3].contains("row 3, column 3") && job.notes[3].contains("0.55 mm"));
}

/// Column 1 is a square as FlatCraft cuts it today; columns 2 and 3 start
/// and end in the middle of the top edge, away from every corner.
#[test]
fn t11_tiles_start_at_a_corner_and_in_the_middle_of_an_edge() {
    let row3 = build("t10-offsets-row3", &default()).unwrap();
    let job = build("t11-start", &default()).unwrap();
    let c = commands(&job.bytes);
    assert_eq!(c[2], "FC0");
    assert_eq!(job.spec.sheet, row3.spec.sheet);
    let low = row3.points_mm.iter().map(|p| p.1).fold(f64::MIN, f64::max);
    let high = job.points_mm.iter().map(|p| p.1).fold(f64::MAX, f64::min);
    assert!(high - low >= 5.0, "{low} to {high}");
    let moves: Vec<(i64, i64)> = c
        .iter()
        .filter_map(|c| c.strip_prefix('M'))
        .map(|m| {
            let (y, x) = m.split_once(',').unwrap();
            (y.parse().unwrap(), x.parse().unwrap())
        })
        .collect();
    let units = |mm: f64| (mm * 20.0).round() as i64;
    assert_eq!(moves.len(), 3);
    // The axis runs the offset ahead of the blade, to the right here.
    for (i, x0) in [37.0, 59.0].into_iter().enumerate() {
        assert_eq!(moves[i + 1], (units(81.0), units(x0 + 7.5 + 0.45)));
        let end = (units(81.0), units(x0 + 7.5 + [0.5, 1.0][i] + 0.45));
        assert!(motion(&job.bytes).0.contains(&end), "no end {end:?}");
    }
}
