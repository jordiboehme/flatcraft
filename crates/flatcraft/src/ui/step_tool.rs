//! The blade or pen of a step in Prepare: the list to pick it from, why
//! FlatCraft chose it, and the lines about it. The name comes from
//! [`Session::tool_of`], which the job is made with too.

use std::collections::HashSet;

use egui::{RichText, Ui};
use flatcraft_core::document::{Step, Tool};
use flatcraft_device::Protocol;
use flatcraft_engine::commands::steps::{PEN_FORCE, PEN_SPEED};
use flatcraft_engine::destination::Destination;
use flatcraft_engine::machine_tools::{JOB_RUNS, MachineTool};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::step_depth;
use flatcraft_engine::session::Session;
use flatcraft_engine::step_tools::{ToolWhy, UnsettledValues};
use serde_json::json;

use super::cut::fit_text;
use super::inspector::blocks;
use super::prepare::Snapshot;
use super::settings::set_name;
use super::theme::Tokens;
use super::{Action, groups};

/// The button that clears the line about another tool while there is no
/// list to pick from.
pub const USE_THIS: &str = "Use this one";
/// The card of that line.
const NO_OTHER: &str =
    "This machine has no other one to pick. Add yours on the Machine tab with Add tool...";
/// The first entry of the list of blades.
pub const AUTOMATIC: &str = "Automatic";
/// The last entry of the list of pens.
pub const ANOTHER_PEN: &str = "Another pen";
/// The mark of the tool that is in the machine.
pub const IN_MACHINE: &str = "in the machine";
/// The button that writes the pen's values into the step.
pub const USE_PEN: &str = "Use the pen's";
/// The button that stores the step's values as the pen's.
pub const KEEP: &str = "Keep for this pen";

const BLADE_LIST_CARD: &str = "Which blade of this machine cuts this step.\nPick one when a material needs a certain blade. The start check asks you to put it in. Automatic takes the one this material was last cut well with, else the one that was last in the machine. Add or change blades on the Machine tab.";
const PEN_LIST_CARD: &str = "Which pen of this machine draws this step. Picking a pen gives the step its speed and force.\nAnother pen is for a pen that is not in the list. Add or change pens on the Machine tab.";
const ANOTHER_PEN_CARD: &str = "Draws with any pen: the step keeps its speed and force, and the start check asks for no certain pen.\nUse it for a pen that is not in the list.";

/// The widest name in the open list; the card has the whole one.
const NAME_W: f32 = 264.0;

/// One tool of the list.
#[derive(Debug, Clone, Default)]
pub struct ToolEntry {
    id: String,
    name: String,
    /// The name, with the cap setting of a blade that has a cap.
    text: String,
    in_machine: bool,
    card: String,
}

/// What a named pen of a pen step says.
#[derive(Debug, Clone, Default)]
pub struct PenLine {
    pen: String,
    name: String,
    text: String,
    /// The step's values are not the pen's: the two buttons show.
    differs: bool,
}

/// The tool of the active step, as the window shows it. All empty for a
/// machine without a list of tools.
#[derive(Debug, Clone, Default)]
pub struct ToolFacts {
    pen: bool,
    /// The tools to pick from; empty while there is nothing to pick.
    entries: Vec<ToolEntry>,
    /// The tool the step has picked, also one that is not here.
    picked: Option<String>,
    /// The tool the step uses.
    used: Option<String>,
    /// What the closed list shows.
    shown: String,
    /// Why the step uses that tool.
    why: String,
    /// The card of Automatic.
    automatic: String,
    /// What the card of the Blade line adds: the one blade's name.
    pub only: Option<String>,
    /// Another tool than the project's is used.
    note: Option<String>,
    /// "Your setting: force 14, set for the 45° blade", and its card.
    pub other_values: Option<(String, String)>,
    pub pen_line: Option<PenLine>,
    /// The picked pen, by name, with the speed and force it has, or without
    /// one what a new pen step starts with: what the values of a pen step are
    /// compared with, never with the material's.
    pub pen_values: Option<(String, Option<u8>, Option<u8>)>,
    /// Why "Keep for this pen" is dimmed.
    keep_why: Option<&'static str>,
}

impl ToolFacts {
    /// Whether there are several tools of the step's kind to pick from.
    pub fn several(&self) -> bool {
        self.entries.len() > 1
    }

