//! Extent, speed and force read back from the bytes of a checked job
//! (`CheckedJob::facts`; gpgl.md sections 2, 3, 9 and 10, hpgl.md sections 2 to 5 and 8).

use flatcraft_device::facts::{FirstLine, JobFacts};
use flatcraft_device::gpgl::quantize::device_grid;
use flatcraft_device::gpgl::{self, CutSettings};
use flatcraft_device::hpgl;
use flatcraft_device::job::{CheckedJob, EmitPath, EmittedJob, GeometryKind};
use flatcraft_device::{
    GpglDialect, Grid, HpglVariant, JobLanguage, KnifeCompensation, Media, MediaKind,
    PlotterProfile, ProfileStore, Protocol,
};
use kurbo::Point;

const DIALECTS: [GpglDialect; 3] = [
    GpglDialect::Cameo12,
    GpglDialect::Cameo3Plus,
    GpglDialect::Cameo4Plus,
];

/// A 20 x 30 mm rectangle far from 0,0, not square so that swapped axes show.
const RECT: [(f64, f64); 5] = [
    (40.01, 70.),
    (60., 70.),
    (60., 100.02),
    (40.01, 100.02),
    (40.01, 70.),
];

fn path(points: &[(f64, f64)]) -> EmitPath {
    EmitPath {
        points: points.iter().copied().map(Point::from).collect(),
        note: "path".into(),
        speeds: Vec::new(),
    }
}

/// The box of `paths` in device units, from the points and not from the bytes.
fn box_of(paths: &[EmitPath], p: &PlotterProfile, media: &str) -> ([u32; 2], [u32; 2]) {
    let grid = device_grid(p, p.media.iter().find(|m| m.id == media).unwrap());
    let units: Vec<Point> = paths
        .iter()
        .flat_map(|p| &p.points)
        .map(|p| grid.rounded_units(*p))
        .collect();
    let range = |of: fn(&Point) -> f64| {
        let min = units.iter().map(of).fold(f64::INFINITY, f64::min);
        let max = units.iter().map(of).fold(f64::NEG_INFINITY, f64::max);
        [min as u32, max as u32]
    };
    (range(|p| p.x), range(|p| p.y))
}

/// The first of `paths` in device units, and the box of the rest, from the points and not from the
/// bytes. `strokes` is how many paths there are.
fn first_of(
    paths: &[EmitPath],
    p: &PlotterProfile,
    media: &str,
    strokes: usize,
) -> Option<FirstLine> {
    assert_eq!(paths.len(), strokes);
    let grid = device_grid(p, p.media.iter().find(|m| m.id == media).unwrap());
    let points = paths[0].points.iter().map(|p| grid.rounded_units(*p));
    Some(FirstLine {
        points: points.map(|p| (p.x as u32, p.y as u32)).collect(),
        rest: (strokes > 1).then(|| box_of(&paths[1..], p, media).into()),
    })
}

/// How far the tool travels down over `paths` in device units, from the points and not from the
/// bytes.
fn drawn_of(paths: &[EmitPath], p: &PlotterProfile, media: &str) -> f64 {
    let grid = device_grid(p, p.media.iter().find(|m| m.id == media).unwrap());
    paths
        .iter()
        .flat_map(|p| p.points.windows(2))
        .map(|w| grid.rounded_units(w[0]).distance(grid.rounded_units(w[1])))
        .sum()
}

fn preset(id: &str) -> PlotterProfile {
    ProfileStore::system().plotter(id).unwrap()
}

fn emit_gpgl(paths: &[EmitPath], p: &PlotterProfile, media: &str) -> CheckedJob {
    let settings = CutSettings {
        speed: 5,
        force: 10,
        track_enhancing: false,
    };
    CheckedJob::check(gpgl::emit_job(paths, GeometryKind::Tip, p, media, &settings).unwrap())
        .unwrap()
}

/// An HPGL machine with one medium `m`, mirrored on x, so the box is not that of the app points.
fn hpgl_plotter(variant: HpglVariant, speed: Option<u16>, swap_xy: bool) -> PlotterProfile {
    let mut p = preset("file-output-gpgl-cameo2");
    p.protocol = Protocol::Hpgl {
        variant,
        speed,
        swap_xy,
        pacing: Default::default(),
        vs_range: None,
    };
    p.units_per_mm = 40.0;
    p.knife_compensation = KnifeCompensation::None;
    p.axis.mirror_x = true;
    p.media = vec![Media {
        id: "m".into(),
        name: "m".into(),
        kind: MediaKind::Mat,
        width_mm: 400.0,
        height_mm: 600.0,
        grid: Grid {
            origin_x_mm: 7.5,
            origin_y_mm: 12.5,
            width_mm: 392.5,
            height_mm: 587.5,
        },
        calibrated: true,
        color: None,
        mat_code: None,
        free_edge_mm: None,
        lies: None,
    }];
    p
}

