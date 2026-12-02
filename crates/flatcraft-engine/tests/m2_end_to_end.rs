//! End to end, the way an agent drives it over MCP: a fresh config dir with
//! a host compensated plotter, the test strip, a traced PNG and two
//! overlapping SVG objects in visible outline, auto-arrange, then the knife
//! simulator, the strategy compare and File Output.

use std::path::{Path, PathBuf};

use flatcraft_core::document::ObjectId;
use flatcraft_device::ProfileStore;
use flatcraft_device::gpgl::check_safe;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use kurbo::{Rect, Shape};
use serde_json::{Value, json};

/// The host preset of the golden quality suite: File Output with host
/// compensation for a 0.3 mm blade, an arc at every corner.
const HOST_PRESET: &str = "id = \"host\"\nname = \"Host compensated\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = { Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.3\n";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::Agent)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// A 240 x 240 px PNG (20.32 mm at the default 300 dpi): a black 200 px
/// square at 20,20 with a white 80 px hole at 80,80.
fn ring_png(path: &Path) {
    let mut img = image::GrayImage::from_pixel(240, 240, image::Luma([255]));
    for y in 20..220 {
        for x in 20..220 {
            let hole = (80..160).contains(&x) && (80..160).contains(&y);
            if !hole {
                img.put_pixel(x, y, image::Luma([0]));
            }
        }
    }
    img.save(path).unwrap();
}

fn svg(body: &str) -> String {
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100">{body}</svg>"#
    )
}

#[test]
fn m2_end_to_end() {
    // 1. A fresh config dir with the host preset, a separate output dir.
    let config = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let src = tempfile::tempdir().unwrap();
    let plotters = config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(plotters.join("host.toml"), HOST_PRESET).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(out.path().to_path_buf()))
        .save(config.path())
        .unwrap();
    let prefs = Preferences::default();
    let profiles = ProfileStore::load(config.path()).unwrap();
    let mut s = Session::new(profiles, prefs, false, config.path().to_path_buf());
    run(&mut s, "job.set_plotter", json!({ "id": "host" }));
    let state = run(&mut s, "document.state", json!({}));
    assert_eq!(state["job"]["plotter_id"], "host", "{state}");

    // 2. The test strip, a traced PNG and two overlapping SVG objects in
    //    visible outline, grouped so arrange keeps them overlapping.
    let r = run(&mut s, "tools.test_patterns", json!({ "layout": "strip" }));
    let sheet = r["id"].as_u64().unwrap();
    let png = src.path().join("ring.png");
    ring_png(&png);
    let ring = run(&mut s, "object.import", json!({ "path": png }))["id"]
        .as_u64()
        .unwrap();
    let back = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg(r#"<rect x="10" y="10" width="40" height="30"/>"#), "name": "back" }),
    )["id"]
        .as_u64()
        .unwrap();
    let front = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg(r#"<circle cx="50" cy="40" r="12"/>"#), "name": "front" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [back, front], "mode": "visible_outline" }),
    );
    let pair = run(&mut s, "object.group", json!({ "ids": [back, front] }))["group_id"]
        .as_u64()
        .unwrap();
    run(&mut s, "object.select", json!({ "ids": [] }));
    let r = run(&mut s, "arrange.auto", json!({}));
    assert!(r["did_not_fit"].as_array().unwrap().is_empty(), "{r}");
    let placed = r["placed"].as_array().unwrap();
    for id in [ring, pair] {
        assert!(placed.iter().any(|v| v.as_u64() == Some(id)), "{id}: {r}");
    }

    // 3. The knife simulator: Good, no pushed blade, nothing into kept
    //    material.
    let r = run(&mut s, "job.simulate", json!({}));
    assert_eq!(r["mode"], "host", "{r}");
    assert_eq!(r["simulated"], true, "{r}");
    assert_eq!(r["grade"], "good", "{r}");
    assert_eq!(r["metrics"]["pushed"], 0, "{r}");
    assert_eq!(r["metrics"]["max_into_kept_mm"].as_f64(), Some(0.0), "{r}");

    // 4. Three strategies, side by side.
    let r = run(&mut s, "job.compare_strategies", json!({}));
    let names: Vec<&str> = r["strategies"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["strategy"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["quality", "fast", "outlines_last"], "{r}");

    // 5. File Output: safe, complete, host compensated (FC0).
    let sent = run(&mut s, "job.send", json!({ "name": "m2" }));
    let gpgl = PathBuf::from(sent["files"][0].as_str().unwrap());
    assert_eq!(gpgl, out.path().join("m2.gpgl"));
    let bytes = std::fs::read(&gpgl).unwrap();
    check_safe(&bytes).unwrap();
    assert!(bytes.ends_with(b"H\x03"));
    assert!(
        bytes.windows(4).any(|w| w == b"FC0\x03"),
        "no FC0 in the host job"
    );

    // 6. The hole-in-square test (two 20 mm squares, one with a triangle,
    //    one with a circle): each hole is cut before the square around it.
    let geometry = &s.doc().document.get(ObjectId(sheet)).unwrap().geometry;
    let peel: Vec<(usize, Rect)> = geometry
        .iter()
        .enumerate()
        .filter(|(_, p)| p.label.as_deref() == Some("flatcraft-sheet-1-peel"))
        .map(|(i, p)| (i, p.path.bounding_box()))
        .collect();
    assert_eq!(peel.len(), 4, "{peel:?}");
    let (squares, holes): (Vec<_>, Vec<_>) = peel
        .iter()
        .partition(|(_, b)| (b.width() - 20.0).abs() < 1e-3);
    assert_eq!((squares.len(), holes.len()), (2, 2), "{peel:?}");
    let plan = &s.doc().last_job().unwrap().plan.toolpaths;
    let at = |i: usize| {
        plan.iter()
            .position(|t| t.source.object == ObjectId(sheet) && t.source.path_index == i)
            .expect("the path is planned")
    };
    for (hole, hb) in &holes {
        let (square, _) = squares
            .iter()
            .find(|(_, sb)| sb.contains_rect(*hb))
            .unwrap_or_else(|| panic!("no square around the hole {hb:?}"));
        assert!(at(*hole) < at(*square), "a square was cut before its hole");
    }
}
