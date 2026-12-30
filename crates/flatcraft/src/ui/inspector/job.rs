//! The Job panel: what this job uses. Machine and material (plotter, mat,
//! material and the test cut hint), the cut values (speed, force and
//! passes, with a change dot against the material), the order, and the
//! folded Weeding, Material tips and Advanced sections. Layout shows it
//! when nothing is selected (or the job line asks for it). The Prepare bar
//! shows the most used of its values and its lists the rest.

use egui::{Response, RichText, Ui};
use flatcraft_core::document::{CutStrategy, Tool, WeedLines};
use flatcraft_core::numexpr::{Field, Kind};
use serde_json::{Value, json};

use flatcraft_device::PlotterProfile;
use flatcraft_engine::materials::{
    CutValues, NO_NUMBERED_CAP, force_of, set_by_hand, speed_of, step_depth,
};
use flatcraft_engine::step_tools::UnsettledValues;
use flatcraft_materials::setting::{Setting as YourSetting, SettingState};
use flatcraft_materials::suggest::{Suggestion, lower_standard_higher};
use flatcraft_materials::{MaterialProfile, ValueSource};

use super::super::calc::{self, Number};
use super::super::cut_bar::{
    CutValue, dimmed_text, hpgl_card, hpgl_reason, hpgl_shown, written_with,
};
use super::super::icons::Icon;
use super::super::prepare::{Eleven, Override, PrepareState, Snapshot};
use super::super::rails::Dot;
use super::super::settings::{
    ELEVEN, SHEET_KEPT_NO_WEEDING, TIPS_HEADING, WEED_BOX_OFF, WEED_BOXES_TOGETHER, WEED_LINES_OFF,
    WEEDING_HINT, WEEDING_OFF, weed_lines_name,
};
use super::super::settings::{WEED_LINES_HINTS, set_name};
use super::super::settings_window::strategy_name;
use super::super::theme::Tokens;
use super::super::tools::Setting;
use super::super::{
    Action, IconLook, groups, icon_button, icon_button_width, materials, materials_window, metrics,
    outcome,
};
use super::blocks::{self, JobSummary, SourceValue};

/// The ids of the Job panel's sections.
pub const MACHINE: &str = "job.machine";
pub const VALUES: &str = "job.values";
pub const ORDER: &str = "job.order";
pub const WEEDING: &str = "job.weeding";
pub const TIPS: &str = "job.tips";
pub const ADVANCED: &str = "job.advanced";

/// The id of the step section (two or more steps).
pub const STEP: &str = "job.step";
/// The accessible name of the step section's header; it shows the step's
/// name.
pub const STEP_TITLE: &str = "Step settings";
/// The step's name field.
pub const STEP_NAME: &str = "Name";
/// The step's note field.
pub const STEP_NOTE: &str = "Note";
/// The note field's placeholder.
pub const NOTE_HINT: &str = "What the person does before this step";
/// The step's tool row.
pub const TOOL: &str = "Tool";
/// The step's blade setting row.
pub const BLADE_SETTING: &str = "Blade setting";
/// The step's pause switch.
pub const PAUSE_BEFORE: &str = "Pause before this step";
/// The step's mat switch.
pub const MAT_STAYS: &str = "Mat stays loaded after this step";

/// The entry of blade setting `n` in its list.
pub fn blade_setting_choice(n: u8) -> String {
    format!("Setting {n}")
}

/// The card of the blade setting choice "From the material", with the
/// material's suggestion (`None` when it has none).
pub fn from_material_card(hint: Option<&str>) -> String {
    match hint {
        Some(h) => format!("Uses the setting the material suggests, {h}. It follows the material when you change it.\nPick this unless a test cut told you to go deeper or shallower."),
        None => "Uses the setting the material suggests. This material has none, so FlatCraft names no number.\nDo a test cut and pick a setting that cuts through the vinyl but not the backing.".to_string(),
    }
}

/// The card of the blade setting choice "Setting n".
pub fn blade_setting_choice_card(n: u8) -> String {
    format!(
        "Gives this step setting {n}: turn the blade's cap to {n} first. A higher number lets the blade stick out further, for thicker material.\nThis step keeps {n} even when you change its material."
    )
}

/// Why the blade setting is dimmed for a pen step.
pub const PEN_NO_BLADE: &str = "This step draws with a pen, so there is no blade to set. Switch the step's tool to Blade to set it.";

/// The titles of the sections, in the panel's order, with their ids.
pub const SECTIONS: [(&str, &str); 6] = [
    (MACHINE, "Machine and material"),
    (VALUES, "Cut values"),
    (ORDER, "Order"),
    (WEEDING, "Weeding"),
    (TIPS, TIPS_HEADING),
    (ADVANCED, "Advanced"),
];

/// Every setting of the Job panel, as (section id, accessible name), for
/// the reachability test: each one is in its section, at most one fold
/// away.
pub const SETTINGS: [(&str, &str); 16] = [
    (MACHINE, "Machine"),
    (MACHINE, "Mat"),
    (MACHINE, "Material"),
    (VALUES, "Speed"),
    (VALUES, "Force"),
    (VALUES, "Passes"),
    (ORDER, "Strategy"),
    (WEEDING, "Weed box"),
    (WEEDING, "Box margin"),
    (WEEDING, "One box per object"),
    (WEEDING, "Weed lines"),
    (WEEDING, "Line spacing"),
    (ADVANCED, "Blade depth"),
    (ADVANCED, "Overcut"),
    (ADVANCED, super::super::profiles_window::STEADY_FEED),
    (ADVANCED, "Corner mode"),
];

/// The job line's summary of `snap`, with the state dot `dot`; `open`
/// says the Job panel shows over a selection.
pub fn summary(snap: &Snapshot, dot: Dot, open: bool) -> JobSummary {
    // The machine by its own name, as the Machine row and the Prepare bar
    // say. The preset's short name only when it is the start of that name
    // ("File" for "File Output"), so a short line never names the preset
    // instead of your machine ("Mum's Cricut" stays itself).
    let name = super::super::cut_bar::machine_name(snap);
    let short = snap
        .plotter
        .as_ref()
        .and_then(plotter_short)
        .filter(|s| name.starts_with(s.as_str()) || snap.choice.machine.is_none());
    JobSummary {
        plotter: name,
        plotter_short: short,
        material: snap
            .material
            .as_ref()
            .map_or(snap.step().material_id.clone(), |m| m.name.clone()),
        mat: snap
            .mat
            .as_ref()
            .map_or(snap.job.media_id.clone(), |m| m.name.clone()),
        strategy: strategy_name(snap.step().strategy).to_string(),
        dot,
        selection: !snap.selection.is_empty(),
        open,
    }
}

/// The word the job line shows for a File Output plotter.
pub const FILE_SHORT: &str = "File";

/// The word the job line shows for a simulator.
pub const SIMULATOR_SHORT: &str = "Simulator";

/// The plotter's short name for the job line: the model of a USB plotter
/// ("Cameo 2"), "File" for a File Output preset, "Simulator" for a
/// simulator. The full name is in the
/// line's hover card.
pub fn plotter_short(p: &flatcraft_device::PlotterProfile) -> Option<String> {
    use flatcraft_device::TransportSpec;
    let model = p.model.trim();
    match p.transport {
        TransportSpec::File { .. } => Some(FILE_SHORT.to_string()),
        TransportSpec::Simulator => Some(SIMULATOR_SHORT.to_string()),
        TransportSpec::Test => Some("Test machine".to_string()),
        TransportSpec::Usb { .. } => {
            (!model.is_empty() && model.len() < p.name.len()).then(|| model.to_string())
        }
    }
}

/// The plotter's name as a combo box `width` points wide shows it: the
/// whole name when it fits, else without its part in brackets ("File
/// Output" for "File Output (GPGL Cameo 2)"), else its short name, so
/// the name is never cut off in the middle. The whole name is in the
/// combo's card and its list.
pub fn fitting_plotter_name(ui: &Ui, snap: &Snapshot, width: f32) -> String {
    let full = snap
        .plotter
        .as_ref()
        .map_or(snap.job.plotter_id.as_str(), |p| p.name.as_str());
    // The combo's arrow and its padding take this much of the width.
    let room = width - ui.spacing().icon_width - 2.0 * ui.spacing().button_padding.x;
    let fits = |text: &str| {
        ui.painter()
            .layout_no_wrap(
                text.to_string(),
                egui::TextStyle::Button.resolve(ui.style()),
                egui::Color32::PLACEHOLDER,
            )
            .size()
            .x
            <= room
    };
    let bare = full.split(" (").next().unwrap_or(full).trim();
    let short = snap.plotter.as_ref().and_then(plotter_short);
    [Some(full.to_string()), Some(bare.to_string()), short]
        .into_iter()
        .flatten()
        .find(|n| fits(n))
        .unwrap_or_else(|| full.to_string())
}

/// The `job.set_overrides` field of an override.
fn override_key(which: Override) -> &'static str {
    match which {
        Override::Speed => "speed",
        Override::Force => "force",
        Override::Passes => "passes",
    }
}

/// The speed hint shows while the clamped attempt is still the speed of
/// this document, plotter and material. On the frame of the attempt the
/// override command has not run yet, so it shows from the next frame on.
pub fn eleven_shown(st: &PrepareState, snap: &Snapshot) -> bool {
    st.speed_eleven.as_ref().is_some_and(|e| e.current(snap))
}

/// "1 pass", "3 passes".
pub(crate) fn passes_word(n: u32) -> String {
    if n == 1 {
        "1 pass".into()
    } else {
        format!("{n} passes")
    }
}

/// A combo box `width` wide with an entry per choice. `cards[i]` is the
/// hover card of choice `i` (titled with its name), beside the list as in
/// the Prepare bar. Returns the combo and the picked value when it differs
/// from `current`. Its text is cut short when it does not fit, so the
/// panel never grows.
#[allow(clippy::too_many_arguments)]
pub fn combo<T: Clone + PartialEq>(
    ui: &mut Ui,
    salt: &str,
    text: &str,
    choices: &[(T, String)],
    cards: &[&str],
    selected: Option<&T>,
    current: Option<&T>,
    enabled: bool,
) -> (Response, Option<T>) {
    let mut picked = None;
    let width = ui.available_width();
    let r = ui
        .add_enabled_ui(enabled, |ui| {
            egui::ComboBox::from_id_salt(salt)
                .selected_text(text)
                .width(width)
                .truncate()
                .show_ui(ui, |ui| {
                    for (i, (value, text)) in choices.iter().enumerate() {
                        let r = ui.selectable_label(selected == Some(value), text.as_str());
                        if let Some(card) = cards.get(i) {
                            groups::card(&r, text, card, None, true);
                        }
                        if r.clicked() && current != Some(value) {
                            picked = Some(value.clone());
                        }
                    }
                })
                .response
        })
        .inner;
    (r, picked)
}

