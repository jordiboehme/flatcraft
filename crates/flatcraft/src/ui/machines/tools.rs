//! The tools of the picked machine on the Machine tab. A machine without a
//! list shows the Blade row ([`blade_ui`]); one with a list shows its
//! blades and pens, and the values of the one picked under it. "Add
//! tool..." opens a dialog ([`FlatCraftApp::add_tool_dialog`]). Only the
//! person changes the list: no registry command leads here. While a job of
//! the machine is being cut, all of it is dimmed; the list can still be
//! read.

use egui::{Align, Color32, Key, Layout, Modifiers, Pos2, Rect, RichText, Sense, Ui, vec2};
use flatcraft_core::numexpr::{Field, Kind as NumKind};
use flatcraft_device::{KnifeCompensation, PlotterProfile};
use flatcraft_engine::commands::steps::{PEN_FORCE, PEN_SPEED};
use flatcraft_engine::machine_tools::{
    BladeQuestion, MACHINE_GONE, MachineTool, NewTool, PickedBlade, RemovedTool, ToolChange,
    ToolField, blade_name, half_of_blade_size,
};
use flatcraft_engine::machines::{Machine, MachineId};
use flatcraft_engine::session::Session;

use super::blade_picker::{self, Blades, Pick};
use crate::ui::calc;
use crate::ui::dialog::{Answer, Dialog, Kind};
use crate::ui::groups::card;
use crate::ui::inspector::blocks;
use crate::ui::manage_machines::{self as manage, Do};
use crate::ui::settings::set_name;
use crate::ui::theme::Tokens;
use crate::ui::toasts::ToastAction;
use crate::ui::{FlatCraftApp, Toast, blade_question, lock, metrics, settings_window};

// ---------------------------------------------------------------- texts

/// The label of the list.
pub const TOOLS: &str = "Tools";
/// The button that opens the dialog, and its card.
pub const ADD: &str = "Add tool...";
pub const ADD_HINT: &str = "Adds another blade or a pen to this machine, each with its own values.\nDo it when you switch between blades of different angles, or when you draw with a pen.";
/// After the name of the tool that is in, in the list.
pub const IN_MACHINE: &str = "in the machine";
/// Under the list when what is in the machine is not on it.
pub const NOT_LISTED: &str = "What is in the machine now is not on this list.";
const ROW_HINT: &str = "A click shows its values below, where you can change them. This does not say that it is in the machine.";
/// The card of a tool of a newer FlatCraft, and why it is dimmed.
const NEWER_HINT: &str =
    "A newer FlatCraft added this tool. It stays on the list. Update FlatCraft to use it.";
pub const NEEDS_NEWER: &str = "This tool needs a newer FlatCraft.";
const DAMAGED_NAME: &str = "Damaged tool";
const DAMAGED_HINT: &str = "Its entry in the machines file lost its id, its kind or its name. FlatCraft never uses it.\nRepair the file by hand, or leave it.";
const DAMAGED_WHY: &str = "This tool is damaged in the machines file.";
/// The name field of a tool: what it shows, and what it is called.
const NAME: &str = "Name";
pub const TOOL_NAME: &str = "Tool name";
const NAME_HINT: &str = "What FlatCraft calls this tool, for example on the start check. Press Enter to keep a new name.\nTwo tools of a machine cannot share a name.";
pub const OFFSET: &str = "Offset (mm)";
const OFFSET_HINT: &str = "The offset is how far the tip of the blade trails behind its middle. With the wrong value small circles do not close.";
/// More of it for a blade without an offset of its own.
const PRESET_HINT: &str = "Until you type one, this blade takes the offset of the plotter preset.";
pub const FIRMWARE_OFFSET: &str =
    "Your plotter corrects the corners itself, so this only changes the simulation.";
pub const CAP: &str = "Has a numbered cap";
const CAP_HINT: &str = "Tells you the number for the blade's cap for each material. Turn it on if your blade has a cap with numbers.\nThe cap sets how deep the blade cuts. Leave it off for a blade you set in another way.";
pub const NO_CAPS: &str =
    "This plotter sets the depth of its blade itself, so there is no cap to turn.";
pub const SPEED: &str = "Speed";
const SPEED_HINT: &str = "How fast this pen draws. Slower gives cleaner lines.";
pub const FORCE: &str = "Force";
const FORCE_HINT: &str = "How hard this pen presses on the paper. Use just enough for a solid line: too much wears the tip.";
pub const PUT_IN: &str = "It is in the machine";
const PUT_IN_HINT: &str = "Tells FlatCraft that this tool is in the holder now. The start check then asks for a change only when a job needs another one.";
pub const ALREADY_IN: &str = "FlatCraft already has this one in the machine. Nothing to do.";
pub const NEW_HERE: &str = "This blade is new";
pub const REMOVE: &str = "Remove tool";
const REMOVE_HINT: &str = "Takes this tool off the list of this machine. Its jobs stay in the journal, and the notice has an Undo.";
pub const LAST_STAYS: &str = "A machine needs a blade, so its last one stays. Add another blade first, then remove this one.";

/// The title of the dialog and its button.
pub const DIALOG_TITLE: &str = "Add a tool";
pub const DIALOG_ADD: &str = "Add tool";
const DIALOG_ADD_HINT: &str = "Puts this tool on the list of this machine. It does not count as in the machine yet.\nPress It is in the machine once it is in the holder.";
const DIALOG_CANCEL_HINT: &str = "Closes this dialog and adds nothing.";
pub const KIND: &str = "Kind";
pub const ANGLE: &str = "Angle";
pub const ANGLE_FIELD: &str = "Angle (degrees)";
pub const FIRST_ROW: &str = "The blade in the machine now";
pub const FIRST_ANGLE_FIELD: &str = "Angle of that blade (degrees)";
const OTHER: &str = "Other";
const UNKNOWN: &str = "I don't know";
/// The Blade row of a blade nobody named.
const NOT_SAID: &str = "Not picked yet";
const FIRST_HINT: &str = "Names the blade that is in the machine now, so you can tell the two apart.\nIts offset, its cuts and its settings stay as they are. Pick I don't know if you are not sure.";
const KIND_HINT: &str = "A blade cuts. A pen draws. Each tool keeps its own values.";
const ANGLE_HINT: &str = "The angle of the blade's tip. It is printed on the blade or its packet.\n45 degrees suits vinyl and paper, 60 degrees suits thick or fine work. Pick Other for any other.";
const ANGLE_FIELD_HINT: &str = "The angle of the tip in degrees, above 0 and up to 90.";
/// Under a field for an angle: which of the two ways of counting is meant.
/// Sellers mostly count from the material (Sollex: "in relation to the cutting
/// surface"). Graphtec's CB15U-K30 is the steep blade for thick material, and
/// Roland draws the angle between the shaft and the edge.
pub const COUNT_ANGLE: &str = "How steep the tip stands, counted from the material: 60° is the steep one, for thick material. Some makers count from the shaft and call that blade 30°.";
/// The id of [`COUNT_ANGLE`], for hiding it (`Preferences.hidden_tips`).
pub const ANGLE_TIP: &str = "tools.blade_angle";
/// Under the offset when the blade files name none.
pub const LOOK_UP: &str = "Look it up at the maker of your blade, or keep this value.";

