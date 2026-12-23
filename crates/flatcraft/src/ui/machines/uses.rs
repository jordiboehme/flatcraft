//! Which machine uses a plotter preset, and the ways to give a machine
//! another one: the lines and the card on the preset's page, "Change its
//! settings", and the one function every way goes through
//! ([`FlatCraftApp::use_preset`]) with its Undo.
//!
//! Only the person changes the preset of a machine: no registry command
//! leads here. A machine whose plotter has a job or a mark keeps its preset;
//! that is asked again inside the machines write
//! ([`flatcraft_engine::session::Session::set_machine_preset`]).

use egui::{RichText, Ui};
use flatcraft_engine::machine_preset::PRESET_NOT_OFFERED;
use flatcraft_engine::machines::{self, MachineId, MachineKind};
use flatcraft_engine::session::{Origin, Session};
use serde_json::json;

use crate::ui::groups::card;
use crate::ui::inspector::blocks::{self, HintButton, Tone};
use crate::ui::manage_machines::{self as manage, Do};
use crate::ui::profiles_window as presets;
use crate::ui::theme::Tokens;
use crate::ui::toasts::{CopyMade, ToastAction};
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
pub const CHANGE: &str = "Change its settings";
pub const CHANGE_CARD: &str = "Opens the values of this machine. A built-in preset stays as it is, so FlatCraft makes your own copy first and uses it for this machine only.";
/// Why there is nothing to change for an export machine.
pub const EXPORT_NO_VALUES: &str =
    "This machine writes a file for another program, so there are no plotter values to change.";

/// The machines the card offers, at most.
const OFFERS: usize = 3;
/// The widest machine name in a button (a fixed size, see
/// docs/design/ui-rules.md). The button's card has the whole name.
const NAME_W: f32 = 200.0;

/// The text of the card on an own preset without a machine.
pub fn unused_text(preset: &str) -> String {
    format!("Your jobs do not use the values of {preset} until you pick a machine for it.")
}

/// The button that gives `machine` the preset of the page, and its card.
pub fn use_it(machine: &str) -> String {
    format!("Use it for {machine}")
}

pub fn use_card(machine: &str, preset: &str) -> String {
    format!(
        "{machine} works with {preset} from now on, in every design. Jobs you sent already stay as they are."
    )
}