fn emit_hpgl(paths: &[EmitPath], p: &PlotterProfile) -> CheckedJob {
    CheckedJob::check(hpgl::emit_job(paths, GeometryKind::Tip, p, "m").unwrap()).unwrap()
}

/// Hand-made bytes; they must pass the safety check.
fn checked(bytes: &[u8], language: JobLanguage) -> CheckedJob {
    CheckedJob::check(EmittedJob {
        bytes: bytes.to_vec(),
        listing: vec![],
        collapsed: vec![],
        language,
    })
    .unwrap_or_else(|e| panic!("{:?}: {e}", String::from_utf8_lossy(bytes)))
}

/// The bytes of GPGL commands: `init` first (`ESC 0x04`), the closing `H` last.
fn gpgl_job(init: &[u8], commands: &[&str]) -> Vec<u8> {
    let mut bytes = init.to_vec();
    for c in commands.iter().chain(&["H"]) {
        bytes.extend_from_slice(c.as_bytes());
        bytes.push(0x03);
    }
    bytes
}

fn gpgl_facts(commands: &[&str], dialect: GpglDialect) -> Option<JobFacts> {
    checked(&gpgl_job(INIT, commands), JobLanguage::Gpgl(dialect)).facts(false)
}

const INIT: &[u8] = b"\x1b\x04";

/// What must come before the first `M` (gpgl.md sections 9 and 10), after the init.
fn frame(dialect: GpglDialect) -> Vec<&'static str> {
    let mut v = vec!["FN0", "TB50,0", "\\0,0", "Z6604,6096"];
    if dialect != GpglDialect::Cameo12 {
        v.insert(0, "TG1");
    }
    v
}

/// The speed, force and `FC` that must come before the first `D`.
fn tool(dialect: GpglDialect) -> [&'static str; 3] {
    if dialect == GpglDialect::Cameo12 {
        ["!5", "FX10", "FC18"]
    } else {
        ["!5,1", "FX10,1", "FC18,1,1"]
    }
}

/// The facts of a valid setup and then `commands`, written with a space between them.
fn cut_facts(commands: &str, dialect: GpglDialect) -> Option<JobFacts> {
    let mut all = frame(dialect);
    all.extend(tool(dialect));
    all.extend(commands.split_whitespace());
    gpgl_facts(&all, dialect)
}

fn hpgl_facts(bytes: &[u8], variant: HpglVariant, swap_xy: bool) -> Option<JobFacts> {
    checked(bytes, JobLanguage::Hpgl(variant)).facts(swap_xy)
}

#[test]
fn cameo_2_facts_are_what_was_emitted() {
    let mut p = preset("silhouette-cameo-2");
    // A grid origin and a mirror: the box is that of the device, not of the app points.
    p.media[0].grid.origin_x_mm = 3.0;
    p.media[0].grid.origin_y_mm = 11.0;
    p.axis.mirror_x = true;
    let paths = [path(&RECT)];
    let job = emit_gpgl(&paths, &p, "mat-12x12");
    let (x, y) = box_of(&paths, &p, "mat-12x12");
    let want = JobFacts {
        x,
        y,
        drawn: drawn_of(&paths, &p, "mat-12x12"),
        strokes: 1,
        first_line: first_of(&paths, &p, "mat-12x12", 1),
        speeds: vec![5],
        speeds_in_lines: 0,
        forces: vec![10],
        fc: Some(18),
        work_area: Some((6096, 6604)),
        mat_code: None,
    };
    assert_eq!(job.facts(false).as_ref(), Some(&want));
    assert_eq!(job.facts(true), Some(want), "GPGL ignores swap_xy");
}