/// Layout's way on to Prepare, pinned at the foot of the right panel, and
/// its card.
pub const GO_TO_PREPARE: &str = "Go to Prepare";
pub const GO_TO_PREPARE_CARD: &str = "Goes to Prepare, where you check the cut and send it. It shows the cut order, the machine and the Send button.\nCmd+3 (Ctrl+3 on Windows and Linux) does the same.";

/// The Go to Prepare button, `w` wide, in the cut colour like Send.
pub fn go_to_prepare(ui: &mut Ui, w: f32, t: &Tokens, actions: &mut Vec<Action>) {
    let text = RichText::new(GO_TO_PREPARE).color(t.on_cut);
    let b = ui.add_sized(
        [w, metrics::CONTROL],
        egui::Button::new(text).fill(t.accent_cut),
    );
    set_name(ui, &b, GO_TO_PREPARE);
    groups::card(&b, GO_TO_PREPARE, GO_TO_PREPARE_CARD, None, false);
    if b.clicked() {
        actions.push(Action::SetWorkspace(super::super::Workspace::Prepare));
    }
}

/// The label of the Roll width row.
pub const ROLL_WIDTH: &str = "Roll width";

/// The card of the Roll width row, for a machine whose widest roll is
/// `max_mm`.
pub fn roll_width_card(max_mm: f64) -> String {
    format!(
        "How wide the material on the roll is.\nFlatCraft cuts across this width and as far down as your design goes. This machine takes rolls up to {max_mm} mm."
    )
}

/// The card of the Mat row.
pub const MAT_CARD: &str = "The carrier sheet the material sits on, or the Roll when the material goes in without one.\nFlatCraft's 0,0 is the 0,0 of the mat's printed grid, and only the grid can be cut. A roll starts at its top edge and takes the Roll width below.";
/// [`MAT_CARD`] on a roll where only the size of the design counts.
pub const MAT_CARD_ROLL: &str = "The carrier sheet the material sits on, or the Roll when the material goes in without one.\nOn a roll the whole job starts at the origin, the corner where the knife waits. So only the size of your design counts, not where it lies in Layout.";
/// The card of the Strategy row.
pub const STRATEGY_CARD: &str = "The order this document cuts in. New documents take it from Settings, Jobs.\nQuality cleans up the corners, Fast keeps the travel short, and Outlines last cuts every outline after the holes and inner pieces.";

/// The Job panel's sections.
pub fn panel(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    if several(snap) {
        step_section(ui, snap, t, actions);
    } else {
        // One step has no section of its own, only the choice of its tool.
        ui.scope(|ui| {
            blocks::panel_spacing(ui);
            blocks::labels(ui, &[TOOL]);
            tool_row(ui, snap, actions);
        });
    }
    machine(ui, snap, t, actions);
    values(ui, st, snap, t, actions);
    // A pen draws every line as it is: cut order and weeding stay in
    // place, dimmed, and say why.
    order(ui, snap, actions);
    weeding(ui, snap, st.sheet_kept, t, actions);
    tips(ui, snap, t);
    advanced(ui, snap, t, actions);
}

fn run(actions: &mut Vec<Action>, snap: &Snapshot, cmd: &'static str, params: Value) {
    actions.push(Action::run(snap.doc_id, cmd, params));
}

/// `params` of a `job.set_*` command for the step being edited: the
/// active step, named so the command never lands on another one.
pub fn with_step(snap: &Snapshot, mut params: Value) -> Value {
    params["step"] = json!(snap.active_step.0);
    params
}

/// True when the document has two or more steps: the step section shows.
pub fn several(snap: &Snapshot) -> bool {
    snap.steps.len() > 1
}

/// Machine and material: the machine (the Prepare bar's list), mat,
/// material, the skipped preset note and the test cut hint.
fn machine(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let machine_name = super::super::cut_bar::machine_name(snap);
    let material = snap
        .material
        .as_ref()
        .map_or(snap.step().material_id.as_str(), |m| m.name.as_str());
    // A mat the plotter no longer lists: its first mat is used and shown
    // as selected, marked "(fallback)"; picking it makes it the
    // document's own mat.
    let fallback = snap.mat_warning.is_some();
    let shown = snap.mat.as_ref().map(|m| m.id.clone());
    let mark = |id: &str, name: &str| {
        if fallback && shown.as_deref() == Some(id) {
            format!("{name} (fallback)")
        } else {
            name.to_string()
        }
    };
    let mat_name = snap
        .mat
        .as_ref()
        .map_or(snap.job.media_id.clone(), |m| mark(&m.id, &m.name));
    let summary = format!("{machine_name} · {mat_name} · {material}");
    blocks::section(
        ui,
        MACHINE,
        "Machine and material",
        "Where the job goes, the mat the material sits on, and the material. The material gives the starting speed, force and passes.",
        &summary,
        true,
        |ui| {
            use super::super::cut_bar;
            if snap.roll.is_some() {
                blocks::labels(ui, &["Machine", "Mat", ROLL_WIDTH, "Material"]);
            } else {
                blocks::labels(ui, &["Machine", "Mat", "Material"]);
            }
            let mut picked = None;
            let machine_card = cut_bar::machine_card_now(snap);
            blocks::row(ui, "Machine", &machine_card, None, |ui| {
                let w = ui.available_width();
                let (r, p) = cut_bar::machine_list(ui, snap, w, "flatcraft-job-machine");
                picked = p;
                r
            });
            if let Some(p) = picked {
                actions.push(cut_bar::pick_action(p, snap));
            }
            let mats: Vec<(String, String)> = snap
                .plotter
                .iter()
                .flat_map(|p| &p.media)
                .map(|m| (m.id.clone(), mark(&m.id, &m.name)))
                .collect();
            let mut picked = None;
            let mat_card = super::super::prepare::mat_card(snap);
            blocks::row(ui, "Mat", &mat_card, None, |ui| {
                let (r, p) = combo(
                    ui,
                    "Mat",
                    &mat_name,
                    &mats,
                    &[],
                    shown.as_ref(),
                    Some(&snap.job.media_id),
                    true,
                );
                picked = p;
                r
            });
            if let Some(id) = picked {
                run(actions, snap, "job.set_media", json!({ "id": id }));
            }
            if let Some(roll) = snap.roll {
                roll_width_row(ui, snap, roll, actions);
            }
            let mut picked = None;
            let mut browse = false;
            // A material new to the cut log gets its test cut card in
            // the Plan panel; here the Material row's card says so.
            let mut material_card = materials::picker_card(snap);
            if materials::test_cut_due(ui.ctx(), snap) {
                let name = snap
                    .material
                    .as_ref()
                    .map_or(snap.step().material_id.as_str(), |m| m.name.as_str());
                let note = format!("\n\n{}", materials::test_cut_note(name));
                material_card = crate::ui::groups::with_note(&material_card, &note);
            }
            blocks::row(ui, "Material", &material_card, None, |ui| {
                // The picker, and the button that opens the material in
                // Materials.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
                    let button = icon_button_width(ui, IconLook::Boxed);
                    let w = ui.available_width() - button - metrics::SPACE_4;
                    let (r, p) = ui
                        .allocate_ui(egui::vec2(w, ui.spacing().interact_size.y), |ui| {
                            ui.set_width(w);
                            materials::picker(ui, snap, t)
                        })
                        .inner;
                    picked = p;
                    browse = icon_button(
                        ui,
                        Icon::Layers,
                        IconLook::Boxed,
                        materials_window::text::OPEN_IN,
                        materials_window::text::OPEN_IN_HINT,
                        None,
                    )
                    .clicked();
                    r
                })
                .inner
            });
            let current = &snap.step().material_id;
            match picked {
                Some(materials::Pick::Material(id)) => run(
                    actions,
                    snap,
                    "job.set_material",
                    with_step(snap, json!({ "id": id })),
                ),
                Some(p) => actions.extend(p.browse_action(current)),
                None => {}
            }
            if browse {
                actions.push(Action::OpenMaterials {
                    select: Some(current.clone()),
                });
            }
            super::super::earlier::rows(ui, snap, t, actions);
            material_lines(ui, snap, t, actions);
        },
        None,
    );
}

