//! The simple path end to end, driven through egui_kittest: pick Copy
//! paper, see FlatCraft's suggestion, send to File Output, rate the cut
//! from the Job card with two answers, and see "Your setting".

mod common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::outcome;
use flatcraft_engine::session::Origin;
use serde_json::json;

/// Lines (label or value) that start with `text`.
fn lines_starting(h: &AppHarness, text: &str) -> usize {
    h.root()
        .children_recursive()
        .filter_map(|n| {
            let a = n.accesskit_node();
            a.label().or(a.value())
        })
        .filter(|l| l.starts_with(text))
        .count()
}

#[test]
fn the_simple_path_pick_send_rate_shows_your_setting() {
    // `session` gives File Output a folder inside the tempdir.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    select_none(&s);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    to_prepare(&mut h);
    h.run_plan();

    // Pick Copy paper on the Job card.
    h.get_by_role_and_label(Role::ComboBox, "Material").click();
    h.run_plan();
    h.get_by_label("Copy paper").click();
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.job.steps[0].material_id,
        "copy-paper"
    );

    // One suggestion, no setting yet.
    assert_eq!(lines_starting(&h, "FlatCraft suggests"), 1);
    assert_eq!(lines_starting(&h, "Your setting:"), 0);

    // Send to File Output.
    s.lock()
        .unwrap()
        .execute("job.send", json!({}), Origin::User)
        .unwrap();
    h.run_plan();
    let entry = s.lock().unwrap().cut_log().entries.last().unwrap().clone();

    // Rate it from the Job card's own entry.
    let rate = outcome::rate_label(&entry);
    h.get_by_role_and_label(Role::Button, &rate).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, &rate).click();
    h.run_plan();
    for label in [outcome::THROUGH_YES, outcome::BACKING_NO] {
        h.get_by_role_and_label(Role::RadioButton, label).click();
        h.run_plan();
    }
    // The question's own Save (the title bar has one too).
    h.root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::Dialog)
        .find(|d| d.query_by_label(outcome::TITLE).is_some())
        .expect("the question is open")
        .get_by_role_and_label(Role::Button, outcome::SAVE)
        .click();
    h.run_plan();
    h.run_plan();

    // The toast, and the Job card's "Your setting" line.
    let toasts: Vec<String> = app(&h).ui.toasts.iter().map(|t| t.text.clone()).collect();
    assert_eq!(toasts, ["Saved. This is your setting now."]);
    assert_eq!(lines_starting(&h, "Your setting:"), 1);
}