#[test]
fn cameo_3_and_4_facts_have_the_mat_code_and_the_last_fc() {
    let paths = [path(&RECT)];
    // Cameo4+ sends its force twice (gpgl.md section 10).
    for (id, forces) in [
        ("silhouette-cameo-3", vec![10]),
        ("silhouette-cameo-4", vec![10, 10]),
    ] {
        let p = preset(id);
        for (media, code, height) in [
            ("mat-12x12", 1, 6604),
            ("mat-12x24", 2, 12700),
            ("no-mat", 0, 60000),
        ] {
            let (x, y) = box_of(&paths, &p, media);
            assert_eq!(
                emit_gpgl(&paths, &p, media).facts(false),
                Some(JobFacts {
                    x,
                    y,
                    drawn: drawn_of(&paths, &p, media),
                    strokes: 1,
                    first_line: first_of(&paths, &p, media, 1),
                    speeds: vec![5],
                    speeds_in_lines: 0,
                    forces: forces.clone(),
                    fc: Some(18),
                    work_area: Some((6096, height)),
                    mat_code: Some(code),
                }),
                "{id} {media}"
            );
        }
    }
}

#[test]
fn every_hpgl_form_gives_the_same_box() {
    let paths = [path(&RECT), path(&[(10., 200.), (15., 210.)])];
    for variant in HpglVariant::ALL {
        for swap_xy in [false, true] {
            for speed in [None, Some(20)] {
                if variant == HpglVariant::JinkaPage && speed.is_some() {
                    continue;
                }
                let p = hpgl_plotter(variant, speed, swap_xy);
                let (x, y) = box_of(&paths, &p, "m");
                assert_eq!(
                    emit_hpgl(&paths, &p).facts(swap_xy),
                    Some(JobFacts {
                        x,
                        y,
                        drawn: drawn_of(&paths, &p, "m"),
                        strokes: 2,
                        first_line: first_of(&paths, &p, "m", 2),
                        speeds: speed.into_iter().collect(),
                        speeds_in_lines: 0,
                        forces: vec![],
                        fc: None,
                        work_area: None,
                        mat_code: None,
                    }),
                    "{variant:?} swap {swap_xy} speed {speed:?}"
                );
            }
        }
    }
}

#[test]
fn the_way_home_is_not_in_the_box() {
    let paths = [path(&RECT)];
    let mut all = vec![emit_gpgl(
        &paths,
        &preset("silhouette-cameo-2"),
        "mat-12x12",
    )];
    all.extend(HpglVariant::ALL.map(|v| emit_hpgl(&paths, &hpgl_plotter(v, None, false))));
    for job in all {
        let f = job.facts(false).unwrap();
        assert!(f.x[0] > 0 && f.y[0] > 0, "{:?}: {f:?}", job.language());
    }
}

#[test]
fn a_long_draw_counts_every_point() {
    // 60 points: several `D` or `PA` commands. Each point in turn is the outermost one.
    let line: Vec<(f64, f64)> = (0..60)
        .map(|i| (50. + f64::from(i % 7), 50. + f64::from(i % 5)))
        .collect();
    let gpgl = preset("silhouette-cameo-2");
    let hpgl = HpglVariant::ALL.map(|v| hpgl_plotter(v, None, false));
    for i in 0..line.len() {
        for far in [(120., 130.), (20., 25.)] {
            let mut points = line.clone();
            points[i] = far;
            let paths = [path(&points)];
            let f = emit_gpgl(&paths, &gpgl, "mat-12x12").facts(false).unwrap();
            assert_eq!((f.x, f.y), box_of(&paths, &gpgl, "mat-12x12"), "point {i}");
            for p in &hpgl {
                let f = emit_hpgl(&paths, p).facts(false).unwrap();
                assert_eq!((f.x, f.y), box_of(&paths, p, "m"), "point {i}");
            }
        }
    }
}