/// Cut values: speed, force and passes, each with the change dot and the
/// reset arrow against the material, and the cut log's last time.
fn values(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let summary = match (&snap.material, &snap.material_default) {
        (Some(m), Some(base)) => {
            let step = snap.step();
            // On an HPGL machine speed and force read what the file holds.
            let held = |v: CutValue| {
                let p = written_with(snap)?;
                hpgl_reason(p, v).map(|_| hpgl_shown(p, v))
            };
            let speed = held(CutValue::Speed);
            let force = held(CutValue::Force);
            // A pen's values are compared with the pen's.
            let pen = snap.tool.pen_values.as_ref();
            let own_speed = pen.and_then(|p| p.1).unwrap_or(m.speed);
            let own_force = pen.and_then(|p| p.2).unwrap_or(m.force);
            let changed = (speed.is_none() && step.speed.is_some_and(|v| v != own_speed))
                || (force.is_none() && step.force.is_some_and(|v| v != own_force))
                || (step.tool != Tool::Pen && step.passes.is_some_and(|v| v != base.passes));
            let mut s = format!(
                "Speed {} · Force {} · {}",
                speed.unwrap_or_else(|| speed_of(step, m).to_string()),
                force.unwrap_or_else(|| force_of(step, m).to_string()),
                passes_word(now_values(snap, m).passes)
            );
            if changed {
                s.push_str(" · changed");
            }
            s
        }
        _ => "no material".into(),
    };
    blocks::section(
        ui,
        VALUES,
        "Cut values",
        "How the blade cuts this material: speed, force (how hard the blade presses) and passes (how often it cuts each line).\nThey start at the material's values; a changed one gets an orange dot and an arrow that puts the material's value back.",
        &summary,
        false,
        |ui| {
            let (Some(plotter), Some(material), Some(base)) =
                (&snap.plotter, &snap.material, &snap.material_default)
            else {
                blocks::note(
                    ui,
                    "Pick a plotter and a material first: they give the cut values.",
                    t.text_dim,
                );
                return;
            };
            let step = snap.step();
            let blade_row = several(snap);
            if blade_row {
                blocks::labels(ui, &["Speed", "Force", "Passes", BLADE_SETTING]);
            } else {
                blocks::labels(ui, &["Speed", "Force", "Passes"]);
            }
            let rows = [
                (
                    Override::Speed,
                    "Speed",
                    step.speed.map(u32::from),
                    u32::from(material.speed),
                    [
                        u32::from(plotter.speed_range[0]),
                        u32::from(plotter.speed_range[1]),
                    ],
                ),
                (
                    Override::Force,
                    "Force",
                    step.force.map(u32::from),
                    u32::from(material.force),
                    [
                        u32::from(plotter.force_range[0]),
                        u32::from(plotter.force_range[1]),
                    ],
                ),
                (
                    Override::Passes,
                    "Passes",
                    step.passes,
                    // The material's own passes, not those of the pool
                    // the step's passes pick: passes set by hand are a
                    // change, and the reset puts the material's back.
                    base.passes,
                    [plotter.passes_range[0].max(1), plotter.passes_range[1]],
                ),
            ];
            // Speed and force say what the file holds: the preset it is
            // written with, which a File Output machine's Format decides.
            let written = written_with(snap).unwrap_or(plotter);
            for (which, label, set, base, range) in rows {
                // An HPGL machine: speed and force stay, dimmed, show what
                // the file holds and say that the cutter's panel sets them.
                let hpgl = match which {
                    Override::Speed => Some(CutValue::Speed),
                    Override::Force => Some(CutValue::Force),
                    Override::Passes => None,
                }
                .and_then(|v| Some((hpgl_reason(written, v)?, hpgl_shown(written, v))));
                if let Some((why, shown)) = hpgl {
                    blocks::row_dimmed(ui, label, hpgl_card(written), Some(&why), None, |ui| {
                        dimmed_text(ui, label, &shown)
                    });
                    continue;
                }
                // A picked pen's speed and force are compared with the
                // pen's.
                let pen = snap.tool.pen_values.as_ref().and_then(|p| {
                    let v = match which {
                        Override::Speed => p.1,
                        Override::Force => p.2,
                        Override::Passes => None,
                    };
                    Some((p.0.clone(), u32::from(v?)))
                });
                let (label_of, against) =
                    pen.unwrap_or_else(|| (format!("the material {}", material.name), base));
                // Unset, the field shows what the step cuts with: for
                // passes that is its own pool's value.
                let value = match (set, which) {
                    (Some(v), _) => v,
                    (None, Override::Passes) => material.passes,
                    (None, Override::Speed) => u32::from(speed_of(step, material)),
                    (None, Override::Force) => u32::from(force_of(step, material)),
                };
                let changed = set.is_some_and(|v| v != against);
                let back = match which {
                    Override::Passes => None,
                    _ => u8::try_from(against).ok(),
                };
                let back = snap.tool.reset_to(step, back);
                let source = SourceValue {
                    label: label_of,
                    value: against.to_string(),
                    changed,
                    // null removes this override only.
                    reset: Action::run(
                        snap.doc_id,
                        "job.set_overrides",
                        with_step(snap, json!({ override_key(which): back })),
                    ),
                };
                let setting = match which {
                    Override::Speed => Setting::Speed,
                    Override::Force => Setting::Force,
                    Override::Passes => Setting::Passes,
                };
                let card = calc::with_hint(
                    &crate::ui::groups::with_note(
                        setting.card(),
                        &format!(" From {} to {}.", range[0], range[1]),
                    ),
                    Kind::Plain,
                );
                let eleven = which == Override::Speed && eleven_shown(st, snap);
                let mut v = f64::from(value);
                let mut typed = false;
                // Typed again, the same number says whose it is.
                let again = snap.unsettled.is_some() && set.is_some();
                // A typed speed (a number or a calculation) above the
                // maximum is clamped, and the reader notes the attempt.
                // Force and passes refuse a value outside their range.
                let typed_over = std::cell::Cell::new(None::<bool>);
                let max = f64::from(range[1]);
                let r = blocks::row_dimmed(
                    ui,
                    label,
                    &card,
                    eleven.then_some(ELEVEN),
                    Some(source),
                    |ui| {
                        let field = Field::plain().integer().range(f64::from(range[0]), max);
                        let spec = Number::new(field).width(ui.available_width()).again(again);
                        let spec = if which == Override::Speed {
                            spec.clamp()
                        } else {
                            spec
                        };
                        let (resp, t) = calc::number_seen(
                            ui,
                            ("flatcraft-job", override_key(which)),
                            true,
                            &mut v,
                            &spec,
                            |n| {
                                if which == Override::Speed {
                                    typed_over.set(Some(n.round() > max));
                                }
                            },
                        );
                        typed = t;
                        resp
                    },
                );
                if let Some(over) = typed_over.get() {
                    st.speed_eleven = over.then(|| Eleven {
                        doc_id: snap.doc_id,
                        plotter_id: snap.job.plotter_id.clone(),
                        material_id: snap.step().material_id.clone(),
                        speed: range[1],
                    });
                }
                if typed {
                    let n = v.round() as u32;
                    if n != value || again {
                        run(
                            actions,
                            snap,
                            "job.set_overrides",
                            with_step(snap, json!({ override_key(which): n })),
                        );
                    }
                }
                actions.extend(r.reset);
            }
            if blade_row {
                blade_setting_row(ui, snap, base, actions);
            }
            if eleven_shown(st, snap) {
                blocks::note(ui, ELEVEN, t.warn_text);
            }
            last_time(ui, snap, t, actions);
        },
        None,
    );
}

/// Order: the strategy of this document (`job.set_strategy`).
fn order(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let current = snap.step().strategy;
    let why = crate::ui::cut_bar::pen_why(snap);
    blocks::section(
        ui,
        ORDER,
        "Order",
        "In which order the shapes are cut. The plan in the Prepare workspace follows it.",
        strategy_name(current),
        false,
        |ui| {
            let all = [
                CutStrategy::Quality,
                CutStrategy::Fast,
                CutStrategy::OutlinesLast,
            ];
            let choices = all.map(|s| (s, strategy_name(s).to_string()));
            let hints = STRATEGY_HINTS;
            blocks::labels(ui, &["Strategy"]);
            let mut picked = None;
            blocks::row_dimmed(ui, "Strategy", STRATEGY_CARD, why, None, |ui| {
                let (r, p) = combo(
                    ui,
                    "Strategy",
                    strategy_name(current),
                    &choices,
                    &hints,
                    Some(&current),
                    Some(&current),
                    why.is_none(),
                );
                picked = p;
                r
            });
            if let Some(s) = picked.filter(|_| why.is_none()) {
                run(
                    actions,
                    snap,
                    "job.set_strategy",
                    with_step(
                        snap,
                        json!({ "strategy": flatcraft_engine::simulate::strategy_name(s) }),
                    ),
                );
            }
            blocks::actions_row(ui, "", COMPARE_CARD, |ui| {
                ui.add_enabled_ui(why.is_none(), |ui| compare_link(ui, why, actions));
            });
        },
        None,
    );
}

/// The cards of the strategies, in the order Quality, Fast, Outlines
/// last.
pub const STRATEGY_HINTS: [&str; 3] = [
    "Clean corners first: the blade starts on corners that go to waste, turns little and travels short.",
    "Short travel first. Use it for simple shapes when time counts.",
    "Like Quality, but every outline comes after the holes and inner pieces, so the sheet holds together until the end.",
];

/// The Order section's link to the strategy comparison, and its card.
pub const COMPARE: &str = "Compare strategies";
pub const COMPARE_CARD: &str = "Opens the simulation in Prepare, with each cut order side by side. Nothing changes until you pick one there.\nYou see the grade, the worst miss, the travel and the time of each.";

/// The link to the strategy comparison, with its card.
pub fn compare_link(ui: &mut Ui, why: Option<&str>, actions: &mut Vec<Action>) {
    let r = ui.link(COMPARE);
    set_name(ui, &r, COMPARE);
    groups::card(&r, COMPARE, COMPARE_CARD, why, false);
    if r.clicked() && why.is_none() {
        actions.push(Action::ShowSimulation);
    }
}

/// The `job.set_weeding` value of a weed lines choice.
pub fn weed_lines_key(l: WeedLines) -> &'static str {
    match l {
        WeedLines::Off => "off",
        WeedLines::Horizontal => "horizontal",
        WeedLines::Vertical => "vertical",
        WeedLines::Both => "both",
    }
}

/// The summary of the Weeding section.
pub fn weeding_summary(snap: &Snapshot, sheet_kept: bool) -> String {
    let w = snap.step().weed;
    let mut parts = Vec::new();
    if w.weed_box {
        parts.push(if w.per_object {
            "box per object".to_string()
        } else {
            "box".to_string()
        });
    }
    if w.lines != WeedLines::Off {
        parts.push(format!("lines {}", weed_lines_name(w.lines).to_lowercase()));
    }
    if parts.is_empty() {
        parts.push("off".into());
    } else if sheet_kept {
        parts.push("nothing to weed".into());
    }
    parts.join(" · ")
}

/// A millimetre field of the weeding rows. Returns the typed value when it
/// changed, and the reset when its arrow was clicked (with a `source`).
/// The Roll width row: the job's roll width, from 10 mm to the machine's
/// widest roll (`job.set_roll_width`). Shown only on a roll.
/// The width of the unit after a length field, in the font its label uses
/// and in whole pixels as the label takes them: measured short, the row
/// would ask for more than it has.
pub fn mm_unit_width(ui: &Ui) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.painter()
        .layout_no_wrap("mm".into(), font, egui::Color32::PLACEHOLDER)
        .size()
        .x
        .ceil()
}

fn roll_width_row(
    ui: &mut Ui,
    snap: &Snapshot,
    roll: flatcraft_engine::roll::RollExtent,
    actions: &mut Vec<Action>,
) {
    let (lo, hi) = (flatcraft_device::ROLL_MIN_WIDTH_MM, roll.max_width_mm);
    let value = roll.width_mm;
    let mut v = value;
    let mut typed = false;
    let card = calc::with_hint(&roll_width_card(hi), Kind::Length);
    blocks::row(ui, ROLL_WIDTH, &card, None, |ui| {
        let w = ui.available_width() - mm_unit_width(ui) - ui.spacing().item_spacing.x;
        let spec = Number::new(Field::new(Kind::Length).range(lo, hi))
            .decimals(0, 2)
            .unit("mm")
            .width(w);
        let (r, t) = calc::number(ui, "flatcraft-roll-width", true, &mut v, &spec);
        typed = t;
        r
    });
    if typed && v != value {
        // The widest roll is the default: it is not written.
        let width = if (v - hi).abs() < 1e-9 {
            Value::Null
        } else {
            json!(v)
        };
        run(
            actions,
            snap,
            "job.set_roll_width",
            json!({ "width_mm": width }),
        );
    }
}

