//! Which machine uses a plotter preset, and the ways to give a machine
//! another one: the lines and the card on the preset's page, "Save for ..."
//! ([`FlatCraftApp::change_preset_of`]), and the one function every way goes
//! through ([`FlatCraftApp::use_preset`]) with its Undo.
//!
//! Only the person changes the preset of a machine: no registry command
//! leads here. A machine whose plotter has a job or a mark keeps its preset;
//! that is asked again inside the machines write
//! ([`flatcraft_engine::session::Session::set_machine_preset`]).

use egui::{RichText, Ui};
use flatcraft_device::PlotterProfile;
use flatcraft_engine::in_use::BladeIn;
use flatcraft_engine::machine_preset::{PRESET_BUSY, PRESET_NOT_OFFERED};
use flatcraft_engine::machines::{self, MachineId, MachineKind, Machines};
use flatcraft_engine::session::{Origin, Session};
use serde_json::json;

use crate::ui::groups::card;
use crate::ui::inspector::blocks::{self, HintButton, Tone};
use crate::ui::machines::designs::{self, DesignChange};
use crate::ui::machines::save_bar::Way;
use crate::ui::manage_machines::{self as manage, Do};
use crate::ui::profiles_window as presets;
use crate::ui::theme::Tokens;
use crate::ui::toasts::{CopyMade, ToastAction, UNDO_FILE_PRESET_CARD};
use crate::ui::{FlatCraftApp, Toast, cut, left_out, lock, metrics};

/// The title of the card on an own preset without a machine, and its card.
pub const UNUSED_TITLE: &str = "No machine uses this preset yet";
const UNUSED_CARD: &str = "A machine cuts with the values of one plotter preset. Pick the machine for this one here, or leave it for later.";
/// The line on a built-in preset without a machine.
pub const NO_MACHINE: &str = "No machine uses this preset.";
/// The button that adds a machine with the preset of the page.
pub const ADD_WITH: &str = "Add a machine with it";
const ADD_WITH_CARD: &str = "Adds a new machine to your list that uses this preset. The machines you have stay as they are.";
/// Why [`ADD_WITH`] is dimmed while no plotter of its model is plugged in.
pub const PLUG_IN: &str = "A new machine needs its own plotter. Plug it in and switch it on first.";
/// Why [`ADD_WITH`] is dimmed on a preset aimed at another plotter by hand.
pub const NO_MODEL: &str = "This preset does not fit any plotter FlatCraft knows: its USB ids or its protocol were changed. Make a new copy of a built-in preset for your plotter.";
/// Why a machine cannot get the preset while its page has changes.
pub const SAVE_FIRST: &str = "Save or revert your changes to this preset first.";
/// The button beside the Plotter preset of a machine, and its card.
pub const SHOW: &str = "Show its settings";
pub const SHOW_CARD: &str =
    "Opens the values of this plotter preset. Change one there and save it for this machine.";
/// What stands in place of the values of an export preset.
pub const EXPORT_NO_VALUES: &str =
    "This machine writes a file for another program, so there are no plotter values to change.";

/// The machines the card offers, at most.
const OFFERS: usize = 3;
/// The widest machine name in a button (a fixed size, see
/// docs/design/ui-rules.md). The button's card has the whole name.
pub(crate) const NAME_W: f32 = 200.0;

/// The text of the card on an own preset without a machine.
pub fn unused_text(preset: &str) -> String {
    format!("Your jobs do not use the values of {preset} until you pick a machine for it.")
}

/// The title of the card while only machines on a preset made from this one
/// follow it (an old copy), and its text.
pub const INDIRECT_TITLE: &str = "No machine uses this preset directly";

pub fn indirect_text(machines: &[&str]) -> String {
    let names = left_out::name_list(machines, machines.len());
    let use_it = match machines {
        [_] => "uses a preset that was made from it",
        _ => "use presets that were made from it",
    };
    format!("{names} {use_it}. You can pick a machine for this one too.")
}

/// The button that gives `machine` the preset of the page, and its card.
pub fn use_it(machine: &str) -> String {
    format!("Use it for {machine}")
}

pub fn use_card(machine: &str, preset: &str) -> String {
    let machine = crate::ui::groups::kept(machine);
    let preset = crate::ui::groups::kept(preset);
    format!("{machine} works with {preset} from now on. Jobs you sent already stay as they are.")
}

/// The card of [`use_it`] for a preset that writes a file: it changes the
/// open design only.
pub fn use_file_card(preset: &str) -> String {
    let preset = crate::ui::groups::kept(preset);
    format!(
        "This design writes its file with {preset} from now on. Your other designs keep theirs."
    )
}

/// The notice after that.
pub fn file_uses(preset: &str) -> String {
    format!("This design writes its file with {preset} now.")
}