/// The notice of a removed tool, and the card of its Undo.
pub fn removed_notice(tool: &str, machine: &str) -> String {
    format!("{tool} is off the list of {machine}.")
}

pub fn back_card(tool: &str) -> String {
    let tool = crate::ui::groups::kept(tool);
    format!("Puts {tool} back on the list with its values.")
}

// ---------------------------------------------------------------- data

/// What the tools of a machine are drawn from, read once a frame.
#[derive(Debug)]
pub(crate) struct ToolsRow {
    /// Why everything is dimmed: a job is being cut.
    pub(crate) why: Option<&'static str>,
    /// The blade of a machine without a list.
    pub(crate) one: Option<BladeRow>,
    /// Blades first, then pens, then what FlatCraft cannot use.
    pub(crate) list: Vec<Line>,
    /// "Which blade is in your ...?", while it is open.
    question: Option<BladeQuestion>,
    /// The blade in the machine while nobody said which one it is.
    pick: Option<ToPick>,
    /// The plotter steers the knife itself.
    firmware: bool,
    /// The plotter sets the depth of the blade itself.
    no_caps: bool,
    /// A blade has a numbered cap only when the person says so.
    cap_if_said: bool,
    speed_range: [u8; 2],
    force_range: [u8; 2],
}

/// The Blade row of a machine without a list.
#[derive(Debug)]
pub(crate) struct BladeRow {
    /// The blade ids and names the machine file lists; the first one is
    /// what a machine that never picked one has. One blade without a name
    /// without a machine file.
    pub(crate) options: Vec<(String, String)>,
    /// The blade in the machine.
    pub(crate) current: String,
    /// The metres since the new-blade mark and the day of the mark.
    pub(crate) since: Option<(f64, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LineKind {
    Blade,
    Pen,
    Newer,
    Damaged,
}

/// A tool of the list.
#[derive(Debug)]
pub(crate) struct Line {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) kind: LineKind,
    /// Of a blade: its own offset, else the preset's.
    offset: f64,
    own_offset: bool,
    /// Of a blade: it has a cap with numbers.
    cap: bool,
    speed: Option<u8>,
    force: Option<u8>,
    in_machine: bool,
    /// The only blade of the list.
    last_blade: bool,
    /// Of the picked blade: the metres since it was new, and the day.
    pub(crate) since: Option<(f64, String)>,
}

/// The offset a blade without one of its own cuts with on `preset`.
fn preset_offset(preset: &PlotterProfile) -> f64 {
    match preset.knife_compensation {
        KnifeCompensation::Host { offset_mm, .. } => offset_mm,
        _ => preset.blade_offset_mm,
    }
}

/// The tools of `m`, whose preset is `preset`, without the metres.
pub(crate) fn read(
    s: &Session,
    m: &Machine,
    preset: &PlotterProfile,
    why: Option<&'static str>,
) -> ToolsRow {
    let holds = m.holds().and_then(|h| h.id);
    let blades = m.tools.iter().filter(|t| t.is_blade()).count();
    let line = |t: &MachineTool| {
        let kind = if t.is_blade() {
            LineKind::Blade
        } else if t.is_pen() {
            LineKind::Pen
        } else if t.needs_newer() {
            LineKind::Newer
        } else {
            LineKind::Damaged
        };
        let (speed, force) = t.pen_values(preset);
        Line {
            id: t.id.clone(),
            name: if t.name.is_empty() {
                DAMAGED_NAME.to_string()
            } else {
                t.name.clone()
            },
            kind,
            offset: t.offset_mm.unwrap_or_else(|| preset_offset(preset)),
            own_offset: t.offset_mm.is_some(),
            cap: t.is_blade() && s.has_numbered_cap(m, t),
            speed,
            force,
            in_machine: t.is_known() && holds.as_deref() == Some(t.id.as_str()),
            last_blade: t.is_blade() && blades == 1,
            since: None,
        }
    };
    let mut list: Vec<Line> = m.tools.iter().map(line).collect();
    list.sort_by_key(|l| match l.kind {
        LineKind::Blade => 0,
        LineKind::Pen => 1,
        LineKind::Newer => 2,
        LineKind::Damaged => 3,
    });
    let one = m.tools.is_empty().then(|| one_blade(s, m));
    ToolsRow {
        why,
        one,
        list,
        question: s.blade_question(&m.id),
        pick: m
            .blade_tool()
            .filter(|_| s.blade_to_pick(m))
            .map(|t| ToPick {
                tool: t.id.clone(),
                angle_deg: t.angle_deg,
                blades: Blades::of(s, &m.profile_id),
            }),
        firmware: matches!(
            preset.knife_compensation,
            KnifeCompensation::Firmware { .. }
        ),
        no_caps: preset.capabilities.auto_blade,
        cap_if_said: flatcraft_engine::materials::caps_only_if_said(preset),
        speed_range: preset.speed_range,
        force_range: preset.force_range,
    }
}

/// A blade to pick from the list of blades.
#[derive(Debug)]
struct ToPick {
    /// Its id in the list of tools.
    tool: String,
    /// The angle somebody said, without the offset for it.
    angle_deg: Option<f64>,
    blades: Blades,
}

fn one_blade(s: &Session, m: &Machine) -> BladeRow {
    let file = flatcraft_engine::materials::material_machine_of(&s.profiles, &m.profile_id)
        .and_then(|model| s.materials.data.machine(&model));
    let name = |id: &str| {
        s.materials
            .data
            .blade(id)
            .map_or_else(|| id.to_string(), |b| b.name.clone())
    };
    match file {
        Some(file) => BladeRow {
            options: file.blades.iter().map(|b| (b.clone(), name(b))).collect(),
            current: m.blade_of(file),
            since: None,
        },
        None => BladeRow {
            options: vec![(String::new(), "First blade".to_string())],
            current: String::new(),
            since: None,
        },
    }
}

// ---------------------------------------------------------------- state

/// What is typed into the fields of the picked tool.
#[derive(Debug, Default)]
pub(crate) struct Edit {
    /// The machine and the tool the texts are of.
    of: Option<(MachineId, String)>,
    name: String,
    offset: String,
    speed: String,
    force: String,
    /// Why the value typed and stored with Enter was refused. It shows
    /// under its field, which keeps the keys.
    pub(crate) error: Option<(ToolField, String)>,
    /// Give that field the keys again in the next frame.
    pub(crate) refocus: Option<ToolField>,
    /// The field typed into and not stored yet, and what it showed then.
    typed: Option<(ToolField, String)>,
    /// Open the list of blades in the next frame.
    pub(crate) open_blades: bool,
    /// Half of the offset that was just stored, when that looks like the
    /// size of the blade.
    half: Option<f64>,
    /// The angle picked in the list for the blade in the machine, while its
    /// offset is still to type: no blade file names one here.
    angle: Option<f64>,
}

/// The list of blades of the picked tool, and the one of the dialog.
fn blades_id(dialog: bool) -> egui::Id {
    egui::Id::unique(("flatcraft-blade-picker", dialog))
}

fn field_id(field: ToolField) -> egui::Id {
    egui::Id::unique(("flatcraft-tool-field", field as u8))
}

/// Offsets and angles as the fields show them.
pub(crate) fn millimetres(v: f64) -> String {
    calc::Number::new(Field::new(NumKind::Length))
        .decimals(0, 3)
        .show(v)
}

impl Edit {
    fn text(&mut self, field: ToolField) -> &mut String {
        match field {
            ToolField::Offset => &mut self.offset,
            ToolField::Speed => &mut self.speed,
            ToolField::Force => &mut self.force,
            _ => &mut self.name,
        }
    }

