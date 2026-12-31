//! The HPGL vectors in `docs/protocol/vectors/hpgl/` (hpgl.md sections 7 and 8).

use std::path::PathBuf;

use flatcraft_device::gpgl::{
    CheckedJob, EmitError, EmitPath, EmittedJob, GeometryKind, SafetyError,
};
use flatcraft_device::hpgl;
use flatcraft_device::{
    Grid, HpglVariant, JobEnd, KnifeCompensation, Media, MediaKind, PlotterProfile, ProfileStore,
    Protocol,
};
use kurbo::Point;
use proptest::prelude::*;

fn vector_file(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/protocol/vectors/hpgl")
        .join(name)
}

fn variant(name: &str) -> HpglVariant {
    serde_json::from_value(serde_json::Value::String(name.to_string()))
        .unwrap_or_else(|e| panic!("unknown variant {name}: {e}"))
}

fn result_name(r: &Result<(), SafetyError>) -> &'static str {
    match r {
        Ok(()) => "ok",
        Err(SafetyError::ForbiddenHpgl { .. }) => "forbidden",
        Err(SafetyError::HpglNotTerminated) => "not_terminated",
        Err(SafetyError::Unrecognised { .. }) => "unrecognised",
        Err(e) => panic!("a GPGL result from the HPGL check: {e:?}"),
    }
}

fn bytes_of(case: &serde_json::Value) -> Vec<u8> {
    case["bytes"]
        .as_str()
        .unwrap()
        .chars()
        .map(|c| u8::try_from(u32::from(c)).expect("vector bytes are 0-255"))
        .collect()
}

fn cases(file: &str) -> Vec<serde_json::Value> {
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(vector_file(file)).unwrap()).unwrap();
    v["cases"].as_array().unwrap().clone()
}

/// Runs every case of `safety.json`; returns how many ran.
fn run_safety() -> usize {
    let mut ran = 0;
    for case in cases("safety.json") {
        let label = case["name"].as_str().unwrap();
        let v = variant(case["variant"].as_str().unwrap());
        let want = case["result"].as_str().unwrap();
        let got = hpgl::check_safe(&bytes_of(&case), v);
        assert_eq!(result_name(&got), want, "{label}: {got:?}");
        ran += 1;
    }
    ran
}

#[test]
fn hpgl_safety_vectors_hold() {
    assert_eq!(run_safety(), 50);
}

#[test]
fn golden_jobs_pass_the_check() {
    let all = cases("jobs.json");
    assert_eq!(all.len(), 8);
    for case in all {
        let v = variant(case["variant"].as_str().unwrap());
        let got = hpgl::check_safe(&bytes_of(&case), v);
        assert_eq!(got, Ok(()), "{}", case["name"]);
    }
}

fn json_file(file: &str) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(vector_file(file)).unwrap()).unwrap()
}

fn mm(v: &serde_json::Value) -> f64 {
    v.as_f64().unwrap()
}

/// The plotter of a `jobs.json` case: the File Output (GPGL Cameo 2) preset
/// turned into an HPGL machine with one mat of the vector's size.
fn vector_plotter(
    media: &serde_json::Value,
    variant: HpglVariant,
    speed: Option<u16>,
    swap_xy: bool,
) -> PlotterProfile {
    let mut p = ProfileStore::system()
        .plotter("file-output-gpgl-cameo2")
        .unwrap();
    p.protocol = Protocol::Hpgl {
        variant,
        speed,
        swap_xy,
        pacing: Default::default(),
        vs_range: None,
    };
    p.units_per_mm = 40.0;
    p.knife_compensation = KnifeCompensation::None;
    let kind = match media.get("kind").and_then(|k| k.as_str()) {
        None | Some("Mat") => MediaKind::Mat,
        Some("Roll") => MediaKind::Roll,
        Some(k) => panic!("unknown media kind {k}"),
    };
    p.media = vec![Media {
        id: "vector".into(),
        name: "Vector".into(),
        kind,
        width_mm: mm(&media["width_mm"]),
        height_mm: mm(&media["height_mm"]),
        grid: Grid {
            origin_x_mm: mm(&media["origin_x_mm"]),
            origin_y_mm: mm(&media["origin_y_mm"]),
            width_mm: mm(&media["grid_width_mm"]),
            height_mm: mm(&media["grid_height_mm"]),
        },
        calibrated: false,
        color: None,
        mat_code: None,
        free_edge_mm: None,
        lies: None,
    }];
    p
}

fn vector_paths(v: &serde_json::Value) -> Vec<EmitPath> {
    v["paths"]
        .as_array()
        .unwrap()
        .iter()
        .enumerate()
        .map(|(i, path)| EmitPath {
            points: path
                .as_array()
                .unwrap()
                .iter()
                .map(|p| Point::new(mm(&p[0]), mm(&p[1])))
                .collect(),
            note: format!("path {i}"),
            speeds: Vec::new(),
        })
        .collect()
}