/// The line on the page of a file preset the open design uses, and the one
/// for a design in another tab.
pub const DESIGN_USES: &str = "This design writes its file with this preset.";
pub const OTHER_DESIGN_USES: &str = "A design in another tab writes its file with this preset.";

/// The notice of an Undo to a preset that was deleted meanwhile.
pub fn preset_gone(preset: &str, machine: &str, now: &str) -> String {
    format!("{preset} is not there any more, so {machine} stays with {now}.")
}

/// Why [`ADD_WITH`] is dimmed while only the plotter of `machine` is
/// plugged in.
pub fn plugged_in_is(machine: &str) -> String {
    format!("The plotter that is plugged in is your machine {machine}. Use the preset for it.")
}

/// The line that names the machines that use a preset. Only an own one
/// (`own`) can change.
pub fn used_by(machines: &[&str], own: bool) -> String {
    let names = left_out::name_list(machines, machines.len());
    if own && machines.len() > 1 {
        format!("Used by {names}. A change counts for all of them.")
    } else {
        format!("Used by {names}.")
    }
}

/// The notice of a machine with another preset.
pub fn now_uses(machine: &str, preset: &str) -> String {
    format!("{machine} uses {preset} now.")
}

/// Under the save bar of an own preset: who a change counts for.
pub fn counts_for(machines: &[&str]) -> String {
    let names = left_out::name_list(machines, machines.len());
    let all = match machines.len() {
        2 => "both",
        _ => "all of them",
    };
    format!("{names} use it. The change counts for {all}.")
}

/// The card of the Undo of changed values, and its notice when the preset
/// `preset` changed again meanwhile.
pub fn values_back_card(preset: &str) -> String {
    let preset = crate::ui::groups::kept(preset);
    format!("Puts the values of {preset} back as they were.")
}

pub fn changed_again(preset: &str) -> String {
    format!("{preset} changed again meanwhile, so it stays as it is.")
}

/// The card of the notice's Undo.
pub fn back_card(preset: &str) -> String {
    let preset = crate::ui::groups::kept(preset);
    format!("Goes back to {preset} for this machine.")
}

// ---------------------------------------------------------------- the page

/// A machine the preset is offered to, and why it has to wait.
#[derive(Debug, Clone)]
pub(crate) struct UseFor {
    pub(crate) id: MachineId,
    pub(crate) name: String,
    pub(crate) why: Option<&'static str>,
}

/// How a machine with the preset is added.
enum AddWith {
    /// A machine that writes files: at once.
    File,
    /// The plotter plugged in: its serial and its model.
    Usb(Option<String>, String),
    No(String),
}

/// What the page of a preset says about machines, read once a frame.
pub(crate) struct Uses {
    preset: String,
    name: String,
    system: bool,
    users: Vec<String>,
    /// A machine is on the preset itself, not on one made from it.
    direct: bool,
    /// It writes a file, and a design that is open is on it: what the page
    /// says then.
    design: Option<&'static str>,
    /// It writes a file.
    file: bool,
    /// Filled while no machine is on the preset and it is the person's own.
    offers: Vec<UseFor>,
    /// The machine the changes are for, else the picked one, when it uses
    /// the preset or may use it.
    picked: Option<UseFor>,
    /// `None` while a machine is on the preset.
    add: Option<AddWith>,
}

/// The machines of a preset, and what they were worked out from: every
/// preset is resolved for them, too much for every frame.
#[derive(Debug)]
pub(crate) struct Fitting {
    revision: u64,
    machines: Machines,
    preset: String,
    kind: Option<MachineKind>,
    /// The built-in preset of its USB model.
    model: Option<String>,
    /// The machines a change of the preset reaches: also those on an old
    /// copy that inherits from it.
    users: Vec<String>,
    /// A machine is on the preset itself.
    direct: bool,
    /// The machines that may use it and do not, while none is on it.
    could: Vec<MachineId>,
    /// The machines over USB that may use it and do not.
    may: Vec<MachineId>,
}

impl Fitting {
    fn of(s: &Session, preset: &str, system: bool) -> Self {
        let kind = s.profiles.plotter(preset).ok().map(|p| machines::kind(&p));
        let users = match system {
            // It never changes: only its own machines count.
            true => s.machines.users_of(preset),
            false => s.machines.followers_of(&s.profiles.plotters(), preset),
        };
        let users: Vec<String> = users.into_iter().map(|m| m.name.clone()).collect();
        let direct = !s.machines.users_of(preset).is_empty();
        let may = match kind {
            Some(MachineKind::Usb) => s.machines.could_use(&s.profiles, preset),
            _ => Vec::new(),
        };
        let could = match kind {
            _ if system || direct => Vec::new(),
            Some(MachineKind::Usb) => may.clone(),
            // Where the file of a design on this preset goes.
            Some(MachineKind::File) => s.machines.file_output(&s.profiles).into_iter().collect(),
            _ => Vec::new(),
        };
        Self {
            revision: s.profiles.revision(),
            machines: s.machines.clone(),
            preset: preset.to_string(),
            kind,
            model: machines::family_root(&s.profiles, preset),
            could: could.into_iter().map(|m| m.id.clone()).collect(),
            may: may.into_iter().map(|m| m.id.clone()).collect(),
            users,
            direct,
        }
    }
}

