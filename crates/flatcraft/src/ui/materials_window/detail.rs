//! The details of the picked material, on the right of Materials: the
//! heading with the pin, "Your setting", FlatCraft's
//! suggestion with its range, word and count and Lower / Standard /
//! Higher, the actions, the facts, the tips, the person's notes and the
//! rated cuts. Every control has its card; what does not apply now stays
//! visible, dimmed, and its card says why and what to do.
//!
//! The panel only draws and says what was asked for ([`Do`]); the window
//! does it (registry commands for the job, the session's own methods for
//! settings, notes and hidden points).

use egui::{Align, Layout, RichText, Sense, Ui, Vec2};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::{self, CutPoint, CutValues, Detail, HiddenPoint, NarrowWhy};
use flatcraft_engine::test_project::TestRoom;
use flatcraft_materials::facts::{Band, CutIntent};
use flatcraft_materials::layers::Kind;
use flatcraft_materials::mapping;
use flatcraft_materials::observe::ObsSource;
use flatcraft_materials::record::{CutResult, RecordOrigin};
use flatcraft_materials::setting::SettingState;
use flatcraft_materials::suggest::{Confidence, NoRange, Suggestion, lower_standard_higher};

use super::list::{Conv, Units};
use super::{Do, parts, text};
use crate::ui::frame::FrameCx;
use crate::ui::groups::card;
use crate::ui::icons::{self, Icon};
use crate::ui::inspector::blocks;
use crate::ui::rails::{self, Side, SidePanel, Summary};
use crate::ui::settings::set_name;
use crate::ui::theme::Tokens;
use crate::ui::{IconLook, icon_button, metrics, outcome};

/// The job the window's buttons act on: the open document's active step.
/// `None` when the person came from Home, or the plotter preset of the
/// design is gone.
#[derive(Debug, Clone, PartialEq)]
pub struct JobContext {
    pub doc_id: u64,
    /// Where the job goes: the machine and the preset it is planned with.
    pub goes: flatcraft_engine::destination::Goes,
    /// The active step's id.
    pub step: u32,
    /// The canonical id of the material the active step cuts (after
    /// links and fallbacks) and its name.
    pub material: String,
    pub material_name: String,
    /// The person's machine of the job's plotter, and its name (else the
    /// plotter's).
    pub machine: Option<MachineId>,
    pub machine_name: String,
    /// The blade of the active step, by the id its cuts have.
    pub blade: Option<String>,
    /// Why the numbers shown cannot go on the step: they are of the blade a
    /// step without a pick uses, and this one cuts with another one.
    pub other_blade: Option<String>,
    /// Why "Save as my setting" is dimmed: the step's values were typed for
    /// another blade than it cuts with.
    pub save_why: Option<String>,
    /// What the active step cuts with now: its material's values with the
    /// step's overrides over them.
    pub values: CutValues,
    /// Those values are invented: nothing is known about the material
    /// on this machine and no force was typed
    /// ([`materials::invented_values`]). They are never saved.
    pub invented: bool,
    /// The person typed the active step's force.
    pub force_typed: bool,
    /// The active step draws with a pen: the material's values do not
    /// apply to it, and its own are no blade setting.
    pub pen: bool,
}

/// What the panel shows for the selected material.
pub struct Panel<'a> {
    pub detail: &'a Detail,
    /// The name of the material's type.
    pub type_name: &'a str,
    /// The canonical id of the material.
    pub canonical: &'a str,
    /// "Narrow it down"'s ladder, or why there is none.
    pub narrow: Option<NarrowWhy>,
    /// The blade a force ladder uses, when the numbers are for another one.
    pub ladder_blade: Option<&'a str>,
    /// Own products linked to this built-in one: id and name.
    pub linked: &'a [(String, String)],
    /// The window's machine and its name.
    pub machine: Option<&'a MachineId>,
    pub machine_name: &'a str,
    /// The machine cuts from another app: FlatCraft has no values for it.
    pub export: bool,
    pub conv: Option<&'a Conv>,
    /// The units the values show in (the window's Units switch).
    pub units: Units,
    /// Worked ladder squares that cannot become the setting for the
    /// blade the numbers are for, by record id, and why.
    pub save_cut_why: &'a std::collections::BTreeMap<String, String>,
    /// The built-in product this own product matches: id and name.
    pub offer: Option<&'a (String, String)>,
    /// An own product has built-in products of its type to link to.
    pub can_link: bool,
    /// The person has a machine FlatCraft drives, for Add a result.
    pub driven: bool,
    /// It is the default material (Settings), which is not deleted.
    pub is_default: bool,
    /// The force range of the machine's plotter.
    pub force_range: [u8; 2],
    pub job: Option<&'a JobContext>,
    /// Why the job's actions are dimmed without a job ([`Shown::no_job`]).
    pub no_job: &'static str,
    /// Why no force ladder can be added now (an export, another machine
    /// than the job's, a full job).
    pub ladder_why: Option<&'a str>,
    /// Where the ladder and the narrow one can go.
    pub rooms: [TestRoom; 2],
    /// The buttons drawn so far that need [`Spot`].
    pub(super) spots: std::cell::RefCell<Vec<Spot>>,
}