/// The `swap_xy` of a `jobs.json` case. The first cases have no `swap_xy`: it
/// is off there. A `swap_xy` that is there but not a bool fails the runner.
fn swap_xy_of(case: &serde_json::Value, label: &str) -> bool {
    flag_of(case, "swap_xy", label)
}

/// A bool field of a vector case that is off when missing; one that is
/// there but not a bool fails the runner.
fn flag_of(case: &serde_json::Value, field: &str, label: &str) -> bool {
    case.get(field).is_some_and(|s| {
        s.as_bool()
            .unwrap_or_else(|| panic!("{label}: {field} is not a bool: {s}"))
    })
}

#[test]
fn swap_xy_is_off_when_missing() {
    assert!(!swap_xy_of(&serde_json::json!({}), "none"));
    assert!(swap_xy_of(&serde_json::json!({ "swap_xy": true }), "on"));
}

#[test]
#[should_panic(expected = "not a bool")]
fn swap_xy_that_is_not_a_bool_fails() {
    swap_xy_of(&serde_json::json!({ "swap_xy": "yes" }), "bad");
}

#[test]
fn hpgl_jobs_match_the_vectors() {
    assert_eq!(run_jobs("jobs.json"), 8);
}

#[test]
fn jinka_roll_job_matches_the_vector() {
    assert_eq!(run_jobs("jinka-roll.json"), 2);
}

#[test]
fn mirror_is_off_when_missing() {
    assert!(!flag_of(&serde_json::json!({}), "mirror_x", "none"));
    assert!(flag_of(
        &serde_json::json!({ "mirror_y": true }),
        "mirror_y",
        "on"
    ));
}