    /// Takes over what the tool `line` of `machine` has, for every field
    /// that is not being typed into.
    fn settle(&mut self, ctx: &egui::Context, machine: &MachineId, line: &Line) {
        let of = Some((machine.clone(), line.id.clone()));
        if self.of != of {
            *self = Edit {
                of,
                ..Edit::default()
            };
        }
        let typing = |f: ToolField| {
            let id = field_id(f);
            ctx.memory(|m| m.has_focus(id) || m.had_focus_last_frame(id))
        };
        let refused = self.error.as_ref().map(|(f, _)| *f);
        // A field left by a click into a later one has not stored yet.
        let typed = self.typed.as_ref().map(|(f, _)| *f);
        let free = |f: ToolField| !typing(f) && refused != Some(f) && typed != Some(f);
        if free(ToolField::Name) {
            self.name.clone_from(&line.name);
        }
        if free(ToolField::Offset) {
            self.offset = millimetres(line.offset);
        }
        if free(ToolField::Speed) {
            self.speed = line.speed.map(|v| v.to_string()).unwrap_or_default();
        }
        if free(ToolField::Force) {
            self.force = line.force.map(|v| v.to_string()).unwrap_or_default();
        }
    }
}

/// The value `text` typed for `field` as a change of a tool, or why it is
/// none.
fn change_of(field: ToolField, text: &str) -> Result<ToolChange, String> {
    let number = |f: Field| f.eval(text, None).map_err(|e| e.message);
    let whole = || {
        let v = number(Field::plain().integer())?;
        Ok::<u8, String>(v.clamp(0.0, 255.0) as u8)
    };
    Ok(match field {
        ToolField::Offset => ToolChange::Offset(number(Field::new(NumKind::Length))?),
        ToolField::Speed => ToolChange::Speed(whole()?),
        ToolField::Force => ToolChange::Force(whole()?),
        _ => ToolChange::Name(text.to_string()),
    })
}

// ---------------------------------------------------------------- the tab

/// The blade or the tools of the picked machine.
pub(crate) fn ui(
    ui: &mut Ui,
    t: &Tokens,
    st: &mut manage::ManageState,
    machine: &MachineId,
    row: &ToolsRow,
    out: &mut Vec<Do>,
) {
    match &row.one {
        Some(one) => {
            blade_ui(ui, t, machine, (one, row), out);
            question_ui(ui, t, row, out);
        }
        None => list_ui(ui, t, st, machine, row, out),
    }
}

/// The card "Which blade is in your ...?" under the blade or the list.
fn question_ui(ui: &mut Ui, t: &Tokens, row: &ToolsRow, out: &mut Vec<Do>) {
    let Some(q) = &row.question else {
        return;
    };
    ui.add_space(metrics::SPACE_4);
    ui.horizontal_top(|ui| {
        manage::label(ui, t, "");
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width().min(metrics::SMALL_DIALOG_W));
            if let Some(answer) = blade_question::show(ui, t, q, row.why) {
                out.push(Do::Blade(q.machine.clone(), answer));
            }
        });
    });
}

/// The button "Add tool...".
fn add_button(ui: &mut Ui, machine: &MachineId, why: Option<&str>, out: &mut Vec<Do>) {
    let r = ui.add_enabled(why.is_none(), egui::Button::new(ADD));
    card(&r, ADD, ADD_HINT, why, false);
    if r.clicked() {
        out.push(Do::OpenAddTool(machine.clone()));
    }
}

fn metres_line(ui: &mut Ui, t: &Tokens, since: Option<&(f64, String)>) {
    let line = match since {
        Some((m, day)) => manage::blade_line(*m, day),
        None => manage::NO_NEW_BLADE.to_string(),
    };
    ui.add(egui::Label::new(RichText::new(line).color(t.text_dim)).wrap());
}

/// The Blade row: the blade (a combo with two or more, else its name),
/// "I put in a new blade", the metres since, the box for a numbered cap where
/// a blade has none by itself, and "Add tool...".
fn blade_ui(
    ui: &mut Ui,
    t: &Tokens,
    machine: &MachineId,
    (b, row): (&BladeRow, &ToolsRow),
    out: &mut Vec<Do>,
) {
    let why = row.why;
    ui.horizontal_top(|ui| {
        manage::label(ui, t, manage::BLADE);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
            let shown = b
                .options
                .iter()
                .find(|(id, _)| *id == b.current)
                .map_or(b.current.as_str(), |(_, n)| n.as_str());
            if b.options.len() > 1 {
                let r = ui
                    .add_enabled_ui(why.is_none(), |ui| {
                        egui::ComboBox::from_id_salt(("flatcraft-manage-blade", &machine.0))
                            .selected_text(shown)
                            .width(metrics::SETTINGS_COMBO_WIDTH)
                            .show_ui(ui, |ui| {
                                for (id, name) in &b.options {
                                    let on = *id == b.current;
                                    if ui.selectable_label(on, name).clicked() && !on {
                                        out.push(Do::PickBlade(machine.clone(), id.clone()));
                                    }
                                }
                            })
                            .response
                    })
                    .inner;
                set_name(ui, &r, manage::BLADE);
                card(&r, manage::BLADE, manage::BLADE_PICK_HINT, why, false);
            } else {
                let text =
                    egui::Label::new(RichText::new(shown).color(t.text)).sense(Sense::hover());
                let r = manage::text_value(ui, |ui| ui.add(text));
                card(&r, manage::BLADE, manage::BLADE_HINT, why, false);
            }
            let r = ui.add_enabled(why.is_none(), egui::Button::new(manage::NEW_BLADE));
            card(&r, manage::NEW_BLADE, manage::NEW_BLADE_HINT, why, false);
            if r.clicked() {
                out.push(Do::NewBlade(machine.clone(), None));
            }
            metres_line(ui, t, b.since.as_ref());
            if row.cap_if_said {
                // The tick puts the blade on a list, which has the box too.
                let mut cap = false;
                if cap_choice(ui, &mut cap, why, row.no_caps) {
                    out.push(Do::CapOfTheBlade(machine.clone()));
                }
            }
            ui.add_space(metrics::ROW_GAP);
            add_button(ui, machine, why, out);
        });
    });
}

/// The list of tools and the values of the picked one.
fn list_ui(
    ui: &mut Ui,
    t: &Tokens,
    st: &mut manage::ManageState,
    machine: &MachineId,
    row: &ToolsRow,
    out: &mut Vec<Do>,
) {
    let picked = (st.tool.as_ref())
        .filter(|(m, _)| m == machine)
        .and_then(|(_, id)| row.list.iter().find(|l| &l.id == id));
    ui.horizontal_top(|ui| {
        manage::label(ui, t, TOOLS);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, line) in row.list.iter().enumerate() {
                let on = picked.is_some_and(|p| p.id == line.id);
                if tool_line(ui, t, (machine, i), line, on) {
                    out.push(Do::SelectTool(machine.clone(), line.id.clone()));
                }
            }
            if row.list.iter().all(|l| !l.in_machine) {
                ui.add(egui::Label::new(RichText::new(NOT_LISTED).color(t.text_dim)).wrap());
            }
            ui.add_space(metrics::ROW_GAP);
            add_button(ui, machine, row.why, out);
        });
    });
    question_ui(ui, t, row, out);
    if let Some(line) = picked {
        details(ui, t, &mut st.edit, machine, row, line, out);
    }
}

