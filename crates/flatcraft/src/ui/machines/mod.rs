//! Machines: your machines on the left ([`list`]), the picked one, the
//! plotter presets and the mats as tabs in the middle ([`view`]) and "Add
//! machine" and "Remove" in the bar ([`bar`]).
//!
//! Everything is read once a frame, before anything draws
//! ([`FlatCraftApp::pump_manage`]). The parts only collect what the person
//! asked for; it is done after the frame
//! ([`FlatCraftApp::machines_workspace`]). What is shown, read and stored
//! is in [`super::manage_machines`], for the presets and the mats in
//! [`super::profiles_window`].

pub mod bar;
pub mod blade_picker;
pub mod designs;
pub mod list;
pub mod roll;
pub mod save_bar;
pub(crate) mod tools;
pub mod uses;
pub(crate) mod values;
pub mod view;

use flatcraft_engine::machines::MachineId;

use super::profiles_window::{self as presets, Leave};
use super::{
    FlatCraftApp, Workspace, lock, manage_machines as manage, modal_open, settings_window,
};

/// The tabs over the main view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tab {
    #[default]
    Machine,
    Presets,
    Mats,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Machine, Tab::Presets, Tab::Mats];

    pub fn name(self) -> &'static str {
        match self {
            Tab::Machine => "Machine",
            Tab::Presets => "Presets",
            Tab::Mats => "Mats",
        }
    }

    /// The text of its hover card.
    pub fn card(self) -> &'static str {
        match self {
            Tab::Machine => {
                "This machine: its name, its plotter and blade, or where it saves its files."
            }
            Tab::Presets => {
                "A plotter preset holds the values FlatCraft uses for a plotter. Each machine uses one.\nThey say how FlatCraft talks to it, how it steers the blade and how fast it may go."
            }
            Tab::Mats => "The mats of the plotter preset, and where their printed grid starts.",
        }
    }
}

impl FlatCraftApp {
    /// Goes to Machines with the pick as it is and closes Settings.
    pub(crate) fn show_machines(&mut self) {
        self.ui.workspace = Workspace::Machines;
        settings_window::leave(self);
    }

    /// Before the app bar draws: reads what Machines shows, or, in another
    /// workspace, ends what was typed there. Never call it while holding
    /// the session lock.
    pub(crate) fn pump_manage(&mut self, ctx: &egui::Context) {
        self.keep_designs();
        if self.ui.workspace != Workspace::Machines || self.ui.manage.tab == Tab::Machine {
            presets::away(ctx, &mut self.ui.profiles);
        }
        if self.ui.workspace != Workspace::Machines {
            if self.ui.manage.name_of.is_some() {
                self.store_typed_name();
            }
            self.store_typed_tool();
            if self.ui.manage.shown.is_some() {
                self.ui.manage.leave();
            }
            return;
        }
        if self.ui.manage.shown.is_none() {
            self.ui.manage.scroll_to_pick = true;
        }
        self.first_pick();
        let shown = manage::read(self);
        manage::settle(ctx, &mut self.ui.manage, &shown.rows);
        self.ui.manage.shown = Some(shown);
        self.follow_pick();
    }

    /// Picks `id` in Machines; its preset shows in Presets and Mats, also
    /// when it is the pick already and they show another one.
    pub(crate) fn pick_machine_row(&mut self, id: MachineId) {
        self.store_typed_name();
        self.ui.manage.selected = Some(id);
        self.ui.manage.followed = None;
        self.follow_pick();
    }

    /// Goes to Machines, Presets, on the preset `id`.
    pub(crate) fn show_preset(&mut self, id: String) {
        self.store_typed_name();
        let machine = {
            let s = lock(&self.session);
            let m = s.machines.for_plotter(&s.profiles, &id);
            m.map(|m| m.id.clone())
        };
        let m = &mut self.ui.manage;
        if machine.is_some() {
            m.selected = machine;
        }
        m.scroll_to_pick = true;
        m.keep_preset = true;
        m.tab = Tab::Presets;
        presets::show_plotter(&mut self.ui.profiles, id);
        self.ui.workspace = Workspace::Machines;
    }