/// The notes field while it is shown: the material it belongs to, the
/// text in the field and the text saved last.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NotesEdit {
    pub id: String,
    pub text: String,
    pub saved: String,
    /// The text could not be written before.
    pub refused: bool,
}

impl NotesEdit {
    /// The field holds text that is not saved yet.
    pub fn unsaved(&self) -> bool {
        self.text != self.saved
    }
}

/// The section ids start with this, so they never clash with the side
/// panels' (the open sections are kept in the preferences).
const ID: &str = "materials.detail";

fn id(part: &str) -> String {
    format!("{ID}.{part}")
}

/// A line of text that wraps, with its card.
fn line(ui: &mut Ui, s: &str, ink: egui::Color32, title: &str, hint: &str) -> egui::Response {
    let r = ui.add(
        egui::Label::new(RichText::new(s).color(ink))
            .wrap()
            .selectable(false),
    );
    card(&r, title, hint, None, false);
    r
}

/// A button of the details whose click must mean what the person saw: its
/// widget and what it asks for.
#[derive(Debug, Clone)]
pub(super) struct Spot {
    pub id: egui::Id,
    pub ask: Do,
}

/// Notes what a click on the button `r` asks for.
fn spot(p: &Panel, r: &egui::Response, ask: Do) {
    if r.enabled() {
        p.spots.borrow_mut().push(Spot { id: r.id, ask });
    }
}

/// A [`button`] that reads or writes the job, or takes numbers of the
/// details.
fn job_button(
    ui: &mut Ui,
    p: &Panel,
    (label, hint): (&str, &str),
    why: Option<&str>,
    ask: Do,
    out: &mut Vec<Do>,
) {
    let r = ui.add_enabled(why.is_none(), egui::Button::new(label));
    card(&r, label, hint, why, false);
    spot(p, &r, ask.clone());
    if r.clicked() {
        out.push(ask);
    }
}

/// A button with its card, dimmed with `why`. Returns whether it was
/// clicked.
fn button(ui: &mut Ui, label: &str, hint: &str, why: Option<&str>) -> bool {
    let r = ui.add_enabled(why.is_none(), egui::Button::new(label));
    card(&r, label, hint, why, false);
    r.clicked()
}

/// A speed in the units shown: "5", or "50 mm/s" in grams and mm/s.
/// `known` is the mm/s FlatCraft has for it; `prefer` uses it before the
/// machine's mapping (a cut of another machine model).
fn speed_text(p: &Panel, v: u8, known: Option<f64>, prefer: bool) -> String {
    let mapped = || {
        p.conv
            .and_then(|c| c.speed.as_ref())
            .map(|m| m.forward(f64::from(v)).value)
    };
    let mm_s = if prefer {
        known.or_else(mapped)
    } else {
        mapped().or(known)
    };
    match (p.units, mm_s) {
        (Units::GramsMmS, Some(x)) => format!("{x:.0} mm/s"),
        _ => v.to_string(),
    }
}

/// A force in the units shown: "10", or "70 g" in grams and mm/s.
fn force_text(p: &Panel, v: u8, known: Option<f64>, prefer: bool) -> String {
    let mapped = || {
        p.conv
            .and_then(|c| c.force.as_ref())
            .map(|m| m.forward(f64::from(v)).value)
    };
    let g = if prefer {
        known.or_else(mapped)
    } else {
        mapped().or(known)
    };
    match (p.units, g) {
        (Units::GramsMmS, Some(x)) => format!("{x:.0} g"),
        _ => v.to_string(),
    }
}

/// Speed, force, passes and the blade: "speed 5 · force 10 · 1 pass", in
/// grams and mm/s "50 mm/s · 70 g · 1 pass" as the list shows them.
fn values(
    p: &Panel,
    speed: u8,
    force: u8,
    passes: u32,
    depth: Option<u8>,
    known: (Option<f64>, Option<f64>),
) -> String {
    let n = if passes == 1 { "pass" } else { "passes" };
    let mut s = match p.units {
        Units::Machine => format!("speed {speed} · force {force} · {passes} {n}"),
        Units::GramsMmS => format!(
            "{} · {} · {passes} {n}",
            speed_text(p, speed, known.1, false),
            force_text(p, force, known.0, false)
        ),
    };
    if let Some(d) = depth {
        s.push_str(&format!(" · blade {d}"));
    }
    s
}

fn confidence_hint(c: Confidence) -> &'static str {
    match c {
        Confidence::StartingGuess => text::STARTING_GUESS_HINT,
        Confidence::AFewCuts => text::A_FEW_CUTS_HINT,
        Confidence::WellTested => text::WELL_TESTED_HINT,
        Confidence::DialledIn => text::DIALLED_IN_HINT,
    }
}