/// The choice whether a blade has a cap with numbers. `why` dims it.
/// `no_caps`: the plotter sets the depth itself, and nobody turns a cap.
/// True when it was changed.
fn cap_choice(ui: &mut Ui, on: &mut bool, why: Option<&str>, no_caps: bool) -> bool {
    let why = why.or(no_caps.then_some(NO_CAPS));
    let mut shown = *on && !no_caps;
    let r = ui
        .add_enabled_ui(why.is_none(), |ui| ui.checkbox(&mut shown, CAP))
        .inner;
    card(&r, CAP, CAP_HINT, why, false);
    if r.changed() {
        *on = shown;
    }
    r.changed()
}

/// One tool in the list: its name, and whether it is in. True when it was
/// clicked.
fn tool_line(ui: &mut Ui, t: &Tokens, key: (&MachineId, usize), line: &Line, on: bool) -> bool {
    let usable = matches!(line.kind, LineKind::Blade | LineKind::Pen);
    let size = vec2(metrics::SETTINGS_COMBO_WIDTH, metrics::CONTROL);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let resp = ui
        .add_enabled_ui(usable, |ui| {
            let sense = if usable {
                Sense::click()
            } else {
                Sense::hover()
            };
            ui.interact(
                rect,
                egui::Id::unique(("flatcraft-tool-row", &key.0.0, key.1)),
                sense,
            )
        })
        .inner;
    let name = if line.in_machine {
        format!("{}, {IN_MACHINE}", line.name)
    } else {
        line.name.clone()
    };
    resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, usable, on, &name));
    let fill = if on {
        t.accent_machines.gamma_multiply(0.25)
    } else if resp.hovered() && usable || resp.has_focus() {
        t.surface
    } else {
        Color32::TRANSPARENT
    };
    // The fill reaches past the text on both sides, so the names stand on
    // the line of the other values.
    let back = rect.expand2(vec2(metrics::SPACE_4, 0.0));
    ui.painter().rect_filled(back, t.radius, fill);
    let mut right = rect.right();
    if line.in_machine {
        let mark =
            ui.painter()
                .layout_no_wrap(IN_MACHINE.to_string(), metrics::secondary(), t.text_dim);
        right -= mark.size().x;
        let at = Pos2::new(right, rect.center().y - mark.size().y / 2.0);
        ui.painter().galley(at, mark, t.text_dim);
        right -= metrics::SPACE_8;
    }
    let ink = if usable { t.text } else { t.text_dim };
    let mut job = egui::text::LayoutJob::simple_singleline(line.name.clone(), metrics::body(), ink);
    job.wrap = egui::text::TextWrapping::truncate_at_width(right - rect.left());
    let galley = ui.painter().layout_job(job);
    let at = Rect::from_min_size(
        Pos2::new(rect.left(), rect.center().y - galley.size().y / 2.0),
        galley.size(),
    );
    ui.painter().galley(at.min, galley, ink);
    let (text, why) = match line.kind {
        LineKind::Blade | LineKind::Pen => (ROW_HINT, None),
        LineKind::Newer => (NEWER_HINT, Some(NEEDS_NEWER)),
        LineKind::Damaged => (DAMAGED_HINT, Some(DAMAGED_WHY)),
    };
    card(&resp, &line.name, text, why, false);
    resp.clicked()
}

/// One field of the picked tool, with the reason under it when its value
/// was refused.
#[allow(clippy::too_many_arguments)]
fn value_row(
    ui: &mut Ui,
    t: &Tokens,
    edit: &mut Edit,
    field: ToolField,
    (label, name, hint): (&str, &str, &str),
    why: Option<&str>,
    stored: &str,
    // Enter stores the value that is shown too: it is not the tool's own yet.
    confirms: bool,
    send: impl FnOnce(String, bool),
) {
    ui.horizontal_top(|ui| {
        manage::label(ui, t, label);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
            let id = field_id(field);
            if edit.refocus == Some(field) {
                edit.refocus = None;
                ui.memory_mut(|m| m.request_focus(id));
            }
            let text = edit.text(field);
            let r = ui.add_enabled(
                why.is_none(),
                egui::TextEdit::singleline(text)
                    .id(id)
                    .desired_width(metrics::SETTINGS_COMBO_WIDTH),
            );
            set_name(ui, &r, name);
            card(&r, label, hint, why, false);
            let mine = edit.typed.as_ref().is_some_and(|(f, _)| *f == field);
            if why.is_some() {
                // A field that a job just dimmed stores nothing half typed.
                if mine {
                    edit.typed = None;
                }
            } else {
                if r.changed() {
                    edit.typed = Some((field, stored.to_string()));
                }
                if r.lost_focus() {
                    let enter = ui.input(|i| i.key_pressed(Key::Enter));
                    let text = edit.text(field);
                    if ui.input(|i| i.key_pressed(Key::Escape)) {
                        // Escape puts the stored value back.
                        text.clear();
                        text.push_str(stored);
                        edit.error = None;
                        edit.typed = None;
                    } else if text != stored || confirms && enter {
                        send(text.clone(), enter);
                    } else {
                        edit.error = None;
                        edit.typed = None;
                    }
                }
            }
            if let Some((_, e)) = edit.error.as_ref().filter(|(f, _)| *f == field) {
                ui.add(egui::Label::new(RichText::new(e).color(t.warn_text)).wrap());
            }
        });
    });
}