/// Runs every case of the jobs vector file `file`; returns how many ran.
fn run_jobs(file: &str) -> usize {
    let v = json_file(file);
    let paths = vector_paths(&v);
    let collapsed: Vec<usize> = v["collapsed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| usize::try_from(i.as_u64().unwrap()).unwrap())
        .collect();
    let mut ran = 0;
    for case in v["cases"].as_array().unwrap() {
        let label = case["name"].as_str().unwrap();
        let variant = variant(case["variant"].as_str().unwrap());
        let speed = case["speed"].as_u64().map(|s| u16::try_from(s).unwrap());
        let swap_xy = swap_xy_of(case, label);
        let mut plotter = vector_plotter(&v["media"], variant, speed, swap_xy);
        plotter.axis.mirror_x = flag_of(case, "mirror_x", label);
        plotter.axis.mirror_y = flag_of(case, "mirror_y", label);
        let emit = |end| {
            hpgl::emit_job_ending(&paths, GeometryKind::Tip, &plotter, "vector", end)
                .unwrap_or_else(|e| panic!("{label}: {e}"))
        };
        let job = match case.get("end").map(|e| e.as_str().unwrap()) {
            Some("behind_last_cut") => emit(JobEnd::BehindLastCut),
            Some("origin") => emit(JobEnd::Origin),
            Some(e) => panic!("{label}: unknown end {e}"),
            None => {
                // A mat: the same bytes, whatever end is asked for.
                assert_eq!(plotter.media[0].kind, MediaKind::Mat, "{label}");
                assert_eq!(emit(JobEnd::BehindLastCut), emit(JobEnd::Origin), "{label}");
                emit(JobEnd::Origin)
            }
        };
        assert_eq!(
            String::from_utf8_lossy(&job.bytes),
            String::from_utf8_lossy(&bytes_of(case)),
            "{label}"
        );
        assert_eq!(job.bytes, bytes_of(case), "{label}");
        assert_eq!(job.collapsed, collapsed, "{label}");
        assert_eq!(
            job.language,
            flatcraft_device::JobLanguage::Hpgl(variant),
            "{label}"
        );
        assert_eq!(hpgl::check_safe(&job.bytes, variant), Ok(()), "{label}");
        ran += 1;
    }
    ran
}

#[test]
fn split_keeps_each_command_with_its_lf() {
    let b = b"IN;\nPU;\nPU0,0;\n ";
    assert_eq!(
        hpgl::split_commands(b),
        vec![&b"IN;\n"[..], b"PU;\n", b"PU0,0;\n", b" "]
    );
}

#[test]
fn split_without_lf_or_padding() {
    assert_eq!(
        hpgl::split_commands(b"IN;PU0,0;"),
        vec![&b"IN;"[..], b"PU0,0;"]
    );
    assert!(hpgl::split_commands(b"").is_empty());
    assert_eq!(hpgl::split_commands(b"IN"), vec![&b"IN"[..]]);
}

#[test]
fn split_keeps_cr_lf_and_the_vevor_padding_whole() {
    let all = cases("jobs.json");
    let golden = |name: &str| {
        let case = all.iter().find(|c| c["name"] == name).unwrap();
        bytes_of(case)
    };
    for name in ["crlf per command", "padded per command"] {
        let job = golden(name);
        let pieces = hpgl::split_commands(&job);
        assert_eq!(pieces.concat(), job, "{name}");
        for p in &pieces {
            assert!(
                !p.starts_with(b"\r") && !p.starts_with(b"\n"),
                "{name}: {p:?}"
            );
        }
    }
    let crlf = golden("crlf per command");
    assert_eq!(hpgl::split_commands(&crlf)[0], b"IN;\r\n");
    let padded = golden("padded per command");
    assert_eq!(
        hpgl::split_commands(&padded).last().copied(),
        Some(hpgl::VEVOR_PADDING)
    );
}

/// The forms whose check takes `bytes`.
fn accepting_forms(bytes: &[u8]) -> Vec<HpglVariant> {
    HpglVariant::ALL
        .into_iter()
        .filter(|v| hpgl::check_safe(bytes, *v).is_ok())
        .collect()
}

#[test]
fn each_golden_job_is_taken_by_exactly_its_form() {
    let all = cases("jobs.json");
    assert_eq!(all.len(), 8);
    for case in all {
        let v = variant(case["variant"].as_str().unwrap());
        assert_eq!(accepting_forms(&bytes_of(&case)), [v], "{}", case["name"]);
    }
}

#[test]
fn an_empty_job_is_taken_by_no_form() {
    assert!(accepting_forms(b"").is_empty());
}

/// The seed of every property run in CI, as in `tests/gpgl.rs`: CI draws
/// the same cases on every run.
const CI_SEED: u64 = 0x5eed_f1a7_c4af_7016;

fn ci_config(cases: u32) -> proptest::test_runner::Config {
    proptest::test_runner::Config {
        cases,
        rng_seed: proptest::test_runner::RngSeed::Fixed(CI_SEED),
        ..proptest::test_runner::Config::default()
    }
}

const HOST: GeometryKind = GeometryKind::HostAxis { offset_mm: 0.25 };

/// The five PA forms, the ones with a `VS` (hpgl.md section 5).
fn pa_forms() -> impl Iterator<Item = HpglVariant> {
    let all = HpglVariant::ALL.into_iter();
    all.filter(|v| *v != HpglVariant::JinkaPage)
}

/// The medium of hpgl.md section 7 on a machine that compensates on the host.
fn host_plotter(variant: HpglVariant, speed: Option<u16>) -> PlotterProfile {
    let media = json_file("jobs.json")["media"].clone();
    let mut p = vector_plotter(&media, variant, speed, false);
    p.knife_compensation = KnifeCompensation::Host {
        offset_mm: 0.25,
        pivot_threshold_deg: 0.0,
    };
    p
}

fn with_vs_range(mut p: PlotterProfile, range: [u16; 2]) -> PlotterProfile {
    let Protocol::Hpgl { vs_range, .. } = &mut p.protocol else {
        unreachable!()
    };
    *vs_range = Some(range);
    p
}

/// A path with one speed per point.
fn speed_path(note: &str, points: &[(f64, f64)], speeds: &[u16]) -> EmitPath {
    EmitPath {
        points: points.iter().map(|&p| Point::from(p)).collect(),
        note: note.into(),
        speeds: speeds.to_vec(),
    }
}

/// Points 1 mm apart on a line that starts `x_mm` from the left, one per speed.
fn run_at(x_mm: f64, speeds: &[u16]) -> EmitPath {
    let points: Vec<(f64, f64)> = (0..speeds.len()).map(|i| (x_mm + i as f64, 10.)).collect();
    speed_path("run", &points, speeds)
}

/// Emits host paths; a job that comes out passes the check of its form.
fn emit_host(paths: &[EmitPath], p: &PlotterProfile) -> Result<EmittedJob, EmitError> {
    let job = hpgl::emit_job(paths, HOST, p, "vector")?;
    let Protocol::Hpgl { variant, .. } = p.protocol else {
        unreachable!()
    };
    assert_eq!(accepting_forms(&job.bytes), [variant]);
    Ok(job)
}

/// The commands of a job, joined with spaces.
fn commands(job: &EmittedJob) -> String {
    let all: Vec<&str> = job.listing.iter().map(|l| l.command.as_str()).collect();
    all.join(" ")
}

fn speed_reason(r: Result<EmittedJob, EmitError>) -> String {
    match r {
        Err(EmitError::SpeedInPath { reason }) => reason,
        other => panic!("not refused for its speeds: {other:?}"),
    }
}

/// The exact bytes of hpgl.md section 7, "Speeds inside a path".
#[test]
fn a_speed_change_sits_between_two_draws() {
    let paths = [
        speed_path(
            "square",
            &[
                (10., 20.),
                (39., 20.),
                (40., 20.),
                (40., 21.),
                (40., 50.),
                (10., 50.),
                (10., 20.),
            ],
            &[20, 20, 5, 5, 20, 20, 20],
        ),
        speed_path("line", &[(50., 5.), (80., 5.)], &[5, 5]),
    ];
    let plain = "IN;VS20;PU;PA700,1300;PD;PA1860,1300;VS5;PA1900,1300,1900,1340;VS20;PA1900,2500,700,2500,700,1300;VS5;PU;PA2300,700;PD;PA3500,700;VS20;PU0,0; ";
    let pen = "IN;SP1;VS20;PU;PA700,1300;PD;PA1860,1300;VS5;PA1900,1300,1900,1340;VS20;PA1900,2500,700,2500,700,1300;VS5;PU;PA2300,700;PD;PA3500,700;VS20;PU0,0;SP0; ";
    let line = "IN;\nVS20;\nPU;\nPA700,1300;\nPD;\nPA1860,1300;\nVS5;\nPA1900,1300;\nPA1900,1340;\nVS20;\nPA1900,2500;\nPA700,2500;\nPA700,1300;\nVS5;\nPU;\nPA2300,700;\nPD;\nPA3500,700;\nVS20;\nPU0,0;\n ";
    let padded = format!("{}@ @{}", line.trim_end_matches(' '), " ".repeat(101));
    for (variant, want) in [
        (HpglVariant::Plain, plain.to_string()),
        (HpglVariant::PenSelect, pen.to_string()),
        (HpglVariant::LinePerCommand, line.to_string()),
        (HpglVariant::LinePerCommandCrLf, line.replace('\n', "\r\n")),
        (HpglVariant::LinePerCommandPadded, padded),
    ] {
        let job = emit_host(&paths, &host_plotter(variant, Some(20))).unwrap();
        assert_eq!(String::from_utf8_lossy(&job.bytes), want, "{variant:?}");
    }
    // Every command of a path carries the note of the path, the speeds too.
    let job = emit_host(&paths, &host_plotter(HpglVariant::Plain, Some(20))).unwrap();
    let speeds: Vec<(&str, &str)> = job
        .listing
        .iter()
        .filter(|l| l.command.starts_with("VS"))
        .map(|l| (l.command.as_str(), l.note.as_str()))
        .collect();
    assert_eq!(
        speeds,
        [
            ("VS20", "Speed 20 (in your cutter's own unit)"),
            ("VS5", "square"),
            ("VS20", "square"),
            ("VS5", "line"),
            // The last one is no part of a path: it is there for what comes after the job.
            ("VS20", "Speed 20 (in your cutter's own unit)"),
        ]
    );
}

#[test]
fn a_speed_is_compared_with_the_one_sent_last_across_lifts() {
    let paths = [
        // Also the first path may begin slow.
        run_at(10., &[5, 5]),
        run_at(20., &[5, 5, 20]),
        run_at(30., &[20, 20]),
        run_at(40., &[5, 5]),
        // No list is the job's speed, and not the speed the path before ended with.
        run_at(50., &[]),
        speed_path("plain", &[(50., 10.), (51., 10.)], &[]),
    ];
    let job = emit_host(&paths, &host_plotter(HpglVariant::Plain, Some(20))).unwrap();
    assert_eq!(
        commands(&job),
        "IN VS20 VS5 PU PA700,900 PD PA740,900 PU PA1100,900 PD PA1140,900 VS20 PA1180,900 \
         PU PA1500,900 PD PA1540,900 VS5 PU PA1900,900 PD PA1940,900 \
         VS20 PU PA2300,900 PD PA2340,900 PU0,0"
    );
    assert_eq!(job.collapsed, [4]);
}

/// Speeds that change nothing give the bytes of a job without them, and a
/// path that is left out sends none.
#[test]
fn the_same_speed_is_never_sent_twice() {
    for v in pa_forms() {
        let p = host_plotter(v, Some(20));
        let plain = EmitPath {
            speeds: Vec::new(),
            ..run_at(10., &[20; 40])
        };
        let want = emit_host(&[plain], &p).unwrap();
        assert_eq!(emit_host(&[run_at(10., &[20; 40])], &p).unwrap(), want);
        let dot = speed_path("dot", &[(10., 10.), (10.001, 10.)], &[5, 5]);
        let job = emit_host(&[dot, run_at(20., &[20, 20])], &p).unwrap();
        assert_eq!(commands(&job).matches("VS").count(), 1, "{v:?}");
        assert_eq!(job.collapsed, [0], "{v:?}");
    }
}

/// The draws are cut at the speeds first, then into the `PA` of the form.
#[test]
fn a_long_stretch_at_one_speed_is_split_every_16_points() {
    // 1 start point, 20 points at 20, 17 at 5, 16 at 20.
    let speeds = [vec![20; 21], vec![5; 17], vec![20; 16]].concat();
    let shape = |v: HpglVariant| -> Vec<String> {
        let job = emit_host(&[run_at(10., &speeds)], &host_plotter(v, Some(20))).unwrap();
        let of = |c: &str| match c.strip_prefix("PA") {
            Some(to) => format!("PA{}", to.split(',').count() / 2),
            None => c.to_string(),
        };
        job.listing.iter().map(|l| of(&l.command)).collect()
    };
    assert_eq!(
        shape(HpglVariant::Plain),
        [
            "IN", "VS20", "PU", "PA1", "PD", "PA16", "PA4", "VS5", "PA16", "PA1", "VS20", "PA16",
            "PU0,0"
        ]
    );
    let lines = shape(HpglVariant::LinePerCommand);
    let at = |c: &str| lines.iter().rposition(|l| l == c).unwrap();
    assert_eq!((at("VS5"), at("VS20")), (5 + 20, 5 + 20 + 1 + 17));
    assert_eq!(lines.iter().filter(|l| *l == "PA1").count(), speeds.len());
}

#[test]
fn a_dropped_point_takes_its_speed_with_it() {
    let of = |points: &[(f64, f64)], speeds: &[u16]| {
        let p = host_plotter(HpglVariant::Plain, Some(20));
        let job = emit_host(&[speed_path("t", points, speeds)], &p).unwrap();
        commands(&job).replace("IN VS20 ", "").replace(" PU0,0", "")
    };
    // In the middle: the slow point lies on the unit of the one before it.
    let middle = [(10., 10.), (20., 10.), (20.005, 10.), (30., 10.)];
    assert_eq!(
        of(&middle, &[20, 20, 5, 20]),
        "PU PA700,900 PD PA1100,900,1500,900"
    );
    assert_eq!(
        of(&middle, &[20, 20, 20, 5]),
        "PU PA700,900 PD PA1100,900 VS5 PA1500,900 VS20"
    );
    // On the start: the first move that is left is the one to the third point.
    let start = [(10., 10.), (10.005, 10.), (20., 10.)];
    assert_eq!(of(&start, &[5, 5, 20]), "PU PA700,900 PD PA1100,900");
    assert_eq!(
        of(&start, &[20, 20, 5]),
        "VS5 PU PA700,900 PD PA1100,900 VS20"
    );
}

#[test]
fn speeds_need_a_speed_and_host_compensation() {
    // Also speeds that change nothing, also after a path without any.
    let paths = [run_at(10., &[20, 20]), run_at(20., &[20, 20])];
    let mut second_only = paths.clone();
    second_only[0] = speed_path("run", &[(10., 10.), (11., 10.)], &[]);
    for v in pa_forms() {
        for paths in [&paths, &second_only] {
            assert_eq!(
                speed_reason(emit_host(paths, &host_plotter(v, None))),
                "run has speeds of its own, but this preset sends no speed",
                "{v:?}"
            );
            // Tip paths on a preset without compensation.
            let mut p = host_plotter(v, Some(20));
            p.knife_compensation = KnifeCompensation::None;
            assert_eq!(
                speed_reason(hpgl::emit_job(paths, GeometryKind::Tip, &p, "vector")),
                "run has speeds of its own, and that needs Host knife compensation",
                "{v:?}"
            );
        }
        // Without speeds both are jobs like before.
        let plain = [speed_path("run", &[(10., 10.), (11., 10.)], &[])];
        emit_host(&plain, &host_plotter(v, None)).unwrap();
    }
    let jinka = |speed| host_plotter(HpglVariant::JinkaPage, speed);
    assert_eq!(
        speed_reason(emit_host(&paths, &jinka(None))),
        "run has speeds of its own, but this preset sends no speed"
    );
    // A Jinka preset with a speed is wrong by itself.
    assert!(matches!(
        emit_host(&paths, &jinka(Some(20))),
        Err(EmitError::InvalidProfile { .. })
    ));
    // The offset test series may have speeds.
    let p = host_plotter(HpglVariant::Plain, Some(20));
    hpgl::emit_job(&paths, GeometryKind::HostCalibration, &p, "vector").unwrap();
}

#[test]
fn a_speed_stays_in_the_cutters_range() {
    let p = with_vs_range(host_plotter(HpglVariant::Plain, Some(100)), [20, 400]);
    let refused = |speeds: &[u16]| {
        // The good path before it changes nothing.
        let paths = [run_at(10., &[100, 100]), run_at(20., speeds)];
        speed_reason(emit_host(&paths, &p))
    };
    assert_eq!(
        refused(&[100, 10, 100]),
        "speed 10 in run is below the slowest speed 20"
    );
    assert_eq!(
        refused(&[19, 100]),
        "speed 19 in run is below the slowest speed 20"
    );
    // In the cutter's range, but faster than the job.
    assert_eq!(
        refused(&[100, 101]),
        "speed 101 in run is above the job's speed 100"
    );
    let job = emit_host(&[run_at(10., &[100, 100, 20])], &p).unwrap();
    assert!(commands(&job).contains(" VS20 "), "{}", commands(&job));
    // Without a range of its own: 1 to 1000.
    let p = host_plotter(HpglVariant::Plain, Some(1000));
    assert_eq!(
        speed_reason(emit_host(&[run_at(10., &[1000, 0])], &p)),
        "speed 0 in run is below the slowest speed 1"
    );
    let job = emit_host(&[run_at(10., &[1000, 1000, 1])], &p).unwrap();
    assert!(commands(&job).contains(" VS1 "), "{}", commands(&job));
}

#[test]
fn a_list_of_another_length_is_refused() {
    let p = host_plotter(HpglVariant::Plain, Some(20));
    let path = speed_path("t", &[(10., 10.), (20., 10.), (30., 10.)], &[20, 5]);
    assert_eq!(
        speed_reason(emit_host(&[path], &p)),
        "t has 3 points but a list of 2 for the speeds"
    );
}

/// What a job of `variant` with these commands is for the check.
fn checked(variant: HpglVariant, commands: &str) -> &'static str {
    let (end, trailer) = match variant {
        HpglVariant::Plain | HpglVariant::PenSelect => ("", " ".to_string()),
        HpglVariant::LinePerCommand => ("\n", " ".to_string()),
        HpglVariant::LinePerCommandCrLf => ("\r\n", " ".to_string()),
        HpglVariant::LinePerCommandPadded => ("\n", format!("@ @{}", " ".repeat(101))),
        HpglVariant::JinkaPage => ("", "\r\n".to_string()),
    };
    let mut job: String = commands
        .split(' ')
        .map(|c| format!("{c};{end}"))
        .collect::<String>();
    job.push_str(&trailer);
    result_name(&hpgl::check_safe(job.as_bytes(), variant))
}