/// Why the buttons that change the job's values are dimmed: no document,
/// a pen step (as on the Job card), another material in the active step,
/// another machine (F11).
fn job_why(p: &Panel) -> Option<String> {
    let Some(job) = p.job else {
        return Some(p.no_job.into());
    };
    if job.pen {
        return Some(crate::ui::inspector::job::PEN_VALUES_WHY.into());
    }
    if job.material != p.canonical {
        return Some(text::other_material(&job.material_name));
    }
    if job.machine.as_ref() != p.machine {
        return Some(text::other_machine(p.machine_name, &job.machine_name));
    }
    None
}

/// The rail: the picked material's name, or that it is not on this
/// computer.
pub(crate) fn summary(cx: &FrameCx<'_>) -> Summary {
    let st = &cx.app.ui.materials;
    let picked = st.selected.is_some();
    let unknown = || picked.then(|| crate::ui::journal::UNKNOWN_MATERIAL.to_string());
    let name = st.picked_name().or_else(unknown);
    Summary {
        parts: vec![name.unwrap_or_else(|| text::NONE_PICKED_RAIL.to_string())],
        dot: None,
        filter: None,
    }
}

/// The open panel: its header with the fold button, then the details.
pub(crate) fn content(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let t = cx.app.tokens;
    let kind = SidePanel::MaterialDetails;
    let fold = rails::header(ui, kind, Side::Right, text::DETAILS_TITLE);
    ui.add_space(metrics::SPACE_8);
    let st = &mut cx.app.ui.materials;
    // Taken for the drawing: the details write into the rest of the state.
    if let Some(now) = st.drawn_from.take() {
        let mut asked = Vec::new();
        parts::details_ui(ui, st, &now.0, &t, &mut asked);
        st.asked.extend(asked);
        st.drawn_from = Some(now);
    }
    if fold {
        cx.app.ui.prepare.panels.set_collapsed(kind, true);
    }
}

/// The notes field, and the notes that could not be saved, by material.
type Notes<'a> = (
    &'a mut Option<NotesEdit>,
    &'a mut std::collections::BTreeMap<String, String>,
);

/// The panel. `pinned` is the pinned material, `notes` the notes field.
pub(super) fn detail_panel(
    ui: &mut Ui,
    p: &Panel,
    notes: Notes,
    pinned: &mut Option<String>,
    t: &Tokens,
    out: &mut Vec<Do>,
) {
    blocks::panel_spacing(ui);
    heading(ui, p, pinned, t);
    if let Some(name) = &p.detail.blade {
        let s = text::for_blade(name);
        line(ui, &s, t.text, text::FOR_BLADE_TITLE, text::FOR_BLADE_HINT);
        ui.add_space(metrics::SPACE_4);
    }
    if let SettingState::Active(s) = &p.detail.setting {
        blocks::section_named(
            ui,
            &id("setting"),
            text::SETTING_TITLE,
            text::SETTING_NAME,
            text::SETTING_HINT,
            &values(p, s.speed, s.force, s.passes, s.blade_depth, (None, None)),
            true,
            |ui| {
                line(
                    ui,
                    &values(p, s.speed, s.force, s.passes, s.blade_depth, (None, None)),
                    t.text,
                    text::SETTING_TITLE,
                    text::SETTING_HINT,
                );
                line(
                    ui,
                    &text::setting_from(&outcome::day(&s.at)),
                    t.text_dim,
                    text::SETTING_TITLE,
                    text::SETTING_HINT,
                );
                ui.add_space(metrics::SPACE_4);
            },
            None,
        );
    }
    suggestion(ui, p, t, out);
    actions(ui, p, t, out);
    facts(ui, p);
    tips(ui, p, t);
    notes_section(ui, p, notes, out);
    cuts(ui, p, t, out);
}

