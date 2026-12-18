//! The HPGL vectors in `docs/protocol/vectors/hpgl/` (hpgl.md sections 7 and 8).

use std::path::PathBuf;

use flatcraft_device::HpglVariant;
use flatcraft_device::gpgl::SafetyError;
use flatcraft_device::hpgl;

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
    assert_eq!(run_safety(), 26);
}

#[test]
fn golden_jobs_pass_the_check() {
    let all = cases("jobs.json");
    assert_eq!(all.len(), 4);
    for case in all {
        let v = variant(case["variant"].as_str().unwrap());
        let got = hpgl::check_safe(&bytes_of(&case), v);
        assert_eq!(got, Ok(()), "{}", case["name"]);
    }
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
