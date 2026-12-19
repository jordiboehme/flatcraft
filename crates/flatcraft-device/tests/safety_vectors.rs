//! The shared safety vectors in `docs/protocol/vectors/safety/` (see the README there).

use std::path::PathBuf;

use flatcraft_device::GpglDialect;
use flatcraft_device::gpgl::{SafetyError, check_safe_for};

fn vector_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/protocol/vectors/safety")
}

fn dialect(name: &str) -> GpglDialect {
    serde_json::from_value(serde_json::Value::String(name.to_string()))
        .unwrap_or_else(|e| panic!("unknown dialect {name}: {e}"))
}

fn result_name(r: &Result<(), SafetyError>) -> &'static str {
    match r {
        Ok(()) => "ok",
        Err(SafetyError::Forbidden { .. }) => "forbidden",
        Err(SafetyError::Unrecognised { .. }) => "unrecognised",
        Err(SafetyError::NotTerminated) => "not_terminated",
        // The HPGL check only; the GPGL check never gives these.
        Err(SafetyError::ForbiddenHpgl { .. }) => "forbidden",
        Err(SafetyError::HpglNotTerminated) => "not_terminated",
    }
}

/// Runs every file of the folder; returns how many cases ran.
fn run_all(only: Option<&str>) -> usize {
    let mut ran = 0;
    let mut files: Vec<_> = std::fs::read_dir(vector_dir())
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    for file in files {
        let v: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        let name = v["dialect"].as_str().unwrap();
        if only.is_some_and(|o| o != name) {
            continue;
        }
        let d = dialect(name);
        for case in v["cases"].as_array().unwrap() {
            let label = case["name"].as_str().unwrap();
            let bytes: Vec<u8> = case["bytes"]
                .as_str()
                .unwrap()
                .chars()
                .map(|c| u8::try_from(u32::from(c)).expect("vector bytes are 0-255"))
                .collect();
            let want = case["result"].as_str().unwrap();
            let got = check_safe_for(&bytes, d);
            assert_eq!(
                result_name(&got),
                want,
                "{}: {label}: {got:?}",
                file.display()
            );
            ran += 1;
        }
    }
    ran
}

#[test]
fn cameo12_safety_vectors_hold() {
    assert_eq!(run_all(Some("Cameo12")), 21);
}

#[test]
fn cameo3plus_safety_vectors_hold() {
    assert_eq!(run_all(Some("Cameo3Plus")), 51);
}

#[test]
fn cameo4plus_safety_vectors_hold() {
    assert_eq!(run_all(Some("Cameo4Plus")), 50);
}

#[test]
fn every_vector_file_has_its_own_test() {
    // A new file needs a test with its exact count above.
    assert_eq!(run_all(None), 21 + 51 + 50);
}

#[test]
fn dialects_keep_their_saved_names() {
    #[derive(serde::Deserialize)]
    struct P {
        protocol: flatcraft_device::Protocol,
    }
    let old: P = toml::from_str("protocol = { Gpgl = { dialect = \"Cameo12\" } }").unwrap();
    assert_eq!(
        old.protocol,
        flatcraft_device::Protocol::Gpgl {
            dialect: GpglDialect::Cameo12
        }
    );
    assert_eq!(dialect("Cameo4Plus"), GpglDialect::Cameo4Plus);
}

#[test]
fn hpgl_variants_keep_their_saved_names() {
    #[derive(serde::Deserialize, serde::Serialize)]
    struct P {
        protocol: flatcraft_device::Protocol,
    }
    let p: P = toml::from_str("protocol = { Hpgl = { variant = \"LinePerCommand\" } }").unwrap();
    assert_eq!(
        p.protocol,
        flatcraft_device::Protocol::Hpgl {
            variant: flatcraft_device::HpglVariant::LinePerCommand,
            speed: None,
            swap_xy: false,
            pacing: flatcraft_device::HpglPacing::default(),
            vs_range: None,
        }
    );
    let back = toml::to_string(&p).unwrap();
    assert!(!back.contains("speed"), "{back}");
    assert!(back.contains("LinePerCommand"), "{back}");
    let full = "protocol = { Hpgl = { variant = \"JinkaPage\", swap_xy = true, pacing = { max_write = 16, pause_ms = 10 }, vs_range = [20, 400] } }";
    let p: P = toml::from_str(full).unwrap();
    assert_eq!(
        p.protocol,
        flatcraft_device::Protocol::Hpgl {
            variant: flatcraft_device::HpglVariant::JinkaPage,
            speed: None,
            swap_xy: true,
            pacing: flatcraft_device::HpglPacing {
                max_write: 16,
                pause_ms: 10
            },
            vs_range: Some([20, 400]),
        }
    );
    let back: P = toml::from_str(&toml::to_string(&p).unwrap()).unwrap();
    assert_eq!(back.protocol, p.protocol);
    for name in [
        "Plain",
        "PenSelect",
        "LinePerCommand",
        "JinkaPage",
        "LinePerCommandCrLf",
        "LinePerCommandPadded",
    ] {
        let v: flatcraft_device::HpglVariant =
            serde_json::from_value(serde_json::Value::String(name.into())).unwrap();
        assert_eq!(serde_json::to_value(v).unwrap(), name);
    }
}