fn weed_mm(
    ui: &mut Ui,
    label: &str,
    value: f64,
    (lo, hi): (f64, f64),
    setting: Setting,
    why: Option<&str>,
    source: Option<SourceValue>,
) -> (Option<f64>, Option<Action>) {
    let mut v = value;
    let mut typed = false;
    let card = calc::with_hint(
        &crate::ui::groups::with_note(setting.card(), &format!(" From {lo} to {hi} mm.")),
        Kind::Length,
    );
    let row = blocks::row_dimmed(ui, label, &card, why, source, |ui| {
        // The field fills the value column, less the unit after it.
        let w = ui.available_width() - mm_unit_width(ui) - ui.spacing().item_spacing.x;
        let spec = Number::new(Field::new(Kind::Length).range(lo, hi))
            .decimals(0, 2)
            .unit("mm")
            .width(w);
        let (r, t) = calc::number(ui, ("flatcraft-weed", label), why.is_none(), &mut v, &spec);
        typed = t;
        r
    });
    ((typed && v != value).then_some(v), row.reset)
}

/// A checkbox row of the weeding rows. Returns the new value when it was
/// clicked, and the reset when its arrow was clicked (with a `source`).
fn weed_check(
    ui: &mut Ui,
    label: &str,
    on: bool,
    setting: Setting,
    why: Option<&str>,
    source: Option<SourceValue>,
) -> (Option<bool>, Option<Action>) {
    let mut v = on;
    let r = blocks::row_dimmed(ui, label, setting.card(), why, source, |ui| {
        ui.add_enabled(why.is_none(), egui::Checkbox::without_text(&mut v))
    });
    (r.widget.clicked().then_some(v), r.reset)
}

/// Weeding: the weed box and weed lines of the job (`job.set_weeding`).
fn weeding(ui: &mut Ui, snap: &Snapshot, sheet_kept: bool, t: &Tokens, actions: &mut Vec<Action>) {
    let summary = weeding_summary(snap, sheet_kept);
    blocks::section(
        ui,
        WEEDING,
        "Weeding",
        WEEDING_HINT,
        &summary,
        false,
        |ui| weeding_rows(ui, snap, sheet_kept, t, actions),
        None,
    );
}

/// The rows of the Weeding section: weed box, its margin and one box
/// per object, weed lines and their spacing (`job.set_weeding`). The Prepare
/// bar shows the box and the lines in its Weeding group and the other
/// three in that group's list ([`weeding_values`]).
pub fn weeding_rows(
    ui: &mut Ui,
    snap: &Snapshot,
    sheet_kept: bool,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let w = snap.step().weed;
    // A pen step has no weeding: every row stays, dimmed, and says why.
    let pen = crate::ui::cut_bar::pen_why(snap);
    let mut out = WeedOut::default();
    blocks::labels(
        ui,
        &[
            "Weed box",
            "Box margin",
            "One box per object",
            "Weed lines",
            "Line spacing",
        ],
    );
    // The settings stay usable: they apply again once no object
    // keeps the sheet.
    if sheet_kept {
        blocks::note(ui, SHEET_KEPT_NO_WEEDING, t.text_dim);
    }
    let (v, reset) = weed_check(
        ui,
        "Weed box",
        w.weed_box,
        Setting::WeedBox,
        pen,
        Some(weed_source(snap, WeedKey::Box)),
    );
    out.add(v.map(|v| json!({ "box": v })), reset);
    weed_margin_row(ui, snap, pen, &mut out);
    weed_per_object_row(ui, snap, pen, &mut out);
    if snap.weed_boxes_together && !sheet_kept {
        blocks::note(ui, WEED_BOXES_TOGETHER, t.text_dim);
    }
    let choices = WEED_LINES_HINTS.map(|(l, _)| (l, weed_lines_name(l).to_string()));
    let mut picked = None;
    let row = blocks::row_dimmed(
        ui,
        "Weed lines",
        Setting::WeedLines.card(),
        pen,
        Some(weed_source(snap, WeedKey::Lines)),
        |ui| {
            let (r, p) = combo(
                ui,
                "Weed lines",
                weed_lines_name(w.lines),
                &choices,
                &WEED_LINES_HINTS.map(|(_, card)| card),
                Some(&w.lines),
                Some(&w.lines),
                pen.is_none(),
            );
            picked = p;
            r
        },
    );
    out.add(
        picked.map(|l| json!({ "lines": weed_lines_key(l) })),
        row.reset,
    );
    weed_spacing_row(ui, snap, pen, &mut out);
    if pen.is_none() {
        out.push(actions, snap);
    }
}

/// The name of the defaults weeding values are compared with, in a row's
/// card ("FlatCraft's default says 2 mm").
pub const DEFAULT_SOURCE: &str = "FlatCraft's default";

/// A weeding value of `job.set_weeding`.
#[derive(Clone, Copy)]
enum WeedKey {
    Box,
    Margin,
    PerObject,
    Lines,
    Spacing,
}

/// The weeding value `key` against FlatCraft's default, for the change
/// dot and the reset arrow of its row.
fn weed_source(snap: &Snapshot, key: WeedKey) -> SourceValue {
    use flatcraft_core::document::WeedSettings;
    let w = snap.step().weed;
    let d = WeedSettings::default();
    let mm = |v: f64| format!("{} mm", super::super::tools::trim_number(v));
    let on_off = |v: bool| if v { "on" } else { "off" }.to_string();
    let (changed, value, params) = match key {
        WeedKey::Box => (
            w.weed_box != d.weed_box,
            on_off(d.weed_box),
            json!({ "box": d.weed_box }),
        ),
        WeedKey::Margin => (
            w.margin_mm != d.margin_mm,
            mm(d.margin_mm),
            json!({ "margin_mm": d.margin_mm }),
        ),
        WeedKey::PerObject => (
            w.per_object != d.per_object,
            on_off(d.per_object),
            json!({ "per_object": d.per_object }),
        ),
        WeedKey::Lines => (
            w.lines != d.lines,
            weed_lines_name(d.lines).to_lowercase(),
            json!({ "lines": weed_lines_key(d.lines) }),
        ),
        WeedKey::Spacing => (
            w.spacing_mm != d.spacing_mm,
            mm(d.spacing_mm),
            json!({ "spacing_mm": d.spacing_mm }),
        ),
    };
    SourceValue {
        label: DEFAULT_SOURCE.into(),
        value,
        changed,
        reset: Action::run(snap.doc_id, "job.set_weeding", with_step(snap, params)),
    }
}

/// What the weeding rows did this frame: the values typed or picked, and
/// the resets clicked. Each is one `job.set_weeding` step.
#[derive(Default)]
struct WeedOut {
    set: Vec<Value>,
    resets: Vec<Action>,
}

impl WeedOut {
    fn add(&mut self, set: Option<Value>, reset: Option<Action>) {
        self.set.extend(set);
        self.resets.extend(reset);
    }

    fn push(self, actions: &mut Vec<Action>, snap: &Snapshot) {
        for params in self.set {
            run(actions, snap, "job.set_weeding", with_step(snap, params));
        }
        actions.extend(self.resets);
    }
}

/// The Box margin row: dimmed while the box and the lines are off.
fn weed_margin_row(ui: &mut Ui, snap: &Snapshot, pen: Option<&str>, out: &mut WeedOut) {
    use flatcraft_core::limits::{MAX_WEED_MARGIN_MM, MIN_WEED_MARGIN_MM};
    let w = snap.step().weed;
    let (v, reset) = weed_mm(
        ui,
        "Box margin",
        w.margin_mm,
        (MIN_WEED_MARGIN_MM, MAX_WEED_MARGIN_MM),
        Setting::WeedMargin,
        pen.or((!w.any()).then_some(WEEDING_OFF)),
        Some(weed_source(snap, WeedKey::Margin)),
    );
    out.add(v.map(|v| json!({ "margin_mm": v })), reset);
}

/// The One box per object row: dimmed while the box is off.
fn weed_per_object_row(ui: &mut Ui, snap: &Snapshot, pen: Option<&str>, out: &mut WeedOut) {
    let w = snap.step().weed;
    let (v, reset) = weed_check(
        ui,
        "One box per object",
        w.per_object,
        Setting::WeedPerObject,
        pen.or((!w.weed_box).then_some(WEED_BOX_OFF)),
        Some(weed_source(snap, WeedKey::PerObject)),
    );
    out.add(v.map(|v| json!({ "per_object": v })), reset);
}

/// The Line spacing row: dimmed while the lines are off.
fn weed_spacing_row(ui: &mut Ui, snap: &Snapshot, pen: Option<&str>, out: &mut WeedOut) {
    use flatcraft_core::limits::{MAX_WEED_SPACING_MM, MIN_WEED_SPACING_MM};
    let w = snap.step().weed;
    let (v, reset) = weed_mm(
        ui,
        "Line spacing",
        w.spacing_mm,
        (MIN_WEED_SPACING_MM, MAX_WEED_SPACING_MM),
        Setting::WeedSpacing,
        pen.or((w.lines == WeedLines::Off).then_some(WEED_LINES_OFF)),
        Some(weed_source(snap, WeedKey::Spacing)),
    );
    out.add(v.map(|v| json!({ "spacing_mm": v })), reset);
}

/// The weeding values the Prepare bar's Weeding list holds: box margin, one
/// box per object and line spacing, each dimmed with the reason while
/// the box or the lines are off, with the change dot and the reset arrow
/// against FlatCraft's defaults, as in the Job panel. Every change is one
/// `job.set_weeding` step.
pub fn weeding_values(
    ui: &mut Ui,
    snap: &Snapshot,
    sheet_kept: bool,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let pen = crate::ui::cut_bar::pen_why(snap);
    let mut out = WeedOut::default();
    blocks::labels(ui, &["Box margin", "One box per object", "Line spacing"]);
    if sheet_kept {
        blocks::note(ui, SHEET_KEPT_NO_WEEDING, t.text_dim);
    }
    weed_margin_row(ui, snap, pen, &mut out);
    weed_per_object_row(ui, snap, pen, &mut out);
    if snap.weed_boxes_together && !sheet_kept {
        blocks::note(ui, WEED_BOXES_TOGETHER, t.text_dim);
    }
    weed_spacing_row(ui, snap, pen, &mut out);
    if pen.is_none() {
        out.push(actions, snap);
    }
}