/// The name, the brand and type, the "yours" badge and the pin.
fn heading(ui: &mut Ui, p: &Panel, pinned: &mut Option<String>, t: &Tokens) {
    let m = &p.detail.material;
    let name = m.display_name();
    let hint = text::heading_hint(p.machine_name);
    let r = ui.add(
        egui::Label::new(RichText::new(&name).font(metrics::heading()).color(t.text))
            .wrap()
            .selectable(false),
    );
    card(&r, &name, &hint, None, false);
    let sub = match (&m.kind, &m.brand) {
        (Kind::Product, Some(b)) => format!("{b} · {}", p.type_name),
        (Kind::Product, None) => p.type_name.to_string(),
        (Kind::Type, _) => format!("{} · {}", text::ANY_BRAND, p.type_name),
    };
    ui.horizontal(|ui| {
        // The badge and the pin keep their room: the line is cut short
        // before them.
        let gap = ui.spacing().item_spacing.x;
        let badge = if m.own {
            ui.painter()
                .layout_no_wrap(text::YOURS.to_string(), metrics::caption(), t.text_dim)
                .size()
                .x
                + gap
        } else {
            0.0
        };
        let room = badge + metrics::ICON_BUTTON + gap;
        let r = ui
            .scope(|ui| {
                ui.set_max_width((ui.available_width() - room).max(0.0));
                ui.add(
                    egui::Label::new(
                        RichText::new(&sub)
                            .font(metrics::secondary())
                            .color(t.text_dim),
                    )
                    .truncate()
                    .selectable(false),
                )
            })
            .inner;
        card(&r, &name, &hint, None, false);
        if m.own {
            let b = ui.add(
                egui::Label::new(
                    RichText::new(text::YOURS)
                        .font(metrics::caption())
                        .color(t.text_dim),
                )
                .selectable(false),
            );
            card(&b, text::YOURS, text::YOURS_HINT, None, false);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let on = pinned.as_deref() == Some(m.id.as_str());
            let (icon, label, hint) = if on {
                (Icon::PinOff, text::UNPIN, text::UNPIN_HINT)
            } else {
                (Icon::Pin, text::PIN, text::PIN_HINT)
            };
            if icon_button(ui, icon, IconLook::Boxed, label, hint, None).clicked() {
                *pinned = if on { None } else { Some(m.id.clone()) };
            }
        });
    });
    ui.add_space(metrics::SPACE_8);
}

/// "FlatCraft suggests": the values, the range, the word and count, what
/// it is based on, a clip warning, Use this, Lower / Standard / Higher,
/// the other pools and the person's disagreeing cuts.
fn suggestion(ui: &mut Ui, p: &Panel, t: &Tokens, out: &mut Vec<Do>) {
    let d = p.detail;
    let main = d.pools.first();
    let sug = main.and_then(|(_, s)| s.as_ref());
    let hint = match &d.type_hint {
        Some(h) => crate::ui::groups::with_note(text::SUGGESTION_HINT, &format!(" {h}")),
        None => text::SUGGESTION_HINT.to_string(),
    };
    let summary = sug.map_or_else(String::new, |s| {
        values(
            p,
            s.speed,
            s.force,
            s.passes,
            s.blade_depth,
            (Some(s.grams), s.speed_mm_s),
        )
    });
    blocks::section(
        ui,
        &id("suggests"),
        text::SUGGESTS_TITLE,
        &hint,
        &summary,
        true,
        |ui| {
            let Some(s) = sug else {
                let why = if p.export {
                    text::EXPORT_NO_VALUES
                } else {
                    text::NO_SUGGESTION
                };
                line(ui, why, t.text_dim, text::SUGGESTS_TITLE, &hint);
                ui.add_space(metrics::SPACE_4);
                return;
            };
            suggested(ui, p, s, &hint, t, out);
            if let Some((key, _)) = main {
                for (k, other) in d.pools.iter().skip(1) {
                    let Some(o) = other else { continue };
                    let what = text::pool_what(k.depth, k.passes, k.depth != key.depth);
                    let s = text::pool_line(
                        &what,
                        &speed_text(p, o.speed, o.speed_mm_s, false),
                        &force_text(p, o.force, Some(o.grams), false),
                        o.confidence.word(),
                    );
                    line(ui, &s, t.text_dim, &what, text::POOLS_HINT);
                }
            }
            if let Some(dis) = &d.disagree {
                line(ui, dis, t.text, text::SUGGESTS_TITLE, text::DISAGREE_HINT);
            }
            ui.add_space(metrics::SPACE_4);
        },
        None,
    );
}

/// The card of the suggestion's values line: the suggestion card, the
/// grams, and last the type's setting when there is one.
pub(super) fn values_hint(d: &Detail, s: &Suggestion) -> String {
    let mut h = text::SUGGESTION_HINT.to_string();
    match s.speed_mm_s {
        Some(v) => h.push_str(&format!(" About {:.0} g at {v:.0} mm/s.", s.grams)),
        None => h.push_str(&format!(" About {:.0} g.", s.grams)),
    }
    if let Some(t) = &d.type_hint {
        h.push(' ');
        h.push_str(t);
    }
    h
}