/// `body` as a whole job of a PA form, with `VS<first>` in the setup.
fn checked_body(variant: HpglVariant, first: Option<&str>, body: &str) -> &'static str {
    let first = first.map(|v| format!(" {v}")).unwrap_or_default();
    if variant == HpglVariant::PenSelect {
        checked(variant, &format!("IN SP1{first} {body} PU0,0 SP0"))
    } else {
        checked(variant, &format!("IN{first} {body} PU0,0"))
    }
}

#[test]
fn a_later_speed_needs_a_first_one() {
    for v in pa_forms() {
        for body in [
            "PU PA0,0 PD PA1,1 VS5 PA2,2",
            "PU PA0,0 PD PA1,1 VS5 PU PA2,2 PD PA3,3",
            "PU PA0,0 PD PA1,1 VS5 PA2,2 VS20 PA3,3 VS5 PU PA4,4 PD PA5,5",
        ] {
            assert_eq!(checked_body(v, Some("VS20"), body), "ok", "{v:?} {body}");
            assert_eq!(checked_body(v, None, body), "unrecognised", "{v:?} {body}");
        }
        // The first path may begin slow, right after the speed of the job.
        assert_eq!(
            checked_body(v, Some("VS20"), "VS5 PU PA0,0 PD PA1,1"),
            "ok",
            "{v:?}"
        );
    }
}

