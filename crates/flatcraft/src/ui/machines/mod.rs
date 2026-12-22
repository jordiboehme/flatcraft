//! Machines: your machines on the left ([`list`]), the picked one in the
//! middle ([`view`]) and "Add machine" and "Remove" in the bar ([`bar`]).
//!
//! Everything is read once a frame, before anything draws
//! ([`FlatCraftApp::pump_manage`]). The parts only collect what the person
//! asked for; it is done after the frame
//! ([`FlatCraftApp::machines_workspace`]). What is shown, read and stored
//! is in [`super::manage_machines`].

pub mod bar;
pub mod list;
pub mod view;

use super::{FlatCraftApp, Workspace, lock, manage_machines as manage, settings_window};

impl FlatCraftApp {
    /// Goes to Machines with the pick as it is and closes Settings. Edits
    /// of a preset there that are not saved keep it open with its question.
    pub(crate) fn show_machines(&mut self) {
        self.ui.workspace = Workspace::Machines;
        settings_window::leave(self);
    }

    /// Before the app bar draws: reads what Machines shows, or, in another
    /// workspace, ends what was typed there. Never call it while holding
    /// the session lock.
    pub(crate) fn pump_manage(&mut self, ctx: &egui::Context) {
        if self.ui.workspace != Workspace::Machines {
            if self.ui.manage.name_of.is_some() {
                self.store_typed_name();
            }
            if self.ui.manage.shown.is_some() {
                self.ui.manage.leave();
            }
            return;
        }
        self.first_pick();
        let shown = manage::read(self);
        manage::settle(ctx, &mut self.ui.manage, &shown.rows);
        self.ui.manage.shown = Some(shown);
    }

    /// Without a pick (the first visit, or the picked machine left): the
    /// machine the open design is for. The first of the list otherwise
    /// ([`manage::settle`]).
    fn first_pick(&mut self) {
        let s = lock(&self.session);
        let st = &mut self.ui.manage;
        let there = |id| s.machines.get(id).is_some();
        if !st.selected.as_ref().is_some_and(there) {
            let plotter = &s.doc().document.job.plotter_id;
            let mine = s.machines.for_plotter(&s.profiles, plotter);
            st.selected = mine.map(|m| m.id.clone());
        }
    }

    /// After the frame: does what was asked, and draws the Remove question,
    /// also when the workspace changed under it. Never call it while
    /// holding the session lock.
    pub(crate) fn machines_workspace(&mut self, ctx: &egui::Context) {
        let asked = std::mem::take(&mut self.ui.manage.asked);
        self.do_manage(ctx, asked);
        self.remove_question(ctx);
    }
}