/// Reads [`Uses`] for the preset that shows. Never call it while holding
/// the session lock.
pub(crate) fn read(app: &mut FlatCraftApp) -> Option<Uses> {
    let d = app.ui.profiles.plotter.as_ref()?;
    let s = lock(&app.session);
    let fits = match app.ui.manage.fits.take() {
        Some(f)
            if f.preset == d.id
                && f.revision == s.profiles.revision()
                && f.machines == s.machines =>
        {
            f
        }
        _ => Fitting::of(&s, &d.id, d.system),
    };
    let on = |d: &str, p: &str| flatcraft_device::imitated_or_self(p) == d;
    let design = if on(&d.id, &s.doc().document.job.plotter_id) {
        Some(DESIGN_USES)
    } else {
        let mut all = s.docs.iter();
        all.any(|x| on(&d.id, &x.document.job.plotter_id))
            .then_some(OTHER_DESIGN_USES)
    };
    drop(s);
    let st = &app.ui.manage;
    let out = st.shown.as_ref().map(|shown| {
        let picked = manage::picked(st, &shown.rows);
        let entry = |r: &manage::Row, why| UseFor {
            id: r.id.clone(),
            name: r.name.clone(),
            why,
        };
        // Changes are for the machine they were made for.
        let target = match &app.ui.profiles.made_for {
            Some(id) => shown.rows.iter().find(|r| &r.id == id),
            None => picked,
        };
        // An export machine keeps the preset it was added with.
        let may = target
            .filter(|r| r.kind() != Some(MachineKind::Export))
            .filter(|r| r.preset_ids().contains(&d.id) || fits.may.contains(&r.id))
            .map(|r| entry(r, r.preset_why()));
        let mut offers: Vec<UseFor> = shown
            .rows
            .iter()
            .filter(|r| fits.could.contains(&r.id))
            .map(|r| entry(r, r.preset_why()))
            .collect();
        // The picked one first, the others in the order of the list.
        offers.sort_by_key(|o| picked.is_none_or(|p| p.id != o.id));
        offers.truncate(OFFERS);
        let add = (!fits.direct).then(|| match (fits.kind, &fits.model) {
            (Some(MachineKind::Usb), Some(model)) => {
                match manage::free_plotter(&shown.usb, model) {
                    Ok(serial) => AddWith::Usb(serial, model.clone()),
                    Err(Some(name)) => AddWith::No(plugged_in_is(&name)),
                    Err(None) => AddWith::No(PLUG_IN.to_string()),
                }
            }
            (Some(MachineKind::Usb), None) => AddWith::No(NO_MODEL.to_string()),
            (Some(_), _) => AddWith::File,
            (None, _) => AddWith::No(presets::FIX_PROBLEMS_FIRST.to_string()),
        });
        let file = fits.kind == Some(MachineKind::File);
        Uses {
            preset: d.id.clone(),
            name: d.saved.name.clone(),
            system: d.system,
            users: fits.users.clone(),
            // A design on a built-in one follows the Format of its machine.
            design: design.filter(|_| file && !d.system && !fits.direct),
            direct: fits.direct,
            file,
            offers,
            picked: may,
            add,
        }
    });
    app.ui.manage.fits = Some(fits);
    out
}

impl Uses {
    fn add_why(&self) -> Option<&str> {
        match &self.add {
            Some(AddWith::No(why)) => Some(why),
            _ => None,
        }
    }

    /// What a click on [`ADD_WITH`] asks for.
    fn add_it(&self) -> Option<Do> {
        let id = self.preset.clone();
        match self.add.as_ref()? {
            AddWith::File => Some(Do::Add(id)),
            AddWith::Usb(serial, model) => Some(Do::AddUsb(id, serial.clone(), model.clone())),
            AddWith::No(_) => None,
        }
    }

    /// The machine "Save for ..." is about ([`Uses::picked`]), unless the
    /// changed values `edit` are for another plotter than those of `root`.
    fn target(&self, edit: &PlotterProfile, root: Option<&PlotterProfile>) -> Option<UseFor> {
        let same = match root {
            Some(root) if self.file => machines::kind(edit) == machines::kind(root),
            Some(root) => machines::same_plotter_talk(edit, root),
            // Only a file machine takes a preset without a built-in root.
            None => self.file && machines::kind(edit) == MachineKind::File,
        };
        self.picked.clone().filter(|_| same)
    }