#[test]
fn a_later_speed_is_never_above_the_first_one() {
    for v in pa_forms() {
        for (first, later, want) in [
            ("VS20", "VS20", "ok"),
            ("VS20", "VS21", "unrecognised"),
            ("VS20", "VS1000", "unrecognised"),
            ("VS1000", "VS1000", "ok"),
            ("VS20", "VS0", "unrecognised"),
            ("VS1000", "VS1001", "unrecognised"),
        ] {
            for body in [
                format!("PU PA0,0 PD PA1,1 {later} PA2,2"),
                format!("{later} PU PA0,0 PD PA1,1"),
                // Compared with the first one, not with the one before.
                format!("PU PA0,0 PD PA1,1 VS1 PA2,2 {later} PA3,3"),
            ] {
                assert_eq!(checked_body(v, Some(first), &body), want, "{v:?} {body}");
            }
        }
    }
}

#[test]
fn a_speed_stands_nowhere_else() {
    for v in pa_forms() {
        for (body, place) in [
            ("PU VS5 PA0,0 PD PA1,1", "after PU"),
            ("PU PA0,0 VS5 PD PA1,1", "after the move"),
            ("PU PA0,0 PD VS5 PA1,1", "after PD"),
            ("PU PA0,0 PD PA1,1 VS5 VS5 PA2,2", "twice in a row"),
            ("PU PA0,0 PD PA1,1 VS5 VS5 PU PA2,2 PD PA3,3", "twice, lift"),
            ("VS5 VS5 PU PA0,0 PD PA1,1", "twice after the setup"),
            ("PU PA0,0 PD PA1,1 VS5", "a slower one before the end"),
            ("PU PA0,0 PD PA1,1 VS20", "the same one before the end"),
            (
                "PU PA0,0 PD PA1,1 VS5 PA2,2 VS10",
                "not the first one's value",
            ),
            (
                "PU PA0,0 PD PA1,1 VS5 PA2,2 VS20 VS20",
                "twice before the end",
            ),
            ("PU PA0,0 PD PA1,1 VS5 VS20", "right after a slower one"),
            ("VS5 VS20", "in an empty job"),
            ("VS20", "the first one's in an empty job"),
            ("VS5", "before the end of an empty job"),
            ("VS5 PA0,0 PU PA0,0 PD PA1,1", "a draw with no path"),
            ("PU PA0,0 PD PA1,1 VS5 PD PA2,2", "before PD"),
        ] {
            assert_eq!(
                checked_body(v, Some("VS20"), body),
                "unrecognised",
                "{v:?}: {place}"
            );
        }
        // After the job end.
        let end = match v {
            HpglVariant::PenSelect => "IN SP1 VS20 PU0,0 VS5 SP0",
            _ => "IN VS20 PU0,0 VS5",
        };
        // The `@` of the padding is then not at the padding place (hpgl.md section 8).
        let want = match v {
            HpglVariant::LinePerCommandPadded => "forbidden",
            _ => "unrecognised",
        };
        assert_eq!(checked(v, end), want, "{v:?}: after the end");
    }
    let pen = HpglVariant::PenSelect;
    assert_eq!(checked(pen, "IN VS20 SP1 PU0,0 SP0"), "unrecognised");
    // The Jinka page form has none at all.
    let jinka = |c: &str| checked(HpglVariant::JinkaPage, c);
    assert_eq!(jinka("IN PU1,1 PD2,2 PD3,3 PU0,0 PG"), "ok");
    for bad in [
        "IN VS20 PU1,1 PD2,2 PD3,3 PU0,0 PG",
        "IN PU1,1 PD2,2 VS5 PD3,3 PU0,0 PG",
        "IN VS20 PU1,1 PD2,2 VS5 PD3,3 PU0,0 PG",
        "IN PU1,1 PD2,2 VS5 PU3,3 PD4,4 PU0,0 PG",
    ] {
        assert_eq!(jinka(bad), "unrecognised", "{bad}");
    }
}