fn suggested(ui: &mut Ui, p: &Panel, s: &Suggestion, hint: &str, t: &Tokens, out: &mut Vec<Do>) {
    let main = values(
        p,
        s.speed,
        s.force,
        s.passes,
        s.blade_depth,
        (Some(s.grams), s.speed_mm_s),
    );
    line(
        ui,
        &main,
        t.text,
        text::SUGGESTS_TITLE,
        &values_hint(p.detail, s),
    );
    let range = match s.no_range {
        Some(NoRange::CutsDisagree) => text::NO_RANGE.to_string(),
        Some(NoRange::TooFewCuts) => text::NO_RANGE_YET.to_string(),
        None => text::range(
            &force_text(p, s.range.0, None, false),
            &force_text(p, s.range.1, None, false),
        ),
    };
    line(ui, &range, t.text, text::SUGGESTS_TITLE, text::RANGE_HINT);
    let word = s.confidence.word();
    line(
        ui,
        &text::confidence(word, s.counts.total, s.counts.own),
        t.text,
        word,
        confidence_hint(s.confidence),
    );
    if !s.based_on.is_empty() {
        line(ui, &s.based_on, t.text_dim, text::SUGGESTS_TITLE, hint);
    }
    if let Some(note) = &s.note {
        use crate::ui::inspector::job::{QUIET_NOTE_HINT, QUIET_NOTE_TITLE};
        line(ui, note, t.text_dim, QUIET_NOTE_TITLE, QUIET_NOTE_HINT);
    }
    if let (Some(clip), Some(c)) = (&s.clip, p.conv) {
        let why = mapping::clip_text(clip, &c.short, &c.word, c.range);
        ui.horizontal(|ui| {
            let tex = icons::texture(ui.ctx(), Icon::Warning, metrics::ICON_SMALL);
            let w = ui.add(
                egui::Image::from_texture(egui::load::SizedTexture::new(
                    tex.id(),
                    Vec2::splat(metrics::ICON_SMALL),
                ))
                .tint(t.warn)
                .sense(Sense::hover()),
            );
            card(&w, text::CLIP_TITLE, &why, None, false);
            line(ui, &why, t.text, text::CLIP_TITLE, &why);
        });
    }
    // The job's values: dimmed unless the job cuts this material on this
    // machine (F11), with the blade these numbers are of.
    let why = job_why(p).or_else(|| p.job.and_then(|j| j.other_blade.clone()));
    let lsh = lower_standard_higher(s, p.force_range);
    let now = p.job.map(|j| j.values.force);
    blocks::buttons_line(ui, |ui| {
        // While the job cuts with the suggestion (no setting, the values
        // are the suggestion's) "In use" stands in Use this's place.
        let in_use = why.is_none()
            && !matches!(p.detail.setting, SettingState::Active(_))
            && p.job.is_some_and(|j| {
                (j.values.speed, j.values.force, j.values.passes) == (s.speed, s.force, s.passes)
            });
        if in_use {
            crate::ui::inspector::blocks::chip(ui, text::IN_USE, text::IN_USE_HINT);
        } else {
            let ask = Do::SetValues {
                speed: s.speed,
                force: s.force,
                passes: s.passes,
            };
            let named = (text::USE_THIS, text::USE_THIS_HINT);
            job_button(ui, p, named, why.as_deref(), ask, out);
        }
        for (label, force) in [
            (text::LOWER, lsh[0]),
            (text::STANDARD, lsh[1]),
            (text::HIGHER, lsh[2]),
        ] {
            let on = why.is_none() && now == Some(force);
            let r = ui.add_enabled(why.is_none(), egui::Button::selectable(on, label));
            let hint =
                crate::ui::groups::with_note(text::LSH_HINT, &format!(" {label}: force {force}."));
            card(&r, label, &hint, why.as_deref(), false);
            let ask = Do::SetValues {
                speed: s.speed,
                force,
                passes: s.passes,
            };
            spot(p, &r, ask.clone());
            if r.clicked() {
                out.push(ask);
            }
        }
    });
}

