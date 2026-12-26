//! The page of a plotter preset in Machines: its groups, its rows and its
//! save bar.

use egui::accesskit::Role;
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::profiles_window::{Kind, OTHERS, SaveAs};

use super::{AppHarness, RunPlan as _, app, app_mut};

/// The group with the technical values, folded at first.
pub const CONNECTION: &str = "preset.connection";

/// Opens or folds a group of the page, or the fold of the list ([`OTHERS`]).
pub fn fold(h: &mut AppHarness, id: &str, open: bool) {
    flatcraft::ui::inspector::blocks::set_open(&h.ctx, id, open);
    h.run_plan();
}

/// Opens everything that starts folded: each preset and each value shows.
pub fn unfold(h: &mut AppHarness) {
    fold(h, OTHERS, true);
    fold(h, CONNECTION, true);
}

/// The name of a value's control now: with "(modified)" while it differs
/// from the built-in one.
pub fn value(h: &AppHarness, label: &str) -> String {
    let changed = format!("{label} (modified)");
    match h.query_by_label(&changed) {
        Some(_) => changed,
        None => label.to_string(),
    }
}

/// The button `name` in the main view: the app bar has a Save too.
pub fn button<'a>(h: &'a AppHarness, name: &'a str) -> Option<Node<'a>> {
    let main = app(h).ui.manage.rect.expect("Machines shows");
    h.query_all_by_role_and_label(Role::Button, name)
        .find(|n| main.contains_rect(n.rect()))
}

pub fn press(h: &mut AppHarness, name: &str) {
    button(h, name)
        .unwrap_or_else(|| panic!("no button {name}"))
        .click();
    for _ in 0..3 {
        h.run_plan();
    }
}

pub fn dimmed(h: &AppHarness, name: &str) -> bool {
    let b = button(h, name).unwrap_or_else(|| panic!("no button {name}"));
    b.accesskit_node().is_disabled()
}

/// "Save as a new preset..." of the bar's menu, which shows only with
/// changes, for a test that starts with a copy without any.
pub fn ask_save_as(h: &mut AppHarness) {
    let d = app(h).ui.profiles.plotter.as_ref().expect("a preset");
    let name = if d.system {
        format!("My {}", d.saved.name)
    } else {
        format!("{} (2)", d.saved.name)
    };
    app_mut(h).ui.profiles.save_as = Some(SaveAs {
        kind: Some(Kind::Plotter),
        name,
        error: None,
    });
    h.run_plan();
    h.run_plan();
}