/// The button on the page of the built-in preset `machine` uses.
pub fn change_for(machine: &str) -> String {
    format!("Change it for {machine}")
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

/// The notice of "Change its settings" that made a copy.
pub fn copy_made(machine: &str, copy: &str) -> String {
    format!("{machine} uses {copy} now. Change what you like, then press Save preset.")
}

/// The card of the notice's Undo.
pub fn back_card(preset: &str) -> String {
    format!("Goes back to {preset} for this machine.")
}

// ---------------------------------------------------------------- the page

/// A machine the card offers the preset to, and why it has to wait.
struct UseFor {
    id: MachineId,
    name: String,
    why: Option<&'static str>,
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
    /// Filled while nobody uses the preset and it is the person's own.
    offers: Vec<UseFor>,
    /// The picked machine, on the page of the built-in preset it uses.
    change: Option<UseFor>,
    /// `None` while a machine uses the preset.
    add: Option<AddWith>,
}

/// Reads [`Uses`] for the preset that shows. Never call it while holding
/// the session lock.
pub(crate) fn read(app: &FlatCraftApp) -> Option<Uses> {
    let d = app.ui.profiles.plotter.as_ref()?;
    let st = &app.ui.manage;
    let shown = st.shown.as_ref()?;
    let picked = manage::picked(st, &shown.rows);
    let s = lock(&app.session);
    let users: Vec<String> = s
        .machines
        .users_of(&d.id)
        .into_iter()
        .map(|m| m.name.clone())
        .collect();
    let change = picked
        .filter(|r| d.system && r.preset_id() == d.id)
        .map(|r| UseFor {
            id: r.id.clone(),
            name: r.name.clone(),
            why: match r.kind() {
                Some(MachineKind::Export) => Some(EXPORT_NO_VALUES),
                _ => r.preset_why(),
            },
        });
    let mut out = Uses {
        preset: d.id.clone(),
        name: d.saved.name.clone(),
        system: d.system,
        users,
        offers: Vec::new(),
        change,
        add: None,
    };
    if !out.users.is_empty() {
        return Some(out);
    }
    let kind = s.profiles.plotter(&d.id).ok().map(|p| machines::kind(&p));
    if !d.system {
        let could = s.machines.could_use(&s.profiles, &d.id);
        out.offers = shown
            .rows
            .iter()
            .filter(|r| match kind {
                Some(MachineKind::Usb) => could.iter().any(|m| m.id == r.id),
                Some(MachineKind::File) => r.kind() == kind,
                _ => false,
            })
            .map(|r| UseFor {
                id: r.id.clone(),
                name: r.name.clone(),
                why: r.preset_why(),
            })
            .collect();
        // The picked one first, the others in the order of the list.
        out.offers
            .sort_by_key(|o| picked.is_none_or(|p| p.id != o.id));
        out.offers.truncate(OFFERS);
    }
    out.add = Some(match kind {
        Some(MachineKind::Usb) => match machines::family_root(&s.profiles, &d.id) {
            Some(model) => match manage::free_plotter(&shown.usb, &model) {
                Ok(serial) => AddWith::Usb(serial, model),
                Err(Some(name)) => AddWith::No(plugged_in_is(&name)),
                Err(None) => AddWith::No(PLUG_IN.to_string()),
            },
            None => AddWith::No(NO_MODEL.to_string()),
        },
        Some(_) => AddWith::File,
        None => AddWith::No(presets::FIX_PROBLEMS_FIRST.to_string()),
    });
    Some(out)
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

    /// Under the preset's name: who uses it, and the way to change a
    /// built-in one.
    pub(crate) fn line(&self, ui: &mut Ui, t: &Tokens, asked: &mut Vec<Do>) {
        if self.users.is_empty() && !self.system {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let users: Vec<&str> = self.users.iter().map(String::as_str).collect();
            let text = match users.as_slice() {
                [] => NO_MACHINE.to_string(),
                _ => used_by(&users, !self.system),
            };
            ui.label(RichText::new(text).color(t.text_dim));
            if let Some(m) = &self.change {
                let label = change_for(&cut::fit_text(ui, &m.name, NAME_W));
                let r = ui.add_enabled(m.why.is_none(), egui::Button::new(&label));
                card(&r, &label, CHANGE_CARD, m.why, false);
                if r.clicked() {
                    asked.push(Do::ChangeSettings(m.id.clone()));
                }
            }
            if self.add.is_some() {
                let why = self.add_why();
                let r = ui.add_enabled(why.is_none(), egui::Button::new(ADD_WITH));
                card(&r, ADD_WITH, ADD_WITH_CARD, why, false);
                if r.clicked() {
                    asked.extend(self.add_it());
                }
            }
        });
    }

    /// The card on an own preset no machine uses. It stays until one does.
    /// `changed`: the page has changes that are not saved.
    pub(crate) fn offer(&self, ui: &mut Ui, t: &Tokens, changed: bool, asked: &mut Vec<Do>) {
        if self.system || !self.users.is_empty() {
            return;
        }
        let texts: Vec<(String, String)> = self
            .offers
            .iter()
            .map(|m| {
                let name = cut::fit_text(ui, &m.name, NAME_W);
                (use_it(&name), use_card(&m.name, &self.name))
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
        ui.add_space(metrics::SPACE_4);
        let clicked = blocks::tone_card(
            ui,
            t,
            None,
            Some((UNUSED_TITLE, UNUSED_CARD)),
            &unused_text(&self.name),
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
/// person: they can change in place. Else they are copied first.
pub(crate) fn own_values(s: &Session, m: &machines::Machine) -> bool {
    let info = s.profiles.plotters().into_iter();
    let system = info.filter(|p| p.id == m.profile_id).any(|p| p.system);
    !system && s.machines.users_of(&m.profile_id).len() == 1
}

impl FlatCraftApp {
    /// Gives machine `id` the plotter preset `preset` (the person's pick
    /// only, never an agent's): the machine first, then the design `doc`,
    /// if it goes to this machine and is on its old preset. The other
    /// designs follow through their machine when they are planned; jobs
    /// that were sent keep what they were sent with. A refusal is a notice
    /// and changes nothing. Else a notice with Undo. Returns whether the
    /// machine uses the preset now. Never call it while holding the session
    /// lock.
    pub fn use_preset(&mut self, id: &MachineId, preset: &str, doc: Option<u64>) -> bool {
        self.give_preset(id, preset, doc, None)
    }

    /// [`FlatCraftApp::use_preset`], for the preset itself or for a `copy`
    /// made for this machine.
    fn give_preset(
        &mut self,
        id: &MachineId,
        preset: &str,
        doc: Option<u64>,
        copy: Option<CopyMade>,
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
        if old == preset {
            return true;
        }
        if file {
            // The Format of a File Output machine changes at any time, and
            // takes the open designs along.
            self.pick_format(id, preset);
        } else {
            let mine = doc.filter(|d| self.goes_to(*d).as_ref() == Some(id));
            if !self.put_preset(id, preset) {
                return false;
            }
            if let Some(doc) = mine {
                self.move_design(doc, &old, preset);
            }
        }
        let (new_name, old_name) = names;
        let text = match &copy {
            Some(_) => copy_made(&machine, &new_name),
            None => now_uses(&machine, &new_name),
        };
        let mut toast = Toast::info(text);
        // The Format row takes a File Output machine back; only a copy that
        // was made on the way needs an Undo.
        if !file || copy.is_some() {
            toast = toast.with_action(ToastAction::PresetBack {
                machine: id.clone(),
                preset: old,
                doc,
                copy,
                card: back_card(&old_name),
            });
        }
        self.toast(toast);
        true
    }

    /// Stores the preset of machine `id` and says why when it cannot
    /// change. Every open design that goes to the machine stays with it:
    /// with a second machine of the model, one that has no pick of its own
    /// would go to the other one now. Returns whether the machine has the
    /// preset.
    pub(crate) fn put_preset(&mut self, id: &MachineId, preset: &str) -> bool {
        let docs: Vec<u64> = {
            let s = lock(&self.session);
            s.docs.iter().map(|d| d.id()).collect()
        };
        let mine: Vec<u64> = docs
            .into_iter()
            .filter(|d| self.goes_to(*d).as_ref() == Some(id))
            .collect();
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
            for d in mine {
                if self.goes_to(d).as_ref() != Some(id) {
                    self.ui.cut.machine_pick.insert(d, id.clone());
                }
            }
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

    /// The machine the job of design `doc` goes to, by the rule of the
    /// machine list ([`crate::ui::cut_bar::MachineChoice::machine`]).
    fn goes_to(&self, doc: u64) -> Option<MachineId> {
        let s = lock(&self.session);
        let i = s.doc_index(doc).ok()?;
        let plotter = &s.docs[i].document.job.plotter_id;
        let picked = self.ui.cut.machine_pick.get(&doc);
        picked
            .and_then(|id| s.machines.get(id))
            .filter(|m| machines::plans_with_machine(&s.profiles, &m.profile_id, plotter))
            .or_else(|| s.machines.for_plotter(&s.profiles, plotter))
            .map(|m| m.id.clone())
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

    /// "Change its settings": opens the preset of machine `id` when it is
    /// the person's own and no other machine uses it. Else it makes a copy,
    /// uses it for this machine and opens that. A machine that cannot
    /// change its preset now gets no copy.
    pub fn change_machine_settings(&mut self, id: &MachineId) {
        let made = {
            let mut s = lock(&self.session);
            let Some(m) = s.machines.get(id).cloned() else {
                return;
            };
            let kind = s.profiles.plotter(&m.profile_id).ok();
            let kind = kind.map(|p| machines::kind(&p));
            if own_values(&s, &m) {
                Ok(None)
            } else if kind == Some(MachineKind::Export) {
                Err(Toast::warning(EXPORT_NO_VALUES))
            } else if let Some(why) = s
                .preset_held(id)
                .filter(|_| kind != Some(MachineKind::File))
            {
                Err(Toast::warning(why))
            } else {
                presets::make_copy(&mut s, &m.profile_id)
                    .map(|copy| Some((copy, s.doc().id())))
                    .map_err(Toast::error)
            }
        };
        match made {
            Err(toast) => self.toast(toast),
            Ok(None) => {
                let preset = lock(&self.session)
                    .machines
                    .get(id)
                    .map(|m| m.profile_id.clone());
                if let Some(preset) = preset {
                    self.show_preset(preset);
                }
            }
            Ok(Some((copy, doc))) => {
                let new = copy.id.clone();
                if self.give_preset(id, &new, Some(doc), Some(copy)) {
                    self.show_preset(new);
                } else {
                    // A job or a mark came in between: no copy stays behind.
                    let gone = lock(&self.session).profiles.delete_user_plotter(&new);
                    if let Err(e) = gone {
                        self.toast(Toast::error(e.to_string()));
                    }
                }
            }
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
            doc,
            copy,
            ..
        } = action
        else {
            return;
        };
        let (now, file) = {
            let s = lock(&self.session);
            let Some(m) = s.machines.get(&machine) else {
                drop(s);
                self.ui.toasts.retain(|t| t.id != toast);
                return;
            };
            let p = s.profiles.plotter(&m.profile_id).ok();
            let file = p.map(|p| machines::kind(&p)) == Some(MachineKind::File);
            (m.profile_id.clone(), file)
        };
        if file {
            // Only a copy has this Undo, and every design on it came there
            // with the machine.
            self.set_format(&machine, &preset, true);
        } else {
            let mine = doc.filter(|d| self.goes_to(*d).as_ref() == Some(&machine));
            if !self.put_preset(&machine, &preset) {
                return;
            }
            if let Some(doc) = mine {
                self.move_design(doc, &now, &preset);
            }
        }
        self.ui.toasts.retain(|t| t.id != toast);
        if let Some(copy) = copy {
            presets::drop_copy(self, &copy, &preset);
        }
    }
}