    /// The facts of `step` in a job that goes to `to`. `elsewhere` are the
    /// machines another window sends to.
    pub fn of(s: &Session, step: &Step, to: &Destination, elsewhere: &HashSet<MachineId>) -> Self {
        let (plotter, machine) = (&to.plotter, to.machine_id());
        if matches!(plotter.protocol, Protocol::Export { .. }) {
            return Self::default();
        }
        let pen = step.tool == Tool::Pen;
        let new_pen = (pen && step.tool_id.is_none()).then(|| {
            let of_a_new_step = "a new pen step".to_string();
            (of_a_new_step, Some(PEN_SPEED), Some(PEN_FORCE))
        });
        let bare = |pen_values| Self {
            pen_values,
            ..Self::default()
        };
        let Some(m) = s.machine_for_step(plotter, machine) else {
            return bare(new_pen);
        };
        if m.tools.is_empty() {
            return bare(new_pen);
        }
        let used = s.tool_of(step, plotter, machine);
        // The cap setting a job of the step with the blade `id` has.
        let cap = |id: &str| {
            let mut with = step.clone();
            with.tool_id = Some(id.to_string());
            if !s.numbered_cap(&with, plotter, machine) {
                return None;
            }
            let material = s.resolve_material(&with, plotter, machine).ok()?;
            step_depth(&with, &material)
        };
        let in_machine = m.tool_in().map(|t| t.id.as_str());
        let of_kind: Vec<&MachineTool> = (m.tools.iter())
            .filter(|t| if pen { t.is_pen() } else { t.is_blade() })
            .collect();
        let list = of_kind.len() >= if pen { 1 } else { 2 };
        let entries: Vec<ToolEntry> = (of_kind.iter())
            .filter(|_| list)
            .map(|t| {
                let here = in_machine == Some(t.id.as_str());
                let text = match (!pen).then(|| cap(&t.id)).flatten() {
                    Some(n) => format!("{}, set to {n}", t.name),
                    None => t.name.clone(),
                };
                let mut card = if pen {
                    let name = super::groups::kept(&t.name);
                    let mut card = format!("Draws this step with {name}");
                    if let (Some(speed), Some(force)) = t.pen_values(plotter) {
                        card += &format!(", at speed {speed} and force {force}");
                    }
                    card + ".\nUse it for lines that need this pen."
                } else {
                    format!(
                        "Cuts this step with the {}.\nUse it when the material needs this blade.",
                        super::groups::kept(&t.name)
                    )
                };
                card += if here {
                    " It is in the machine now."
                } else {
                    " The start check asks you to put it in."
                };
                ToolEntry {
                    id: t.id.clone(),
                    name: t.name.clone(),
                    text,
                    in_machine: here,
                    card,
                }
            })
            .collect();
        let name = used.name.clone().unwrap_or_default();
        let shown = match used.id.as_deref() {
            Some(id) => (entries.iter().find(|e| e.id == id))
                .map_or_else(|| name.clone(), |e| e.text.clone()),
            // A pen of another computer, known by name, or no pen picked.
            None if name.is_empty() => ANOTHER_PEN.to_string(),
            None => name.clone(),
        };
        let engine_note = s.tool_note(step, plotter, machine);
        // A line only while the step has a tool picked: else the card says
        // what Automatic does.
        let note = engine_note.clone().filter(|_| step.tool_id.is_some());
        let why = match (&used.why, &note) {
            (ToolWhy::Picked, _) if pen => format!("{name} is picked for this step."),
            (ToolWhy::Picked, _) => format!("The {name} is picked for this step."),
            (_, Some(note)) => note.clone(),
            (ToolWhy::InMachine, None) => {
                format!(
                    "It is on Automatic, so this step cuts with the {name}, the one that was last in the machine."
                )
            }
            (ToolWhy::Worked { .. }, None) => engine_note.unwrap_or_default(),
            (ToolWhy::Similar { .. }, None) => {
                format!("This step uses {}.", said(pen, &name))
            }
            (ToolWhy::OnlyOne | ToolWhy::NotHere, None) if pen => {
                "No pen is picked, so this step draws with any pen.".into()
            }
            (ToolWhy::OnlyOne | ToolWhy::NotHere, None) => {
                format!("This step cuts with the {name}.")
            }
        };
        // The closed list may cut a long name short, and the number with it.
        let why = match used.id.as_deref().filter(|_| !pen).and_then(cap) {
            Some(n) => format!(
                "{why} Turn the blade's cap to {n} before you cut: that sets how deep it cuts."
            ),
            None => why,
        };
        // What Automatic takes, also while a blade is picked.
        let mut unpicked = step.clone();
        unpicked.forget_tool();
        let auto = s.tool_of(&unpicked, plotter, machine);
        let automatic = match (&auto.why, auto.name.as_deref()) {
            (ToolWhy::Worked { .. }, _) => format!(
                "Leaves the choice to FlatCraft: it takes the blade this material was last cut well with.\n{} Use it to cut the way that worked.",
                s.tool_note(&unpicked, plotter, machine).unwrap_or_default()
            ),
            (_, Some(name)) => last_in_card(name),
            (_, None) => String::new(),
        };
        let only = (!pen && !list && !name.is_empty())
            .then(|| format!("The {name} is the only blade of this machine."));
        let other_values = match s.unsettled_values(step, plotter, machine) {
            Some(UnsettledValues::Other { was, .. }) => {
                let values: Vec<String> = [
                    step.speed.map(|v| format!("speed {v}")),
                    step.force.map(|v| format!("force {v}")),
                    step.passes.map(super::inspector::job::passes_word),
                ]
                .into_iter()
                .flatten()
                .collect();
                let card = s.values_note(step, plotter, machine).1.unwrap_or_default();
                let card = super::groups::kept(&card);
                Some((
                    format!("Your setting: {}, set for {was}", values.join(", ")),
                    format!(
                        "{card}\nThey stay until you change them. Back to the suggestion, or Back to my setting, in the Material list, takes the values of this blade."
                    ),
                ))
            }
            _ => None,
        };
        let picked_pen = (pen && step.tool_id.is_some())
            .then(|| used.id.as_deref().and_then(|id| m.tool(id)))
            .flatten();
        let pen_values = picked_pen.map(|tool| {
            let (speed, force) = tool.pen_values(plotter);
            (tool.name.clone(), speed, force)
        });
        let pen_values = pen_values.or(new_pen);
        let pen_line = picked_pen.map(|tool| {
                let (speed, force) = tool.pen_values(plotter);
                let off = |step: Option<u8>, pen: Option<u8>| {
                    matches!((step, pen), (Some(a), Some(b)) if a != b)
                };
                let differs = off(step.speed, speed) || off(step.force, force);
                let both = |speed: Option<u8>, force: Option<u8>| {
                    [
                        speed.map(|v| format!("speed {v}")),
                        force.map(|v| format!("force {v}")),
                    ]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(", ")
                };
                let text = if differs {
                    format!(
                        "This step draws at {}. {} has {}.",
                        both(step.speed, step.force),
                        tool.name,
                        both(speed, force)
                    )
                } else {
                    format!("{}: {}", tool.name, both(step.speed, step.force))
                };
                PenLine {
                    pen: tool.id.clone(),
                    name: tool.name.clone(),
                    text,
                    differs,
                }
            });
        let runs = elsewhere.contains(&m.id) || s.jobs.cutting_on(&m.id);
        Self {
            pen,
            entries,
            picked: step.tool_id.clone(),
            used: used.id,
            shown,
            why,
            automatic,
            only,
            note,
            other_values,
            pen_line,
            pen_values,
            keep_why: runs.then_some(JOB_RUNS),
        }
    }

