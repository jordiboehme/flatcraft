//! Rows a click picks, as in a file list: a click picks one row, Shift
//! picks a range from the anchor, Cmd or Ctrl adds a row or takes it out.
//! The Debug window picks its rows by number, the Journal by entry id.
//!
//! Not to be mixed up with `materials::Picks`, the material picker's
//! Recent lists.

use std::collections::BTreeSet;

use egui::Ui;

/// The picked rows, borrowed from the window that holds them.
pub struct Picks<'a, K: Ord + Clone> {
    pub selected: &'a mut BTreeSet<K>,
    pub anchor: &'a mut Option<K>,
}

impl<K: Ord + Clone> Picks<'_, K> {
    /// A click on row `key`: picks it alone; with Cmd or Ctrl adds it or
    /// takes it out; with Shift picks the rows from the anchor to it, in
    /// the order the window shows them (`order`).
    pub fn click(&mut self, key: K, m: egui::Modifiers, order: &dyn Fn() -> Vec<K>) {
        if m.shift
            && let Some(anchor) = self.anchor.clone()
        {
            let order = order();
            let at = |s: &K| order.iter().position(|o| o == s);
            if let (Some(a), Some(b)) = (at(&anchor), at(&key)) {
                self.selected.clear();
                self.selected
                    .extend(order[a.min(b)..=a.max(b)].iter().cloned());
                return;
            }
        }
        if m.command || m.ctrl || m.mac_cmd {
            if !self.selected.remove(&key) {
                self.selected.insert(key.clone());
            }
        } else {
            self.selected.clear();
            self.selected.insert(key.clone());
        }
        *self.anchor = Some(key);
    }
}

/// One row across the whole width that a click picks: the selection
/// colour behind it when picked, else `band` when given.
pub fn pickable_row<K: Ord + Clone>(
    ui: &mut Ui,
    height: f32,
    key: K,
    picks: &mut Picks<'_, K>,
    order: &dyn Fn() -> Vec<K>,
    band: Option<egui::Color32>,
    contents: impl FnOnce(&mut Ui),
) {
    pickable_row_with(ui, height, key, "", picks, order, band, |ui, _| {
        contents(ui)
    });
}

/// [`pickable_row`] whose `contents` learn whether the row is picked
/// (after this frame's click), to draw on the selection fill. `name` is
/// what a screen reader says of the row. Returns whether it was clicked.
#[expect(clippy::too_many_arguments, reason = "the parts of a row")]
pub fn pickable_row_with<K: Ord + Clone>(
    ui: &mut Ui,
    height: f32,
    key: K,
    name: &str,
    picks: &mut Picks<'_, K>,
    order: &dyn Fn() -> Vec<K>,
    band: Option<egui::Color32>,
    contents: impl FnOnce(&mut Ui, bool),
) -> bool {
    let (rect, r) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), height),
        // Pointer only: a row draws no focus mark, so Tab skips it.
        egui::Sense::CLICK,
    );
    if r.clicked() {
        picks.click(key.clone(), ui.input(|i| i.modifiers), order);
    }
    let on = picks.selected.contains(&key);
    r.widget_info(|| egui::WidgetInfo::selected(egui::accesskit::Role::Row, true, on, name));
    let fill = if on {
        Some(ui.visuals().selection.bg_fill)
    } else {
        band
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, 0.0, fill);
    }
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| contents(ui, on),
    );
    r.clicked()
}