/// The values of the picked tool `line` and what can be done with it.
fn details(
    ui: &mut Ui,
    t: &Tokens,
    edit: &mut Edit,
    machine: &MachineId,
    row: &ToolsRow,
    line: &Line,
    out: &mut Vec<Do>,
) {
    let why = row.why;
    edit.settle(ui.ctx(), machine, line);
    ui.add_space(metrics::SPACE_8);
    ui.add(
        egui::Label::new(
            RichText::new(&line.name)
                .font(metrics::subsection_title())
                .color(t.text),
        )
        .truncate(),
    );
    if let Some(pick) = row.pick.as_ref().filter(|p| p.tool == line.id) {
        let open = std::mem::take(&mut edit.open_blades) && why.is_none();
        ui.horizontal_top(|ui| {
            manage::label(ui, t, manage::BLADE);
            let size = vec2(metrics::SETTINGS_COMBO_WIDTH, metrics::CONTROL);
            let layout = Layout::top_down(Align::Min);
            ui.allocate_ui_with_layout(size, layout, |ui| {
                ui.add_enabled_ui(why.is_none(), |ui| {
                    let id = blades_id(false);
                    let angle = edit.angle.or(pick.angle_deg);
                    let label = angle.map_or(NOT_SAID.to_string(), blade_name);
                    let now = angle.map(Pick::Angle);
                    let (r, picked) =
                        blade_picker::show(ui, id, &label, &pick.blades, now.as_ref(), open);
                    set_name(ui, &r, manage::BLADE);
                    card(&r, manage::BLADE, blade_picker::FIELD_CARD, why, false);
                    if let Some(picked) = picked {
                        out.push(Do::PickNamed(machine.clone(), picked));
                    }
                });
            });
        });
    }
    let half = (edit.half).filter(|h| why.is_none() && line.offset == h * 2.0);
    let asks = row.question.is_some() || edit.angle.is_some();
    let mut field = |ui: &mut Ui,
                     field: ToolField,
                     texts: (&str, &str, &str),
                     stored: String,
                     out: &mut Vec<Do>| {
        let confirms = field == ToolField::Offset && !line.own_offset && asks;
        value_row(
            ui,
            t,
            edit,
            field,
            texts,
            why,
            &stored,
            confirms,
            |text, enter| {
                out.push(Do::ChangeTool(
                    machine.clone(),
                    line.id.clone(),
                    field,
                    text,
                    enter,
                ));
            },
        );
    };
    let name = (NAME, TOOL_NAME, NAME_HINT);
    field(ui, ToolField::Name, name, line.name.clone(), out);
    let is_blade = line.kind == LineKind::Blade;
    if is_blade {
        let mut hint = OFFSET_HINT.to_string();
        let preset = (!line.own_offset).then_some(PRESET_HINT);
        let firmware = row.firmware.then_some(FIRMWARE_OFFSET);
        for more in preset.into_iter().chain(firmware) {
            hint = crate::ui::groups::with_note(&hint, &format!(" {more}"));
        }
        let offset = (OFFSET, OFFSET, hint.as_str());
        let stored = millimetres(line.offset);
        field(ui, ToolField::Offset, offset, stored, out);
        if let Some(half) = half {
            ui.horizontal_top(|ui| {
                manage::label(ui, t, "");
                ui.vertical(|ui| {
                    if blade_picker::size_hint(ui, t, half) {
                        let (machine, tool) = (machine.clone(), line.id.clone());
                        let half = millimetres(half);
                        let field = ToolField::Offset;
                        out.push(Do::ChangeTool(machine, tool, field, half, false));
                    }
                });
            });
        }
        ui.horizontal_top(|ui| {
            manage::label(ui, t, "");
            let mut cap = line.cap;
            if cap_choice(ui, &mut cap, why, row.no_caps) {
                out.push(Do::SetCap(machine.clone(), line.id.clone(), cap));
            }
        });
    } else {
        let [lo, hi] = row.speed_range;
        let hint =
            crate::ui::groups::with_note(SPEED_HINT, &format!(" It goes from {lo} to {hi} here."));
        let stored = line.speed.map(|v| v.to_string()).unwrap_or_default();
        field(ui, ToolField::Speed, (SPEED, SPEED, &hint), stored, out);
        let [lo, hi] = row.force_range;
        let hint =
            crate::ui::groups::with_note(FORCE_HINT, &format!(" It goes from {lo} to {hi} here."));
        let stored = line.force.map(|v| v.to_string()).unwrap_or_default();
        field(ui, ToolField::Force, (FORCE, FORCE, &hint), stored, out);
    }
    ui.horizontal_top(|ui| {
        manage::label(ui, t, "");
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::ROW_GAP;
            ui.horizontal_wrapped(|ui| {
                let off = why.or(line.in_machine.then_some(ALREADY_IN));
                let r = ui.add_enabled(off.is_none(), egui::Button::new(PUT_IN));
                card(&r, PUT_IN, PUT_IN_HINT, off, false);
                if r.clicked() {
                    out.push(Do::PickBlade(machine.clone(), line.id.clone()));
                }
                if is_blade {
                    let r = ui.add_enabled(why.is_none(), egui::Button::new(NEW_HERE));
                    card(&r, NEW_HERE, manage::NEW_BLADE_HINT, why, false);
                    if r.clicked() {
                        out.push(Do::NewBlade(machine.clone(), Some(line.id.clone())));
                    }
                }
            });
            if is_blade {
                metres_line(ui, t, line.since.as_ref());
            }
            let off = why.or(line.last_blade.then_some(LAST_STAYS));
            let r = ui.add_enabled(off.is_none(), egui::Button::new(REMOVE));
            card(&r, REMOVE, REMOVE_HINT, off, false);
            if r.clicked() {
                out.push(Do::RemoveTool(machine.clone(), line.id.clone()));
            }
        });
    });
    // Apart from the rows of the machine that follow.
    ui.add_space(metrics::SPACE_8);
}