    /// Where the changes of a built-in preset go.
    pub(crate) fn way(&self, edit: &PlotterProfile, root: Option<&PlotterProfile>) -> Way {
        match self.target(edit, root) {
            _ if !self.system => Way::Stored,
            Some(m) => Way::For(m),
            None => Way::New,
        }
    }

    /// The machine that can get the changes of an own preset alone, while
    /// others use it too.
    pub(crate) fn only(
        &self,
        edit: &PlotterProfile,
        root: Option<&PlotterProfile>,
    ) -> Option<UseFor> {
        self.target(edit, root)
            .filter(|m| !self.system && self.users.iter().any(|u| *u != m.name))
    }

    /// Who else a change of an own preset counts for: the line under the
    /// save bar.
    pub(crate) fn note(&self) -> Option<String> {
        let users: Vec<&str> = self.users.iter().map(String::as_str).collect();
        let mine = self.picked.as_ref().map(|m| m.name.as_str());
        match users.as_slice() {
            _ if self.system => None,
            [] => None,
            [one] => (mine != Some(*one)).then(|| used_by(&[one], true)),
            all => Some(counts_for(all)),
        }
    }

    /// Under the preset's name: who uses it.
    pub(crate) fn line(&self, ui: &mut Ui, t: &Tokens, asked: &mut Vec<Do>) {
        if self.users.is_empty() && !self.system && self.design.is_none() {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let users: Vec<&str> = self.users.iter().map(String::as_str).collect();
            let text = match users.as_slice() {
                [] => self.design.unwrap_or(NO_MACHINE).to_string(),
                _ => used_by(&users, !self.system),
            };
            ui.label(RichText::new(text).color(t.text_dim));
            // Without the card, which has the button too.
            if self.add.is_some() && (self.system || self.design.is_some()) {
                let why = self.add_why();
                let r = ui.add_enabled(why.is_none(), egui::Button::new(ADD_WITH));
                card(&r, ADD_WITH, ADD_WITH_CARD, why, false);
                if r.clicked() {
                    asked.extend(self.add_it());
                }
            }
        });
    }

    /// The card on an own preset no machine is on. It stays until one is.
    /// `changed`: the page has changes that are not saved.
    pub(crate) fn offer(&self, ui: &mut Ui, t: &Tokens, changed: bool, asked: &mut Vec<Do>) {
        if self.system || self.design.is_some() || self.direct {
            return;
        }
        let texts: Vec<(String, String)> = self
            .offers
            .iter()
            .map(|m| {
                let name = cut::fit_text(ui, &m.name, NAME_W);
                let card = match self.file {
                    true => use_file_card(&self.name),
                    false => use_card(&m.name, &self.name),
                };
                (use_it(&name), card)
            })
            .collect();
        let mut buttons: Vec<HintButton<'_>> = texts
            .iter()
            .zip(&self.offers)
            .map(|((label, card), m)| HintButton {
                label,
                card,
                why: m.why.or(changed.then_some(SAVE_FIRST)),
            })
            .collect();
        buttons.push(HintButton {
            label: ADD_WITH,
            card: ADD_WITH_CARD,
            why: self.add_why().or(changed.then_some(SAVE_FIRST)),
        });
        let followers: Vec<&str> = self.users.iter().map(String::as_str).collect();
        let (title, text) = match followers.is_empty() {
            true => (UNUSED_TITLE, unused_text(&self.name)),
            false => (INDIRECT_TITLE, indirect_text(&followers)),
        };
        ui.add_space(metrics::SPACE_4);
        let clicked = blocks::tone_card(
            ui,
            t,
            None,
            Some((title, UNUSED_CARD)),
            &text,
            &[],
            None,
            Tone::Info,
            &buttons,
        );
        match clicked.map(|i| self.offers.get(i)) {
            Some(Some(m)) => asked.push(Do::UsePreset(m.id.clone(), self.preset.clone())),
            Some(None) => asked.extend(self.add_it()),
            None => {}
        }
    }
}

// ---------------------------------------------------------------- app

/// The name of the preset `id`, as the lists show it.
fn preset_name(s: &Session, id: &str) -> String {
    s.profiles
        .plotter_unchecked(id)
        .map_or_else(|_| id.to_string(), |p| p.name)
}