    /// What the arrow of a changed speed or force sets: nothing, so the
    /// material or the picked pen gives the value, and for a pen step without
    /// a picked pen the value `new` of a new one.
    pub fn reset_to(&self, step: &Step, new: Option<u8>) -> serde_json::Value {
        match new.filter(|_| step.tool == Tool::Pen && step.tool_id.is_none()) {
            Some(v) => serde_json::json!(v),
            None => serde_json::Value::Null,
        }
    }

    /// Whether the Blade row of the bar is a list.
    pub fn has_list(&self) -> bool {
        !self.entries.is_empty()
    }

    /// Whether [`lines`] has anything the Plan panel should say: a named
    /// pen with its own values needs no line there.
    pub fn has_lines(&self) -> bool {
        self.note.is_some()
            || self.other_values.is_some()
            || self.pen_line.as_ref().is_some_and(|p| p.differs)
    }

    /// The name of the row.
    pub fn row(&self) -> &'static str {
        if self.pen { "Pen" } else { "Blade" }
    }

    /// The card of the row: what the list does, why this tool, its whole
    /// name.
    pub fn list_card(&self) -> String {
        let card = if self.pen {
            PEN_LIST_CARD
        } else {
            BLADE_LIST_CARD
        };
        groups::with_state(card, &self.why)
    }
}

/// The card of Automatic while it takes the blade `name`, the last one in
/// the machine.
pub fn last_in_card(name: &str) -> String {
    let name = super::groups::kept(name);
    format!(
        "Leaves the choice to FlatCraft: it takes the blade that was last in the machine, now the {name}.\nOnce you rate a cut of this material \"Worked\", it takes the blade of that cut. Use it when the blade you leave in is the right one."
    )
}

/// The card of [`KEEP`] for the pen `name`.
pub fn keep_card(name: &str) -> String {
    let name = super::groups::kept(name);
    format!(
        "Stores this step's speed and force as those of {name} on this machine. Undo does not take it back.\nNew pen steps start with them. Use it when these numbers draw better. To change them again, change the pen on the Machine tab."
    )
}

/// "the 60° blade", "Fineliner 0.4".
fn said(pen: bool, name: &str) -> String {
    if pen {
        name.to_string()
    } else {
        format!("the {name}")
    }
}