// ---------------------------------------------------------------- dialog

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NewKind {
    Blade,
    Pen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Angle {
    A45,
    A60,
    Other,
    /// Only for the blade that is there.
    Unknown,
}

impl Angle {
    fn degrees(self, other: &str) -> Option<f64> {
        match self {
            Angle::A45 => Some(45.0),
            Angle::A60 => Some(60.0),
            Angle::Other => Field::new(NumKind::Angle).eval(other, None).ok(),
            Angle::Unknown => None,
        }
    }
}

/// The open "Add a tool" dialog.
#[derive(Debug)]
pub(crate) struct AddTool {
    machine: MachineId,
    kind: NewKind,
    /// The id of the blade picked by name; then `angle` says nothing.
    named: Option<String>,
    angle: Angle,
    other: String,
    offset: String,
    offset_typed: bool,
    /// The new blade has a cap with numbers.
    cap: bool,
    name: String,
    name_typed: bool,
    speed: String,
    force: String,
    /// The blade that is there, asked with the first added blade.
    first: Angle,
    first_other: String,
    /// Why the last Add was refused, until something is changed.
    refused: Option<String>,
}

impl AddTool {
    fn new(machine: MachineId, preset: &PlotterProfile) -> Self {
        let within = |v: u8, [lo, hi]: [u8; 2]| v.clamp(lo, hi.max(lo)).to_string();
        Self {
            machine,
            kind: NewKind::Blade,
            named: None,
            angle: Angle::A60,
            other: String::new(),
            offset: String::new(),
            offset_typed: false,
            cap: false,
            name: String::new(),
            name_typed: false,
            speed: within(PEN_SPEED, preset.speed_range),
            force: within(PEN_FORCE, preset.force_range),
            first: Angle::Unknown,
            first_other: String::new(),
            refused: None,
        }
    }

    /// The angle of the blade that is there, as [`Session::add_tool`] takes
    /// it.
    fn first_angle(&self, asks: bool) -> Option<f64> {
        (asks && self.kind == NewKind::Blade)
            .then(|| self.first.degrees(&self.first_other))
            .flatten()
    }

    /// Takes over what was picked in the list of blades.
    fn pick(&mut self, picked: Pick) {
        self.named = None;
        match picked {
            Pick::Angle(45.0) => self.angle = Angle::A45,
            Pick::Angle(_) => self.angle = Angle::A60,
            Pick::Other => self.angle = Angle::Other,
            Pick::Named(id) => {
                self.named = Some(id);
                // A value typed for another blade is not the one of this.
                self.offset_typed = false;
            }
        }
    }

    /// What is picked in that list.
    fn picked(&self) -> Pick {
        match (&self.named, self.angle) {
            (Some(id), _) => Pick::Named(id.clone()),
            (None, Angle::A45) => Pick::Angle(45.0),
            (None, Angle::A60) => Pick::Angle(60.0),
            (None, _) => Pick::Other,
        }
    }

    /// What would be added, or which value is not right.
    fn tool(&self, asks: bool) -> Result<NewTool, (ToolField, String)> {
        let number = |f: Field, text: &str, field, empty: &str| {
            if text.trim().is_empty() {
                return Err((field, empty.to_string()));
            }
            f.eval(text, None).map_err(|e| (field, e.message))
        };
        let angle_of = |angle: Angle, other: &str, field| match angle {
            Angle::Other => number(
                Field::new(NumKind::Angle),
                other,
                field,
                "Type the angle of the blade, in degrees.",
            ),
            _ => Ok(angle.degrees(other).unwrap_or_default()),
        };
        if asks && self.kind == NewKind::Blade && self.first == Angle::Other {
            angle_of(self.first, &self.first_other, ToolField::FirstAngle)?;
        }
        let name = self.name.clone();
        let offset = || {
            let empty = "Type the offset of the blade, in millimetres.";
            let field = Field::new(NumKind::Length);
            number(field, &self.offset, ToolField::Offset, empty)
        };
        Ok(match (self.kind, &self.named) {
            (NewKind::Blade, Some(blade)) => NewTool::Named {
                blade: blade.clone(),
                offset_mm: offset()?,
                numbered_cap: self.cap,
                name,
            },
            (NewKind::Blade, None) => NewTool::Blade {
                numbered_cap: self.cap,
                angle_deg: angle_of(self.angle, &self.other, ToolField::Angle)?,
                offset_mm: offset()?,
                name,
            },
            (NewKind::Pen, _) => {
                let whole = |text: &str, field, empty| {
                    let v = number(Field::plain().integer(), text, field, empty)?;
                    Ok(v.clamp(0.0, 255.0) as u8)
                };
                NewTool::Pen {
                    name,
                    speed: whole(&self.speed, ToolField::Speed, "Type the speed of the pen.")?,
                    force: whole(&self.force, ToolField::Force, "Type the force of the pen.")?,
                }
            }
        })
    }

    /// Why it cannot be added.
    fn problem(&self, s: &Session, asks: bool) -> Option<(ToolField, String)> {
        match self.tool(asks) {
            Ok(new) => s.new_tool_problem(&self.machine, &new, self.first_angle(asks)),
            Err(why) => Some(why),
        }
    }
}

/// The label column of the dialog.
const LABEL_W: f32 = metrics::LABEL_MIN + metrics::SPACE_16;

fn dialog_label(ui: &mut Ui, t: &Tokens, text: &str) {
    let (rect, _) = ui.allocate_exact_size(vec2(LABEL_W, metrics::CONTROL), Sense::hover());
    ui.painter().text(
        rect.left_center(),
        egui::Align2::LEFT_CENTER,
        text,
        metrics::body(),
        t.text_dim,
    );
}

/// A row of choices. An Enter on a focused one picks it and is used up:
/// it does not press the dialog's button too.
fn choices<T: Copy + PartialEq>(
    ui: &mut Ui,
    t: &Tokens,
    (name, hint): (&str, &str),
    value: &mut T,
    options: &[(T, &str)],
) {
    if settings_window::segments(ui, t, name, hint, value, options, None) {
        ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
    }
}

/// A field of the dialog, and the reason under it when its value is not
/// right.
#[allow(clippy::too_many_arguments)]
fn dialog_field(
    ui: &mut Ui,
    t: &Tokens,
    (label, name, hint): (&str, &str, &str),
    text: &mut String,
    field: ToolField,
    problem: Option<&(ToolField, String)>,
) -> bool {
    let mut typed = false;
    ui.horizontal_top(|ui| {
        dialog_label(ui, t, label);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
            let r = ui.add(
                egui::TextEdit::singleline(text)
                    .id(egui::Id::unique(("flatcraft-add-tool", field as u8)))
                    .desired_width(f32::INFINITY),
            );
            set_name(ui, &r, name);
            // A field under its choice has no label beside it.
            let title = if label.is_empty() { name } else { label };
            card(&r, title, hint, None, false);
            typed = r.changed();
            if let Some((_, why)) = problem.filter(|(f, _)| *f == field) {
                ui.add(egui::Label::new(RichText::new(why).color(t.warn_text)).wrap());
            }
        });
    });
    typed
}

/// A quiet line under a field of the dialog, in the column of the fields.
fn under_field(ui: &mut Ui, t: &Tokens, text: &str) {
    ui.horizontal_top(|ui| {
        ui.allocate_exact_size(vec2(LABEL_W, 0.0), Sense::hover());
        let text = RichText::new(text)
            .font(metrics::secondary())
            .color(t.text_dim);
        ui.add(egui::Label::new(text).wrap());
    });
}

/// How the angle is counted, under its field, with an X that hides it for
/// good.
fn angle_line(ui: &mut Ui, t: &Tokens) {
    if blocks::tip_hidden(ui.ctx(), ANGLE_TIP) {
        return;
    }
    // Under the whole row, not only under the field: the line is long, and
    // in the field's column it stands six lines high.
    let font = metrics::secondary();
    let row = ui.fonts_mut(|f| f.row_height(&font));
    ui.horizontal_top(|ui| {
        let w = ui.available_width() - blocks::HIDE_TIP_TARGET - metrics::SPACE_8;
        ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
            // Its first line level with the X.
            ui.add_space((blocks::HIDE_TIP_TARGET - row) / 2.0);
            let text = RichText::new(COUNT_ANGLE).font(font).color(t.text_dim);
            ui.add(egui::Label::new(text).wrap());
        });
        if blocks::hide_tip_button(ui, t) {
            blocks::hide_tip(ui.ctx(), ANGLE_TIP);
        }
    });
}

/// The list of blades in the dialog.
fn pick_ui(ui: &mut Ui, d: &mut AddTool, blades: &Blades) {
    let now = d.picked();
    let label = match &now {
        Pick::Named(id) => blades.get(id).map_or_else(String::new, |b| b.name.clone()),
        Pick::Angle(deg) => blade_name(*deg),
        Pick::Other => blade_picker::OTHER.to_string(),
    };
    let (r, picked) = blade_picker::show(ui, blades_id(true), &label, blades, Some(&now), false);
    set_name(ui, &r, manage::BLADE);
    card(&r, manage::BLADE, blade_picker::FIELD_CARD, None, false);
    if let Some(picked) = picked {
        if picked == Pick::Other {
            let angle = egui::Id::unique(("flatcraft-add-tool", ToolField::Angle as u8));
            ui.memory_mut(|m| m.request_focus(angle));
        }
        d.pick(picked);
    }
}