/// A `VS` holds until the next one, also after the job (hpgl.md section 5).
#[test]
fn a_job_ends_at_the_speed_it_began_with() {
    for v in pa_forms() {
        let end = match v {
            HpglVariant::PenSelect => "PU0,0 SP0",
            _ => "PU0,0",
        };
        let p = host_plotter(v, Some(20));
        let of = |speeds: &[u16]| commands(&emit_host(&[run_at(10., speeds)], &p).unwrap());
        for slow_end in [&[20, 5][..], &[5, 5], &[20, 5, 20, 10]] {
            let job = of(slow_end);
            assert!(job.ends_with(&format!(" VS20 {end}")), "{v:?}: {job}");
        }
        for fast_end in [&[20, 20][..], &[5, 5, 20], &[]] {
            let job = of(&[fast_end, &[20, 20]].concat());
            assert!(!job.ends_with(&format!(" VS20 {end}")), "{v:?}: {job}");
        }
        // The check takes a job with it and one without it.
        for body in ["PU PA0,0 PD PA1,1 VS5 PA2,2", "VS5 PU PA0,0 PD PA1,1"] {
            for end in ["", " VS20"] {
                let body = format!("{body}{end}");
                assert_eq!(checked_body(v, Some("VS20"), &body), "ok", "{v:?} {body}");
            }
        }
    }
}