#[test]
fn only_what_the_tool_travels_down_is_drawn() {
    let mut bad = Vec::new();
    let mut check = |what: &str, f: Option<JobFacts>, drawn: f64, strokes: usize| {
        let got = f.map(|f| (f.drawn, f.strokes));
        if got != Some((drawn, strokes)) {
            bad.push(format!("{what}: {got:?}, not {drawn} in {strokes}"));
        }
    };
    for d in DIALECTS {
        for (c, drawn, strokes) in [
            ("M10,20", 0., 0),
            ("M10,20 M50,90 D53,94", 5., 1),
            ("M0,0 D3,4,3,14 D3,4", 25., 1),
            ("M0,0 D3,4 M0,0 D3,4", 10., 2),
            ("M0,0 D3,4 M3,4 D0,0", 10., 2),
            ("M0,0 D0,0", 0., 0),
            ("M0,0 D3,4 H M100,0 D103,4", 10., 2),
        ] {
            check(&format!("{d:?} {c}"), cut_facts(c, d), drawn, strokes);
        }
    }
    let pa = |c: &str, drawn, strokes| {
        let bytes = format!("IN;{c}PU0,0; ");
        let f = hpgl_facts(bytes.as_bytes(), HpglVariant::Plain, false);
        (c.to_string(), f, drawn, strokes)
    };
    for (c, f, drawn, strokes) in [
        pa("PU;PA10,20;PD;PA13,24,13,34;", 15., 1),
        pa("PU;PA10,20;PD;PA13,24;PA13,34;PU;PA0,0;PD;PA0,0;", 15., 1),
        pa("PU;PA10,20;PD;PA13,24;PU;PA10,20;PD;PA13,24;", 10., 2),
    ] {
        check(&c, f, drawn, strokes);
    }
    for (c, drawn, strokes) in [
        ("PU10,20;PD13,24;PD13,34;", 15., 1),
        ("PU10,20;PD13,24;PU10,20;PD13,24;", 10., 2),
    ] {
        for swap_xy in [false, true] {
            let bytes = format!("IN;{c}PU0,0;PG;\r\n");
            let f = hpgl_facts(bytes.as_bytes(), HpglVariant::JinkaPage, swap_xy);
            check(c, f, drawn, strokes);
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn facts_list_every_speed() {
    for id in [
        "silhouette-cameo-2",
        "silhouette-cameo-3",
        "silhouette-cameo-4",
    ] {
        let mut p = preset(id);
        p.knife_compensation = KnifeCompensation::Host {
            offset_mm: 0.25,
            pivot_threshold_deg: 0.0,
        };
        let settings = CutSettings {
            speed: 10,
            force: 10,
            track_enhancing: false,
        };
        let paths = [EmitPath {
            speeds: vec![10, 10, 2, 2, 10],
            ..path(&RECT)
        }];
        let geometry = GeometryKind::HostAxis { offset_mm: 0.25 };
        let job = gpgl::emit_job(&paths, geometry, &p, "mat-12x12", &settings).unwrap();
        let f = CheckedJob::check(job).unwrap().facts(false).unwrap();
        assert_eq!(f.speeds, [10, 2, 10], "{id}");
        assert_eq!(f.fc, Some(0), "{id}");
        assert_eq!((f.x, f.y), box_of(&paths, &p, "mat-12x12"), "{id}");
        // A speed change does not lift the tool.
        assert_eq!(f.strokes, 1, "{id}");
        assert_eq!(f.drawn, drawn_of(&paths, &p, "mat-12x12"), "{id}");
    }
}

#[test]
fn a_second_speed_is_listed_in_order() {
    let f = cut_facts("M10,20 D30,40 !2 FX7 D50,60 !5 D5,70", GpglDialect::Cameo12).unwrap();
    assert_eq!(f.speeds, [5, 2, 5]);
    assert_eq!(f.forces, [10, 7]);
    assert_eq!((f.x, f.y), ([20, 70], [5, 50]));
    let f = cut_facts(
        "!30,1 FX40,1 M1,1 D2,2 !2,1 FX1,1 D3,3",
        GpglDialect::Cameo4Plus,
    )
    .unwrap();
    assert_eq!((f.speeds, f.forces), (vec![5, 30, 2], vec![10, 40, 1]));
}

/// A speed change inside a path does not lift the tool (hpgl.md section 5).
#[test]
fn hpgl_facts_list_every_speed() {
    let job = b"IN;VS20;PU;PA0,0;PD;PA40,0;VS5;PA80,0;VS20;PA80,40;PU0,0; ";
    let f = hpgl_facts(job, HpglVariant::Plain, false).unwrap();
    assert_eq!((f.speeds, f.strokes), (vec![20, 5, 20], 1));
    // One before the end is no part of a line.
    let job = b"IN;VS20;PU;PA0,0;PD;PA40,0;VS5;PA80,0;VS20;PU0,0; ";
    let f = hpgl_facts(job, HpglVariant::Plain, false).unwrap();
    assert_eq!((f.speeds, f.speeds_in_lines), (vec![20, 5, 20], 1));
}

/// The lines of a job in the words of each language: `M` goes, `D` draws, `V` sends a speed.
fn in_every_language(moves: &str) -> Vec<(String, JobFacts)> {
    let words = || moves.split_whitespace();
    let point = |w: &str| {
        let (x, y) = w[1..].split_once(',').unwrap();
        (x.to_string(), y.to_string())
    };
    let mut out = Vec::new();
    for d in DIALECTS {
        let tool = if d == GpglDialect::Cameo12 { "" } else { ",1" };
        let commands: Vec<String> = words()
            .map(|w| match &w[..1] {
                "V" => format!("!{}{tool}", &w[1..]),
                c => {
                    let (x, y) = point(w);
                    format!("{c}{y},{x}")
                }
            })
            .collect();
        out.push((format!("{d:?}"), cut_facts(&commands.join(" "), d).unwrap()));
    }
    let mut plain = String::from("IN;VS5;");
    let mut down = false;
    for w in words() {
        match &w[..1] {
            "V" => plain += &format!("VS{};", &w[1..]),
            "M" => {
                plain += &format!("PU;PA{};PD;", &w[1..]);
                down = true;
            }
            _ => {
                assert!(down);
                plain += &format!("PA{};", &w[1..]);
            }
        }
    }
    plain += "PU0,0; ";
    let f = hpgl_facts(plain.as_bytes(), HpglVariant::Plain, false).unwrap();
    out.push(("Plain".into(), f));
    out
}

#[test]
fn the_first_line_is_told_apart() {
    let mut bad = Vec::new();
    let line = |from, to, rest| {
        let points = vec![from, to];
        Some(FirstLine { points, rest })
    };
    let bent = |points: &[(u32, u32)], rest| {
        let points = points.to_vec();
        Some(FirstLine { points, rest })
    };
    for (moves, want) in [
        ("M10,20 D50,20", line((10, 20), (50, 20), None)),
        // Up to where the tool goes up, corners and a way back too.
        (
            "M10,20 D50,20 D10,20",
            bent(&[(10, 20), (50, 20), (10, 20)], None),
        ),
        (
            "M10,20 D50,20 D50,60 M100,100 D110,110",
            bent(
                &[(10, 20), (50, 20), (50, 60)],
                Some([[100, 110], [100, 110]]),
            ),
        ),
        // The box of the rest begins at the next move.
        (
            "M10,20 D50,20 M100,101 D110,121",
            line((10, 20), (50, 20), Some([[100, 110], [101, 121]])),
        ),
        // From where the line ended, or back to it: that is in the rest.
        (
            "M10,20 D50,20 M50,20 D50,60",
            line((10, 20), (50, 20), Some([[50, 50], [20, 60]])),
        ),
        // A move that draws nothing does not hide.
        (
            "M10,20 D50,20 M900,901 D900,901 M100,101 D110,121",
            line((10, 20), (50, 20), Some([[100, 900], [101, 901]])),
        ),
        // A draw to the same place adds no line.
        (
            "M10,20 D10,20 D50,20 D50,20 M100,101 D110,121",
            line((10, 20), (50, 20), Some([[100, 110], [101, 121]])),
        ),
        // A slower rest changes nothing.
        (
            "M10,20 D50,20 V2 M100,101 D110,121",
            line((10, 20), (50, 20), Some([[100, 110], [101, 121]])),
        ),
    ] {
        for (what, f) in in_every_language(moves) {
            if f.first_line != want {
                bad.push(format!("{what} {moves}: {:?}", f.first_line));
            }
        }
    }
    // A move before the line's own is in the rest, and so is one before a way home.
    for c in ["M901,900 M20,10 D20,50", "M901,900 H M20,10 D20,50"] {
        for d in DIALECTS {
            let got = cut_facts(c, d).unwrap().first_line;
            if got != line((10, 20), (50, 20), Some([[900, 900], [901, 901]])) {
                bad.push(format!("{d:?} {c}: {got:?}"));
            }
        }
    }
    // An alignment cut has a few points, a long first line is none.
    for (n, told) in [(63, true), (64, false), (5000, false)] {
        let draws: String = (1..=n).map(|i| format!(" D{},20", 10 + i)).collect();
        for (what, f) in in_every_language(&format!("M10,20{draws}")) {
            if f.first_line.is_some() != told {
                bad.push(format!("{what}: {n} draws"));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_speed_inside_a_line_is_counted() {
    let mut bad = Vec::new();
    for (moves, want) in [
        ("M10,20 D50,20", 0),
        ("M10,20 D50,20 V2 M100,100 D110,110 V5 M7,7 D8,8", 0),
        ("M10,20 D50,20 V2 D50,60", 1),
        // Also when nothing changes: the machine does not look at the value.
        ("M10,20 D50,20 V5 D50,60", 1),
        ("M10,20 D50,20 V2 D50,60 V5 D90,60 M7,7 D8,8", 2),
    ] {
        for (what, f) in in_every_language(moves) {
            if f.speeds_in_lines != want {
                bad.push(format!("{what} {moves}: {}", f.speeds_in_lines));
            }
        }
    }
    // Places only the GPGL check lets through.
    for (c, want) in [
        ("M10,20 D30,40 !2", 0),
        ("M10,20 !2 D30,40", 1),
        ("M10,20 !2 !3 D30,40", 2),
        ("M10,20 !2 M30,40 D50,60", 0),
        ("M10,20 D30,40 !2 H M1,1 D2,2", 0),
    ] {
        let got = cut_facts(c, GpglDialect::Cameo12).unwrap().speeds_in_lines;
        if got != want {
            bad.push(format!("{c}: {got}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn a_job_that_moves_nowhere_has_no_facts() {
    for d in DIALECTS {
        assert_eq!(gpgl_facts(&[], d), None, "{d:?}");
        assert_eq!(cut_facts("L0", d), None, "{d:?}");
    }
    assert_eq!(hpgl_facts(b"IN;PU0,0; ", HpglVariant::Plain, false), None);
    assert_eq!(
        hpgl_facts(b"IN;SP1;VS20;PU0,0;SP0; ", HpglVariant::PenSelect, false),
        None
    );
    assert_eq!(
        hpgl_facts(b"IN;PU0,0;PG;\r\n", HpglVariant::JinkaPage, false),
        None
    );
}

#[test]
fn each_gpgl_setting_is_known_and_adds_nothing_to_the_box() {
    let cameo12 = ["FY0", "FY1", "FN0", "TB50,0", "L0", "FE0,0", "FF0,0,0"];
    let later = ["FY0", "FN0", "TB50,0", "L0", "FE0,1", "FF0,0,1", "J1"];
    for d in DIALECTS {
        let mut settings = if d == GpglDialect::Cameo12 {
            cameo12.to_vec()
        } else {
            later.to_vec()
        };
        if d == GpglDialect::Cameo4Plus {
            settings.extend(["TJ0", "TJ3"]);
        }
        for s in settings {
            // Before the cut, inside a path and after it.
            let f = cut_facts(&format!("{s} M10,20 {s} D30,40 {s}"), d);
            let plain = JobFacts {
                x: [20, 40],
                y: [10, 30],
                drawn: 800f64.sqrt(),
                strokes: 1,
                first_line: Some(FirstLine {
                    points: vec![(20, 10), (40, 30)],
                    rest: None,
                }),
                speeds: vec![5],
                speeds_in_lines: 0,
                forces: vec![10],
                fc: Some(18),
                work_area: Some((6096, 6604)),
                mat_code: (d != GpglDialect::Cameo12).then_some(1),
            };
            assert_eq!(f, Some(plain), "{d:?} {s}");
        }
    }
}

#[test]
fn each_gpgl_value_lands_in_its_field() {
    let f = cut_facts("FC0 FC7 M1,2", GpglDialect::Cameo12).unwrap();
    assert_eq!(f.work_area, Some((6096, 6604)), "Z is y,x");
    assert_eq!(f.fc, Some(7));
    assert_eq!((f.x, f.y), ([2, 2], [1, 1]), "a move without a draw counts");
    for d in [GpglDialect::Cameo3Plus, GpglDialect::Cameo4Plus] {
        for code in [0, 1, 2, 8, 9] {
            let tg = format!("TG{code}");
            let mut c = vec![tg.as_str()];
            c.extend(&frame(d)[1..]);
            c.extend(["FC18,1,1", "FC0,1,1", "M1,2"]);
            let f = gpgl_facts(&c, d).unwrap();
            assert_eq!((f.mat_code, f.fc), (Some(code), Some(0)));
        }
    }
}

#[test]
fn coordinates_in_another_frame_give_no_facts() {
    let d = GpglDialect::Cameo12;
    // The work area corner is where device 0,0 lies (gpgl.md sections 2 and 9), and
    // `TB50,1` is landscape.
    for c in [
        "\\0,1 M1,2 D3,4",
        "\\500,0 M1,2 D3,4",
        "M1,2 \\9,9 D3,4",
        "TB50,1 M1,2 D3,4",
        "M1,2 TB50,1 D3,4 TB50,0",
    ] {
        assert_eq!(cut_facts(c, d), None, "{c}");
    }
}

#[test]
fn a_setup_token_that_is_missing_or_late_gives_no_facts() {
    for d in DIALECTS {
        let full = [frame(d), tool(d).to_vec()].concat();
        let with = |rest: &[&'static str]| [&full[..], rest].concat();
        assert!(gpgl_facts(&with(&["M1,2", "D3,4"]), d).is_some(), "{d:?}");
        let no_init = gpgl_job(b"", &with(&["M1,2", "D3,4"]));
        let no_init = checked(&no_init, JobLanguage::Gpgl(d));
        assert_eq!(no_init.facts(false), None, "{d:?} without init");
        for token in frame(d) {
            let rest: Vec<&str> = full.iter().copied().filter(|c| *c != token).collect();
            let job = |end: &[&str]| gpgl_facts(&[&rest[..], end].concat(), d);
            assert_eq!(job(&["M1,2", "D3,4"]), None, "{d:?} without {token}");
            assert_eq!(job(&["M1,2"]), None, "{d:?} without {token}, no draw");
            assert_eq!(job(&["M1,2", token, "D3,4"]), None, "{d:?} late {token}");
            assert_eq!(
                job(&["M1,2", token, "M1,2", "D3,4"]),
                None,
                "{d:?} {token} between two moves"
            );
        }
    }
}

#[test]
fn a_draw_before_speed_force_or_fc_gives_no_facts() {
    for d in DIALECTS {
        for token in tool(d) {
            let mut rest = frame(d);
            rest.extend(tool(d).into_iter().filter(|c| *c != token));
            let job = |end: &[&str]| gpgl_facts(&[&rest[..], end].concat(), d);
            assert_eq!(job(&["M1,2", "D3,4"]), None, "{d:?} without {token}");
            assert_eq!(
                job(&["M1,2", "D3,4", token, "D5,6"]),
                None,
                "{d:?} late {token}"
            );
            assert!(job(&["M1,2", token, "D3,4"]).is_some(), "{d:?} {token}");
        }
    }
}

#[test]
fn an_fc_that_changes_after_the_first_draw_gives_no_facts() {
    for d in DIALECTS {
        let fc = |n: u8| match d {
            GpglDialect::Cameo12 => format!("FC{n}"),
            _ => format!("FC{n},1,1"),
        };
        let (off, on) = (fc(0), fc(18));
        let job = |c: String| cut_facts(&c, d).map(|f| f.fc);
        assert_eq!(job(format!("M1,2 D3,4 {off}")), None, "{d:?}");
        assert_eq!(job(format!("M1,2 D3,4 {off} {on} D5,6")), None, "{d:?}");
        assert_eq!(job(format!("M1,2 D3,4 {on} D5,6")), Some(Some(18)));
        assert_eq!(job(format!("{off} {on} M1,2 D3,4")), Some(Some(18)));
        assert_eq!(job(format!("M1,2 {off} D3,4")), Some(Some(0)));
    }
}

#[test]
fn a_draw_from_an_unknown_place_gives_no_facts() {
    for d in DIALECTS {
        assert_eq!(cut_facts("D3,4,5,6", d), None, "{d:?}");
        assert_eq!(cut_facts("M1,2 D3,4 H D5,6", d), None, "{d:?}");
        // A home in the middle is a way home too, and a move after it says where the head is.
        let f = cut_facts("M1,2 D3,4 H M5,6 D7,8", d).unwrap();
        assert_eq!((f.x, f.y), ([2, 8], [1, 7]), "{d:?}");
    }
}

#[test]
fn two_work_areas_or_mat_codes_that_differ_give_no_facts() {
    let d = GpglDialect::Cameo3Plus;
    assert_eq!(cut_facts("M1,2 Z20,10", d), None);
    assert_eq!(cut_facts("M1,2 TG2", d), None);
    let f = cut_facts("M1,2 TG1 Z6604,6096", d).unwrap();
    assert_eq!((f.mat_code, f.work_area), (Some(1), Some((6096, 6604))));
}

#[test]
fn the_largest_allowed_numbers_are_read_whole() {
    let max = i32::MAX as u32;
    let f = gpgl_facts(
        &[
            "FN0",
            "TB50,0",
            "\\0,0",
            "Z2147483647,2147483647",
            "!5",
            "FX10",
            "FC18",
            "M0,2147483647",
            "D2147483647,0",
        ],
        GpglDialect::Cameo12,
    )
    .unwrap();
    assert_eq!((f.x, f.y), ([0, max], [0, max]));
    assert_eq!(f.work_area, Some((max, max)));
    // Seven digits, and leading zeros, which the HPGL check allows (hpgl.md section 8).
    let f = hpgl_facts(
        b"IN;VS0001000;PU;PA0000007,9999999;PD;PA9999999,0000008;PU0,0; ",
        HpglVariant::Plain,
        false,
    )
    .unwrap();
    assert_eq!((f.x, f.y), ([7, 9_999_999], [8, 9_999_999]));
    assert_eq!(f.speeds, [1000]);
}

#[test]
fn hpgl_reads_both_point_orders() {
    let pa = b"IN;PU;PA1,20;PD;PA3,40,5,10;PU0,0; ";
    let jinka = b"IN;PU1,20;PD3,40;PD5,10;PU0,0;PG;\r\n";
    for (bytes, v) in [
        (&pa[..], HpglVariant::Plain),
        (&jinka[..], HpglVariant::JinkaPage),
    ] {
        let f = hpgl_facts(bytes, v, false).unwrap();
        assert_eq!((f.x, f.y), ([1, 5], [10, 40]), "{v:?}");
        let f = hpgl_facts(bytes, v, true).unwrap();
        assert_eq!((f.x, f.y), ([10, 40], [1, 5]), "{v:?} swapped");
    }
}

#[test]
fn a_path_through_0_0_counts() {
    // Only the closing `PU0,0;` is the way home, not every `PU0,0;`.
    let f = hpgl_facts(
        b"IN;PU0,0;PD30,40;PU50,60;PD70,80;PU0,0;PG;\r\n",
        HpglVariant::JinkaPage,
        false,
    )
    .unwrap();
    assert_eq!((f.x, f.y), ([0, 70], [0, 80]));
    let f = hpgl_facts(b"IN;PU;PA0,0;PD;PA30,40;PU0,0; ", HpglVariant::Plain, false).unwrap();
    assert_eq!((f.x, f.y), ([0, 30], [0, 40]));
}

#[test]
fn a_last_jinka_move_far_from_the_job_is_refused() {
    // The end is 0,0 or lies inside the job, at the side (hpgl.md section 8).
    let v = HpglVariant::JinkaPage;
    let far = b"IN;PU10,20;PD30,40;PU9999999,0;PG;\r\n";
    assert!(hpgl::check_safe(far, v).is_err());
    let f = hpgl_facts(b"IN;PU10,20;PD30,40;PU0,40;PG;\r\n", v, false).unwrap();
    assert_eq!((f.x, f.y), ([10, 30], [20, 40]));
}

#[test]
fn a_fresh_job_of_every_language_has_facts() {
    let paths = [path(&RECT)];
    let mut seen = Vec::new();
    for info in ProfileStore::system().plotters() {
        let p = preset(&info.id);
        let Protocol::Gpgl { dialect } = p.protocol else {
            continue;
        };
        seen.push(dialect);
        for track_enhancing in [false, true] {
            // Firmware compensation, and `FC0`.
            for k in [
                KnifeCompensation::Firmware { fc: 18 },
                KnifeCompensation::None,
            ] {
                for holders in [1, 2] {
                    let mut p = p.clone();
                    p.knife_compensation = k;
                    p.holders = holders;
                    for m in &p.media {
                        let settings = CutSettings {
                            speed: p.speed_range[0],
                            force: p.force_range[0],
                            track_enhancing,
                        };
                        let job = gpgl::emit_job(&paths, GeometryKind::Tip, &p, &m.id, &settings)
                            .unwrap();
                        let f = CheckedJob::check(job).unwrap().facts(false);
                        assert!(f.is_some(), "{} {} {k:?}", p.id, m.id);
                    }
                }
            }
        }
    }
    for d in DIALECTS {
        assert!(seen.contains(&d), "no preset for {d:?}");
    }
    for v in HpglVariant::ALL {
        let f = emit_hpgl(&paths, &hpgl_plotter(v, None, false)).facts(false);
        assert!(
            f.unwrap().speeds.is_empty(),
            "{v:?} without VS is a normal job"
        );
    }
}
