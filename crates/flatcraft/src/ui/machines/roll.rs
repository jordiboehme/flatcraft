//! Where the roll of a machine comes from: from behind the cutter or from its
//! front. A person can see that, and need not know that it is a turn of the
//! job by 180 degrees, so both mirrors of the preset ([`RollFrom`]). The row
//! on the Machine tab and the menu of the start of the roll in Prepare set
//! it, the one like the other ([`FlatCraftApp::turn_roll`]). Only the
//! person does: no registry command leads here.

use egui::Ui;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::start::RollFrom;

use crate::ui::groups::card;
use crate::ui::machines::uses::SAVE_FIRST;
use crate::ui::manage_machines::{Do, label};
use crate::ui::profiles_window::{self as presets, ProfilesState};
use crate::ui::settings::set_name;
use crate::ui::theme::Tokens;
use crate::ui::{FlatCraftApp, Toast, lock, metrics};

/// The row, and its card.
pub const ROLL: &str = "The roll comes";
pub const ROLL_CARD: &str = "Where the roll hangs when you stand in front of the cutter. FlatCraft turns the whole job to match.\nIt turns by 180 degrees, so the cut looks like the picture in Prepare. It never mirrors anything.";

/// Both choices, in the order they are listed.
pub const BOTH: [RollFrom; 2] = [RollFrom::Behind, RollFrom::Front];

/// The choice in the row.
pub fn choice(from: RollFrom) -> &'static str {
    match from {
        RollFrom::Behind => "From behind",
        RollFrom::Front => "From the front",
    }
}

/// The entry in the menu of the start of the roll.
pub fn entry(from: RollFrom) -> &'static str {
    match from {
        RollFrom::Behind => "The roll comes from behind",
        RollFrom::Front => "The roll comes from the front",
    }
}

/// The notice after a change.
pub fn comes_now(machine: &str, from: RollFrom) -> String {
    match from {
        RollFrom::Behind => format!("{machine}: the roll comes from behind now."),
        RollFrom::Front => format!("{machine}: the roll comes from the front now."),
    }
}

/// Where the roll of a machine comes from, and why that has to wait.
#[derive(Debug, Clone, PartialEq)]
pub struct Roll {
    pub machine: MachineId,
    pub now: RollFrom,
    pub why: Option<&'static str>,
}

/// Why nothing may change `preset` behind its page: it has changes that are
/// not saved.
pub(crate) fn page_waits(st: &ProfilesState, preset: &str) -> Option<&'static str> {
    let open = st.plotter.as_ref().is_some_and(|d| d.id == preset);
    (open && presets::unsaved(st)).then_some(SAVE_FIRST)
}

/// The row on the Machine tab.
pub(crate) fn row(ui: &mut Ui, t: &Tokens, r: &Roll, out: &mut Vec<Do>) {
    ui.horizontal_top(|ui| {
        label(ui, t, ROLL);
        let combo = |ui: &mut Ui| {
            egui::ComboBox::from_id_salt(("flatcraft-manage-roll", &r.machine.0))
                .selected_text(choice(r.now))
                .width(metrics::SETTINGS_COMBO_WIDTH)
                .show_ui(ui, |ui| {
                    for from in BOTH {
                        let on = from == r.now;
                        if ui.selectable_label(on, choice(from)).clicked() && !on {
                            out.push(Do::TurnRoll(r.machine.clone(), from));
                        }
                    }
                })
                .response
        };
        let resp = ui.add_enabled_ui(r.why.is_none(), combo).inner;
        set_name(ui, &resp, ROLL);
        card(&resp, ROLL, ROLL_CARD, r.why, false);
    });
}

impl FlatCraftApp {
    /// Sets where the roll of machine `id` comes from, in the preset it uses
    /// ([`Self::change_preset_of`]): one notice with Undo, nothing when it is
    /// so already. Refused with a notice while the preset of the machine must
    /// not change or its page has changes that are not saved. Returns whether
    /// it comes from there. Never call it while holding the session lock.
    pub fn turn_roll(&mut self, id: &MachineId, from: RollFrom) -> bool {
        let (name, why) = {
            let s = lock(&self.session);
            let Some(m) = s.machines.get(id) else {
                return false;
            };
            match s.profiles.plotter(&m.profile_id).map(|p| RollFrom::of(&p)) {
                Ok(Some(now)) if now == from => return true,
                Ok(Some(_)) => {}
                _ => return false,
            }
            let held = s.preset_held(id);
            let page = page_waits(&self.ui.profiles, &m.profile_id);
            (m.name.clone(), held.or(page))
        };
        if let Some(why) = why {
            self.toast(Toast::warning(why));
            return false;
        }
        self.change_preset_of(id, comes_now(&name, from), |p| from.set(p))
    }

    /// [`Roll`] of the machine the open design goes to, for the menu in
    /// Prepare; `None` where the machine has no such row.
    pub(crate) fn roll_of(&self, snap: &crate::ui::prepare::Snapshot) -> Option<Roll> {
        let machine = snap.choice.machine.as_ref()?;
        let now = RollFrom::of(snap.plotter.as_ref()?)?;
        let held = snap.choice.held.iter().find(|(id, _)| *id == machine.id);
        let why = held.map(|(_, why)| *why);
        Some(Roll {
            machine: machine.id.clone(),
            now,
            why: why.or_else(|| page_waits(&self.ui.profiles, &machine.profile_id)),
        })
    }
}
