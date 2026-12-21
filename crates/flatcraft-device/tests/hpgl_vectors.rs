//! The HPGL vectors in `docs/protocol/vectors/hpgl/` (hpgl.md sections 7 and 8).

use std::path::PathBuf;

use flatcraft_device::gpgl::{EmitPath, GeometryKind, SafetyError};
use flatcraft_device::hpgl;
use flatcraft_device::{
    Grid, HpglVariant, KnifeCompensation, Media, MediaKind, PlotterProfile, ProfileStore, Protocol,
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
    assert_eq!(run_safety(), 39);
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
    assert_eq!(run_jobs("jinka-roll.json"), 1);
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
        let job = hpgl::emit_job(&paths, GeometryKind::Tip, &plotter, "vector")
            .unwrap_or_else(|e| panic!("{label}: {e}"));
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
                Err(flatcraft_device::gpgl::EmitError::EmptyJob) => {}
                Err(e) => prop_assert!(false, "{:?}: {}", v, e),
            }
        }
    }
}