/// True when the values of machine `m` belong to it alone and to the
/// person: they can change in place. Else, also when a machine is on an old
/// copy that inherits from them, they are copied first.
pub(crate) fn own_values(s: &Session, m: &machines::Machine) -> bool {
    let infos = s.profiles.plotters();
    let system = infos.iter().any(|p| p.id == m.profile_id && p.system);
    !system && s.machines.followers_of(&infos, &m.profile_id).len() == 1
}

/// True while a job of a machine that follows `preset` runs or waits. A
/// machine that writes files does not count, as for the change itself.
fn job_on(s: &Session, preset: &PlotterProfile) -> bool {
    let infos = s.profiles.plotters();
    let on = s.machines.followers_of(&infos, &preset.id);
    machines::kind(preset) != MachineKind::File
        && on.iter().any(|m| s.preset_held(&m.id) == Some(PRESET_BUSY))
}

/// Leaves the speed, force and passes of the design as they are now: another
/// blade is in the machine, and they were chosen for the one before.
fn keep_values(d: &mut DesignChange) {
    for step in &mut d.before.job.steps {
        if let Some(left) = d.after.job.steps.iter().find(|s| s.id == step.id) {
            (step.speed, step.force, step.passes) = (left.speed, left.force, left.passes);
        }
    }
}

impl FlatCraftApp {
    /// Gives machine `id` the plotter preset `preset` (the person's pick
    /// only, never an agent's): the machine first, then the design `doc`,
    /// if it goes to this machine and is on its old preset. The other
    /// designs follow through their machine when they are planned; jobs
    /// that were sent keep what they were sent with. For a machine that
    /// writes files only the design changes ([`Self::use_file_preset`]). A
    /// refusal is a notice and changes nothing. Else a notice with Undo.
    /// Returns whether it was done. Never call it while holding the session
    /// lock.
    pub fn use_preset(&mut self, id: &MachineId, preset: &str, doc: Option<u64>) -> bool {
        self.give_preset(id, preset, doc, None, false)
    }

    /// A preset of machine `id` in the machine list of design `doc`: the
    /// machine uses it from now on, and the design goes there.
    pub(crate) fn pick_preset_for(&mut self, doc: u64, id: &MachineId, preset: &str) {
        self.give_preset(id, preset, Some(doc), None, true);
    }

    /// The design `doc` writes its file with the own preset `preset`. The
    /// machine keeps its Format, which the other designs follow.
    fn use_file_preset(&mut self, doc: u64, preset: &str, name: &str) -> bool {
        let of = |app: &Self| {
            let s = lock(&app.session);
            let i = s.doc_index(doc).ok()?;
            Some((
                s.docs[i].document.job.plotter_id == preset,
                s.docs[i].revision(),
            ))
        };
        match of(self) {
            None => return false,
            Some((true, _)) => return true,
            Some(_) => {}
        }
        self.run_on(doc, "job.set_plotter", json!({ "id": preset }));
        let Some((true, revision)) = of(self) else {
            return false;
        };
        let undo = ToastAction::Undo {
            doc_id: doc,
            revision,
            card: UNDO_FILE_PRESET_CARD,
        };
        self.toast(Toast::info(file_uses(name)).with_action(undo));
        true
    }

    /// [`FlatCraftApp::use_preset`], for the preset itself or for a `copy`
    /// made for this machine, with what the notice says of it. `pick`: the
    /// design goes to the machine too.
    fn give_preset(
        &mut self,
        id: &MachineId,
        preset: &str,
        doc: Option<u64>,
        copy: Option<(CopyMade, String)>,
        pick: bool,
    ) -> bool {
        let (machine, old, file, names) = {
            let s = lock(&self.session);
            let Some(m) = s.machines.get(id) else {
                return false;
            };
            let kind = |p: &str| s.profiles.plotter(p).ok().map(|p| machines::kind(&p));
            let file = kind(&m.profile_id) == Some(MachineKind::File);
            if file && kind(preset) != Some(MachineKind::File) {
                drop(s);
                self.toast(Toast::warning(PRESET_NOT_OFFERED));
                return false;
            }
            let names = (preset_name(&s, preset), preset_name(&s, &m.profile_id));
            (m.name.clone(), m.profile_id.clone(), file, names)
        };
        if file && copy.is_none() && !pick {
            return doc.is_some_and(|d| self.use_file_preset(d, preset, &names.0));
        }
        let before = doc.and_then(|d| self.design_job(d));
        if old != preset {
            if file {
                // The copy becomes the Format of the machine, which takes the
                // open designs along.
                self.pick_format(id, preset);
            } else if !self.put_preset(id, preset) {
                return false;
            }
        }
        if let (Some(doc), Some(before)) = (doc, &before) {
            if pick {
                self.pick_machine(doc, Some(id.clone()), preset);
            } else if !file && before.machine.as_ref() == Some(id) {
                self.move_design(doc, &old, preset);
            }
            self.keep_designs();
        }
        if old == preset {
            return true;
        }
        let after = doc.and_then(|d| self.design_job(d));
        let design = match (doc, before, after) {
            (Some(doc), Some(before), Some(after)) if !file && before != after => {
                Some(Box::new(DesignChange { doc, before, after }))
            }
            _ => None,
        };
        let went = design.as_ref().and_then(|d| d.before.machine.clone());
        let blade = went.and_then(|m| self.blade_in(&m));
        let (new_name, old_name) = names;
        let (copy, text) = match copy {
            Some((copy, said)) => (Some(copy), said),
            None => (None, now_uses(&machine, &new_name)),
        };
        let back = ToastAction::PresetBack {
            machine: id.clone(),
            preset: old,
            design,
            copy,
            blade,
            card: back_card(&old_name),
            name: old_name,
        };
        self.toast(Toast::info(text).with_action(back));
        true
    }