/// The trimmed text of an optional note, when it has one.
fn some_text(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

/// How many tips a material's tips text holds: one per sentence.
pub fn tip_count(tips: &str) -> usize {
    let ends = tips
        .split(['.', '!', '?'])
        .filter(|s| s.chars().any(char::is_alphanumeric))
        .count();
    ends.max(1)
}

/// The summary of the Material tips section: how many tips the material
/// has ("3 tips"), and whether there are notes of your own. A count, not
/// the first words: a sentence cut short on the header is noise.
pub fn tips_summary(snap: &Snapshot) -> String {
    let mut parts = Vec::new();
    if let Some(tips) = snap
        .material
        .as_ref()
        .and_then(|m| some_text(Some(m.tips.as_str())))
    {
        parts.push(match tip_count(tips) {
            1 => "1 tip".to_string(),
            n => format!("{n} tips"),
        });
    }
    let notes = snap
        .plotter
        .as_ref()
        .is_some_and(|p| some_text(p.notes.as_deref()).is_some())
        || snap
            .material
            .as_ref()
            .is_some_and(|m| some_text(Some(m.notes.as_str())).is_some());
    if notes {
        parts.push("your notes".into());
    }
    if parts.is_empty() {
        "none for this material".into()
    } else {
        parts.join(" · ")
    }
}

/// The card of the Material tips section for the material `name`.
pub fn tips_card(name: &str) -> String {
    let name = crate::ui::groups::kept(name);
    format!(
        "Tips that come with {name}, and your own notes on the plotter and the material.\nThe tips say which side goes up and how to weed. Plotter notes go in Machines, under Presets; notes on a material go in Materials, under Your notes."
    )
}

/// Material tips: the built-in tips of the material, and the person's
/// notes on the plotter and the material.
fn tips(ui: &mut Ui, snap: &Snapshot, t: &Tokens) {
    let name = snap
        .material
        .as_ref()
        .map_or(snap.step().material_id.as_str(), |m| m.name.as_str());
    let card = tips_card(name);
    blocks::section(
        ui,
        TIPS,
        TIPS_HEADING,
        &card,
        &tips_summary(snap),
        false,
        |ui| tips_body(ui, snap, t),
        None,
    );
}

/// The material's tips and the person's notes on the plotter and the
/// material: the Material tips section, and the Prepare bar's Material list.
pub fn tips_body(ui: &mut Ui, snap: &Snapshot, t: &Tokens) {
    let mut any = false;
    if let Some(tips) = snap
        .material
        .as_ref()
        .and_then(|m| some_text(Some(m.tips.as_str())))
    {
        ui.add(egui::Label::new(tips).wrap());
        any = true;
    }
    if let Some(p) = &snap.plotter {
        let change = format!("Change them in Machines, under Presets, on {}.", p.name);
        any |= preset_notes(ui, "Plotter notes", &p.name, p.notes.as_deref(), &change, t);
    }
    if let Some(m) = &snap.material {
        any |= preset_notes(
            ui,
            "Material notes",
            &m.name,
            Some(m.notes.as_str()),
            "Change them in Materials, under Your notes.",
            t,
        );
    }
    if !any {
        blocks::note(
            ui,
            "No tips for this material, and no notes yet. Add notes on the plotter in Machines, under Presets; notes on a material go in Materials, under Your notes.",
            t.text_dim,
        );
    }
}

/// The person's notes on the picked plotter or material, under a small
/// heading. Nothing shows when the preset has none. Returns whether it
/// showed.
fn preset_notes(
    ui: &mut Ui,
    heading: &str,
    preset: &str,
    notes: Option<&str>,
    change: &str,
    t: &Tokens,
) -> bool {
    let Some(notes) = notes.map(str::trim_end).filter(|n| !n.trim().is_empty()) else {
        return false;
    };
    ui.add_space(metrics::SPACE_4);
    let r = ui.label(
        RichText::new(heading)
            .font(metrics::subsection_title())
            .color(t.text_dim),
    );
    super::super::groups::card(
        &r,
        heading,
        &format!(
            "Your notes on {}. {change}",
            crate::ui::groups::kept(preset)
        ),
        None,
        false,
    );
    ui.add(egui::Label::new(notes).wrap());
    true
}

/// How to change Steady feed of a built-in material.
pub const STEADY_COPY_TO_CHANGE: &str = "Make your own copy of this material to change it.";

/// How to change Steady feed of your own material.
pub const STEADY_EDIT_TO_CHANGE: &str = "Change it with Edit in Materials.";

/// The Steady feed row of the job settings, read-only: (value, card).
/// "On" only when the material has it and the plotter the job cuts with
/// may be asked for it ([`flatcraft_engine::materials::steady_feed_why`];
/// no plotter gives no reason), as the job's `cut_settings` decide. The
/// card says where it comes from and how to change it (`built_in`: make
/// a copy), and why the plotter leaves it off.
pub fn steady_feed_row(
    m: &MaterialProfile,
    built_in: bool,
    plotter: Option<&PlotterProfile>,
) -> (String, String) {
    let why = plotter.and_then(flatcraft_engine::materials::steady_feed_why);
    let on = m.track_enhancing && why.is_none();
    let mut card = crate::ui::groups::with_note(
        Setting::TrackEnhancing.card(),
        &format!(
            " It comes from the material {}. {}",
            m.name,
            if built_in {
                STEADY_COPY_TO_CHANGE
            } else {
                STEADY_EDIT_TO_CHANGE
            }
        ),
    );
    if let Some(why) = why.filter(|_| m.track_enhancing) {
        card = crate::ui::groups::with_note(&card, &format!(" {why}"));
    }
    (if on { "On" } else { "Off" }.to_string(), card)
}

/// `m` is a built-in material: not one of the person's own in the picker.
fn built_in(snap: &Snapshot, m: &MaterialProfile) -> bool {
    snap.material_cards
        .iter()
        .find(|c| c.id == m.id)
        .is_none_or(|c| c.system)
}

/// Advanced: the blade depth, the overcut and track enhancing of the
/// material. They show here; they come from the material database.
fn advanced(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let summary = advanced_summary(snap);
    blocks::section(
        ui,
        ADVANCED,
        "Advanced",
        "Values of the material you rarely need: the blade depth to set by hand, the overcut, track enhancing and the corner mode.\nThey come from the material's type, or from the product itself. Lower, Standard and Higher try another force for this step, and Save as my setting keeps the step's values for next time.",
        &summary,
        false,
        |ui| advanced_rows(ui, snap, t, actions),
        None,
    );
}

/// The one-line summary of the Advanced section: blade depth, overcut
/// and Steady feed as the job does it ([`steady_feed_row`]).
pub fn advanced_summary(snap: &Snapshot) -> String {
    match &snap.material {
        Some(m) => {
            let mut parts = Vec::new();
            if let Some(d) = m.blade_depth {
                parts.push(format!("blade {d}"));
            }
            parts.push(format!("overcut {} mm", m.overcut_mm));
            let (track, _) = steady_feed_row(m, built_in(snap, m), snap.cut_plotter.as_ref());
            parts.push(format!("track {}", track.to_lowercase()));
            parts.join(" · ")
        }
        None => "no material".into(),
    }
}

/// The rows of the Advanced section: the material's blade depth,
/// overcut, track enhancing and corner mode, read-only, then Lower /
/// Standard / Higher and "Save as my setting". The Prepare bar's Material
/// list shows them too.
pub fn advanced_rows(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let Some(m) = &snap.material else {
        blocks::note(ui, "Pick a material first.", t.text_dim);
        return;
    };
    let from = format!(" It comes from the material {}.", m.name);
    let depth_card = crate::ui::groups::with_note(Setting::BladeDepthHint.card(), &from);
    let (depth, depth_card) = match m.blade_depth {
        _ if m.no_cap => (
            "No numbered cap".to_string(),
            crate::ui::groups::by_sentence(NO_NUMBERED_CAP),
        ),
        Some(d) => (d.to_string(), depth_card),
        None => ("Not known yet".to_string(), depth_card),
    };
    blocks::labels(
        ui,
        &[
            "Blade depth",
            "Overcut",
            super::super::profiles_window::STEADY_FEED,
            "Corner mode",
        ],
    );
    blocks::value_row(ui, "Blade depth", &depth_card, &depth);
    blocks::value_row(
        ui,
        "Overcut",
        &crate::ui::groups::with_note(Setting::Overcut.card(), &from),
        &format!("{} mm", m.overcut_mm),
    );
    let (steady, steady_card) = steady_feed_row(m, built_in(snap, m), snap.cut_plotter.as_ref());
    blocks::value_row(
        ui,
        super::super::profiles_window::STEADY_FEED,
        &steady_card,
        &steady,
    );
    blocks::value_row(
        ui,
        "Corner mode",
        &crate::ui::groups::with_note(Setting::CornerMode.card(), &from),
        &corner_mode_text(m.corner_mode),
    );
    job_buttons(ui, snap, actions);
}

/// The note for values that name no blade, and the button that says they
/// are for the one the step cuts with.
fn unknown_blade(ui: &mut Ui, snap: &Snapshot, blade: &str, actions: &mut Vec<Action>) {
    let t = Tokens::of(ui.visuals());
    blocks::note(ui, VALUES_OF_NO_BLADE, t.warn_text);
    let label = these_are_for(blade);
    let r = ui.add(egui::Button::new(&label).small());
    groups::card(&r, &label, THESE_ARE_CARD, None, false);
    if r.clicked() {
        // Giving the values again says whose they are.
        let step = snap.step();
        let mut values = json!({});
        if let Some(v) = step.speed {
            values["speed"] = json!(v);
        }
        if let Some(v) = step.force {
            values["force"] = json!(v);
        }
        if let Some(v) = step.passes {
            values["passes"] = json!(v);
        }
        run(actions, snap, "job.set_overrides", with_step(snap, values));
    }
}

/// The note above [`these_are_for`].
pub const VALUES_OF_NO_BLADE: &str = "FlatCraft does not know which blade these values are for.";

/// The button that says which blade typed values are for.
pub fn these_are_for(blade: &str) -> String {
    format!("These are for the {blade}")
}

/// Its card.
pub const THESE_ARE_CARD: &str = "FlatCraft then knows which blade this speed and force are for and can keep them as your setting.";

/// Lower / Standard / Higher (the suggestion's range, force only; speed
/// and passes are the suggestion's) and "Save as my setting" (the values
/// this step cuts with now, for the machine of the plotter). Each is
/// dimmed with its reason when it does not apply.
fn job_buttons(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    use super::super::materials_window::text;
    let Some(m) = &snap.material else {
        return;
    };
    let step = snap.step();
    let pen = (step.tool == Tool::Pen).then_some(PEN_VALUES_WHY);
    let sug = snap
        .suggestion
        .as_ref()
        .filter(|_| m.source != ValueSource::NoMachine);
    let lsh_why = pen.or(sug.is_none().then_some(NO_SUGGESTION_WHY));
    let force_range = snap.plotter.as_ref().map_or([1, 33], |p| p.force_range);
    let now = force_of(step, m);
    ui.add_space(metrics::SPACE_4);
    blocks::buttons_line(ui, |ui| {
        let lsh = sug.map(|s| lower_standard_higher(s, force_range));
        for (i, label) in [text::LOWER, text::STANDARD, text::HIGHER]
            .into_iter()
            .enumerate()
        {
            let force = lsh.map(|l| l[i]);
            let on = lsh_why.is_none() && force == Some(now);
            let r = ui.add_enabled(lsh_why.is_none(), egui::Button::selectable(on, label));
            let card = match force {
                Some(f) => {
                    crate::ui::groups::with_note(text::LSH_HINT, &format!(" {label}: force {f}."))
                }
                None => text::LSH_HINT.to_string(),
            };
            groups::card(&r, label, &card, lsh_why, false);
            if r.clicked()
                && let (Some(s), Some(force)) = (sug, force)
            {
                run(
                    actions,
                    snap,
                    "job.set_overrides",
                    with_step(
                        snap,
                        json!({ "speed": s.speed, "force": force, "passes": s.passes }),
                    ),
                );
            }
        }
        if let Some(UnsettledValues::Unknown { now }) = &snap.unsettled {
            unknown_blade(ui, snap, now, actions);
        }
        let unsettled = snap.unsettled.as_ref().map(UnsettledValues::save_why);
        let save_why = pen
            .or(snap
                .machine
                .is_none()
                .then_some(flatcraft_engine::materials::ADD_NEEDS_MACHINE))
            .or(flatcraft_engine::materials::invented_values(step, m)
                .then_some(flatcraft_engine::materials::NOTHING_TO_SAVE))
            .or(unsettled.as_deref());
        let r = ui.add_enabled(save_why.is_none(), egui::Button::new(text::SAVE_SETTING));
        groups::card(
            &r,
            text::SAVE_SETTING,
            text::SAVE_SETTING_HINT,
            save_why,
            false,
        );
        if r.clicked()
            && let Some(machine) = &snap.machine
        {
            actions.push(Action::SaveSetting {
                material: m.id.clone(),
                name: m.name.clone(),
                machine: machine.clone(),
                blade: snap.blade.clone(),
                values: now_values(snap, m),
                force_typed: step.force.is_some(),
            });
        }
    });
}

/// The values the active step cuts with: its overrides, else what its
/// material gives in the step's own pool. A pen draws every line once,
/// whatever the passes say.
fn now_values(snap: &Snapshot, m: &flatcraft_materials::MaterialProfile) -> CutValues {
    let step = snap.step();
    CutValues {
        speed: speed_of(step, m),
        force: force_of(step, m),
        passes: match step.tool {
            Tool::Pen => 1,
            Tool::Blade => step.passes.unwrap_or(m.passes),
        },
        blade_depth: step_depth(step, m),
    }
}

// ---------------------------------------------------------------- lines

/// "Your setting: speed 5 · force 10 · 1 pass": one line in the default
/// panel width. The blade setting is in the Advanced summary and in the
/// line's card ([`setting_card`]).
pub fn setting_line(s: &YourSetting) -> String {
    format!(
        "Your setting: speed {} · force {} · {}",
        s.speed,
        s.force,
        passes_word(s.passes)
    )
}

/// The card of the setting line: the blade setting, then what a setting is.
pub fn setting_card(s: &YourSetting) -> String {
    let hint = super::super::materials_window::text::SETTING_HINT;
    match s.blade_depth {
        Some(d) => format!("With blade setting {d}. {hint}"),
        None => hint.to_string(),
    }
}

/// "Suggested: speed 5 · force 11 · 1 pass": one line in the default
/// panel width. The grams and how sure FlatCraft is are in its card
/// ([`suggestion_detail`]).
pub fn suggestion_line(s: &Suggestion) -> String {
    format!(
        "Suggested: speed {} · force {} · {}",
        s.speed,
        s.force,
        passes_word(s.passes)
    )
}

/// The whole suggestion for its card: "FlatCraft suggests speed 5, force
/// 11 (about 77 g), 1 pass. How sure: A few cuts." A machine without a
/// force mapping has no grams to name.
pub fn suggestion_detail(s: &Suggestion) -> String {
    let grams = if s.grams > 0.0 {
        format!(" (about {:.0} g)", s.grams)
    } else {
        String::new()
    };
    format!(
        "FlatCraft suggests speed {}, force {}{grams}, {}. How sure: {}.",
        s.speed,
        s.force,
        passes_word(s.passes),
        s.confidence.word()
    )
}

/// "This job: speed 5, force 11 (set by hand)".
pub fn this_job_line(speed: u8, force: u8) -> String {
    format!("This job: speed {speed}, force {force} (set by hand)")
}

/// The "This job" line of `now` against the material's own values
/// `base`: [`this_job_line`], with the passes and the blade setting
/// named too when they differ.
pub fn this_job_text(now: &CutValues, base: &flatcraft_materials::MaterialProfile) -> String {
    let mut extra = String::new();
    if now.passes != base.passes {
        extra.push_str(&format!(", {}", passes_word(now.passes)));
    }
    if now.blade_depth != base.blade_depth {
        match now.blade_depth {
            Some(d) => extra.push_str(&format!(", blade {d}")),
            None => extra.push_str(", no blade setting"),
        }
    }
    let line = this_job_line(now.speed, now.force);
    match line.strip_suffix(" (set by hand)") {
        Some(head) if !extra.is_empty() => format!("{head}{extra} (set by hand)"),
        _ => line,
    }
}

/// The card of the suggestion line: what a suggestion is, what this one
/// is based on, and last the type's setting when there is one.
pub fn suggestion_card(s: &Suggestion, type_hint: Option<&str>) -> String {
    let mut card = format!(
        "{}\n{}",
        suggestion_detail(s),
        crate::ui::groups::kept(&crate::ui::groups::full(
            super::super::materials_window::text::SUGGESTION_HINT
        ))
    );
    if !s.based_on.trim().is_empty() {
        card = crate::ui::groups::with_note(&card, &format!(" {}", s.based_on.trim()));
    }
    if let Some(h) = type_hint {
        card = crate::ui::groups::with_note(&card, &format!(" {h}"));
    }
    card
}

/// The button that clears the values set by hand when there is a
/// setting, and its card with the setting's values.
pub const BACK_TO_SETTING: &str = "Back to my setting";
pub fn back_to_setting_card(s: &YourSetting) -> String {
    let mut values = format!(
        "speed {}, force {}, {}",
        s.speed,
        s.force,
        passes_word(s.passes)
    );
    if let Some(d) = s.blade_depth {
        values.push_str(&format!(", blade {d}"));
    }
    format!(
        "Puts your setting back for this step: {values}. It clears the speed, force, passes and blade setting set by hand here, in one undo step."
    )
}
/// The same without a setting.
pub const BACK_TO_SUGGESTION: &str = "Back to the suggestion";
pub const BACK_TO_SUGGESTION_HINT: &str = "Puts FlatCraft's suggestion back for this step. It clears the speed, force, passes and blade setting set by hand here, in one undo step.";
/// The card of the "This job" line.
pub const THIS_JOB_TITLE: &str = "This job";
pub const THIS_JOB_HINT: &str = "This step cuts with values set by hand, not with your setting or FlatCraft's suggestion. They count for this step only.\nYou typed them, picked them with Use this or Lower, Standard and Higher, or gave the step its own passes or blade setting. If the cut works and you rate it, they become your setting.";
/// The card of the line that says why a setting ended.
pub const ENDED_TITLE: &str = "Setting ended";
pub const ENDED_HINT: &str = "A cut with your setting went wrong, so FlatCraft stopped using it and suggests new values from all your cuts.\nRate your next cut: if it works, it becomes your setting.";
/// The card of a quiet note under the lines.
pub const QUIET_NOTE_TITLE: &str = "Note";
pub const QUIET_NOTE_HINT: &str = "Why the values are what they are.\nIt can be a material that is not on this computer, a blade setting or number of passes nobody has cut with yet, or a blade without cuts of its own, which starts from the values of another blade.";
/// Why Lower / Standard / Higher are dimmed without a suggestion.
pub const NO_SUGGESTION_WHY: &str = "FlatCraft has no suggestion for this material on this machine: the machine cuts from its own app, or nothing is known yet. Set the values by hand in the cut values instead.";
/// Why the job's value buttons are dimmed on a pen step.
pub const PEN_VALUES_WHY: &str = "This step draws with a pen, at the pen's own speed and force, so the material's values do not apply. Switch the step's tool to Blade to use them.";

/// A line of the Job card with its card, wrapped in a narrow panel.
fn card_line(ui: &mut Ui, text: &str, ink: egui::Color32, title: &str, card: &str) -> Response {
    let r = ui.add(
        egui::Label::new(RichText::new(text).color(ink))
            .wrap()
            .selectable(false),
    );
    groups::card(&r, title, card, None, false);
    r
}

/// The material's lines on the Job card and in the Prepare bar's Material
/// list, for a cutter FlatCraft drives (an export shows none):
///
/// - what to set on the panel of a cutter that takes no force from
///   FlatCraft, quiet, and nothing else there;
/// - "Your setting: ..." while the step cuts with it, or "This job: ...
///   (set by hand)" when its values differ from it (from the suggestion
///   without a setting), with "Back to my setting" ("Back to the
///   suggestion");
/// - the reason line of a setting that just ended;
/// - "FlatCraft suggests: ..." in the quiet colour, with "Use this"
///   (always there; dimmed without a suggestion, or without a setting:
///   the job cuts with the suggestion then)
///   and the clip warning mark;
/// - the material's note (another pool, another blade, a missing
///   material), quiet.
pub fn material_lines(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    use super::super::materials_window::text;
    let (Some(m), Some(base)) = (&snap.material, &snap.material_default) else {
        return;
    };
    // The tool first: it says why the values are what they are. Without a
    // line about it, the card stands as it did.
    let tool_lines = snap.tool.has_lines() || snap.tool.pen_line.is_some();
    if tool_lines || m.source != ValueSource::NoMachine || snap.panel.is_some() {
        ui.add_space(metrics::SPACE_4);
    }
    super::super::step_tool::lines(ui, snap, t, actions);
    if let Some(line) = &snap.panel {
        let (title, card) = flatcraft_engine::materials::panel_card(line);
        card_line(ui, line, t.text_dim, title, card);
    }
    if m.source == ValueSource::NoMachine {
        return;
    }
    let step = snap.step();
    let pen = (step.tool == Tool::Pen).then_some(PEN_VALUES_WHY);
    let setting = match &snap.setting {
        SettingState::Active(s) => Some(s),
        _ => None,
    };
    let by_hand = set_by_hand(step, m, base);
    // Values of another blade, and those of a named pen, have their own
    // line above.
    let other_blade = snap.tool.other_values.is_some();
    if other_blade || snap.tool.pen_line.is_some() {
    } else if by_hand {
        let mut now = now_values(snap, m);
        if pen.is_some() {
            // A pen has no blade setting to name or to miss.
            now.blade_depth = base.blade_depth;
        }
        let line = this_job_text(&now, base);
        card_line(ui, &line, t.text, THIS_JOB_TITLE, THIS_JOB_HINT);
    } else if let Some(s) = setting {
        card_line(
            ui,
            &setting_line(s),
            t.text,
            text::SETTING_TITLE,
            &setting_card(s),
        );
    }
    if let SettingState::Ended { reason, .. } = &snap.setting {
        card_line(ui, reason, t.text_dim, ENDED_TITLE, ENDED_HINT);
    }
    let sug = snap.suggestion.as_ref();
    if let Some(s) = sug {
        let card = suggestion_card(s, snap.type_hint.as_deref());
        // A suggestion clipped to the machine's range has the warning
        // mark on its line.
        let clip = base.clip.as_deref();
        ui.horizontal(|ui| {
            if let Some(clip) = clip {
                ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
                let tex =
                    super::super::icons::texture(ui.ctx(), Icon::Warning, metrics::ICON_SMALL);
                let w = ui.add(
                    egui::Image::from_texture(egui::load::SizedTexture::new(
                        tex.id(),
                        egui::Vec2::splat(metrics::ICON_SMALL),
                    ))
                    .tint(t.warn)
                    .alt_text(text::CLIP_TITLE)
                    .sense(egui::Sense::hover()),
                );
                groups::card(&w, text::CLIP_TITLE, clip, None, false);
            }
            card_line(
                ui,
                &suggestion_line(s),
                t.text_dim,
                text::SUGGESTS_TITLE,
                &card,
            );
        });
    }
    // A pen draws every line once: nobody asks how its passes cut.
    let note = if pen.is_some() { &base.note } else { &m.note };
    if let Some(note) = note {
        card_line(ui, note, t.text_dim, QUIET_NOTE_TITLE, QUIET_NOTE_HINT);
    }
    blocks::buttons_line(ui, |ui| {
        // While the job cuts with the suggestion (no setting, nothing set
        // by hand) "In use" says so; else Use this, dimmed with its
        // reason when it does not apply.
        let why = pen.or(sug.is_none().then_some(NO_SUGGESTION_WHY));
        if why.is_none() && setting.is_none() && !by_hand && !other_blade {
            blocks::chip(ui, text::IN_USE, text::IN_USE_HINT);
            return;
        }
        let r = ui.add_enabled(why.is_none(), egui::Button::new(text::USE_THIS));
        groups::card(&r, text::USE_THIS, text::USE_THIS_HINT, why, false);
        if let Some(s) = sug
            && r.clicked()
            && why.is_none()
        {
            run(
                actions,
                snap,
                "job.set_overrides",
                with_step(
                    snap,
                    json!({ "speed": s.speed, "force": s.force, "passes": s.passes }),
                ),
            );
        }
        if by_hand || other_blade {
            let (label, card) = match setting {
                Some(s) => (BACK_TO_SETTING, back_to_setting_card(s)),
                None => (BACK_TO_SUGGESTION, BACK_TO_SUGGESTION_HINT.to_string()),
            };
            let r = ui.add_enabled(pen.is_none(), egui::Button::new(label));
            groups::card(&r, label, &card, pen, false);
            if r.clicked() && pen.is_none() {
                actions.push(Action::run(
                    snap.doc_id,
                    "steps.set",
                    json!({
                        "id": step.id.0,
                        "speed": null,
                        "force": null,
                        "passes": null,
                        "blade_setting": null,
                    }),
                ));
            }
        }
    });
}

/// A corner mode in words: "Turn in place", "Lift and overshoot 0.1 mm".
pub fn corner_mode_text(c: flatcraft_materials::facts::CornerModeSpec) -> String {
    match c {
        flatcraft_materials::facts::CornerModeSpec::Arc => {
            super::super::profiles_window::TURN_IN_PLACE.into()
        }
        flatcraft_materials::facts::CornerModeSpec::LiftOvershoot { overshoot_mm } => {
            format!("Lift and overshoot {overshoot_mm} mm")
        }
    }
}

/// The "Last time with this material" line from the cut log (the newest
/// rated cut with this material, else the newest), and a button that asks
/// how the newest cut nobody rated yet went.
pub fn last_time(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    if let Some(e) = &snap.last_time {
        ui.add_space(metrics::SPACE_4);
        let text = outcome::last_time_text(e);
        let r = ui.add(egui::Label::new(RichText::new(&text).color(t.text_dim)).wrap());
        super::super::groups::card(
            &r,
            "Last time",
            &format!(
                "From the cut log on this computer: the newest cut with {} that you rated, else the newest cut with it. The cut: {}.",
                crate::ui::groups::kept(&e.material),
                crate::ui::groups::kept(&outcome::cut_text(e))
            ),
            None,
            false,
        );
    }
    if let Some(e) = &snap.to_rate {
        let label = outcome::rate_label(e);
        let b = ui.button(&label);
        super::super::groups::card(
            &b,
            &label,
            &crate::ui::groups::with_note(
                outcome::ASK_HINT,
                &format!(" The cut: {}.", outcome::cut_text(e)),
            ),
            None,
            false,
        );
        if b.clicked() {
            actions.push(Action::AskOutcome(e.id.clone()));
        }
    }
}

// ---------------------------------------------------------------- step

/// The card of the step section.
pub const STEP_CARD: &str = "The settings of the step you work on: its name and colour, the tool, what you do before it, and whether the job waits.\nIts material and cut values follow below. Click another step's heading in the Objects list to edit that step.";
/// The card of the Name row.
pub const NAME_CARD: &str = "The step's name, as the Objects list, the job and the pause card show it.\nName it after what it does, like \"Pen lines\" or \"Kiss cut\". Enter keeps it, Esc keeps the old one.";
/// The card of the Tool row.
pub const TOOL_CARD: &str = "What sits in the tool holder for this step. A blade cuts; a pen draws every line once, as it is.\nWhen the tool changes from the step before, the job pauses so you can swap it.";
/// The same in a project of one step: no step before it, no pause.
pub const TOOL_CARD_ONE: &str = "What sits in the tool holder for this step. A blade cuts; a pen draws every line once, as it is.";
/// The cards of the tools, in the order Blade, Pen.
pub const TOOL_CARDS: [&str; 2] = [
    "Cuts the lines, with the material's overcut, the cut order and weeding.",
    "Draws every line once, as it is: no overcut, no weeding, no blade tricks. A new pen step starts at force 10 and speed 5.",
];
/// The card of the Blade setting row.
pub const BLADE_SETTING_CARD: &str = "The number to turn the blade cap to for this step, from 1 (shallow) to 10 (deep). FlatCraft does not turn it.\nThe pause before the step reminds you. It starts at the material's blade hint, so set it only when this step cuts deeper or shallower, like a cut through the backing.";
/// The card of the Note field.
pub const NOTE_CARD: &str = "What you do by hand before this step, in plain words, like \"Put in the black pen\".\nThe job pauses before the step and shows it on the pause card. A note always means a pause.";
/// The card of the pause switch.
pub const PAUSE_CARD: &str = "The job waits for you before this step, so you can look at the mat or change something.\nOff, the step starts by itself right after the step before, as long as nothing needs your hands.";
/// The card of the mat switch.
pub const MAT_STAYS_CARD: &str = "The mat stays in the machine after this step, so the next step cuts in exactly the same place.\nOff, the mat comes out after this step and the pause asks you to load it again.";
/// Why the mat switch is dimmed on the last step.
pub const MAT_LAST: &str = "This is the last step: the job ends after it, so there is no next step to keep the mat for. Add a step after it to use this.";
/// The card of the Colour row.
pub const COLOUR_CARD: &str = super::super::objects::STEP_COLOUR_CARD;

/// The row label of a step's material colour.
pub const MATERIAL_COLOUR: &str = super::super::objects::MATERIAL_COLOUR;

/// The Material colour row of the active step: None, the material
/// colours and "Other colour...". A pick is one `steps.set`, so one undo
/// step. In the step section and in the Prepare bar's Material list.
pub fn material_colour_row(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let card = super::super::objects::MATERIAL_COLOUR_CARD;
    let step = snap.step();
    blocks::actions_row(ui, MATERIAL_COLOUR, card, |ui| {
        ui.spacing_mut().item_spacing.x = metrics::SPACE_2;
        let key = super::super::objects::material_colour_key(snap.doc_id, step.id.0);
        if let Some(c) =
            super::super::objects::material_colour_swatches(ui, t, step.material_colour, key)
        {
            let hex = c.map(flatcraft_core::colour::to_hex);
            actions.push(Action::run(
                snap.doc_id,
                "steps.set",
                json!({ "id": step.id.0, "material_colour": hex }),
            ));
        }
    });
}

/// The name of a tool.
pub fn tool_name(t: Tool) -> &'static str {
    match t {
        Tool::Blade => "Blade",
        Tool::Pen => "Pen",
    }
}