/// The content of the dialog. Returns why the tool cannot be added.
fn dialog_content(
    ui: &mut Ui,
    t: &Tokens,
    d: &mut AddTool,
    session: &Session,
    asks: bool,
) -> Option<String> {
    ui.spacing_mut().item_spacing = vec2(metrics::SPACE_8, metrics::ROW_GAP);
    ui.add_space(metrics::SPACE_4);
    let before = d.problem(session, asks);
    let asked = d.tool(asks);
    let kinds = [(NewKind::Blade, "Blade"), (NewKind::Pen, "Pen")];
    let angles = [
        (Angle::A45, "45°"),
        (Angle::A60, "60°"),
        (Angle::Other, OTHER),
    ];
    if asks && d.kind == NewKind::Blade {
        ui.label(RichText::new(FIRST_ROW).color(t.text_dim));
        let first = [angles[0], angles[1], angles[2], (Angle::Unknown, UNKNOWN)];
        choices(ui, t, (FIRST_ROW, FIRST_HINT), &mut d.first, &first);
        if d.first == Angle::Other {
            dialog_field(
                ui,
                t,
                (ANGLE, FIRST_ANGLE_FIELD, ANGLE_FIELD_HINT),
                &mut d.first_other,
                ToolField::FirstAngle,
                before.as_ref(),
            );
            angle_line(ui, t);
        }
        ui.add_space(metrics::SPACE_8);
    }
    ui.horizontal(|ui| {
        dialog_label(ui, t, KIND);
        choices(ui, t, (KIND, KIND_HINT), &mut d.kind, &kinds);
    });
    let base = match d.kind {
        NewKind::Blade => {
            let preset = (session.machines.get(&d.machine)).map(|m| m.profile_id.clone());
            let plotter = (preset.as_ref()).and_then(|p| session.profiles.plotter(p).ok());
            let steers = (plotter.as_ref())
                .is_some_and(|p| matches!(p.knife_compensation, KnifeCompensation::Host { .. }));
            if let Some(preset) = preset.as_ref().filter(|_| steers) {
                ui.horizontal(|ui| {
                    dialog_label(ui, t, manage::BLADE);
                    pick_ui(ui, d, &Blades::of(session, preset));
                });
            } else {
                ui.horizontal(|ui| {
                    dialog_label(ui, t, ANGLE);
                    choices(ui, t, (ANGLE, ANGLE_HINT), &mut d.angle, &angles);
                });
            }
            let by_name = (d.named.as_ref()).and_then(|id| session.named_blade(id).ok());
            if d.named.is_none() && d.angle == Angle::Other {
                dialog_field(
                    ui,
                    t,
                    ("", ANGLE_FIELD, ANGLE_FIELD_HINT),
                    &mut d.other,
                    ToolField::Angle,
                    before.as_ref(),
                );
                // Once is enough: the field above says it already.
                if !(asks && d.first == Angle::Other) {
                    angle_line(ui, t);
                }
            }
            let angle = d.angle.degrees(&d.other);
            let named = match by_name {
                Some(b) => b.offset_mm,
                None => (angle.zip(preset.as_ref())).and_then(|(a, p)| session.named_offset(p, a)),
            };
            if !d.offset_typed {
                d.offset = match &named {
                    Some(mm) => millimetres(*mm),
                    None => (plotter.as_ref())
                        .map(|p| millimetres(preset_offset(p)))
                        .unwrap_or_default(),
                };
            }
            d.offset_typed |= dialog_field(
                ui,
                t,
                (OFFSET, OFFSET, OFFSET_HINT),
                &mut d.offset,
                ToolField::Offset,
                before.as_ref(),
            );
            // Nothing to add to a value the person typed, unless it looks
            // like the size of the blade.
            if !d.offset_typed {
                let line = named.map_or(LOOK_UP, |_| blade_question::PACKET);
                under_field(ui, t, line);
            } else if let Some(half) = (Field::new(NumKind::Length).eval(&d.offset, None).ok())
                .filter(|mm| by_name.and_then(|b| b.offset_mm) != Some(*mm))
                .zip(plotter.as_ref())
                .and_then(|(mm, p)| half_of_blade_size(p, mm))
            {
                ui.horizontal_top(|ui| {
                    ui.allocate_exact_size(vec2(LABEL_W, 0.0), Sense::hover());
                    ui.vertical(|ui| {
                        if blade_picker::size_hint(ui, t, half) {
                            d.offset = millimetres(half);
                        }
                    });
                });
            }
            let sets_itself = (plotter.as_ref()).is_some_and(|p| p.capabilities.auto_blade);
            ui.horizontal_top(|ui| {
                dialog_label(ui, t, "");
                if cap_choice(ui, &mut d.cap, None, sets_itself) {
                    // An Enter on it is used up, as on the other choices.
                    ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
                }
            });
            match by_name {
                Some(b) => Some(b.name.clone()),
                None => angle.map(blade_name),
            }
        }
        NewKind::Pen => Some("Pen".to_string()),
    };
    if !d.name_typed
        && let Some(base) = base
    {
        let for_blade = d.kind == NewKind::Blade;
        d.name = session.free_tool_name(&d.machine, &base, for_blade, d.first_angle(asks));
    }
    d.name_typed |= dialog_field(
        ui,
        t,
        (NAME, TOOL_NAME, NAME_HINT),
        &mut d.name,
        ToolField::Name,
        before.as_ref(),
    );
    if d.kind == NewKind::Pen {
        dialog_field(
            ui,
            t,
            (SPEED, SPEED, SPEED_HINT),
            &mut d.speed,
            ToolField::Speed,
            before.as_ref(),
        );
        dialog_field(
            ui,
            t,
            (FORCE, FORCE, FORCE_HINT),
            &mut d.force,
            ToolField::Force,
            before.as_ref(),
        );
    }
    let now = d.problem(session, asks);
    if d.tool(asks) != asked {
        d.refused = None;
    }
    // Not twice when a field says it already.
    let said = now.as_ref().map(|(_, why)| why);
    if let Some(why) = d.refused.as_ref().filter(|w| Some(*w) != said) {
        ui.add(egui::Label::new(RichText::new(why).color(t.warn_text)).wrap());
    }
    if now != before {
        // The line under its field shows in the next frame.
        ui.ctx().request_repaint();
    }
    now.map(|(_, why)| why)
}

impl FlatCraftApp {
    /// Opens "Add a tool" for `machine`.
    pub(crate) fn open_add_tool(&mut self, machine: &MachineId) {
        let preset = {
            let s = lock(&self.session);
            let m = s.machines.get(machine);
            m.and_then(|m| s.profiles.plotter(&m.profile_id).ok())
        };
        match preset {
            Some(p) => self.ui.manage.add_tool = Some(AddTool::new(machine.clone(), &p)),
            None => self.toast(Toast::error(manage::PRESET_GONE)),
        }
    }