    /// Stores the preset of machine `id` and says why when it cannot
    /// change. Every open design stays on its machine
    /// ([`FlatCraftApp::keep_designs`]). Returns whether the machine has the
    /// preset.
    pub(crate) fn put_preset(&mut self, id: &MachineId, preset: &str) -> bool {
        self.keep_designs();
        let (done, has) = {
            let mut s = lock(&self.session);
            let done = s.set_machine_preset(id, preset);
            let has = s.machines.get(id).is_some_and(|m| m.profile_id == preset);
            (done, has)
        };
        if let Err(why) = done {
            // A refusal, else a change that holds here but is not stored.
            self.toast(match has {
                false => Toast::warning(why),
                true => Toast::error(why),
            });
        }
        if has {
            self.drop_preset_undo(id);
            self.keep_designs();
        }
        has
    }

    /// Takes away the notices that would put back an older preset of
    /// machine `id`.
    pub(crate) fn drop_preset_undo(&mut self, id: &MachineId) {
        self.ui.toasts.retain(
            |t| !matches!(&t.action, Some(ToastAction::PresetBack { machine, .. }) if machine == id),
        );
    }

    /// Design `doc` takes the preset `new` when it is on `old`, one undo
    /// step. It may have been closed meanwhile.
    fn move_design(&mut self, doc: u64, old: &str, new: &str) {
        let (there, active) = {
            let s = lock(&self.session);
            let i = s.doc_index(doc).ok();
            let there = i.is_some_and(|i| s.docs[i].document.job.plotter_id == old);
            (there, s.doc().id() == doc)
        };
        if !there {
            return;
        }
        let params = json!({ "id": new });
        if active {
            self.run_on(doc, "job.set_plotter", params);
            return;
        }
        let done = lock(&self.session).execute_in(doc, "job.set_plotter", params, Origin::User);
        if let Err(e) = done {
            self.toast(Toast::error(e.to_string()));
        }
    }

    /// The blade in machine `id`.
    fn blade_in(&self, id: &MachineId) -> Option<BladeIn> {
        lock(&self.session).blade_in(id)
    }

    /// Takes a design back to its job and its machine from before a change.
    /// Without its old machine it stays on the one it is on now, and when that
    /// cannot take its old preset, it keeps its job as it is too: an Undo never
    /// sends it to a machine nobody named.
    fn design_back(&mut self, d: DesignChange) {
        let done = {
            let mut s = lock(&self.session);
            let there = |id: &MachineId| s.machines.get(id).is_some();
            let machine = match d.before.machine {
                Some(m) if !there(&m) => {
                    let now = s.goes_to(d.doc).machine;
                    let old = &d.before.job.plotter_id;
                    if now.is_none() || s.machine_with(now.as_ref(), old) != now {
                        let on = now.as_ref().and_then(|id| s.machines.get(id));
                        let names = on.map(|m| m.name.clone()).zip(d.before.name);
                        drop(s);
                        if let Some((on, gone)) = names {
                            let text = designs::stays_on(&self.doc_name(d.doc), &on, &gone);
                            self.toast(Toast::info(text));
                        }
                        return;
                    }
                    now
                }
                m => m,
            };
            s.pick_machine(d.doc, machine);
            s.design_back(d.doc, &d.before.job, &d.after.job)
        };
        if let Err(e) = done {
            self.toast(Toast::error(e.to_string()));
        }
        self.keep_designs();
    }

    /// The click on "Use it for ...": not while its page has changes that
    /// are not saved, also one that was typed until this very click.
    pub(crate) fn use_shown_preset(&mut self, id: &MachineId, preset: &str) {
        let p = &self.ui.profiles;
        if presets::unsaved(p) && p.plotter.as_ref().is_some_and(|d| d.id == preset) {
            self.toast(Toast::warning(SAVE_FIRST));
            return;
        }
        let doc = lock(&self.session).doc().id();
        self.use_preset(id, preset, Some(doc));
    }