/// The Tool row of the active step: Blade or Pen. A pick is one `steps.set`,
/// so one undo step.
fn tool_row(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let step = snap.step();
    let tools = [Tool::Blade, Tool::Pen].map(|k| (k, tool_name(k).to_string()));
    let mut picked = None;
    let card = if several(snap) {
        TOOL_CARD
    } else {
        TOOL_CARD_ONE
    };
    blocks::row(ui, TOOL, card, None, |ui| {
        let (r, p) = combo(
            ui,
            TOOL,
            tool_name(step.tool),
            &tools,
            &TOOL_CARDS,
            Some(&step.tool),
            Some(&step.tool),
            true,
        );
        picked = p;
        r
    });
    if let Some(k) = picked {
        let key = match k {
            Tool::Blade => "blade",
            Tool::Pen => "pen",
        };
        actions.push(Action::run(
            snap.doc_id,
            "steps.set",
            json!({ "id": step.id.0, "tool": key }),
        ));
    }
}

/// The step section: name, colour, tool, note, the pause before the step
/// (not on the first step; dimmed and on while the step needs a hand
/// action) and the mat after it. Only with two or more steps; its title
/// is the step's name.
fn step_section(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let step = snap.step();
    let index = snap.steps.iter().position(|r| r.id == step.id.0);
    let first = index == Some(0);
    let last = index == Some(snap.steps.len() - 1);
    let reason = index.and_then(|i| snap.steps[i].hand_action_reason.clone());
    let pauses = step.pause_before || reason.is_some();
    let mut parts = vec![tool_name(step.tool).to_string()];
    if !first {
        parts.push(
            if pauses {
                "pauses before"
            } else {
                "starts by itself"
            }
            .to_string(),
        );
    }
    if !step.note.trim().is_empty() {
        parts.push("note".into());
    }
    let summary = parts.join(" · ");
    let id = step.id.0;
    let doc_id = snap.doc_id;
    let set_step = move |step: u32, params: Value| {
        let mut p = params;
        p["id"] = json!(step);
        Action::run(doc_id, "steps.set", p)
    };
    let set = move |params: Value| set_step(id, params);
    blocks::section_named(
        ui,
        STEP,
        &step.name,
        STEP_TITLE,
        STEP_CARD,
        &summary,
        true,
        |ui| {
            blocks::labels(ui, &[STEP_NAME, "Colour", MATERIAL_COLOUR, TOOL]);
            let mut renamed = None;
            blocks::row(ui, STEP_NAME, NAME_CARD, None, |ui| {
                let (r, done) = committed_text(
                    ui,
                    egui::Id::unique(("flatcraft-step-name", doc_id)),
                    id,
                    &step.name,
                    false,
                    "",
                );
                renamed = done.filter(|(_, n)| !n.trim().is_empty());
                r
            });
            if let Some((to, name)) = renamed {
                actions.push(set_step(to, json!({ "name": name.trim() })));
            }
            blocks::actions_row(ui, "Colour", COLOUR_CARD, |ui| {
                ui.spacing_mut().item_spacing.x = metrics::SPACE_2;
                if let Some(c) = super::super::objects::colour_swatches(
                    ui,
                    snap,
                    t,
                    "Step colour",
                    step.colour.0,
                ) {
                    actions.push(set(json!({ "colour": c })));
                }
            });
            material_colour_row(ui, snap, t, actions);
            tool_row(ui, snap, actions);
            ui.add_space(metrics::SPACE_4);
            // Painted, so only the field reads as "Note".
            let galley =
                ui.painter()
                    .layout_no_wrap(STEP_NOTE.to_string(), metrics::body(), t.text_dim);
            let (rect, r) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
            ui.painter().galley(rect.left_top(), galley, t.text_dim);
            groups::card(&r, STEP_NOTE, NOTE_CARD, None, false);
            ui.add_space(metrics::SPACE_2);
            let (r, note) = committed_text(
                ui,
                egui::Id::unique(("flatcraft-step-note", doc_id)),
                id,
                &step.note,
                true,
                NOTE_HINT,
            );
            set_name(ui, &r, STEP_NOTE);
            groups::card(&r, STEP_NOTE, NOTE_CARD, None, false);
            if let Some((to, note)) = note {
                actions.push(set_step(to, json!({ "note": note })));
            }
            ui.add_space(metrics::SPACE_4);
            if !first {
                let r = blocks::switch_row(ui, PAUSE_BEFORE, PAUSE_CARD, pauses, reason.as_deref());
                if r.clicked() && reason.is_none() {
                    actions.push(set(json!({ "pause_before": !pauses })));
                }
            }
            let why = last.then_some(MAT_LAST);
            let r = blocks::switch_row(ui, MAT_STAYS, MAT_STAYS_CARD, step.mat_stays_loaded, why);
            if r.clicked() && why.is_none() {
                actions.push(set(json!({ "mat_stays_loaded": !step.mat_stays_loaded })));
            }
        },
        None,
    );
}