/// Use this material, Save as my setting, the ladders, Add a result and
/// what the person can do with an own material.
fn actions(ui: &mut Ui, p: &Panel, t: &Tokens, out: &mut Vec<Do>) {
    let d = p.detail;
    let m = &d.material;
    blocks::section(
        ui,
        &id("actions"),
        text::ACTIONS_TITLE,
        text::ACTIONS_HINT,
        "",
        true,
        |ui| {
            blocks::buttons_line(ui, |ui| {
                let use_why = match p.job {
                    None => Some(p.no_job.to_string()),
                    Some(j) if j.material == p.canonical => {
                        Some(text::USE_IN_JOB_ALREADY.to_string())
                    }
                    Some(_) => None,
                };
                let named = (text::USE_IN_JOB, text::USE_IN_JOB_HINT);
                let ask = Do::Use(m.id.clone());
                job_button(ui, p, named, use_why.as_deref(), ask, out);
                let save_why = if p.export {
                    Some(materials::ADD_NEEDS_MACHINE.to_string())
                } else {
                    job_why(p)
                        .or_else(|| {
                            p.job
                                .filter(|j| j.invented)
                                .map(|_| materials::NOTHING_TO_SAVE.to_string())
                        })
                        .or_else(|| p.job.and_then(|j| j.save_why.clone()))
                };
                let named = (text::SAVE_SETTING, text::SAVE_SETTING_HINT);
                job_button(ui, p, named, save_why.as_deref(), Do::SaveSetting, out);
                let with_blade = |card: &str| match p.ladder_blade {
                    Some(blade) => text::ladder_uses(card, blade),
                    None => card.to_string(),
                };
                let b = text::ladder_button(p.rooms[0], p.ladder_why);
                let ask = Do::ForceLadder { narrow: false };
                job_button(ui, p, (b.label, &with_blade(b.card)), b.why, ask, out);
                let narrow_why = p.ladder_why.or_else(|| p.narrow.map(text::narrow_why));
                let b = text::narrow_button(p.rooms[1], narrow_why);
                let ask = Do::ForceLadder { narrow: true };
                job_button(ui, p, (b.label, &with_blade(b.card)), b.why, ask, out);
                let add_why = (!p.driven).then_some(text::ADD_NO_MACHINE);
                if button(ui, text::ADD_RESULT, text::ADD_RESULT_HINT, add_why) {
                    out.push(Do::AddResult);
                }
                let copy_why = m.own.then_some(materials::ALREADY_YOURS);
                if button(ui, text::COPY, text::COPY_HINT, copy_why) {
                    out.push(Do::Copy);
                }
                let own_why = (!m.own).then_some(materials::BUILT_IN);
                if button(ui, text::EDIT, text::EDIT_HINT, own_why) {
                    out.push(Do::Edit);
                }
                let delete_why = own_why.or(p.is_default.then_some(materials::IS_DEFAULT));
                if button(ui, text::DELETE, text::DELETE_HINT, delete_why) {
                    out.push(Do::Delete);
                }
                let link_why = if !m.own {
                    Some(text::LINK_BUILT_IN)
                } else if m.kind == Kind::Type {
                    Some(text::LINK_NEW_KIND)
                } else if !p.can_link {
                    Some(text::LINK_NO_MATCH)
                } else {
                    None
                };
                if button(ui, text::LINK, text::LINK_HINT, link_why) {
                    out.push(Do::Link);
                }
            });
            if let Some((target, name)) = p.offer {
                line(
                    ui,
                    &text::link_offer(name),
                    t.text,
                    text::LINK_YOURS,
                    text::LINK_YOURS_HINT,
                );
                if button(ui, text::LINK_YOURS, text::LINK_YOURS_HINT, None) {
                    out.push(Do::LinkTo(target.clone()));
                }
            }
            for (own, name) in p.linked {
                ui.push_id(own, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        line(
                            ui,
                            &text::linked(name),
                            t.text,
                            text::UNLINK,
                            text::UNLINK_HINT,
                        );
                        let r = ui.button(text::UNLINK);
                        set_name(ui, &r, &text::unlink_name(name));
                        card(&r, text::UNLINK, text::UNLINK_HINT, None, false);
                        by_id(ui, p, &r, Do::Unlink(own.clone()), out);
                    })
                });
            }
            ui.add_space(metrics::SPACE_4);
        },
        None,
    );
}

fn band(b: &Band, unit: &str) -> String {
    match *b {
        Band::One(v) => format!("{v:.0} {unit}"),
        Band::Range([lo, hi]) => format!("{lo:.0}-{hi:.0} {unit}"),
    }
}

/// The material's facts, every one the list's columns may drop.
fn facts(ui: &mut Ui, p: &Panel) {
    let f = &p.detail.material.facts;
    let yes_no = |b: bool| if b { text::YES } else { text::NO };
    let mut rows: Vec<(&str, &str, String)> = vec![(
        text::FACT_CUT,
        text::FACT_CUT_HINT,
        match f.cut_intent {
            CutIntent::Kiss => text::KISS,
            CutIntent::Through => text::THROUGH,
        }
        .into(),
    )];
    rows.push((
        text::COL_THICKNESS,
        text::THICKNESS_COL_HINT,
        f.thickness_um
            .as_ref()
            .map_or_else(|| text::NONE.into(), |b| band(b, "µm")),
    ));
    if let Some(g) = &f.grammage_gsm {
        rows.push((
            text::FACT_GRAMMAGE,
            text::FACT_GRAMMAGE_HINT,
            band(g, "gsm"),
        ));
    }
    rows.push((
        text::COL_BACKING,
        text::BACKING_COL_HINT,
        yes_no(f.backing).into(),
    ));
    rows.push((
        text::COL_MAT_TACK,
        text::MAT_TACK_COL_HINT,
        f.mat_tack.label().into(),
    ));
    rows.push((
        text::FACT_OVERCUT,
        text::FACT_OVERCUT_HINT,
        format!("{} mm", f.overcut_mm),
    ));
    rows.push((
        text::FACT_FROM_BACK,
        text::FACT_FROM_BACK_HINT,
        yes_no(f.cut_from_back).into(),
    ));
    // Folded, the header says how thick or heavy it is, else how deep
    // it is cut.
    let summary = f
        .thickness_um
        .as_ref()
        .map(|b| band(b, "µm"))
        .or_else(|| f.grammage_gsm.as_ref().map(|g| band(g, "gsm")))
        .unwrap_or_else(|| rows[0].2.clone());
    blocks::section(
        ui,
        &id("facts"),
        text::FACTS_TITLE,
        text::FACTS_HINT,
        &summary,
        false,
        |ui| {
            let labels: Vec<&str> = rows.iter().map(|r| r.0).collect();
            blocks::labels(ui, &labels);
            for (label, hint, value) in &rows {
                blocks::data_row(ui, label, hint, value, None);
            }
        },
        None,
    );
}

