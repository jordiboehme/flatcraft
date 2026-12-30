//! The bar over the page of a plotter preset while something in it is
//! changed: how many values, the one button that saves them where they
//! belong, a small menu with the other ways, and Revert. It only says what
//! was clicked; [`super::super::profiles_window`] and
//! [`super::uses`] do it.

use egui::{Button, Popup, RichText, Stroke, Ui, vec2};
use flatcraft_engine::machines::MachineId;

use super::uses::{NAME_W, UseFor};
use crate::ui::groups::{self, ChevronFrame, card};
use crate::ui::settings::set_name;
use crate::ui::theme::{self, Tokens};
use crate::ui::{calc, cut, metrics, profiles_window as presets};

/// The button on an own preset.
pub const SAVE: &str = "Save";
const SAVE_CARD: &str = "Writes your changes into your preset's file.";
/// The button on a built-in preset that fits no picked machine.
pub const SAVE_NEW: &str = "Save as my own preset";
/// The part with the arrow, and its card.
pub const MORE: &str = "More ways to save";
const MORE_CARD: &str = "Keeps this preset as it is and saves your changes in a new one.";
pub const REVERT: &str = "Revert";
const REVERT_CARD: &str = "Puts all values back as they were stored.";

/// "You changed 3 values."
pub fn changed(n: usize) -> String {
    match n {
        0 | 1 => "You changed 1 value.".to_string(),
        n => format!("You changed {n} values."),
    }
}

/// The button on a built-in preset, and its card: `copy` is the name of the
/// new preset.
pub fn save_for(machine: &str) -> String {
    format!("Save for {machine}")
}

pub fn save_for_card(copy: &str, machine: &str) -> String {
    let copy = crate::ui::groups::kept(copy);
    let machine = crate::ui::groups::kept(machine);
    format!(
        "Makes your own preset {copy} with these values and uses it for {machine}.\nThe built-in one stays as it is, so you can always go back."
    )
}

fn save_new_card(copy: &str) -> String {
    let copy = crate::ui::groups::kept(copy);
    format!(
        "Makes your own preset {copy} with these values. The built-in one and your machines stay as they are."
    )
}

/// The way in the menu for an own preset other machines use, and its card.
pub fn save_only_for(machine: &str) -> String {
    format!("Save only for {machine}")
}

pub fn save_only_card(copy: &str, machine: &str, preset: &str) -> String {
    let copy = crate::ui::groups::kept(copy);
    let machine = crate::ui::groups::kept(machine);
    let preset = crate::ui::groups::kept(preset);
    format!(
        "Makes your own preset {copy} with these values and uses it for {machine} only. {preset} stays as it is."
    )
}

/// What the button does.
pub(crate) enum Way {
    /// A copy of the built-in preset for this machine.
    For(UseFor),
    /// Into the own preset.
    Stored,
    /// A copy alone.
    New,
}

pub(crate) struct Bar<'a> {
    /// The values that are changed.
    pub(crate) count: usize,
    pub(crate) way: Way,
    /// "Save only for ..." in the menu.
    pub(crate) only: Option<UseFor>,
    /// Who else a change counts for.
    pub(crate) note: Option<&'a str>,
    /// Why nothing can be saved: a value out of its limits.
    pub(crate) why: Option<&'a str>,
    /// The name of the preset, and the one a copy gets.
    pub(crate) name: &'a str,
    pub(crate) copy: &'a str,
    pub(crate) system: bool,
}

/// What was clicked.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Asked {
    Stored,
    For(MachineId),
    New,
    /// The dialog that asks for a name.
    Named,
    Revert,
}

impl Bar<'_> {
    /// Draws the bar in one row, with the note under it.
    pub(crate) fn show(&self, ui: &mut Ui, t: &Tokens) -> Option<Asked> {
        let mut asked = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new(changed(self.count)).color(t.text));
            asked = self.split(ui, t);
            let r = ui.button(REVERT);
            card(&r, REVERT, REVERT_CARD, None, false);
            if r.clicked() {
                asked = Some(Asked::Revert);
            }
        });
        if let Some(note) = self.note {
            ui.label(RichText::new(note).color(t.text_dim));
        }
        asked
    }

    /// The button and the arrow of its menu, joined.
    fn split(&self, ui: &mut Ui, t: &Tokens) -> Option<Asked> {
        let (label, shown, text, why, does) = match &self.way {
            Way::For(m) => {
                // The machine's name takes what Revert leaves, at most.
                let words = metrics::body();
                let words =
                    (ui.painter()).layout_no_wrap(save_for(""), words, egui::Color32::PLACEHOLDER);
                let room = ui.available_width()
                    - words.size().x
                    - metrics::SPLIT_CHEVRON
                    - 2.0 * metrics::BUTTON_MIN_W;
                let name = cut::fit_text(ui, &m.name, room.min(NAME_W));
                (
                    save_for(&m.name),
                    save_for(&name),
                    save_for_card(self.copy, &m.name),
                    self.why.or(m.why),
                    Asked::For(m.id.clone()),
                )
            }
            Way::Stored => (
                SAVE.into(),
                SAVE.into(),
                SAVE_CARD.into(),
                self.why,
                Asked::Stored,
            ),
            Way::New => (
                SAVE_NEW.into(),
                SAVE_NEW.into(),
                save_new_card(self.copy),
                self.why,
                Asked::New,
            ),
        };
        let gap = std::mem::take(&mut ui.spacing_mut().item_spacing.x);
        let corners = groups::main_part_corners(ui);
        let main = Button::new(RichText::new(shown).strong()).corner_radius(corners);
        let r = ui.add_enabled(why.is_none(), main);
        ui.spacing_mut().item_spacing.x = gap;
        set_name(ui, &r, &label);
        card(&r, &label, &text, why, false);
        // A number still being typed counts first.
        let mut asked = calc::click(ui, &r).then_some(does);
        let plain = ui.visuals().widgets.inactive;
        let frame = ChevronFrame {
            fill: plain.weak_bg_fill,
            stroke: plain.bg_stroke,
            ink: None,
            faded: false,
        };
        let more = groups::joined_chevron(ui, MORE, r.rect.height(), frame);
        let line = more.rect.shrink2(vec2(0.0, metrics::SPACE_4));
        let line_at = Stroke::new(metrics::HAIRLINE, t.border);
        ui.painter().vline(line.left(), line.y_range(), line_at);
        card(&more, MORE, MORE_CARD, None, false);
        Popup::menu(&more).style(theme::tight_menu).show(|ui| {
            if let Some(m) = &self.only {
                let label = save_only_for(&m.name);
                let shown = save_only_for(&cut::fit_text(ui, &m.name, NAME_W));
                let why = self.why.or(m.why);
                let r = ui.add_enabled(why.is_none(), Button::new(shown));
                set_name(ui, &r, &label);
                let text = save_only_card(self.copy, &m.name, self.name);
                card(&r, &label, &text, why, true);
                if r.clicked() {
                    asked = Some(Asked::For(m.id.clone()));
                }
            }
            let r = ui.add_enabled(self.why.is_none(), Button::new(presets::SAVE_AS));
            let text = match self.system {
                true => presets::SAVE_AS_CARD,
                false => presets::SAVE_AS_OWN_CARD,
            };
            card(&r, presets::SAVE_AS, text, self.why, true);
            if r.clicked() {
                asked = Some(Asked::Named);
            }
        });
        asked
    }
}