/// The list of the Blade or Pen row, `w` wide. Returns what was picked:
/// `None` inside for Automatic or Another pen.
pub fn list(ui: &mut Ui, snap: &Snapshot, w: f32) -> Option<Option<String>> {
    let tool = &snap.tool;
    let row = tool.row();
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt("flatcraft-cut-bar-tool")
        .selected_text(tool.shown.as_str())
        .width(w)
        .truncate()
        .show_ui(ui, |ui| {
            let none = |ui: &mut Ui, name: &str, card: &str, picked: &mut Option<_>| {
                let on = tool.picked.is_none();
                let r = ui.selectable_label(on, name);
                groups::card(&r, name, card, None, true);
                if r.clicked() && !on {
                    *picked = Some(None);
                }
            };
            if !tool.pen {
                none(ui, AUTOMATIC, &tool.automatic, &mut picked);
            }
            for e in &tool.entries {
                let used = tool.used.as_ref() == Some(&e.id);
                let on = tool.picked.is_some() && used;
                let mut button = egui::Button::selectable(on, fit_text(ui, &e.text, NAME_W));
                if e.in_machine {
                    button = button.right_text(RichText::new(IN_MACHINE).weak());
                }
                let r = ui.add(button);
                let name = if e.in_machine {
                    format!("{}, {IN_MACHINE}", e.text)
                } else {
                    e.text.clone()
                };
                set_name(ui, &r, &name);
                groups::card(&r, &e.name, &e.card, None, true);
                if r.clicked() && tool.picked.as_ref() != Some(&e.id) {
                    picked = Some(Some(e.id.clone()));
                }
            }
            if tool.pen {
                none(ui, ANOTHER_PEN, ANOTHER_PEN_CARD, &mut picked);
            }
        })
        .response;
    set_name(ui, &r, row);
    groups::card(&r, row, &tool.list_card(), None, false);
    picked
}

/// The button under a line about another tool than the project's, without
/// a list: it takes the tool the step uses now.
fn take_this_one(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let tool = &snap.tool;
    blocks::buttons_line(ui, |ui| {
        let r = ui.button(USE_THIS);
        let card = if tool.used.is_some() {
            "Picks the tool this step uses now, in one undo step. Use it when that one is right: the line goes away."
        } else {
            "Picks no pen, so the step draws with any pen, at its own speed and force, in one undo step.\nUse it when that is right: the line goes away."
        };
        groups::card(&r, USE_THIS, card, None, false);
        if r.clicked() {
            actions.push(Action::run(
                snap.doc_id,
                "steps.set",
                json!({ "id": snap.step().id.0, "tool_id": tool.used }),
            ));
        }
    });
}

/// The lines about the step's tool, under the material in the Job card and
/// the Material list, and in the Plan panel: another tool than the
/// project's, values typed for another blade, a pen's values.
pub fn lines(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let tool = &snap.tool;
    let line = |ui: &mut Ui, text: &str, ink: egui::Color32, title: &str, card: &str| {
        let r = ui.add(
            egui::Label::new(RichText::new(text).color(ink))
                .wrap()
                .selectable(false),
        );
        groups::card(&r, title, card, None, false);
    };
    if let Some(note) = &tool.note {
        if tool.has_list() {
            let card = format!(
                "The machine does not have the {} this project was made with. Pick the one you want in the {} list of Prepare.",
                if tool.pen { "pen" } else { "blade" },
                tool.row()
            );
            line(ui, note, t.warn_text, tool.row(), &card);
        } else {
            line(ui, note, t.warn_text, tool.row(), NO_OTHER);
            take_this_one(ui, snap, actions);
        }
    }
    if let Some((text, card)) = &tool.other_values {
        line(ui, text, t.text, "Your setting", card);
    }
    let Some(pen) = &tool.pen_line else {
        return;
    };
    let card = "The speed and force of this step next to those of its pen. They differ when you changed one of them.";
    line(ui, &pen.text, t.text, &pen.name, card);
    if !pen.differs {
        return;
    }
    let step = snap.step().id.0;
    blocks::buttons_line(ui, |ui| {
        let r = ui.button(USE_PEN);
        let card = format!(
            "Writes the speed and force of {} into this step, in one undo step.\nUse it when this step should draw as the pen does.",
            groups::kept(&pen.name)
        );
        groups::card(&r, USE_PEN, &card, None, false);
        if r.clicked() {
            actions.push(Action::run(
                snap.doc_id,
                "steps.set",
                json!({ "id": step, "tool_id": pen.pen }),
            ));
        }
        let r = ui.add_enabled(tool.keep_why.is_none(), egui::Button::new(KEEP));
        let card = keep_card(&pen.name);
        groups::card(&r, KEEP, &card, tool.keep_why, false);
        if r.clicked() {
            actions.push(Action::KeepForPen {
                doc_id: snap.doc_id,
                step,
            });
        }
    });
}