#[test]
fn a_bare_speed_is_refused() {
    for v in pa_forms() {
        for (first, body) in [
            ("VS", "PU PA0,0 PD PA1,1"),
            ("VS20", "PU PA0,0 PD PA1,1 VS PA2,2"),
            ("VS20", "VS PU PA0,0 PD PA1,1"),
            ("VS20", "PU PA0,0 PD PA1,1 VS PU PA2,2 PD PA3,3"),
        ] {
            let got = checked_body(v, Some(first), body);
            assert_eq!(got, "unrecognised", "{v:?} {first} {body}");
        }
    }
}

/// A job that is cut off right after a later `VS` is a clean prefix, as after
/// every other command.
#[test]
fn a_job_that_stops_after_a_speed_is_not_terminated() {
    let p = HpglVariant::Plain;
    for job in [
        &b"IN;VS20;VS5;"[..],
        b"IN;VS20;PU;PA0,0;PD;PA1,1;VS5;",
        b"IN;VS20;PU;PA0,0;PD;PA1,1;VS5;PA2,2;",
    ] {
        assert_eq!(result_name(&hpgl::check_safe(job, p)), "not_terminated");
    }
    let no_first = hpgl::check_safe(b"IN;PU;PA0,0;PD;PA1,1;VS5;", p);
    assert_eq!(result_name(&no_first), "unrecognised");
}