fn tips(ui: &mut Ui, p: &Panel, t: &Tokens) {
    let tips = p.detail.tips.trim();
    blocks::section_named(
        ui,
        &id("tips"),
        text::TIPS_TITLE,
        text::TIPS_NAME,
        text::TIPS_HINT,
        "",
        false,
        |ui| {
            if tips.is_empty() {
                line(
                    ui,
                    text::NO_TIPS,
                    t.text_dim,
                    text::TIPS_TITLE,
                    text::TIPS_HINT,
                );
            } else {
                line(ui, tips, t.text, text::TIPS_TITLE, text::TIPS_HINT);
            }
            ui.add_space(metrics::SPACE_4);
        },
        None,
    );
}

/// The person's notes: a field, saved when it is left.
fn notes_section(ui: &mut Ui, p: &Panel, (notes, unsaved): Notes, out: &mut Vec<Do>) {
    let d = p.detail;
    // Another material: what the field held for the last one is saved
    // first, then the field shows this one's notes.
    if notes.as_ref().is_none_or(|n| n.id != d.material.id) {
        if let Some(n) = notes.take()
            && n.unsaved()
        {
            out.push(Do::Notes {
                material: n.id,
                text: n.text,
            });
        }
        let typed = unsaved.remove(&d.material.id);
        *notes = Some(NotesEdit {
            id: d.material.id.clone(),
            refused: typed.is_some(),
            text: typed.unwrap_or_else(|| d.notes.clone()),
            saved: d.notes.clone(),
        });
    }
    let Some(n) = notes.as_mut() else { return };
    blocks::section(
        ui,
        &id("notes"),
        text::NOTES_TITLE,
        text::NOTES_HINT,
        "",
        true,
        |ui| {
            let r = ui.add(
                egui::TextEdit::multiline(&mut n.text)
                    .desired_rows(3)
                    .desired_width(ui.available_width()),
            );
            // The notes as saved come back as the data has them (a long
            // dash becomes "-"): shown again while the field rests.
            if !r.has_focus() && !n.unsaved() && n.saved != d.notes {
                n.text = d.notes.clone();
                n.saved = d.notes.clone();
            }
            set_name(ui, &r, text::NOTES_FIELD);
            card(&r, text::NOTES_TITLE, text::NOTES_HINT, None, false);
            if r.lost_focus() && n.unsaved() {
                out.push(Do::Notes {
                    material: n.id.clone(),
                    text: n.text.clone(),
                });
                n.saved = n.text.clone();
            }
            ui.add_space(metrics::SPACE_4);
        },
        None,
    );
}

/// One cut as a line: "Your ladder square, 2026-12: worked. Speed 5,
/// force 10."
fn cut_line(p: &Panel, c: &CutPoint) -> String {
    let who = match (c.own, c.origin) {
        (true, RecordOrigin::Send) => "Your cut".to_string(),
        (true, RecordOrigin::Ladder) => "Your ladder square".to_string(),
        (true, RecordOrigin::Saved) => "Your saved setting".to_string(),
        (true, RecordOrigin::Added) => "Your added result".to_string(),
        (false, _) => format!("Report, {}", c.machine_model),
    };
    let passes = match c.raw.passes {
        1 => String::new(),
        n => format!(", {n} passes"),
    };
    format!(
        "{who}, {}: {}. Speed {}, force {}{passes}.",
        text::month(&c.month),
        text::result_word(c.raw.result),
        speed_text(p, c.raw.speed, c.mm_s, true),
        force_text(p, c.raw.force, c.grams, true)
    )
}

/// The card of a cut's line: where and how, and its grams.
fn cut_hint(c: &CutPoint) -> String {
    let mut s = String::new();
    if let (Some(at), Some(m)) = (&c.at, &c.machine_name) {
        s.push_str(&format!(" Cut on {} on {m}.", outcome::day(at)));
    }
    if let Some(g) = c.grams {
        s.push_str(&format!(" About {g:.0} g."));
    }
    if c.translated {
        s.push_str(" Cut on another machine model: its force came through grams.");
    }
    if !c.in_pool {
        s.push_str(" With another blade setting or another number of passes than the suggestion.");
    }
    crate::ui::groups::with_note(text::CUT_HINT, &s)
}

/// The button `r` of a row that names its thing by an id. A click of the
/// mouse is worked out from what showed at the press
/// ([`super::parts::details_ui`]): the row may stand elsewhere by now. Only
/// the keyboard and a screen reader click `r` itself.
fn by_id(ui: &Ui, p: &Panel, r: &egui::Response, ask: Do, out: &mut Vec<Do>) {
    spot(p, r, ask.clone());
    if r.clicked() && !ui.input(|i| i.pointer.any_released()) {
        out.push(ask);
    }
}

