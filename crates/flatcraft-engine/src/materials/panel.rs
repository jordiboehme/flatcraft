//! What to set on the panel of a cutter that takes no force from FlatCraft:
//! a reminder where the person looks before a cut, never a value of the job.

use flatcraft_core::document::{Step, Tool};
use flatcraft_device::profile::{PlotterProfile, Protocol, imitated_or_self};

use crate::machines::built_in_root;
use crate::session::Session;

/// The line for a material nobody has a panel value for.
pub const NO_PANEL_VALUE: &str = "No value known yet. Start with the test cut.";

/// The title of the card of a line with values, and the card. Its first
/// line break ends the part that shows at once, as in every hover card.
pub const PANEL_TITLE: &str = "Set on the panel";
pub const PANEL_CARD: &str = "This cutter takes its force from its own panel, so FlatCraft cannot set it. This line says what to set there before the cut.\nForce in grams is how hard the blade presses, the tip how far it sticks out. A speed stands here when the job sends none. Grams differ from plotter to plotter: start with a test cut.";

/// The title of the card of [`NO_PANEL_VALUE`], and the card.
pub const NO_PANEL_VALUE_TITLE: &str = "No value known yet";
pub const NO_PANEL_VALUE_CARD: &str = "This cutter takes its force from its own panel, and I found no value for this material that I trust.\nSet a low force there, cut the test cut, and raise the force until the shape comes out clean. Grams differ from plotter to plotter, so a value from another cutter is only a first try.";

/// The title and the text of the card of `line`, a line of
/// [`Session::panel_line`].
pub fn panel_card(line: &str) -> (&'static str, &'static str) {
    if line == NO_PANEL_VALUE {
        (NO_PANEL_VALUE_TITLE, NO_PANEL_VALUE_CARD)
    } else {
        (PANEL_TITLE, PANEL_CARD)
    }
}

impl Session {
    /// What to set on the panel of `plotter`, the preset the job is written
    /// with, for the material `id`: "Set on the panel: about 70 g and 200
    /// mm/s. Let the blade stick out 0.15 mm.", without the speed when the
    /// job sends one, else [`NO_PANEL_VALUE`]. A preset of the person's own
    /// has the line of the built-in one it comes from. `None` for every
    /// plotter whose panel FlatCraft knows nothing about.
    pub fn panel_line(&self, id: &str, plotter: &PlotterProfile) -> Option<String> {
        let Protocol::Hpgl { speed, .. } = &plotter.protocol else {
            return None;
        };
        let presets = self.profiles.plotters();
        let root = built_in_root(&presets, imitated_or_self(&plotter.id))?;
        let data = &self.materials.data;
        if !data.has_panel(root) {
            return None;
        }
        let material = data.material_ref(id);
        let known = material.and_then(|m| data.panel_of(&m.type_id, root));
        let Some(p) = known else {
            return Some(NO_PANEL_VALUE.into());
        };
        let mut set = format!("about {} g", p.force_g);
        if speed.is_none() {
            set += &format!(" and {} mm/s", p.speed_mm_s);
        }
        Some(format!(
            "Set on the panel: {set}. Let the blade stick out {} mm.",
            p.blade_out_mm
        ))
    }

    /// [`Session::panel_line`] for the material `step` cuts; `None` for a
    /// pen.
    pub fn panel_line_of(&self, step: &Step, plotter: &PlotterProfile) -> Option<String> {
        let data = &self.materials.data;
        let id = || super::find_material(data, step, &self.prefs.default_material).id;
        (step.tool == Tool::Blade)
            .then(|| self.panel_line(&id(), plotter))
            .flatten()
    }
}