/// A text field that sends its text once it is done: on Enter (one line)
/// or when it loses the keyboard, and only when the text changed. Esc
/// keeps the old text. While it has the keyboard it keeps what is typed;
/// otherwise it shows `current`, so an undo or an agent's change shows at
/// once. Returns the field and the text to send.
fn committed_text(
    ui: &mut Ui,
    id: egui::Id,
    step: u32,
    current: &str,
    multiline: bool,
    hint: &str,
) -> (Response, Option<(u32, String)>) {
    // What was typed, with the step it was typed for and that step's text
    // then. The field is the same for every step: when another step shows
    // before the field saw itself lose the keyboard (a click on another
    // step's heading), the text still goes to its own step.
    type Typed = (u32, String, String);
    let typed: Option<Typed> = ui.ctx().data(|d| d.get_temp(id));
    let mut done = None;
    let mut text = match typed {
        Some((s, _, text)) if s == step => text,
        Some((s, before, text)) => {
            if text != before {
                done = Some((s, text));
            }
            current.to_string()
        }
        None => current.to_string(),
    };
    let edit = if multiline {
        egui::TextEdit::multiline(&mut text).desired_rows(3)
    } else {
        egui::TextEdit::singleline(&mut text)
    };
    let r = ui.add(
        edit.id(id.with("field"))
            .hint_text(hint)
            .desired_width(ui.available_width()),
    );
    if r.has_focus() {
        let typed: Typed = (step, current.to_string(), text);
        ui.ctx().data_mut(|d| d.insert_temp(id, typed));
    } else {
        // Done: on Enter, or when the keyboard went elsewhere. Esc keeps
        // the old text.
        let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if !escaped && text != current {
            done = Some((step, text));
        }
        ui.ctx().data_mut(|d| d.remove::<Typed>(id));
    }
    (r, done)
}