/// A button of a cut's row; its accessible name says which cut.
fn cut_button(
    ui: &mut Ui,
    p: &Panel,
    (label, hint): (&str, &str),
    cut: &str,
    why: Option<&str>,
    ask: Do,
    out: &mut Vec<Do>,
) {
    let r = ui.add_enabled(why.is_none(), egui::Button::new(label));
    set_name(ui, &r, &format!("{label}: {cut}"));
    card(&r, label, hint, why, false);
    by_id(ui, p, &r, ask, out);
}

/// A rated cut and its buttons, under an id of its own: the keys stay with
/// it when the rows move.
fn cut_row(ui: &mut Ui, p: &Panel, c: &CutPoint, t: &Tokens, out: &mut Vec<Do>) {
    ui.push_id(format!("{:?}", c.source), |ui| cut_row_ui(ui, p, c, t, out));
}

fn cut_row_ui(ui: &mut Ui, p: &Panel, c: &CutPoint, t: &Tokens, out: &mut Vec<Do>) {
    let s = cut_line(p, c);
    let ink = if c.in_pool && !c.hidden {
        t.text
    } else {
        t.text_dim
    };
    line(ui, &s, ink, text::CUT_TITLE, &cut_hint(c));
    blocks::buttons_line(ui, |ui| match &c.source {
        ObsSource::Own {
            record_id,
            cut_index,
            machine_id,
        } => {
            let named = if c.hidden {
                (text::PUT_BACK, text::PUT_BACK_HINT)
            } else {
                (text::LEAVE_OUT, text::LEAVE_OUT_HINT)
            };
            let ask = Do::Hide {
                point: HiddenPoint::Own {
                    record_id: record_id.clone(),
                    cut: *cut_index,
                },
                hidden: !c.hidden,
            };
            cut_button(ui, p, named, &s, None, ask, out);
            if matches!(c.origin, RecordOrigin::Added | RecordOrigin::Saved) {
                let named = (text::DELETE_RESULT, text::DELETE_RESULT_HINT);
                let ask = Do::DeleteResult(record_id.clone());
                cut_button(ui, p, named, &s, None, ask, out);
            }
            if c.origin == RecordOrigin::Ladder && c.raw.result == CutResult::Worked {
                // It becomes the setting of the window's machine and of the
                // blade the numbers are for: only a square cut there, with that blade.
                let here = p.machine.is_some_and(|m| m.0 == *machine_id);
                let why = if here {
                    p.save_cut_why.get(record_id).cloned()
                } else {
                    Some(text::cut_elsewhere(
                        c.machine_name.as_deref().unwrap_or(&c.machine_model),
                    ))
                };
                let values = CutValues {
                    speed: c.raw.speed,
                    force: c.raw.force,
                    passes: c.raw.passes,
                    blade_depth: c.blade_depth,
                };
                let named = (text::SAVE_SETTING, text::SAVE_CUT_HINT);
                let ask = Do::SaveCut(values, record_id.clone());
                cut_button(ui, p, named, &s, why.as_deref(), ask, out);
            }
        }
        ObsSource::Report {
            file_id, cut_index, ..
        } => {
            let named = if c.hidden {
                (text::SHOW_POINT, text::SHOW_POINT_HINT)
            } else {
                (text::HIDE_POINT, text::HIDE_POINT_HINT)
            };
            let ask = Do::Hide {
                point: HiddenPoint::Report {
                    file_id: file_id.clone(),
                    cut: *cut_index,
                },
                hidden: !c.hidden,
            };
            cut_button(ui, p, named, &s, None, ask, out);
        }
    });
}

/// The rated cuts: own first, then reports, the hidden ones folded at
/// the end under "3 hidden".
fn cuts(ui: &mut Ui, p: &Panel, t: &Tokens, out: &mut Vec<Do>) {
    let d = p.detail;
    let title = text::cuts_title(d.cuts.len());
    blocks::section(
        ui,
        &id("cuts"),
        &title,
        text::CUTS_HINT,
        "",
        false,
        |ui| {
            if d.cuts.is_empty() {
                line(ui, text::NO_CUTS, t.text_dim, &title, text::CUTS_HINT);
            }
            for c in d.cuts.iter().filter(|c| !c.hidden) {
                cut_row(ui, p, c, t, out);
            }
            if d.hidden > 0 {
                blocks::section(
                    ui,
                    &id("cuts.hidden"),
                    &text::hidden(d.hidden),
                    text::HIDDEN_HINT,
                    "",
                    false,
                    |ui| {
                        for c in d.cuts.iter().filter(|c| c.hidden) {
                            cut_row(ui, p, c, t, out);
                        }
                    },
                    None,
                );
            }
            ui.add_space(metrics::SPACE_4);
        },
        None,
    );
}