    /// "Save for ..." and "Save only for ...": the values of the open page
    /// for machine `id`, in a preset of its own that it uses from then on.
    /// When that is refused the page keeps its changes.
    pub(crate) fn save_for(&mut self, id: &MachineId) {
        let p = &self.ui.profiles;
        let Some(d) = p.plotter.as_ref().filter(|_| presets::unsaved(p)) else {
            return;
        };
        let (preset, edit) = (d.id.clone(), d.edit.clone());
        let saved = d.saved.clone();
        let (on_it, said) = {
            let s = lock(&self.session);
            let Some(m) = s.machines.get(id) else {
                return;
            };
            let copy = presets::copy_name(&edit.name, d.system, &s.profiles.plotters());
            (m.profile_id == preset, now_uses(&m.name, &copy))
        };
        let typed = presets::Typed {
            id: preset.clone(),
            saved,
            edit: edit.clone(),
            machine: id.clone(),
            then: None,
        };
        let values = move |p: &mut PlotterProfile| *p = edit;
        let done = if on_it {
            self.change_preset_of(id, said, values)
        } else {
            self.copy_for(id, &preset, said, values)
        };
        if !done {
            return;
        }
        // Its Undo brings the changes back into the page.
        for t in &mut self.ui.toasts {
            if let Some(ToastAction::PresetBack { machine, copy, .. }) = &mut t.action
                && machine == id
                && let Some(copy) = copy
            {
                copy.typed = Some(Box::new(typed.clone()));
            }
        }
        let now = lock(&self.session).machines.get(id).cloned();
        if let Some(m) = now {
            // The changes are in the new one.
            presets::saved_elsewhere(&mut self.ui.profiles, m.profile_id);
            self.ui.manage.selected = Some(m.id);
        }
    }

    /// Changes the preset of machine `id`: in place when only this machine
    /// uses an own one, else in a copy that it uses from then on. One notice,
    /// which says `said`, with Undo; none when nothing changes. Refused while
    /// a job of a plotter runs or waits: jobs in line would cut the old way.
    /// A refusal is a notice and changes nothing. Returns whether the machine has the change. Never an agent's.
    /// Never call it while holding the session lock.
    pub fn change_preset_of(
        &mut self,
        id: &MachineId,
        said: String,
        change: impl FnOnce(&mut PlotterProfile),
    ) -> bool {
        // Another FlatCraft may have given the preset to a machine.
        self.reload_machines();
        let (preset, own, stored, file) = {
            let s = lock(&self.session);
            let Some(m) = s.machines.get(id) else {
                return false;
            };
            let stored = s.profiles.plotter_unchecked(&m.profile_id);
            let file = stored
                .as_ref()
                .is_ok_and(|p| machines::kind(p) == MachineKind::File);
            (m.profile_id.clone(), own_values(&s, m), stored, file)
        };
        let stored = match stored {
            Ok(p) => p,
            Err(e) => {
                self.toast(Toast::error(e.to_string()));
                return false;
            }
        };
        let mut changed = stored.clone();
        change(&mut changed);
        if changed == stored {
            return true;
        }
        let change = move |p: &mut PlotterProfile| *p = changed;
        if !own {
            return self.copy_for(id, &preset, said, change);
        }
        let done = {
            let mut s = lock(&self.session);
            // An agent may have sent a job meanwhile.
            if !file && s.preset_held(id) == Some(PRESET_BUSY) {
                drop(s);
                self.toast(Toast::warning(PRESET_BUSY));
                return false;
            }
            presets::change_stored(&mut s, &preset, change)
        };
        match done {
            Err(why) => {
                self.toast(Toast::error(why));
                false
            }
            Ok((before, after)) => {
                if before != after {
                    self.took_values(&before, &after);
                    let back = ToastAction::ValuesBack {
                        card: values_back_card(&after.name),
                        before: Box::new(before),
                        after: Box::new(after),
                    };
                    self.toast(Toast::info(said).with_action(back));
                }
                true
            }
        }
    }