    /// The "Add a tool" dialog, while it is open.
    pub(crate) fn add_tool_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.ui.manage.add_tool.take() else {
            return;
        };
        let t = self.tokens;
        let session = std::sync::Arc::clone(&self.session);
        let elsewhere = self.devices.elsewhere.contains(&d.machine);
        let (asks, why) = {
            let s = lock(&session);
            let Some(m) = s.machines.get(&d.machine) else {
                drop(s);
                self.toast(Toast::warning(MACHINE_GONE));
                return;
            };
            let runs = s.jobs.cutting_on(&d.machine) || elsewhere;
            (
                m.asks_first_blade(&s.materials.data),
                runs.then_some(flatcraft_engine::machine_tools::JOB_RUNS),
            )
        };
        let mut dialog = Dialog::new("flatcraft-add-tool", Kind::Info, DIALOG_TITLE);
        dialog.width = metrics::SMALL_DIALOG_W;
        // A click beside the open list closes the list and nothing else.
        let list_open = egui::Popup::is_id_open(ctx, blades_id(true));
        let answer = dialog
            .primary(DIALOG_ADD)
            .primary_hint(DIALOG_ADD_HINT)
            .cancel_hint(DIALOG_CANCEL_HINT)
            .show_with(ctx, &t, |ui| {
                let s = lock(&session);
                let problem = dialog_content(ui, &t, &mut d, &s, asks);
                why.map(str::to_string).or(problem)
            });
        match answer.filter(|_| !list_open) {
            None => self.ui.manage.add_tool = Some(d),
            Some(Answer::Primary) => {
                let done = d
                    .tool(asks)
                    .map_err(|(_, why)| why)
                    .and_then(|new| lock(&session).add_tool(&d.machine, new, d.first_angle(asks)));
                match done {
                    Ok(id) => self.ui.manage.tool = Some((d.machine, id)),
                    Err(e) => {
                        // Nothing typed is lost: the dialog stays.
                        d.refused = Some(e);
                        self.ui.manage.add_tool = Some(d);
                    }
                }
                ctx.request_repaint();
            }
            Some(_) => ctx.request_repaint(),
        }
    }

    /// Stores what was typed for `field` of `tool`. A refused one shows its
    /// reason under the field after Enter, else in a notice.
    pub(crate) fn change_tool(
        &mut self,
        machine: &MachineId,
        tool: &str,
        field: ToolField,
        text: &str,
        enter: bool,
    ) {
        let change = change_of(field, text);
        let done = match (change, self.waiting_angle(machine, tool)) {
            (Ok(ToolChange::Offset(offset_mm)), Some(angle_deg)) => {
                let picked = PickedBlade::Typed {
                    angle_deg,
                    offset_mm,
                };
                let done = lock(&self.session).pick_blade(machine, &picked);
                done.map(|set| {
                    self.ui.manage.edit.angle = None;
                    self.say_blade(machine, Ok(set));
                })
            }
            (Ok(change), _) => lock(&self.session).change_tool(machine, tool, change),
            (Err(why), _) => Err(why),
        };
        let half = (done.is_ok() && field == ToolField::Offset)
            .then(|| lock(&self.session).half_for_tool(machine, tool))
            .flatten();
        let edit = &mut self.ui.manage.edit;
        if field == ToolField::Offset {
            edit.half = half;
        }
        let shown = edit.of.as_ref() == Some(&(machine.clone(), tool.to_string()));
        match done {
            Ok(()) if shown => {
                edit.error = None;
                edit.typed = None;
            }
            Ok(()) => {}
            Err(why) if enter && shown => {
                edit.error = Some((field, why));
                edit.refocus = Some(field);
            }
            Err(why) => {
                if shown {
                    edit.error = None;
                    edit.typed = None;
                }
                self.toast(Toast::warning(format!("{why} The value stays as it was.")));
            }
        }
    }

    /// The angle that was picked for `tool` and waits for its offset, while
    /// nobody said which blade it is.
    fn waiting_angle(&self, machine: &MachineId, tool: &str) -> Option<f64> {
        let edit = &self.ui.manage.edit;
        let angle = edit.angle?;
        let s = lock(&self.session);
        let m = s.machines.get(machine)?;
        let here = edit.of.as_ref() == Some(&(machine.clone(), tool.to_string()))
            && m.blade_tool().is_some_and(|t| t.id == tool);
        (here && s.blade_to_pick(m)).then_some(angle)
    }

    /// Stores the value typed for a tool and not left yet: Machines is
    /// left, or the window closes. A job that cuts meanwhile has dimmed the
    /// field, so it stores nothing half typed.
    pub(crate) fn store_typed_tool(&mut self) {
        let edit = &mut self.ui.manage.edit;
        let (Some((field, shown)), Some((machine, tool))) = (edit.typed.take(), edit.of.clone())
        else {
            return;
        };
        let text = edit.text(field).clone();
        if text == shown {
            return;
        }
        let cuts = self.devices.elsewhere.contains(&machine)
            || lock(&self.session).jobs.cutting_on(&machine);
        if !cuts {
            self.change_tool(&machine, &tool, field, &text, false);
        }
    }

    /// Goes to the blade `tool` of `machine` in Machines, its offset ready
    /// to type.
    pub(crate) fn show_blade(&mut self, machine: &MachineId, tool: String) {
        self.show_machines();
        self.pick_machine_row(machine.clone());
        let m = &mut self.ui.manage;
        m.tab = super::Tab::Machine;
        m.scroll_to_pick = true;
        m.tool = Some((machine.clone(), tool.clone()));
        m.edit = Edit {
            of: Some((machine.clone(), tool)),
            refocus: Some(ToolField::Offset),
            ..Edit::default()
        };
    }

    /// Goes to the blade `tool` of `machine`, the list to pick it from open.
    pub(crate) fn show_blades(&mut self, machine: &MachineId, tool: String) {
        self.show_blade(machine, tool);
        let edit = &mut self.ui.manage.edit;
        edit.refocus = None;
        edit.open_blades = true;
    }

    /// Does what was picked in the list of blades of `machine`. A blade
    /// without a known offset leads to the field for it, and its angle waits
    /// until that is typed.
    pub(crate) fn pick_named(&mut self, machine: &MachineId, picked: Pick) {
        self.ui.manage.edit.angle = None;
        let picked = match picked {
            Pick::Named(id) => Some(PickedBlade::Named(id)),
            Pick::Angle(deg) => {
                let s = lock(&self.session);
                let m = s.machines.get(machine);
                let known = m.and_then(|m| s.named_offset(&m.profile_id, deg));
                drop(s);
                if known.is_none() {
                    self.ui.manage.edit.angle = Some(deg);
                }
                known.map(|_| PickedBlade::Angle(deg))
            }
            Pick::Other => None,
        };
        match picked {
            Some(picked) => self.pick_blade(machine, &picked),
            None => self.ui.manage.edit.refocus = Some(ToolField::Offset),
        }
    }

    /// Takes `tool` off the list of `machine`, with a notice that has an
    /// Undo.
    pub(crate) fn remove_tool(&mut self, machine: &MachineId, tool: &str) {
        let (done, name) = {
            let mut s = lock(&self.session);
            let name = s.machines.get(machine).map(|m| m.name.clone());
            (s.remove_tool(machine, tool), name.unwrap_or_default())
        };
        match done {
            Ok(was) => {
                self.ui.manage.tool = None;
                let card = back_card(&was.tool.name);
                let notice = removed_notice(&was.tool.name, &name);
                self.toast(Toast::info(notice).with_action(ToastAction::ToolBack {
                    machine: machine.clone(),
                    was: Box::new(was),
                    card,
                }));
            }
            Err(e) => self.toast(Toast::error(e)),
        }
    }

    /// The Undo of a removed tool, from the notice `toast`. A refusal keeps
    /// the button.
    pub(crate) fn put_tool_back(&mut self, toast: u64, machine: &MachineId, was: RemovedTool) {
        let id = was.tool.id.clone();
        let done = lock(&self.session).put_tool_back(machine, was);
        match done {
            Ok(()) => {
                self.ui.toasts.retain(|t| t.id != toast);
                self.ui.manage.tool = Some((machine.clone(), id));
            }
            Err(e) => self.toast(Toast::error(e)),
        }
    }
}
