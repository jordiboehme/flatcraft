//! Helpers of the "different from your last good cut" tests (the Plan
//! panel, the start check and the save offer).

use egui_kittest::kittest::Queryable as _;
use serde_json::{Value, json};

use super::{AppHarness, RunPlan as _};

/// The material of the good cuts.
pub const CARD: &str = "cardstock-light";

/// Appends a cut of cardstock to the cut log in `dir`, sent to `plotter`
/// at speed 3, force `force` and `passes` passes on 3 Dec 2026, of the
/// design "Fox", with its step 0 rated Worked. `extra` adds or replaces
/// fields of the cut line (blade, cut_intent, language).
pub fn good_cut(
    dir: &std::path::Path,
    id: &str,
    plotter: &str,
    force: u8,
    passes: u32,
    extra: Value,
) {
    use std::io::Write as _;
    let date = "2026-12-03T10:00:00Z";
    let mut cut = json!({
        "kind": "cut", "id": id, "date": date, "document": "Fox",
        "plotter_id": plotter, "plotter": "Plotter",
        "material_id": CARD, "material": "Cardstock",
        "mat_id": "cameo-12x12", "mat": "Mat",
        "speed": 3, "force": force, "passes": passes,
        "strategy": "quality",
        "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 1.0, "travel_mm": 1.0 },
        "target": { "kind": "usb" },
        "end": { "state": "done" },
    });
    for (k, v) in extra.as_object().into_iter().flatten() {
        cut[k] = v.clone();
    }
    let result = json!({
        "kind": "result",
        "record": {
            "schema": 1, "app": "0.3.0", "type": CARD,
            "machine": "silhouette-cameo-2", "blade": "silhouette-ratchet",
            "cut_intent": "through", "date": "2026-12", "origin": "send",
            "cut": [{ "speed": 3, "force": force, "passes": passes, "result": "worked" }],
        },
        "local": {
            "id": format!("r-{id}"), "machine_id": "m-1", "material": CARD,
            "at": date, "entry": id, "step": 0,
        },
    });
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(flatcraft_engine::cutlog::path(dir))
        .unwrap();
    writeln!(f, "{cut}\n{result}").unwrap();
    let log = flatcraft_engine::cutlog::read(dir);
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
}

/// True when hovering the first `label` shows a card with `text`.
pub fn card_says(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    let before = h.query_all_by_label_contains(text).count();
    h.query_all_by_label(label)
        .next()
        .unwrap_or_else(|| panic!("no {label}"))
        .hover();
    h.run_plan();
    h.run_plan();
    h.query_all_by_label_contains(text).count() > before
}