    /// Makes a copy of the preset `from`, changes it and gives it to machine
    /// `id`. A machine that cannot change its preset now gets no copy.
    fn copy_for(
        &mut self,
        id: &MachineId,
        from: &str,
        said: String,
        change: impl FnOnce(&mut PlotterProfile),
    ) -> bool {
        let made = {
            let mut s = lock(&self.session);
            let Some(m) = s.machines.get(id) else {
                return false;
            };
            let kind = s.profiles.plotter(&m.profile_id).ok();
            let kind = kind.map(|p| machines::kind(&p));
            if kind == Some(MachineKind::Export) {
                Err(Toast::warning(EXPORT_NO_VALUES))
            } else if let Some(why) = s
                .preset_held(id)
                .filter(|_| kind != Some(MachineKind::File))
            {
                Err(Toast::warning(why))
            } else {
                presets::make_copy(&mut s, from, change)
                    .map(|copy| (copy, s.doc().id()))
                    .map_err(Toast::error)
            }
        };
        let (copy, doc) = match made {
            Ok(made) => made,
            Err(toast) => {
                self.toast(toast);
                return false;
            }
        };
        let new = copy.id.clone();
        if self.give_preset(id, &new, Some(doc), Some((copy, said)), false) {
            return true;
        }
        // A job or a mark came in between: no copy stays behind.
        let gone = lock(&self.session).profiles.delete_user_plotter(&new);
        if let Err(e) = gone {
            self.toast(Toast::error(e.to_string()));
        }
        false
    }

    /// The stored preset changed from `old` to `new` behind its open page:
    /// the page follows and keeps what is not saved. Notices that would put
    /// back an older state of it go.
    fn took_values(&mut self, old: &PlotterProfile, new: &PlotterProfile) {
        let of = |t: &Toast| matches!(&t.action, Some(ToastAction::ValuesBack { after, .. }) if after.id == new.id);
        self.ui.toasts.retain(|t| !of(t));
        presets::follow_stored(&mut self.ui.profiles, old, new);
    }

    /// Undo of the notice `toast`: the preset gets the values `before` back,
    /// while it is still what the change left. Refused while a job of a
    /// plotter on it waits, which was sent with the values of now: the
    /// notice stays for later.
    pub(crate) fn values_back(
        &mut self,
        toast: u64,
        before: &PlotterProfile,
        after: &PlotterProfile,
    ) {
        // Another FlatCraft may have given the preset to a machine.
        self.reload_machines();
        let done = {
            let mut s = lock(&self.session);
            if job_on(&s, after) {
                drop(s);
                self.toast(Toast::warning(PRESET_BUSY));
                return;
            }
            let now = s.profiles.plotter_unchecked(&after.id);
            now.is_ok_and(|now| now == *after)
                .then(|| presets::change_stored(&mut s, &after.id, |p| *p = before.clone()))
        };
        match done {
            None => {
                self.ui.toasts.retain(|t| t.id != toast);
                self.toast(Toast::info(changed_again(&after.name)));
            }
            Some(Ok((old, new))) => self.took_values(&old, &new),
            Some(Err(why)) => self.toast(Toast::error(why)),
        }
    }

    /// Undo of the notice `toast`: the machine goes back to `preset`, by
    /// the same rules, and the design with it. A copy made for the machine
    /// goes too, while it is still nothing but a copy. A refusal says why
    /// and keeps the notice for later.
    pub(crate) fn preset_back(&mut self, toast: u64, action: ToastAction) {
        let ToastAction::PresetBack {
            machine,
            preset,
            design,
            copy,
            blade,
            name: old_name,
            ..
        } = action
        else {
            return;
        };
        let (file, gone) = {
            let s = lock(&self.session);
            let Some(m) = s.machines.get(&machine) else {
                drop(s);
                self.ui.toasts.retain(|t| t.id != toast);
                return;
            };
            let p = s.profiles.plotter(&m.profile_id).ok();
            let file = p.map(|p| machines::kind(&p)) == Some(MachineKind::File);
            let there = s.profiles.plotters().iter().any(|p| p.id == preset);
            let now = preset_name(&s, &m.profile_id);
            (
                file,
                (!there).then(|| preset_gone(&old_name, &m.name, &now)),
            )
        };
        if let Some(text) = gone {
            self.ui.toasts.retain(|t| t.id != toast);
            self.toast(Toast::info(text));
            return;
        }
        if file {
            // Only a copy has this Undo, and every design on it came there
            // with the machine.
            self.set_format(&machine, &preset, true);
        } else {
            // Only while the design is where the change left it.
            let design = design.filter(|d| {
                self.design_job(d.doc).is_some_and(|now| {
                    now.machine == d.after.machine && now.job.plotter_id == d.after.job.plotter_id
                })
            });
            if !self.put_preset(&machine, &preset) {
                return;
            }
            if let Some(mut d) = design {
                let now = d.before.machine.as_ref().and_then(|m| self.blade_in(m));
                if now.is_some() != blade.is_some() || !BladeIn::same(now.as_ref(), blade.as_ref())
                {
                    keep_values(&mut d);
                }
                self.design_back(*d);
            }
        }
        self.ui.toasts.retain(|t| t.id != toast);
        if let Some(copy) = copy {
            presets::drop_copy(self, &copy);
        }
    }
}