/// The step's blade setting (blade steps of a document of several
/// steps): a list of 1 to 10 and the material's hint, with the change dot
/// and the reset arrow against the material. `material` is resolved
/// without the step's own passes and blade setting
/// ([`Snapshot::material_default`]), so "From the material (N)" names the
/// material's depth, not the one picked here.
fn blade_setting_row(
    ui: &mut Ui,
    snap: &Snapshot,
    material: &flatcraft_materials::MaterialProfile,
    actions: &mut Vec<Action>,
) {
    let step = snap.step();
    let hint = material.blade_depth.map(|d| d.to_string());
    let from_material = match &hint {
        Some(h) => format!("From the material ({h})"),
        None if snap.tool.several() => "From the material (no number yet)".to_string(),
        None => "From the material (none)".to_string(),
    };
    let mut choices: Vec<(Option<u8>, String)> = vec![(None, from_material.clone())];
    choices.extend((1..=10u8).map(|n| (Some(n), blade_setting_choice(n))));
    let mut cards = vec![from_material_card(hint.as_deref())];
    cards.extend((1..=10u8).map(blade_setting_choice_card));
    let cards: Vec<&str> = cards.iter().map(String::as_str).collect();
    // A pen has no blade, and not every blade has a cap: the row stays,
    // dimmed, and says why.
    let why = (step.tool == Tool::Pen)
        .then_some(PEN_NO_BLADE)
        .or(material.no_cap.then_some(NO_NUMBERED_CAP));
    let shown = match step.blade_setting {
        Some(n) => blade_setting_choice(n),
        None => from_material,
    };
    let changed = step
        .blade_setting
        .is_some_and(|n| hint.as_deref() != Some(n.to_string().as_str()));
    let source = SourceValue {
        label: format!("the material {}", material.name),
        value: hint.clone().unwrap_or_else(|| "no setting".into()),
        changed,
        reset: Action::run(
            snap.doc_id,
            "steps.set",
            json!({ "id": step.id.0, "blade_setting": null }),
        ),
    };
    let mut picked = None;
    let r = blocks::row_dimmed(
        ui,
        BLADE_SETTING,
        BLADE_SETTING_CARD,
        why,
        Some(source),
        |ui| {
            let (r, p) = combo(
                ui,
                BLADE_SETTING,
                &shown,
                &choices,
                &cards,
                Some(&step.blade_setting),
                Some(&step.blade_setting),
                why.is_none(),
            );
            picked = p;
            r
        },
    );
    if why.is_some() {
        return;
    }
    if let Some(v) = picked {
        actions.push(Action::run(
            snap.doc_id,
            "steps.set",
            json!({ "id": step.id.0, "blade_setting": v }),
        ));
    }
    actions.extend(r.reset);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A weeding row with its "mm" never takes more than the width it
    /// has: a row that over-asks would widen a resizable panel on every
    /// frame. Widths with fractions, at 1x and 2x, in the app's style and
    /// in egui's own (whose body text is larger).
    #[test]
    fn weed_rows_use_at_most_their_width() {
        for themed in [true, false] {
            weed_rows_fit(themed);
        }
    }

    fn weed_rows_fit(themed: bool) {
        let ctx = egui::Context::default();
        crate::ui::fonts::install(&ctx);
        if themed {
            crate::ui::theme::apply(&ctx, &Tokens::light(), false);
        }
        for ppp in [1.0, 2.0] {
            for w in [240.0, 256.5, 263.25, 271.75, 296.0] {
                let mut used = 0.0;
                for _ in 0..2 {
                    let input = egui::RawInput {
                        viewports: std::iter::once((
                            egui::ViewportId::ROOT,
                            egui::ViewportInfo {
                                native_pixels_per_point: Some(ppp),
                                ..Default::default()
                            },
                        ))
                        .collect(),
                        ..Default::default()
                    };
                    let mut out = ctx.run_ui(input, |ui| {
                        let rect = egui::Rect::from_min_size(
                            ui.max_rect().min,
                            egui::vec2(w, metrics::ROW * 2.0),
                        );
                        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                        blocks::panel_spacing(&mut child);
                        weed_mm(
                            &mut child,
                            "Box margin",
                            2.0,
                            (0.0, 50.0),
                            Setting::WeedMargin,
                            None,
                            None,
                        );
                        weed_mm(
                            &mut child,
                            "Line spacing",
                            10.0,
                            (1.0, 100.0),
                            Setting::WeedSpacing,
                            Some(WEED_LINES_OFF),
                            None,
                        );
                        used = child.min_rect().width();
                    });
                    out.textures_delta.clear();
                }
                assert!(used <= w + 1e-3, "{used} of {w} at {ppp}x, themed {themed}");
            }
        }
    }
}