/// Up to 5 paths of 1 to 6 points inside the vector mat's grid, also when
/// x and y are swapped.
fn arb_paths() -> impl Strategy<Value = Vec<EmitPath>> {
    let point = (0.0..350.0f64, 0.0..350.0f64).prop_map(|(x, y)| Point::new(x, y));
    let path = prop::collection::vec(point, 1..7);
    prop::collection::vec(path, 1..6).prop_map(|paths| {
        paths
            .into_iter()
            .enumerate()
            .map(|(i, points)| EmitPath {
                points,
                note: format!("path {i}"),
                speeds: Vec::new(),
            })
            .collect()
    })
}

proptest! {
    #![proptest_config(ci_config(64))]
    #[test]
    fn an_emitted_job_is_taken_by_exactly_its_form(
        paths in arb_paths(),
        speed in prop::option::of(1u16..=40),
        swap_xy in any::<bool>(),
    ) {
        let media = json_file("jobs.json")["media"].clone();
        for v in HpglVariant::ALL {
            // The Jinka form takes no speed (hpgl.md section 5).
            let speed = if v == HpglVariant::JinkaPage { None } else { speed };
            let plotter = vector_plotter(&media, v, speed, swap_xy);
            match hpgl::emit_job(&paths, GeometryKind::Tip, &plotter, "vector") {
                Ok(job) => prop_assert_eq!(accepting_forms(&job.bytes), vec![v]),
                Err(EmitError::EmptyJob) => {}
                Err(e) => prop_assert!(false, "{:?}: {}", v, e),
            }
        }
    }

    /// Whatever speeds a job has, the check takes it in its form only, no `VS`
    /// is above the first or repeats the one before, and without its `VS` the
    /// points are those of the job without speeds.
    #[test]
    fn a_job_with_speeds_is_taken_by_exactly_its_form(
        paths in arb_paths(),
        picks in prop::collection::vec(prop::sample::select(vec![5u16, 10, 20]), 36),
        swap_xy in any::<bool>(),
    ) {
        let mut picks = picks.into_iter().cycle();
        let with: Vec<EmitPath> = paths
            .iter()
            .map(|p| EmitPath { speeds: picks.by_ref().take(p.points.len()).collect(), ..p.clone() })
            .collect();
        for v in pa_forms() {
            let mut p = host_plotter(v, Some(20));
            let Protocol::Hpgl { swap_xy: swap, .. } = &mut p.protocol else { unreachable!() };
            *swap = swap_xy;
            let Ok(plain) = hpgl::emit_job(&paths, HOST, &p, "vector") else {
                prop_assert_eq!(hpgl::emit_job(&with, HOST, &p, "vector"), Err(EmitError::EmptyJob));
                continue;
            };
            let job = hpgl::emit_job(&with, HOST, &p, "vector").unwrap();
            prop_assert_eq!(accepting_forms(&job.bytes), vec![v]);
            prop_assert_eq!(&job.collapsed, &plain.collapsed);
            let facts = |j: EmittedJob| CheckedJob::check(j).unwrap().facts(swap_xy).unwrap();
            let numbers = |j: &EmittedJob| -> Vec<String> {
                let moves = j.listing.iter().filter_map(|l| l.command.strip_prefix("PA"));
                moves.flat_map(|a| a.split(',')).map(str::to_string).collect()
            };
            prop_assert_eq!(numbers(&job), numbers(&plain));
            let speeds = facts(job).speeds;
            prop_assert_eq!(speeds[0], 20);
            prop_assert_eq!(speeds.last(), Some(&20));
            prop_assert!(speeds.iter().all(|s| *s <= 20));
            prop_assert!(speeds.windows(2).all(|w| w[0] != w[1]), "{:?}", speeds);
        }
    }
}