    /// Shows the preset of the picked machine in the other tabs when the
    /// pick or its preset changed. A machine whose preset is gone changes
    /// nothing there.
    fn follow_pick(&mut self) {
        let m = &mut self.ui.manage;
        let (now, there) = {
            let s = lock(&self.session);
            let machine = m.selected.as_ref().and_then(|id| s.machines.get(id));
            let now = machine.map(|x| (x.id.clone(), x.profile_id.clone()));
            let there = |id: &str| s.profiles.plotters().iter().any(|p| p.id == id);
            // The presets are listed only for a new pick.
            let there = now != m.followed && now.as_ref().is_some_and(|(_, id)| there(id));
            (now, there)
        };
        let keep = std::mem::take(&mut m.keep_preset);
        if now == m.followed {
            return;
        }
        m.followed.clone_from(&now);
        if let Some((_, preset)) = now
            && there
            && !keep
        {
            presets::show_plotter(&mut self.ui.profiles, preset);
        }
    }

    /// Asks about changes of a preset that are not saved once the person is
    /// in another workspace: over it, and only while no other dialog is
    /// open. Asked anew every frame, so the question never stands behind
    /// one that opened later, nor in Machines itself. Call it after
    /// everything that may switch the workspace, before the frame asks
    /// whether a dialog is open.
    pub(crate) fn guard_preset(&mut self) {
        if self.ui.profiles.leave == Some(Leave::Away) {
            self.ui.profiles.leave = None;
        }
        let away = self.ui.workspace != Workspace::Machines;
        if away && presets::unsaved(&self.ui.profiles) && !modal_open(self) {
            self.ui.profiles.leave = Some(Leave::Away);
        }
    }

    /// Without a pick (the first visit, or the picked machine left): the
    /// machine the open design is for. The first of the list otherwise
    /// ([`manage::settle`]).
    fn first_pick(&mut self) {
        let s = lock(&self.session);
        let st = &mut self.ui.manage;
        let there = |id| s.machines.get(id).is_some();
        if !st.selected.as_ref().is_some_and(there) {
            st.selected = s.goes_to(s.doc().id()).machine;
        }
    }

    /// Remembers which machine the changes of the open preset are for: the
    /// one that is picked when they come. Call it before a pick changes.
    fn keep_changes(&mut self) {
        let p = &mut self.ui.profiles;
        if !p.plotter.as_ref().is_some_and(presets::Draft::changed) {
            p.made_for = None;
        } else if p.made_for.is_none() {
            p.made_for.clone_from(&self.ui.manage.selected);
        }
    }

    /// "Keep editing": the machine the changes are for is picked again, and
    /// the page stays on them.
    fn back_to_changes(&mut self) {
        if !presets::unsaved(&self.ui.profiles) {
            return;
        }
        if let Some(id) = self.ui.profiles.made_for.clone() {
            self.ui.manage.selected = Some(id);
            self.ui.manage.scroll_to_pick = true;
            self.ui.manage.keep_preset = true;
        }
    }

    /// After the frame: does what was asked, and draws the Remove question
    /// and the one about preset changes, also in another workspace. Never
    /// call it while holding the session lock.
    pub(crate) fn machines_workspace(&mut self, ctx: &egui::Context) {
        self.keep_changes();
        let asked = std::mem::take(&mut self.ui.manage.asked);
        self.do_manage(ctx, asked);
        self.remove_question(ctx);
        self.add_tool_dialog(ctx);
        let t = self.tokens;
        if presets::leave_dialog(ctx, &mut self.ui.profiles, &t) {
            // Keep editing: back to the tab with the changes.
            if self.ui.manage.tab != Tab::Mats {
                self.ui.manage.tab = Tab::Presets;
            }
            self.ui.workspace = Workspace::Machines;
            self.back_to_changes();
            ctx.request_repaint();
        }
    }
}
