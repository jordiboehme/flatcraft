//! The plotter presets and the mats of each plotter: the tabs Presets and
//! Mats of Machines (see [`super::machines::view`], which draws the tabs
//! and what goes around them).
//!
//! Built-in presets are read-only; "Save as my own preset..." makes a
//! preset of the person's own that inherits from them. The widgets only edit a draft in
//! [`ProfilesState`] and push [`Request`]s; [`apply`] writes presets under
//! the session lock, one short step each, so the MCP thread never sees half
//! a change. The Presets and Mats tabs edit the same plotter draft, and
//! "Save preset" stores both.

use super::tools::Setting;
use crate::ui::metrics;
use egui::{Color32, Response, RichText, Sense, Ui, vec2};
use flatcraft_core::numexpr::{Field, Kind as NumKind};
use flatcraft_device::profile::MAX_SIZE_MM;
use flatcraft_device::{
    GpglDialect, Grid, HPGL_SPEED_RANGE, HpglVariant, KnifeCompensation, Media, MediaField,
    MediaKind, NoCornerSpeed, PlotterProfile, PresetInfo, Protocol, RingDirection, TransportSpec,
};

use flatcraft_engine::machines;

use super::calc::{self, Number};
use super::machines::uses::Uses;
use super::manage_machines::Do;
use super::settings::set_name;
use super::theme::Tokens;
use super::{Action, FlatCraftApp, Toast, canvas, fonts, lock};

/// Help text under the Theme combo.
#[cfg(target_os = "macos")]
pub const THEME_HELP: &str = "System follows your Mac's appearance.";
/// Help text under the Theme combo.
#[cfg(not(target_os = "macos"))]
pub const THEME_HELP: &str = "System follows your computer's appearance.";
/// Help text of the auto-reload switch.
pub const AUTO_RELOAD_HELP: &str = "When an imported file changes on disk, FlatCraft reloads it and keeps your placement and cut settings.";

/// Why a mat cannot be hidden or deleted.
pub const MAT_IN_USE: &str = "This mat is in use. Pick another mat in the job first.";

/// Why an export preset's Protocol cannot be changed.
pub const EXPORT_PROTOCOL_FIXED: &str = "An export preset always writes a file for other cutting software. To send plotter commands, pick a GPGL preset like File Output (GPGL Cameo 2) for a Silhouette, or an HPGL preset like File Output (HPGL) for most vinyl cutters.";
/// Why an HPGL preset's Protocol cannot be changed.
pub const HPGL_PROTOCOL_FIXED: &str = "An HPGL preset always writes HPGL. For a Silhouette, pick a GPGL preset like File Output (GPGL Cameo 2).";
/// Why the Transport of an HPGL preset that writes a file is dimmed.
pub const HPGL_FILE_ONLY: &str = "HPGL goes into a file here. For a cutter on USB, start from its preset (Jinka, Skycut, Vevor or USCutter).";
/// Why an HPGL preset's Units per mm are dimmed.
pub const HPGL_UNITS_FIXED: &str = "HPGL is always 40 units per mm. If your cuts come out a little too big or small, calibrate with the x and y scale.";
/// Why the USB vendor id and product id of an HPGL cutter on USB are
/// dimmed. The Transport row says the rest (`HPGL_USB_IDS_ONLY`).
pub const HPGL_USB_IDS_FIXED: &str =
    "FlatCraft knows this cutter by these USB ids. They stay as the preset sets them.";
/// What the Knife compensation card adds on an HPGL preset.
pub const HPGL_NO_FIRMWARE: &str = "HPGL has no command for the blade offset, so FlatCraft steers the blade itself (Host), or not at all (None).";
/// Why Send speed (VS) is dimmed on an HPGL cutter over USB whose
/// preset has no speed range (`vs_range`).
pub const SPEED_UNKNOWN: &str = "Nobody has found out yet which speed unit this cutter reads, so FlatCraft leaves the speed to its panel.";
/// Why Speed (VS) is dimmed while Send speed (VS) is off.
pub const SPEED_OFF: &str = "Turn on Send speed first.";

/// Why Slow down at corners is dimmed, and what to do. None of them points
/// to a control that is dimmed as well.
pub fn no_corner_speed(why: NoCornerSpeed) -> &'static str {
    match why {
        NoCornerSpeed::FirmwareKnife => {
            "Your plotter steers the blade itself right now, and a speed change in the middle of a cut would confuse it. Set Knife compensation to Host to use this: then FlatCraft steers the blade."
        }
        NoCornerSpeed::NoKnifeCompensation => {
            "Nobody steers the blade here, and FlatCraft slows down only while it steers the blade itself. Set Knife compensation to Host to use this."
        }
        NoCornerSpeed::NoSpeedSent => {
            "This preset sends no speed, so there is nothing to slow down. Turn on Send speed (VS) first."
        }
        NoCornerSpeed::UnknownSpeedUnit => {
            "Nobody has found out yet which speed unit this cutter reads, so FlatCraft sends it no speed and cannot slow it down. The speed on the cutter's own panel counts. If corners come out rough, set a lower one there."
        }
        NoCornerSpeed::FixedSpeedForm => {
            "The Jinka form has no command for the speed: the cutter takes it only from its own panel. If corners come out rough, set a lower speed there."
        }
        NoCornerSpeed::Export => {
            "An export writes a file for another program, and that program sets the speed. Set it there."
        }
    }
}
/// The reason on a preset for a pen: Host would start with its blade offset
/// of 0, which cannot be saved.
pub const CORNERS_PEN: &str = "The blade offset is 0, so this preset is for a pen, and a pen always draws at one speed. For a blade, set Blade offset first, then set Knife compensation to Host.";
/// Comes before the reason on the card of a built-in preset, which says
/// first that it stays as it is.
pub const CORNERS_NEXT: &str = "In your own copy, this still applies:";
/// What the card of Slow down at corners adds on a Vevor EH-720TS, whose
/// preset has it off (hpgl.md question 14).
pub const CORNERS_STORED: &str = "This cutter stores every speed it gets in its panel, and nobody knows yet if many changes wear it out. That is why this is off at the start.";
/// What the card of Slow down at corners adds while two steps are missing.
pub const CORNERS_THEN_SPEED: &str = "Then turn on Send speed (VS).";
/// What the card of Slow down at corners adds on an HPGL preset.
pub const CORNERS_PANEL_NOTE: &str = "Some cutters listen only to the speed on their panel. Then this changes nothing. A job you stop can leave the cutter at its slow corner speed, so look at the panel then.";

/// What the Blade offset card adds where the size limits count from a value
/// of their own (`detail_offset_mm`).
pub const BLADE_ALONE: &str =
    "How small a detail may be is counted separately, so this does not change it (0 means a pen).";
/// What it adds where they count from the blade offset.
pub const BLADE_AND_DETAILS: &str = "How small a detail may be is counted from it too: with a bigger value, FlatCraft warns about small shapes sooner, and leaves out more of the very thin ones.";

/// Why a field of a built-in preset is dimmed, on its hover card.
pub const SYSTEM_READ_ONLY: &str =
    "This is a built-in preset, so it stays as it is. Make your own copy to change it.";

/// Why Save preset or Save as is dimmed while a field needs a fix.
pub const FIX_PROBLEMS_FIRST: &str =
    "A field needs a fix first: the red lines above say which one and why.";

/// Why Save preset is dimmed when nothing changed.
pub const NOTHING_TO_SAVE: &str = "Nothing changed yet, so there is nothing to save.";

/// Why Copy mat is dimmed with no mat picked.
pub const PICK_A_MAT: &str = "No mat is picked. Pick one in the list first.";

/// Why Copy mat is dimmed while the picked mat is hidden.
pub const HIDDEN_NO_COPY: &str = "Hidden mats cannot be copied. Turn off Hidden first.";

/// Warning under "Allow agents to start jobs".
pub const AGENT_CUTS_WARNING: &str = "With this on, an agent can start a USB job without asking you first. Turn it on only when the mat is loaded and you trust the agent. File Output never needs it.";

/// The kind of preset this window edits: plotters only (materials live
/// in the material database).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Plotter,
}

/// The preset being edited: the stored (resolved) profile and the edits.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft<T> {
    pub id: String,
    pub system: bool,
    /// The preset this one inherits from; a user preset saves against it.
    /// A user preset without `inherits` is read-only here: the store saves
    /// a user preset only as the difference to a parent, so Save stays
    /// disabled and the window says to edit its file instead.
    pub parent: Option<String>,
    pub saved: T,
    pub edit: T,
    /// `ProfileStore::modified_plotter_fields` of the stored preset.
    pub modified: Vec<String>,
}

impl<T: PartialEq> Draft<T> {
    pub fn changed(&self) -> bool {
        self.saved != self.edit
    }
}

/// The button that makes a preset of the person's own from the open one.
pub const SAVE_AS: &str = "Save as my own preset...";
/// The title of its card and of its dialog.
pub const SAVE_AS_TITLE: &str = "Save as my own preset";

/// The card of [`SAVE_AS`] on a built-in preset, and on one of the person's.
pub const SAVE_AS_CARD: &str = "Saves this preset under a new name as your own preset. It inherits from this one, so everything you leave alone keeps up with it.";
pub const SAVE_AS_OWN_CARD: &str = "Saves this preset under a new name as another preset of your own, with the same values. Later changes to this one do not change the copy.";

/// What the dialog says about the machines.
pub const SAVE_AS_LINE: &str = "This makes a new plotter preset. Your machines stay as they are until you pick it for one of them.";

/// The headings of the preset list.
pub const FOR_THIS_MACHINE: &str = "For this machine";
pub const BUILT_IN: &str = "Built-in";
pub const YOURS: &str = "Yours";
/// Under "Yours" while the person has no preset of their own.
pub const NONE_YET: &str = "None yet. Make one from a built-in preset.";

/// The open "Save as my own preset" dialog.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SaveAs {
    pub kind: Option<Kind>,
    pub name: String,
    pub error: Option<String>,
}

/// What the window shows besides the session.
#[derive(Debug, Default)]
pub struct ProfilesState {
    /// The grouped material picker's entries (the Settings default
    /// material), built again only when the presets or the cut log change
    /// ([`choices`]).
    pub cards_cache: super::materials::CardsCache,
    pub plotter: Option<Draft<PlotterProfile>>,
    /// The mats of the parent preset: the built-in mats of the selected plotter.
    pub parent_media: Vec<Media>,
    /// The selected mat id.
    pub mat: Option<String>,
    /// Why the selected preset could not be loaded.
    pub load_error: Option<(Kind, String, String)>,
    /// Load this plotter at the start of the next frame.
    pub want_plotter: Option<String>,
    pub save_as: Option<SaveAs>,
    /// The preset waiting for "Yes, delete".
    pub confirm_delete: Option<(Kind, String, String)>,
    /// Waiting for "Discard your changes?".
    pub leave: Option<Leave>,
    /// The draft with the number being typed in it, as leaving its field
    /// now would store it there ([`keep_typed`]).
    typed: Option<PlotterProfile>,
    /// Why the number being typed cannot be read.
    unread: Option<String>,
    /// A message for a toast, from a widget that cannot reach the app.
    notice: Option<String>,
    /// "Save notes" of a system preset was clicked in a form, which has no
    /// way to the actions; the page sends it.
    notes_request: Option<Request>,
    /// The text of the hex colour field while it has the keyboard.
    hex: String,
    hex_editing: bool,
}

/// What waits for "Discard your changes?".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
    /// Show this plotter preset.
    Plotter(String),
    /// The person is in another workspace already ([`leave_dialog`]).
    Away,
}

/// What the window asks [`apply`] to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Request {
    /// Store a user plotter preset that inherits from `parent`. `new` is
    /// true for "Save as my own preset": an existing id is refused then.
    SavePlotter {
        profile: Box<PlotterProfile>,
        parent: Option<String>,
        new: bool,
    },
    Delete(Kind, String),
    /// Store the notes of a system preset beside it (the preset itself
    /// stays as it ships), or of a user preset without a parent in its
    /// file. `name` is for the toast.
    SaveNotes {
        kind: Kind,
        id: String,
        name: String,
        notes: String,
    },
    /// Read the user preset files again (after fixing a broken one).
    ReloadPresets,
}

/// What the choices for new documents in Settings list.
pub(crate) struct Choices {
    pub(crate) plotters: Vec<PresetInfo>,
    /// The materials as the grouped picker lists them.
    pub(crate) material_cards: Vec<super::materials::MaterialCard>,
}

/// What the tabs read from the session, copied under one lock.
pub(crate) struct View {
    plotters: Vec<PresetInfo>,
    /// (plotter id, mat id) pairs open jobs and new documents use.
    mats_in_use: Vec<(String, String)>,
    /// User preset files the store could not read.
    diagnostics: Vec<flatcraft_device::PresetDiagnostic>,
    /// The Settings default mat colours of the light and the dark theme:
    /// what a mat without a colour of its own is painted in.
    mat_default: ([u8; 3], [u8; 3]),
}

impl View {
    /// Ids of unreadable preset files of `kind` (their file stems).
    fn broken_ids(&self, kind: Kind) -> impl Iterator<Item = &str> {
        let folder = match kind {
            Kind::Plotter => "plotters",
        };
        self.diagnostics.iter().filter_map(move |d| {
            let parent = d.path.parent()?.file_name()?.to_str()?;
            (parent == folder)
                .then(|| d.path.file_stem()?.to_str())
                .flatten()
        })
    }
}

/// The (plotter id, mat id) pairs the open documents use, plus the mat new
/// documents start on with the default device.
fn mats_in_use(s: &flatcraft_engine::session::Session) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = s
        .docs
        .iter()
        .map(|d| {
            (
                flatcraft_device::imitated_or_self(&d.document.job.plotter_id).to_string(),
                d.document.job.media_id.clone(),
            )
        })
        .collect();
    out.push((
        flatcraft_device::imitated_or_self(&s.prefs.default_plotter).to_string(),
        s.default_media(&s.prefs.default_plotter),
    ));
    out
}

/// The prefix of every id "Save as my own preset" makes. No built-in preset
/// id starts with it, so a user preset never collides with one that ships
/// later.
pub const USER_ID_PREFIX: &str = "user-";

/// The id of a new user preset named `name`: [`USER_ID_PREFIX`] plus
/// [`slug`], with "-2", "-3" and so on when an id in `taken` has it.
/// Empty when the name has no letter or digit.
pub fn new_preset_id(name: &str, taken: &[&str]) -> String {
    let s = slug(name);
    if s.is_empty() {
        return s;
    }
    fresh_mat_id(&format!("{USER_ID_PREFIX}{s}"), taken)
}

/// A preset id from a name: lowercase letters and digits, words joined by
/// single hyphens ("My Cameo 2" -> "my-cameo-2").
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// `#RRGGBB` of a colour.
pub fn hex(c: [u8; 3]) -> String {
    flatcraft_device::hex_colour(c)
}

/// Why the hex field of a mat that follows the default is dimmed.
const MAT_COLOUR_DEFAULT_WHY: &str = "This mat follows the default colour from Settings. Pick Custom to give it a colour of its own.";

/// A colour from `#RRGGBB` (the `#` may be left out).
pub fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim();
    let h = h.strip_prefix('#').unwrap_or(h);
    flatcraft_device::parse_hex_colour(&format!("#{h}")).ok()
}

/// The problem of a mat for a person ("The grid size must be above 0."),
/// and the field whose row shows it.
pub fn mat_problem(m: &Media) -> Option<(MediaField, String)> {
    let e = m.validate().err()?;
    Some((e.field, sentence(&e.reason)))
}

/// A check result as a sentence: capital first letter, full stop.
fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    let mut out: String = chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default();
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

/// Problems of a plotter draft that block Save.
pub fn plotter_problems(p: &PlotterProfile) -> Vec<String> {
    let mut out = Vec::new();
    let pos = |v: f64| v.is_finite() && v > 0.0;
    if p.name.trim().is_empty() {
        out.push("Give the preset a name.".into());
    }
    if !pos(p.units_per_mm) {
        out.push("Units per mm must be above 0.".into());
    }
    if !pos(p.scale_x) || !pos(p.scale_y) {
        out.push("The scale must be above 0.".into());
    }
    if !(p.blade_offset_mm.is_finite() && p.blade_offset_mm >= 0.0) {
        out.push("The blade offset must not be negative.".into());
    }
    if let Err(e) = p.validate_values() {
        out.push(sentence(&e));
    }
    if p.speed_range[0] > p.speed_range[1] || p.speed_range[0] == 0 {
        out.push("The speed range must start at 1 or more and not run backwards.".into());
    }
    if p.force_range[0] > p.force_range[1] || p.force_range[0] == 0 {
        out.push("The force range must start at 1 or more and not run backwards.".into());
    }
    if p.passes_range[0] > p.passes_range[1] || p.passes_range[0] == 0 {
        out.push("The passes range must start at 1 or more and not run backwards.".into());
    }
    if let TransportSpec::File { extension, .. } = &p.transport
        && extension.trim().is_empty()
    {
        out.push("File Output needs a file extension.".into());
    }
    if p.media.is_empty() {
        out.push("Keep at least one mat.".into());
    }
    if p.media.iter().any(|m| m.validate().is_err()) {
        out.push("A mat has a problem. Check the mats marked \"needs a fix\".".into());
    } else if let Err(e) = flatcraft_device::store::validate_media(&p.id, p) {
        out.push(e.to_string());
    }
    out
}

/// The unreadable preset files and "Reload presets", over a preset page.
pub(crate) fn diagnostics(ui: &mut Ui, view: &View, t: &Tokens, actions: &mut Vec<Action>) {
    for d in &view.diagnostics {
        ui.label(
            RichText::new(format!("This preset file can't be read: {}", d.reason)).color(t.danger),
        )
        .on_hover_text(d.path.display().to_string());
    }
    if !view.diagnostics.is_empty()
        && ui
            .button("Reload presets")
            .on_hover_ui(|ui| {
                super::groups::card_ui(
                    ui,
                    "Reload presets",
                    "Fixed the file? This reads the preset folder again.",
                    None,
                )
            })
            .clicked()
    {
        actions.push(Action::Profiles(Request::ReloadPresets));
    }
}

/// Whether a preset draft holds edits that are not saved. A draft that is
/// about to be loaded again (after Save preset or Discard) holds none.
pub(crate) fn unsaved(st: &ProfilesState) -> bool {
    st.want_plotter.is_none() && st.plotter.as_ref().is_some_and(Draft::changed)
}

/// Save as, Delete or the question about leaving is open.
pub(crate) fn asking(st: &ProfilesState) -> bool {
    st.save_as.is_some() || st.confirm_delete.is_some() || st.leave == Some(Leave::Away)
}

/// Takes a number that is still being typed into the draft. For a way out
/// that leaves the field no frame to do it itself: a key or a menu item
/// that switches the workspace.
pub(crate) fn keep_typed(st: &mut ProfilesState) {
    st.unread = None;
    if let (Some(p), Some(d)) = (st.typed.take(), st.plotter.as_mut()) {
        d.edit = p;
    }
}

/// Shows the preset `id`, or asks first when the open one has changes that
/// are not saved ([`discard_banner`]).
pub(crate) fn show_plotter(st: &mut ProfilesState, id: String) {
    // A simulator shows the plotter it imitates, as in [`load`].
    let id = flatcraft_device::imitated_or_self(&id).to_string();
    keep_typed(st);
    if !unsaved(st) {
        st.leave = None;
        st.want_plotter = Some(id);
    } else if st.plotter.as_ref().is_some_and(|d| d.id == id) {
        // It shows already, with its changes.
        st.leave = None;
    } else {
        st.leave = Some(Leave::Plotter(id));
    }
}

/// The Save as and Delete questions over the tabs.
pub(crate) fn dialogs(
    ctx: &egui::Context,
    st: &mut ProfilesState,
    view: &View,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    save_as_dialog(ctx, st, view, t, actions);
    delete_dialog(ctx, st, t, actions);
}

/// The tabs do not show any more: a number being typed counts (one that
/// cannot be read is said, as when its field is left), and Save as and
/// Delete, which only they draw, close.
pub(crate) fn away(ctx: &egui::Context, st: &mut ProfilesState) {
    if let Some(why) = st.unread.take() {
        calc::toast(ctx, calc::dropped(&why));
    }
    keep_typed(st);
    st.save_as = None;
    st.confirm_delete = None;
}

/// The title of the question about leaving, and what the banner says.
pub const DISCARD_TITLE: &str = "Discard your changes?";
/// Its buttons.
pub const DISCARD: &str = "Discard";
pub const KEEP_EDITING: &str = "Keep editing";
/// Their cards in the question about leaving.
pub const AWAY_DISCARD_CARD: &str = "Drops the changes. The preset stays as it was stored.";
pub const AWAY_KEEP_CARD: &str = "Goes back to Machines with your changes, so you can save them.";
/// The card of the banner's Discard.
pub const DISCARD_CARD: &str =
    "Drops the changes you did not save and shows the preset you picked.";

/// What the question about leaving says of the preset `name`.
pub fn leave_body(name: &str) -> String {
    format!("You changed the plotter preset {name} and did not save it.")
}

/// The question about changes that are not saved, over the workspace the
/// person went to ([`Leave::Away`]). Returns true for "Keep editing";
/// "Discard" puts the stored values back.
pub(crate) fn leave_dialog(ctx: &egui::Context, st: &mut ProfilesState, t: &Tokens) -> bool {
    if st.leave != Some(Leave::Away) {
        return false;
    }
    let Some(d) = st.plotter.as_mut() else {
        st.leave = None;
        return false;
    };
    let answer = super::dialog::Dialog::new(
        "flatcraft-leave-preset",
        super::dialog::Kind::Warning,
        DISCARD_TITLE,
    )
    .body(leave_body(&d.saved.name))
    .safe_default()
    .primary(DISCARD)
    .primary_hint(AWAY_DISCARD_CARD)
    .cancel(KEEP_EDITING)
    .cancel_hint(AWAY_KEEP_CARD)
    .show(ctx, t, |_| {});
    let Some(answer) = answer else { return false };
    st.leave = None;
    if answer != super::dialog::Answer::Primary {
        return true;
    }
    d.edit = d.saved.clone();
    // Read again, so the next visit shows what is on disk.
    st.want_plotter = Some(d.id.clone());
    st.hex_editing = false;
    false
}

/// Takes the toast a widget asked for.
pub(crate) fn take_notice(st: &mut ProfilesState) -> Option<String> {
    st.notice.take()
}

/// "Discard your changes?" over the tabs, for another preset while the
/// open one has unsaved edits. It goes when nothing is left to discard.
pub(crate) fn discard_banner(ui: &mut Ui, st: &mut ProfilesState, t: &Tokens) {
    if !matches!(st.leave, Some(Leave::Plotter(_))) {
        return;
    }
    if !unsaved(st) {
        st.leave = None;
        return;
    }
    egui::Frame::new()
        .stroke(egui::Stroke::new(1.0, t.warn))
        .corner_radius(t.radius)
        .inner_margin(egui::Margin::same(metrics::SPACE_8 as i8))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(DISCARD_TITLE).color(t.warn_text));
                let r = ui.button(DISCARD);
                action_card(&r, DISCARD, DISCARD_CARD, None);
                if r.clicked()
                    && let Some(Leave::Plotter(id)) = st.leave.take()
                {
                    st.want_plotter = Some(id);
                }
                let r = ui.button(KEEP_EDITING);
                action_card(
                    &r,
                    KEEP_EDITING,
                    "Stays on this preset with your changes, so you can save them first.",
                    None,
                );
                if r.clicked() {
                    st.leave = None;
                }
            });
        });
    ui.add_space(metrics::SPACE_4);
}

/// The presets a person can pick and edit: the simulator entries are none.
fn presets(s: &flatcraft_engine::session::Session) -> Vec<PresetInfo> {
    let all = s.profiles.plotters().into_iter();
    all.filter(|p| !p.simulator).collect()
}

/// The choices for new documents in Settings, read under one lock.
pub(crate) fn choices(app: &mut FlatCraftApp) -> Choices {
    let st = &mut app.ui.profiles;
    let s = lock(&app.session);
    let doc = s.doc().id();
    let plotter = s.plan_plotter().ok();
    let machine = s.values_machine(doc);
    Choices {
        plotters: presets(&s),
        material_cards: st
            .cards_cache
            .get(&s, plotter.as_ref(), machine.as_ref(), &s.cut_log()),
    }
}

/// Copies what the tabs show, and loads a newly selected preset, under one
/// lock.
pub(crate) fn load(app: &mut FlatCraftApp) -> View {
    let st = &mut app.ui.profiles;
    let s = lock(&app.session);
    let job = &s.doc().document.job;
    if st.plotter.is_none() && st.want_plotter.is_none() {
        st.want_plotter = Some(job.plotter_id.clone());
    }
    let plotters = presets(&s);
    if let Some(id) = st.want_plotter.take() {
        // A job on a simulator opens the plotter it imitates: a simulator
        // is not a preset to edit.
        st.typed = None;
        let id = flatcraft_device::imitated_or_self(&id).to_string();
        let info = plotters.iter().find(|p| p.id == id);
        match (info, s.profiles.plotter_unchecked(&id)) {
            (Some(info), Ok(p)) => {
                let parent_media = match &info.inherits {
                    Some(parent) => s
                        .profiles
                        .plotter_unchecked(parent)
                        .map(|p| p.media)
                        .unwrap_or_default(),
                    None => p.media.clone(),
                };
                if !st
                    .mat
                    .as_ref()
                    .is_some_and(|m| p.media.iter().chain(&parent_media).any(|x| &x.id == m))
                {
                    st.mat = p.media.first().map(|m| m.id.clone());
                }
                st.parent_media = parent_media;
                st.plotter = Some(Draft {
                    id: id.clone(),
                    system: info.system,
                    parent: info.inherits.clone(),
                    saved: p.clone(),
                    edit: p,
                    // Without a parent there is nothing to differ from.
                    modified: match &info.inherits {
                        Some(_) => s.profiles.modified_plotter_fields(&id),
                        None => Vec::new(),
                    },
                });
                st.load_error = None;
            }
            (_, Err(e)) => {
                st.plotter = None;
                st.load_error = Some((Kind::Plotter, id, e.to_string()));
            }
            (None, Ok(_)) => st.plotter = None,
        }
    }
    View {
        mats_in_use: mats_in_use(&s),
        plotters,
        diagnostics: s.profiles.diagnostics().to_vec(),
        mat_default: (s.prefs.mat_color_light, s.prefs.mat_color_dark),
    }
}

/// The name of the selected preset and where it comes from. The name is
/// painted, so the preset list keeps the only node with that name.
fn header(ui: &mut Ui, name: &str, parent: Option<&str>, system: bool, t: &Tokens) {
    let galley = ui
        .painter()
        .layout_no_wrap(name.to_string(), metrics::heading(), t.text);
    let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
    ui.painter().galley(rect.left_top(), galley, t.text);
    let origin = match (parent, system) {
        (Some(p), true) => format!("Built-in preset, based on {p}"),
        (None, true) => "Built-in preset".to_string(),
        (Some(p), false) => format!("Your preset, based on {p}"),
        (None, false) => "Your preset".to_string(),
    };
    if system {
        // A closed lock before the line: it stays as it is, at a glance.
        let r = ui
            .horizontal(|ui| {
                let (slot, _) = ui
                    .allocate_exact_size(egui::Vec2::splat(metrics::ICON_COMPACT), Sense::hover());
                let shape =
                    super::ribbon::lock_shape(slot.center(), false, ui.ctx().pixels_per_point());
                ui.painter().rect_filled(shape.body, 1.0, t.text_dim);
                ui.painter()
                    .line(shape.shackle, egui::Stroke::new(1.0, t.text_dim));
                ui.label(RichText::new(origin).color(t.text_dim));
            })
            .response;
        super::groups::card(&r, BUILT_IN, READ_ONLY_CARD, None, false);
    } else {
        ui.label(RichText::new(origin).color(t.text_dim));
    }
    ui.add_space(metrics::SPACE_4);
}

/// The card of the lock line.
pub const READ_ONLY_CARD: &str = "Built-in presets come with FlatCraft and stay as they are, so you can always go back to them. To change a value, press Save as my own preset: your copy keeps up with this one for everything you leave alone.";

/// Text painted without an accessibility node, so the widget next to it
/// is the only node with that name. `dot` marks a modified field.
fn paint_text(ui: &mut Ui, text: &str, color: Color32, dot: Option<Color32>) -> egui::Rect {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let extra = if dot.is_some() {
        metrics::DOT_SLOT
    } else {
        0.0
    };
    let (rect, _) = ui.allocate_exact_size(galley.size() + vec2(extra, 0.0), Sense::hover());
    ui.painter().galley(rect.left_top(), galley, color);
    if let Some(c) = dot {
        ui.painter()
            .circle_filled(egui::pos2(rect.right() - 4.0, rect.center().y), 3.5, c);
    }
    rect
}

/// What a row's card says beyond its setting: why the row is dimmed, and
/// a note after the setting's text.
#[derive(Clone, Copy)]
struct CardExtra<'a> {
    reason: Option<&'a str>,
    note: Option<&'a str>,
}

/// Rows of a form with "modified" dots from the modified fields of the
/// stored preset.
struct Form<'a> {
    modified: &'a [String],
    t: &'a Tokens,
    /// A built-in preset: every field is dimmed and its card says why.
    system: bool,
}

impl Form<'_> {
    fn is_modified(&self, key: &str) -> bool {
        self.modified
            .iter()
            .any(|m| m == key || m.strip_prefix(key).is_some_and(|r| r.starts_with('.')))
    }

    fn name(&self, label: &str, key: &str) -> String {
        if self.is_modified(key) {
            format!("{label} (modified)")
        } else {
            label.to_string()
        }
    }

    /// A label cell, the widget, its accessible name, end of row, with the
    /// hover card of `setting`. Every row has one.
    fn row(
        &self,
        ui: &mut Ui,
        label: &str,
        key: &str,
        setting: Setting,
        add: impl FnOnce(&mut Ui) -> Response,
    ) {
        self.row_dimmed(ui, label, key, setting, None, add);
    }

    /// Like [`Self::row`], for a widget that `reason` says is dimmed.
    fn row_dimmed(
        &self,
        ui: &mut Ui,
        label: &str,
        key: &str,
        setting: Setting,
        reason: Option<&str>,
        add: impl FnOnce(&mut Ui) -> Response,
    ) {
        let extra = CardExtra { reason, note: None };
        self.row_noted(ui, label, key, setting, extra, add);
    }

    /// Like [`Self::row_dimmed`], with the note of `extra` added to the
    /// card's text.
    fn row_noted(
        &self,
        ui: &mut Ui,
        label: &str,
        key: &str,
        setting: Setting,
        extra: CardExtra<'_>,
        add: impl FnOnce(&mut Ui) -> Response,
    ) {
        let dot = self.is_modified(key).then_some(self.t.accent_layout);
        paint_text(ui, label, ui.visuals().text_color(), dot);
        let r = add(ui);
        set_name(ui, &r, &self.name(label, key));
        self.card(&r, label, setting, extra.reason, extra.note);
        ui.end_row();
    }

    /// The hover card of an action on `r`. On a built-in preset it says why
    /// the action is dimmed; otherwise `reason` does, when there is one.
    fn card_text(&self, r: &Response, title: &str, text: &str, reason: Option<&str>) {
        let reason = if self.system {
            Some(SYSTEM_READ_ONLY)
        } else {
            reason
        };
        action_card(r, title, text, reason);
    }

    /// The hover card of `setting` on `r`, with `note` after its text. On
    /// a built-in preset it says why the field is dimmed; otherwise `reason`
    /// does, when there is one.
    fn card(
        &self,
        r: &Response,
        label: &str,
        setting: Setting,
        reason: Option<&str>,
        note: Option<&str>,
    ) {
        let reason = if self.system {
            Some(SYSTEM_READ_ONLY)
        } else {
            reason
        };
        let base = match note {
            Some(note) => format!("{} {note}", setting.card()),
            None => setting.card().to_string(),
        };
        let text = match setting.number_kind() {
            Some(kind) => calc::with_hint(&base, kind),
            None => base,
        };
        super::groups::card(r, label, &text, reason, false);
    }

    /// A checkbox in the widget column, with the hover card of `setting`.
    /// Every checkbox has one.
    fn check(&self, ui: &mut Ui, label: &str, key: &str, setting: Setting, v: &mut bool) {
        self.check_dimmed(ui, label, key, setting, None, v);
    }

    /// Like [`Self::check`], dimmed while `reason` says why.
    fn check_dimmed(
        &self,
        ui: &mut Ui,
        label: &str,
        key: &str,
        setting: Setting,
        reason: Option<&str>,
        v: &mut bool,
    ) {
        let extra = CardExtra { reason, note: None };
        self.check_noted(ui, label, key, setting, extra, v);
    }

    /// Like [`Self::check_dimmed`], with the note of `extra` added to the
    /// card's text.
    fn check_noted(
        &self,
        ui: &mut Ui,
        label: &str,
        key: &str,
        setting: Setting,
        extra: CardExtra<'_>,
        v: &mut bool,
    ) {
        let dot = self.is_modified(key).then_some(self.t.accent_layout);
        paint_text(ui, "", ui.visuals().text_color(), dot);
        let r = ui
            .add_enabled_ui(extra.reason.is_none(), |ui| ui.checkbox(v, label))
            .inner;
        set_name(ui, &r, &self.name(label, key));
        self.card(&r, label, setting, extra.reason, extra.note);
        ui.end_row();
    }
}

/// The hover card of an action button: what it does, and why it is dimmed
/// when `reason` says so.
fn action_card(r: &Response, title: &str, text: &str, reason: Option<&str>) {
    super::groups::card(r, title, text, reason, false);
}

/// A decimal field that takes a calculation in `kind`'s units (see
/// [`calc`]). The profile checks the ranges when it is saved.
fn num(ui: &mut Ui, on: bool, v: &mut f64, decimals: usize, kind: NumKind) -> Response {
    let salt = ui.next_auto_id();
    let spec = Number::new(Field::new(kind)).decimals(0, decimals);
    number(ui, salt, on, v, &spec)
}

/// A whole-number field that takes a calculation; it keeps to its type's
/// limits.
fn int<T: egui::emath::Numeric>(ui: &mut Ui, on: bool, v: &mut T) -> Response {
    let salt = ui.next_auto_id();
    number(ui, salt, on, v, &Number::new(Field::plain()))
}

/// A USB id: four hex digits, no calculation.
fn hex_id(ui: &mut Ui, on: bool, v: &mut u16) -> Response {
    let salt = ui.next_auto_id();
    let spec = Number::hex(4).width(48.0);
    number(ui, salt, on, v, &spec)
}

/// What the field being typed into says while a form draws for
/// [`with_typed`].
#[derive(Debug, Clone, Default, PartialEq)]
enum Typing {
    /// Nothing yet.
    #[default]
    Asked,
    /// The draft holds the number.
    Put,
    /// Its text cannot be read, for this reason.
    Unread(String),
}

/// Where a form keeps its [`Typing`].
fn typing_id() -> egui::Id {
    egui::Id::unique("flatcraft-preset-typing")
}

/// A number field of a form. For the time of [`with_typed`], `v` also takes
/// what is being typed and does not count yet.
fn number<T: egui::emath::Numeric>(
    ui: &mut Ui,
    salt: egui::Id,
    on: bool,
    v: &mut T,
    spec: &Number<'_>,
) -> Response {
    let r = calc::number(ui, salt, on, v, spec).0;
    let wanted = ui.data(|d| d.get_temp::<Typing>(typing_id()).is_some());
    if wanted && let Some(typed) = calc::typed(ui.ctx(), r.id, spec) {
        let said = match typed {
            Ok(typed) => {
                *v = typed;
                Typing::Put
            }
            Err(why) => Typing::Unread(why),
        };
        ui.data_mut(|d| d.insert_temp(typing_id(), said));
    }
    r
}

/// Draws a form of the draft with `add`. A number that is being typed does
/// not count before its field is left, but the person may leave the whole
/// workspace first, by a key or a menu item: the draft as it would be then
/// is kept beside it ([`keep_typed`]).
fn with_typed(ui: &mut Ui, st: &mut ProfilesState, add: impl FnOnce(&mut Ui, &mut ProfilesState)) {
    // While one types nothing else changes the draft. A click may, and it
    // also ends the typing: that frame keeps nothing.
    let click = ui.input(|i| {
        let asked = |e: &egui::Event| matches!(e, egui::Event::AccessKitActionRequest(_));
        i.pointer.any_down() || i.pointer.any_released() || i.events.iter().any(asked)
    });
    let before = match &st.plotter {
        Some(d) if !click && calc::editing(ui.ctx()).is_some() => Some(d.edit.clone()),
        _ => None,
    };
    if before.is_some() {
        ui.data_mut(|d| d.insert_temp(typing_id(), Typing::Asked));
    }
    add(ui, st);
    let typing = ui.data_mut(|d| d.remove_temp::<Typing>(typing_id()));
    let put = typing == Some(Typing::Put);
    st.unread = match typing {
        Some(Typing::Unread(why)) => Some(why),
        _ => None,
    };
    st.typed = match (before, st.plotter.as_mut()) {
        (Some(before), Some(d)) if put => Some(std::mem::replace(&mut d.edit, before)),
        _ => None,
    };
}

/// A combo box of `choices`; sets `value` to the picked one.
fn combo<T: PartialEq + Clone>(
    ui: &mut Ui,
    salt: &str,
    value: &mut T,
    choices: &[(T, &str)],
) -> Response {
    let text = choices
        .iter()
        .find(|(v, _)| v == value)
        .map_or("", |(_, s)| *s);
    egui::ComboBox::from_id_salt(("flatcraft-profiles", salt))
        .selected_text(text)
        .width(180.0)
        .show_ui(ui, |ui| {
            for (v, label) in choices {
                ui.selectable_value(value, v.clone(), *label);
            }
        })
        .response
}

/// The groups of the preset list, each with its heading: the presets
/// `mine` that fit the picked machine, then the other built-in ones and the
/// other ones of the person. No preset is in two of them. A group without
/// a preset is left out, but for "Yours" while the person has none at all.
fn groups<'a>(
    presets: &'a [PresetInfo],
    mine: &[String],
) -> Vec<(&'static str, Vec<&'a PresetInfo>)> {
    let fits: Vec<&PresetInfo> = mine
        .iter()
        .filter_map(|id| presets.iter().find(|p| p.id == *id))
        .collect();
    let rest = |system: bool| -> Vec<&PresetInfo> {
        presets
            .iter()
            .filter(|p| p.system == system && !mine.contains(&p.id))
            .collect()
    };
    let none_own = presets.iter().all(|p| p.system);
    let mut out = vec![
        (FOR_THIS_MACHINE, fits),
        (BUILT_IN, rest(true)),
        (YOURS, rest(false)),
    ];
    out.retain(|(heading, list)| !list.is_empty() || (*heading == YOURS && none_own));
    out
}

/// The preset list: the groups under their headings. Returns the preset
/// that was clicked.
fn preset_list(
    ui: &mut Ui,
    groups: &[(&str, Vec<&PresetInfo>)],
    selected: Option<&str>,
    t: &Tokens,
) -> Option<String> {
    let mut picked = None;
    for (heading, presets) in groups {
        ui.label(
            RichText::new(*heading)
                .font(metrics::section_title())
                .color(t.text_dim),
        );
        for p in presets {
            let on = selected == Some(p.id.as_str());
            let r = ui.add(egui::Button::selectable(on, list_name(ui, &p.name, t)));
            // The whole name stays the row's name.
            set_name(ui, &r, &p.name);
            action_card(
                &r,
                &p.name,
                "Shows this preset. If the open one has changes you did not save, FlatCraft asks first.",
                None,
            );
            if r.clicked() && !on {
                picked = Some(p.id.clone());
            }
        }
        if presets.is_empty() {
            ui.label(RichText::new(NONE_YET).color(t.text_dim));
        }
        ui.add_space(metrics::SPACE_8);
    }
    picked
}

/// A preset's row in the list: its short name, then what the brackets
/// held, dimmed ("Cardstock" and "heavy, about 250-300 g/m2"), so the
/// names line up and the weight or type reads as a detail.
pub fn list_name(ui: &Ui, name: &str, t: &Tokens) -> egui::text::LayoutJob {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    let (short, detail) = match name.split_once(" (") {
        Some((a, b)) => (a, b.strip_suffix(')')),
        None => (name, None),
    };
    job.append(short, 0.0, egui::TextFormat::simple(font.clone(), t.text));
    if let Some(d) = detail {
        job.append(
            d,
            metrics::SPACE_4,
            egui::TextFormat::simple(metrics::secondary(), t.text_dim),
        );
    }
    job
}

/// The name for a copy of the preset `name`, for Save as and every other
/// way to make one: "My ..." for a
/// built-in one, the name itself for an own one, each with the next free
/// number when a preset of `presets` has it ("My Cameo (2)", then "(3)").
pub(crate) fn copy_name(name: &str, system: bool, presets: &[PresetInfo]) -> String {
    let free = |n: &str| {
        let n = n.to_lowercase();
        presets.iter().all(|p| p.name.to_lowercase() != n)
    };
    let base = if system {
        format!("My {name}")
    } else {
        // "My Cameo (2)" counts on from "My Cameo".
        let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
        name.strip_suffix(')')
            .and_then(|n| n.rsplit_once(" ("))
            .filter(|(_, n)| number(n))
            .map_or(name, |(base, _)| base)
            .to_string()
    };
    if free(&base) {
        return base;
    }
    (2..)
        .map(|n| format!("{base} ({n})"))
        .find(|n| free(n))
        .unwrap_or(base)
}

/// The preset an editor shows, for its buttons.
struct PresetLine<'a> {
    kind: Kind,
    id: &'a str,
    name: &'a str,
    system: bool,
    changed: bool,
    problems: &'a [String],
    /// Every preset, for the name Save as offers.
    presets: &'a [PresetInfo],
}

/// What the buttons under an editor ask for: the Save as and the Delete
/// dialog, a revert, and the actions to run.
struct PresetAsks<'a> {
    save_as: &'a mut Option<SaveAs>,
    delete: &'a mut Option<(Kind, String, String)>,
    revert: &'a mut bool,
    actions: &'a mut Vec<Action>,
}

/// Save, Save as, Delete and Revert under an editor.
fn preset_buttons(
    ui: &mut Ui,
    preset: PresetLine<'_>,
    t: &Tokens,
    save: impl FnOnce() -> Request,
    asks: PresetAsks<'_>,
) {
    let PresetLine {
        kind,
        id,
        name,
        system,
        changed,
        problems,
        presets,
    } = preset;
    let PresetAsks {
        save_as: st_save_as,
        delete: st_delete,
        revert,
        actions,
    } = asks;
    for p in problems {
        ui.label(RichText::new(p).color(t.danger));
    }
    ui.horizontal(|ui| {
        if !system {
            // A value still being typed counts as a change: the click
            // waits for it (see `calc::click`).
            let typing = calc::editing(ui.ctx()).is_some();
            let ok = problems.is_empty() && (changed || typing);
            let r = ui.add_enabled(ok, egui::Button::new("Save preset"));
            let why = if !problems.is_empty() {
                Some(FIX_PROBLEMS_FIRST)
            } else if !changed {
                Some(NOTHING_TO_SAVE)
            } else {
                None
            };
            action_card(
                &r,
                "Save preset",
                "Writes your changes into your preset's file.",
                why,
            );
            if calc::click(ui, &r) {
                actions.push(Action::Profiles(save()));
            }
        }
        // Save as writes too, so it waits for valid fields like Save.
        let r = ui.add_enabled(problems.is_empty(), egui::Button::new(SAVE_AS));
        action_card(
            &r,
            SAVE_AS_TITLE,
            if system { SAVE_AS_CARD } else { SAVE_AS_OWN_CARD },
            (!problems.is_empty()).then_some(FIX_PROBLEMS_FIRST),
        );
        if calc::click(ui, &r) {
            *st_save_as = Some(SaveAs {
                kind: Some(kind),
                name: copy_name(name, system, presets),
                error: None,
            });
        }
        if changed {
            let r = ui.button("Revert");
            action_card(
                &r,
                "Revert",
                "Takes back every change you did not save yet.",
                None,
            );
            if r.clicked() {
                *revert = true;
            }
        }
        if !system {
            let r = ui.button("Delete preset");
            action_card(
                &r,
                "Delete preset",
                "Removes your preset's file, after you say yes. A preset that an open document or the default uses is not deleted, and neither is one that other presets inherit from.",
                None,
            );
            if r.clicked() {
                *st_delete = Some((kind, id.to_string(), name.to_string()));
            }
        }
    });
    if system {
        ui.label(
            RichText::new(
                "Built-in presets stay as they are. Make your own copy to change a value. It keeps up with this one for everything you leave alone.",
            )
            .color(t.text_dim),
        );
    }
}

/// The plotter preset list in the left column. Returns the preset that was
/// clicked.
fn plotter_list(
    ui: &mut Ui,
    st: &ProfilesState,
    view: &View,
    mine: &[String],
    t: &Tokens,
) -> Option<String> {
    let height = ui.available_height();
    ui.vertical(|ui| {
        ui.set_width(LIST_WIDTH);
        egui::ScrollArea::vertical()
            .id_salt("flatcraft-profiles-plotter-list")
            .max_height(height)
            .show(ui, |ui| {
                let sel = st.plotter.as_ref().map(|d| d.id.as_str());
                preset_list(ui, &groups(&view.plotters, mine), sel, t)
            })
            .inner
    })
    .inner
}

/// The width of the preset list (a fixed size, see docs/design/ui-rules.md).
const LIST_WIDTH: f32 = 176.0;

/// The machines beside a preset page.
pub(crate) struct Fits<'a> {
    /// The presets that fit the picked machine, first in the list.
    pub(crate) mine: &'a [String],
    /// What the page says about the machines of its preset.
    pub(crate) uses: Option<&'a Uses>,
    /// What the person asked for there.
    pub(crate) asked: &'a mut Vec<Do>,
}

/// The name, origin and Save buttons of the selected plotter preset with
/// the machines that use it, then `body` with the draft. The Presets and
/// the Mats tab share it.
fn plotter_page(
    ui: &mut Ui,
    st: &mut ProfilesState,
    view: &View,
    fits: Fits<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
    body: impl FnOnce(&mut Ui, &mut ProfilesState, &View, &Tokens),
) {
    let mut picked = None;
    ui.horizontal_top(|ui| {
        picked = plotter_list(ui, st, view, fits.mine, t);
        ui.separator();
        let Some(d) = st.plotter.as_ref() else {
            if let Some((Kind::Plotter, id, e)) = &st.load_error {
                ui.label(RichText::new(format!("Cannot load {id}: {e}")).color(t.danger));
            }
            return;
        };
        let problems = plotter_problems(&d.edit);
        let (id, name, system, parent) = (
            d.id.clone(),
            d.saved.name.clone(),
            d.system,
            d.parent.clone(),
        );
        let edit = d.edit.clone();
        let changed = d.changed();
        let mut revert = false;
        ui.vertical(|ui| {
            // The parent by its name, as the list shows it.
            let based_on = parent.as_deref().map(|id| {
                let info = view.plotters.iter().find(|p| p.id == id);
                info.map_or(id, |p| p.name.as_str())
            });
            header(ui, &name, based_on, system, t);
            if let Some(uses) = fits.uses {
                uses.line(ui, t, fits.asked);
            }
            preset_buttons(
                ui,
                PresetLine {
                    kind: Kind::Plotter,
                    id: &id,
                    name: &name,
                    system,
                    changed,
                    problems: &problems,
                    presets: &view.plotters,
                },
                t,
                || Request::SavePlotter {
                    profile: Box::new(edit),
                    parent: parent.clone(),
                    new: false,
                },
                PresetAsks {
                    save_as: &mut st.save_as,
                    delete: &mut st.confirm_delete,
                    revert: &mut revert,
                    actions,
                },
            );
            if let Some(uses) = fits.uses {
                uses.offer(ui, t, changed, fits.asked);
            }
            ui.separator();
            with_typed(ui, st, |ui, st| body(ui, st, view, t));
        });
        if revert && let Some(d) = st.plotter.as_mut() {
            d.edit = d.saved.clone();
        }
    });
    // After the form: a number field the click left counts by now.
    if let Some(id) = picked {
        show_plotter(st, id);
    }
}

/// The Presets tab: the preset list and the plotter form.
pub(crate) fn plotters_page(
    ui: &mut Ui,
    st: &mut ProfilesState,
    view: &View,
    fits: Fits<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    plotter_page(ui, st, view, fits, t, actions, |ui, st, _, t| {
        let Some(d) = st.plotter.as_mut() else { return };
        let out = &mut st.notes_request;
        egui::ScrollArea::vertical()
            .id_salt("flatcraft-profiles-plotter-form")
            .max_height(ui.available_height())
            .show(ui, |ui| {
                plotter_form(ui, d, t);
                *out = notes_field(ui, Kind::Plotter, d).or(out.take());
            });
    });
    if let Some(req) = st.notes_request.take() {
        actions.push(Action::Profiles(req));
    }
}

/// The Mats tab: the preset list and the mats of the selected plotter
/// preset, which "Save preset" stores with it.
pub(crate) fn mats_page(
    ui: &mut Ui,
    st: &mut ProfilesState,
    view: &View,
    fits: Fits<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    plotter_page(ui, st, view, fits, t, actions, |ui, st, view, t| {
        let ProfilesState {
            plotter: Some(d),
            notice,
            parent_media,
            mat,
            hex,
            hex_editing,
            ..
        } = st
        else {
            return;
        };
        egui::ScrollArea::vertical()
            .id_salt("flatcraft-profiles-mats")
            .max_height(ui.available_height())
            .show(ui, |ui| {
                let in_use: Vec<&str> = view
                    .mats_in_use
                    .iter()
                    .filter(|(p, _)| *p == d.id)
                    .map(|(_, m)| m.as_str())
                    .collect();
                mats(
                    ui,
                    d,
                    MatsView {
                        in_use: &in_use,
                        parent: parent_media,
                        default_colour: if t.is_dark() {
                            view.mat_default.1
                        } else {
                            view.mat_default.0
                        },
                    },
                    MatsState {
                        notice,
                        selected: mat,
                        hex_text: hex,
                        hex_editing,
                    },
                    t,
                );
                ui.add_space(metrics::SPACE_16);
                ui.label(RichText::new("Calibration").font(metrics::heading()));
                ui.label(CALIBRATION_LATER);
                ui.label(
                    RichText::new(
                        "The mat assistant, which finds where the printed grid of your mat starts, arrives there too.",
                    )
                    .color(t.text_dim),
                );
            });
    });
}

/// What the Mats tab says about calibration.
pub const CALIBRATION_LATER: &str = "The calibration wizard is coming soon.";

fn plotter_form(ui: &mut Ui, d: &mut Draft<PlotterProfile>, t: &Tokens) {
    let f = Form {
        modified: &d.modified,
        t,
        system: d.system,
    };
    let p = &mut d.edit;
    ui.add_enabled_ui(!d.system, |ui| {
        egui::Grid::new("flatcraft-profiles-plotter")
            .num_columns(2)
            .spacing([metrics::SPACE_8, metrics::ROW_GAP])
            .min_row_height(metrics::CONTROL)
            .show(ui, |ui| {
                f.row(ui, "Name", "name", Setting::PresetName, |ui| {
                    ui.text_edit_singleline(&mut p.name)
                });
                f.row(ui, "Vendor", "vendor", Setting::Vendor, |ui| {
                    ui.text_edit_singleline(&mut p.vendor)
                });
                f.row(ui, "Model", "model", Setting::Model, |ui| {
                    ui.text_edit_singleline(&mut p.model)
                });
                if let Protocol::Export { format, .. } = &p.protocol {
                    // Fixed for an export preset; the card says why.
                    let text = match format {
                        flatcraft_device::profile::ExportFile::Svg => "Export (SVG file)",
                        flatcraft_device::profile::ExportFile::Dxf => "Export (DXF file)",
                    };
                    f.row_dimmed(
                        ui,
                        "Protocol",
                        "protocol",
                        Setting::Protocol,
                        Some(EXPORT_PROTOCOL_FIXED),
                        |ui| ui.add_enabled(false, egui::Label::new(text).sense(Sense::hover())),
                    );
                } else if let Protocol::Hpgl { .. } = &p.protocol {
                    // Fixed for an HPGL preset; the card says why.
                    f.row_dimmed(
                        ui,
                        "Protocol",
                        "protocol",
                        Setting::Protocol,
                        Some(HPGL_PROTOCOL_FIXED),
                        |ui| ui.add_enabled(false, egui::Label::new("HPGL").sense(Sense::hover())),
                    );
                } else {
                    f.row(ui, "Protocol", "protocol", Setting::Protocol, |ui| {
                        let mut v = 0;
                        combo(ui, "protocol", &mut v, &[(0, "GPGL")])
                    });
                }
                if let Protocol::Gpgl { dialect } = &mut p.protocol {
                    f.row(ui, "Dialect", "protocol", Setting::Dialect, |ui| {
                        combo(
                            ui,
                            "dialect",
                            dialect,
                            &[
                                (GpglDialect::Cameo12, "Cameo 1 and 2"),
                                (GpglDialect::Cameo3Plus, "Cameo 3"),
                                (GpglDialect::Cameo4Plus, "Cameo 4"),
                            ],
                        )
                    });
                }
                let usb_hpgl = p.is_send_only();
                if let Protocol::Hpgl {
                    variant,
                    speed,
                    vs_range,
                    ..
                } = &mut p.protocol
                {
                    hpgl_rows(ui, &f, variant, speed, usb_hpgl.then_some(*vs_range));
                }
                let hpgl = matches!(p.protocol, Protocol::Hpgl { .. });
                let mut usb = matches!(p.transport, TransportSpec::Usb { .. });
                // An HPGL preset keeps its transport: a file, or the USB
                // ids of the printer-class cutters FlatCraft knows.
                let fixed = match (hpgl, usb_hpgl) {
                    (true, true) => Some(flatcraft_device::store::HPGL_USB_IDS_ONLY),
                    (true, false) => Some(HPGL_FILE_ONLY),
                    _ => None,
                };
                f.row_dimmed(
                    ui,
                    "Transport",
                    "transport",
                    Setting::Transport,
                    fixed,
                    |ui| {
                        ui.add_enabled_ui(!hpgl, |ui| {
                            combo(ui, "transport", &mut usb, &[(true, "USB"), (false, "File")])
                        })
                        .inner
                    },
                );
                // The ids of a known cutter stay: the Transport card's
                // advice cannot be followed on these rows.
                let ids_fixed = fixed.map(|_| HPGL_USB_IDS_FIXED);
                match (&mut p.transport, usb) {
                    (TransportSpec::Usb { vid, pid }, true) => {
                        f.row_dimmed(
                            ui,
                            "USB vendor id",
                            "transport",
                            Setting::UsbVendorId,
                            ids_fixed,
                            |ui| hex_id(ui, fixed.is_none(), vid),
                        );
                        f.row_dimmed(
                            ui,
                            "USB product id",
                            "transport",
                            Setting::UsbProductId,
                            ids_fixed,
                            |ui| hex_id(ui, fixed.is_none(), pid),
                        );
                    }
                    (TransportSpec::File { extension }, false) => {
                        f.row(
                            ui,
                            "File extension",
                            "transport",
                            Setting::FileExtension,
                            |ui| ui.text_edit_singleline(extension),
                        );
                    }
                    // The test machine keeps its transport.
                    (TransportSpec::Test, _) => {}
                    (_, true) => {
                        p.transport = TransportSpec::Usb {
                            vid: 0x0b4d,
                            pid: 0x112b,
                        }
                    }
                    (_, false) => {
                        p.transport = TransportSpec::File {
                            extension: "gpgl".into(),
                        }
                    }
                }
                f.row_dimmed(
                    ui,
                    "Units per mm",
                    "units_per_mm",
                    Setting::UnitsPerMm,
                    hpgl.then_some(HPGL_UNITS_FIXED),
                    |ui| num(ui, !hpgl, &mut p.units_per_mm, 3, NumKind::Plain),
                );
                f.check(
                    ui,
                    "Mirror x",
                    "axis.mirror_x",
                    Setting::MirrorX,
                    &mut p.axis.mirror_x,
                );
                f.check(
                    ui,
                    "Mirror y",
                    "axis.mirror_y",
                    Setting::MirrorY,
                    &mut p.axis.mirror_y,
                );
                f.row(ui, "Scale x", "scale_x", Setting::ScaleX, |ui| {
                    num(ui, true, &mut p.scale_x, 5, NumKind::Plain)
                });
                f.row(ui, "Scale y", "scale_y", Setting::ScaleY, |ui| {
                    num(ui, true, &mut p.scale_y, 5, NumKind::Plain)
                });
                knife(ui, &f, p);
                f.row(
                    ui,
                    "Ring direction",
                    "ring_direction",
                    Setting::RingDirection,
                    |ui| {
                        combo(
                            ui,
                            "ring-direction",
                            &mut p.ring_direction,
                            &[
                                (RingDirection::Ccw, "Counter-clockwise"),
                                (RingDirection::Cw, "Clockwise"),
                            ],
                        )
                    },
                );
                // An offset of 0 is a pen, and then the limits are its own.
                let separate = p.detail_offset_mm.is_some() && p.blade_offset_mm != 0.0;
                let extra = CardExtra {
                    reason: None,
                    note: Some(if separate {
                        BLADE_ALONE
                    } else {
                        BLADE_AND_DETAILS
                    }),
                };
                f.row_noted(
                    ui,
                    "Blade offset (mm)",
                    "blade_offset_mm",
                    Setting::BladeOffset,
                    extra,
                    |ui| num(ui, true, &mut p.blade_offset_mm, 3, NumKind::Length),
                );
                f.row(ui, "Speed min", "speed_range", Setting::SpeedRange, |ui| {
                    int(ui, true, &mut p.speed_range[0])
                });
                f.row(ui, "Speed max", "speed_range", Setting::SpeedRange, |ui| {
                    int(ui, true, &mut p.speed_range[1])
                });
                f.row(ui, "Force min", "force_range", Setting::ForceRange, |ui| {
                    int(ui, true, &mut p.force_range[0])
                });
                f.row(ui, "Force max", "force_range", Setting::ForceRange, |ui| {
                    int(ui, true, &mut p.force_range[1])
                });
                f.row(
                    ui,
                    "Passes min",
                    "passes_range",
                    Setting::PassesRange,
                    |ui| int(ui, true, &mut p.passes_range[0]),
                );
                f.row(
                    ui,
                    "Passes max",
                    "passes_range",
                    Setting::PassesRange,
                    |ui| int(ui, true, &mut p.passes_range[1]),
                );
                let c = &mut p.capabilities;
                f.check(
                    ui,
                    STEADY_FEED,
                    "capabilities.track_enhancing",
                    Setting::TrackEnhancingSupport,
                    &mut c.track_enhancing,
                );
                f.check(
                    ui,
                    "Registration marks",
                    "capabilities.registration_marks",
                    Setting::RegistrationMarks,
                    &mut c.registration_marks,
                );
                f.check(
                    ui,
                    "Auto blade",
                    "capabilities.auto_blade",
                    Setting::AutoBlade,
                    &mut c.auto_blade,
                );
                f.row(
                    ui,
                    "Flatten tolerance (mm)",
                    "flatten_tolerance_mm",
                    Setting::FlattenTolerance,
                    |ui| num(ui, true, &mut p.flatten_tolerance_mm, 4, NumKind::Length),
                );
            });
    });
}

/// The rows of an HPGL preset: its form, whether the file sends a speed
/// (`VS`), and that speed, dimmed while none is sent. `usb` is the speed
/// range of an HPGL cutter over USB (`Some(vs_range)`), `None` for a file:
/// a cutter over USB lists every form, and takes a speed only when its
/// range is known.
fn hpgl_rows(
    ui: &mut Ui,
    f: &Form<'_>,
    variant: &mut HpglVariant,
    speed: &mut Option<u16>,
    usb: Option<Option<[u16; 2]>>,
) {
    f.row(ui, "HPGL form", "protocol", Setting::HpglForm, |ui| {
        let forms: Vec<(HpglVariant, &str)> = if usb.is_some() {
            HpglVariant::ALL.iter().map(|v| (*v, v.label())).collect()
        } else {
            [
                HpglVariant::Plain,
                HpglVariant::PenSelect,
                HpglVariant::LinePerCommand,
            ]
            .iter()
            .map(|v| (*v, v.label()))
            .collect()
        };
        combo(ui, "hpgl-form", variant, &forms)
    });
    // Over USB, a speed needs a known unit (`vs_range`); a file takes any.
    let [lo, hi] = match usb {
        Some(Some(range)) => range,
        _ => HPGL_SPEED_RANGE,
    };
    let unknown = usb.is_some_and(|r| r.is_none()) && speed.is_none();
    let mut send = speed.is_some();
    f.check_dimmed(
        ui,
        "Send speed (VS)",
        "protocol",
        Setting::HpglSpeed,
        unknown.then_some(SPEED_UNKNOWN),
        &mut send,
    );
    let first = HPGL_SPEED_DEFAULT.clamp(lo, hi);
    if send != speed.is_some() {
        *speed = send.then_some(first);
    }
    let mut v = speed.unwrap_or(first);
    f.row_dimmed(
        ui,
        "Speed (VS)",
        "protocol",
        Setting::HpglSpeed,
        (!send).then_some(if unknown { SPEED_UNKNOWN } else { SPEED_OFF }),
        |ui| {
            let salt = ui.next_auto_id();
            let field = Field {
                min: f64::from(lo),
                max: f64::from(hi),
                ..Field::plain()
            };
            number(ui, salt, send, &mut v, &Number::new(field))
        },
    );
    if let Some(s) = speed {
        *s = v;
    }
}

/// The speed Send speed (VS) starts with.
const HPGL_SPEED_DEFAULT: u16 = 20;

fn knife(ui: &mut Ui, f: &Form<'_>, p: &mut PlotterProfile) {
    #[derive(Clone, Copy, PartialEq)]
    enum K {
        Firmware,
        Host,
        None,
    }
    let mut k = match p.knife_compensation {
        KnifeCompensation::Firmware { .. } => K::Firmware,
        KnifeCompensation::Host { .. } => K::Host,
        KnifeCompensation::None => K::None,
    };
    let before = k;
    // HPGL has no blade offset command: no Firmware to pick.
    let hpgl = matches!(p.protocol, Protocol::Hpgl { .. });
    let choices: &[(K, &str)] = if hpgl {
        &[(K::Host, "Host"), (K::None, "None")]
    } else {
        &[
            (K::Firmware, "Firmware"),
            (K::Host, "Host"),
            (K::None, "None"),
        ]
    };
    f.row_noted(
        ui,
        "Knife compensation",
        "knife_compensation",
        Setting::KnifeCompensation,
        CardExtra {
            reason: None,
            note: hpgl.then_some(HPGL_NO_FIRMWARE),
        },
        |ui| combo(ui, "knife", &mut k, choices),
    );
    if k != before {
        p.knife_compensation = match k {
            K::Firmware => KnifeCompensation::Firmware { fc: 18 },
            // The pivot threshold defaults to 0: an arc at every corner (R2).
            K::Host => KnifeCompensation::Host {
                offset_mm: p.blade_offset_mm,
                pivot_threshold_deg: 0.0,
            },
            K::None => KnifeCompensation::None,
        };
    }
    match &mut p.knife_compensation {
        KnifeCompensation::Firmware { fc } => {
            f.row(
                ui,
                "FC value",
                "knife_compensation",
                Setting::FcValue,
                |ui| int(ui, true, fc),
            );
        }
        KnifeCompensation::Host {
            offset_mm,
            pivot_threshold_deg,
        } => {
            f.row(
                ui,
                "Host offset (mm)",
                "knife_compensation",
                Setting::HostOffset,
                |ui| num(ui, true, offset_mm, 3, NumKind::Length),
            );
            f.row(
                ui,
                "Pivot threshold (deg)",
                "knife_compensation",
                Setting::PivotThreshold,
                |ui| num(ui, true, pivot_threshold_deg, 1, NumKind::Angle),
            );
        }
        KnifeCompensation::None => {}
    }
    corners(ui, f, p);
}

/// The switch that slows the plotter down at corners. Where it cannot apply
/// it has no tick, and the choice of the person stays in the preset.
fn corners(ui: &mut Ui, f: &Form<'_>, p: &mut PlotterProfile) {
    let why = p.corner_speed_why();
    let pen = p.blade_offset_mm == 0.0;
    let mut reason = why.map(|w| match w {
        NoCornerSpeed::FirmwareKnife | NoCornerSpeed::NoKnifeCompensation if pen => {
            CORNERS_PEN.to_string()
        }
        _ => no_corner_speed(w).to_string(),
    });
    if why == Some(NoCornerSpeed::NoKnifeCompensation)
        && let Some(text) = &mut reason
    {
        // Host alone would dim it again with the next reason.
        let mut steered = p.clone();
        steered.knife_compensation = KnifeCompensation::Host {
            offset_mm: p.blade_offset_mm,
            pivot_threshold_deg: 0.0,
        };
        if steered.corner_speed_why() == Some(NoCornerSpeed::NoSpeedSent) {
            *text = format!("{text} {CORNERS_THEN_SPEED}");
        }
    }
    let hpgl = matches!(p.protocol, Protocol::Hpgl { .. });
    let mut notes: Vec<String> = Vec::new();
    match &reason {
        // The card of a built-in preset says that it stays as it is. A copy of
        // it still has the reason.
        Some(text) if f.system => notes.push(format!("{CORNERS_NEXT} {text}")),
        Some(_) => {}
        None if hpgl => notes.push(CORNERS_PANEL_NOTE.into()),
        None => {}
    }
    // A copy keeps the vendor and the model of its preset.
    if (p.vendor.as_str(), p.model.as_str()) == ("Vevor", "EH-720TS") {
        notes.push(CORNERS_STORED.into());
    }
    let note = notes.join(" ");
    let extra = CardExtra {
        reason: reason.as_deref(),
        note: (!note.is_empty()).then_some(note.as_str()),
    };
    let mut on = p.corner_speed && reason.is_none();
    f.check_noted(
        ui,
        "Slow down at corners",
        "corner_speed",
        Setting::CornerSpeed,
        extra,
        &mut on,
    );
    if reason.is_none() {
        p.corner_speed = on;
    }
}

/// An id not used by any mat in `taken`, from `base`.
fn fresh_mat_id(base: &str, taken: &[&str]) -> String {
    if !taken.contains(&base) {
        return base.to_string();
    }
    (2..)
        .map(|n| format!("{base}-{n}"))
        .find(|id| !taken.contains(&id.as_str()))
        .unwrap_or_else(|| base.to_string())
}

/// What the Mats section reads besides the draft: the mats documents use,
/// the parent's mats and the default mat colour of the theme.
struct MatsView<'a> {
    in_use: &'a [&'a str],
    parent: &'a [Media],
    default_colour: [u8; 3],
}

/// The Mats section's own state: its notice, the picked mat and the hex
/// field being typed.
struct MatsState<'a> {
    notice: &'a mut Option<String>,
    selected: &'a mut Option<String>,
    hex_text: &'a mut String,
    hex_editing: &'a mut bool,
}

/// The Mats section: list, add, copy, delete, the fields of the selected
/// mat and a small drawing of it.
fn mats(
    ui: &mut Ui,
    d: &mut Draft<PlotterProfile>,
    view: MatsView<'_>,
    state: MatsState<'_>,
    t: &Tokens,
) {
    let MatsView {
        in_use,
        parent,
        default_colour,
    } = view;
    let MatsState {
        notice,
        selected,
        hex_text,
        hex_editing,
    } = state;
    let f = Form {
        modified: &d.modified,
        t,
        system: d.system,
    };
    ui.label(
        RichText::new("Measure twice, cut once. The grid's 0,0 is FlatCraft's 0,0.")
            .color(t.text_dim),
    );
    let system = d.system;
    let media = &mut d.edit.media;
    let builtin = |id: &str| parent.iter().any(|m| m.id == id);
    // Visible mats in their order, then the hidden built-in ones.
    let hidden: Vec<&Media> = parent
        .iter()
        .filter(|p| !media.iter().any(|m| m.id == p.id))
        .collect();
    // The mats side by side, so the form below stays in view.
    ui.horizontal_wrapped(|ui| {
        for (m, is_hidden) in media
            .iter()
            .map(|m| (m, false))
            .chain(hidden.iter().map(|m| (*m, true)))
        {
            let mut notes = Vec::new();
            if is_hidden {
                notes.push("hidden");
            }
            if m.validate().is_err() && !is_hidden {
                notes.push("needs a fix");
            }
            if f.is_modified(&format!("media.{}", m.id)) {
                notes.push("modified");
            }
            let label = if notes.is_empty() {
                m.name.clone()
            } else {
                format!("{} ({})", m.name, notes.join(", "))
            };
            let on = selected.as_deref() == Some(m.id.as_str());
            let r = ui.add(egui::Button::selectable(on, label.as_str()));
            action_card(&r, &label, "Shows this mat's fields below.", None);
            if r.clicked() {
                *selected = Some(m.id.clone());
                *hex_editing = false;
            }
        }
    });
    ui.add_enabled_ui(!system, |ui| {
        ui.horizontal(|ui| {
            let owned: Vec<String> = media
                .iter()
                .chain(parent.iter())
                .map(|m| m.id.clone())
                .collect();
            let taken: Vec<&str> = owned.iter().map(String::as_str).collect();
            let r = ui.button("Add mat");
            f.card_text(
                &r,
                "Add mat",
                "Adds a new mat to this plotter with a 12 by 12 inch grid. Then set its fields below to match your mat.",
                None,
            );
            if r.clicked() {
                let id = fresh_mat_id("my-mat", &taken);
                media.push(Media {
                    id: id.clone(),
                    name: "New mat".into(),
                    kind: MediaKind::Mat,
                    width_mm: 304.8,
                    height_mm: 330.2,
                    grid: Grid {
                        origin_x_mm: 0.0,
                        origin_y_mm: 0.0,
                        width_mm: 304.8,
                        height_mm: 304.8,
                    },
                    calibrated: false,
                    color: None,
                    mat_code: None,
                });
                *selected = Some(id);
            }
            let sel = selected
                .as_ref()
                .and_then(|s| media.iter().position(|m| &m.id == s));
            let r = ui.add_enabled(sel.is_some(), egui::Button::new("Copy mat"));
            f.card_text(
                &r,
                "Copy mat",
                "Adds a copy of the picked mat, so you can change it and keep the original.",
                match (selected.is_some(), sel.is_some()) {
                    (false, _) => Some(PICK_A_MAT),
                    // Picked, but not among the visible mats: a hidden
                    // built-in one.
                    (true, false) => Some(HIDDEN_NO_COPY),
                    (true, true) => None,
                },
            );
            if r.clicked()
                && let Some(i) = sel
            {
                let mut copy = media[i].clone();
                copy.id = fresh_mat_id(&format!("{}-copy", copy.id), &taken);
                copy.name = format!("{} copy", copy.name);
                *selected = Some(copy.id.clone());
                media.push(copy);
            }
            let own = sel.filter(|i| !builtin(&media[*i].id));
            // Only your own mats can be deleted; built-in ones are hidden.
            let delete = own.map(|i| {
                let r = ui.button("Delete mat");
                f.card_text(
                    &r,
                    "Delete mat",
                    "Removes this mat of your own. Built-in mats cannot be deleted, only hidden. A mat in use is not deleted: pick another mat in the job first.",
                    None,
                );
                (i, r.clicked())
            });
            if let Some((i, true)) = delete {
                if in_use.contains(&media[i].id.as_str()) {
                    *notice = Some(MAT_IN_USE.into());
                } else {
                    media.remove(i);
                    *selected = media.first().map(|m| m.id.clone());
                }
            }
        });
    });
    ui.add_space(metrics::SPACE_4);

    let Some(id) = selected.clone() else {
        return;
    };
    let is_builtin = builtin(&id);
    let at = media.iter().position(|m| m.id == id);
    ui.add_enabled_ui(!system, |ui| {
        if is_builtin {
            let mut hide = at.is_none();
            let r = ui.checkbox(&mut hide, "Hidden");
            set_name(ui, &r, "Hidden");
            f.card(&r, "Hidden", Setting::HiddenMat, None, None);
            if r.changed() {
                match (hide, at) {
                    (true, Some(_)) if in_use.contains(&id.as_str()) => {
                        *notice = Some(MAT_IN_USE.into());
                    }
                    (true, Some(i)) => {
                        media.remove(i);
                    }
                    (false, None) => {
                        if let Some(m) = parent.iter().find(|m| m.id == id) {
                            // Back where the parent lists it.
                            let rank = |x: &str| parent.iter().position(|p| p.id == x);
                            let mine = rank(&id);
                            let pos = media
                                .iter()
                                .position(|o| match (rank(&o.id), mine) {
                                    (Some(r), Some(me)) => r > me,
                                    _ => true,
                                })
                                .unwrap_or(media.len());
                            media.insert(pos, m.clone());
                        }
                    }
                    _ => {}
                }
            }
            ui.label(
                RichText::new("Built-in mats can be hidden, never deleted.").color(t.text_dim),
            );
        }
    });
    let Some(i) = media.iter().position(|m| m.id == id) else {
        if is_builtin {
            ui.label(
                RichText::new("This mat is hidden. Turn off Hidden to use it again.")
                    .color(t.text_dim),
            );
        }
        return;
    };
    // The dots mark the fields of the stored mat that differ from the
    // parent's mat with the same id (`media.<id>` in `modified_plotter_fields`).
    let mat_modified: Vec<String> = match (
        f.is_modified(&format!("media.{id}")),
        d.saved.media.iter().find(|m| m.id == id),
        parent.iter().find(|m| m.id == id),
    ) {
        (true, Some(s), Some(p)) => mat_differences(s, p),
        _ => Vec::new(),
    };
    let f = Form {
        modified: &mat_modified,
        t,
        system,
    };
    let m = &mut media[i];
    let problem = mat_problem(m);
    // The error goes on the row right under the field it names.
    let show_problem = |ui: &mut Ui, g: MediaField| {
        if let Some((pg, text)) = &problem
            && *pg == g
        {
            paint_text(ui, "", t.danger, None);
            ui.label(RichText::new(text).color(t.danger));
            ui.end_row();
        }
    };
    let grid_before = (m.grid.width_mm, m.grid.height_mm);
    // The drawing goes beside the fields when there is room, else under them.
    let layout = if ui.available_width() >= 540.0 {
        egui::Layout::left_to_right(egui::Align::Min)
    } else {
        egui::Layout::top_down(egui::Align::Min)
    };
    ui.with_layout(layout, |ui| {
        ui.add_enabled_ui(!system, |ui| {
            egui::Grid::new("flatcraft-profiles-mat")
                .num_columns(2)
                .spacing([metrics::SPACE_8, metrics::ROW_GAP])
                .min_row_height(metrics::CONTROL)
                .show(ui, |ui| {
                    f.row(ui, "Mat name", "name", Setting::MatName, |ui| {
                        ui.add(egui::TextEdit::singleline(&mut m.name).desired_width(160.0))
                    });
                    f.row(ui, "Mat kind", "kind", Setting::MatKind, |ui| {
                        combo(
                            ui,
                            "mat-kind",
                            &mut m.kind,
                            &[(MediaKind::Mat, "Mat"), (MediaKind::Roll, "Roll")],
                        )
                    });
                    f.row(
                        ui,
                        "Physical width (mm)",
                        "width",
                        Setting::MatWidth,
                        |ui| num(ui, true, &mut m.width_mm, 2, NumKind::Length),
                    );
                    show_problem(ui, MediaField::Width);
                    f.row(
                        ui,
                        "Physical height (mm)",
                        "height",
                        Setting::MatHeight,
                        |ui| num(ui, true, &mut m.height_mm, 2, NumKind::Length),
                    );
                    show_problem(ui, MediaField::Height);
                    f.row(
                        ui,
                        "Grid origin x (mm)",
                        "origin_x",
                        Setting::GridOriginX,
                        |ui| num(ui, true, &mut m.grid.origin_x_mm, 2, NumKind::Length),
                    );
                    show_problem(ui, MediaField::OriginX);
                    f.row(
                        ui,
                        "Grid origin y (mm)",
                        "origin_y",
                        Setting::GridOriginY,
                        |ui| num(ui, true, &mut m.grid.origin_y_mm, 2, NumKind::Length),
                    );
                    show_problem(ui, MediaField::OriginY);
                    f.row(
                        ui,
                        "Grid width (mm)",
                        "grid_width",
                        Setting::GridWidth,
                        |ui| num(ui, true, &mut m.grid.width_mm, 2, NumKind::Length),
                    );
                    show_problem(ui, MediaField::GridWidth);
                    f.row(
                        ui,
                        "Grid height (mm)",
                        "grid_height",
                        Setting::GridHeight,
                        |ui| num(ui, true, &mut m.grid.height_mm, 2, NumKind::Length),
                    );
                    show_problem(ui, MediaField::GridHeight);
                    // A mat code was set for the old grid size. A resized grid derives its
                    // code again (or has none), never keeps a code that was meant for another
                    // mat.
                    if (m.grid.width_mm, m.grid.height_mm) != grid_before {
                        m.mat_code = None;
                    }
                    f.check(
                        ui,
                        "Calibrated",
                        "calibrated",
                        Setting::Calibrated,
                        &mut m.calibrated,
                    );
                    f.row(ui, "Mat colour", "color", Setting::MatColour, |ui| {
                        ui.horizontal(|ui| {
                            let own = m.color.is_some();
                            if ui.selectable_label(!own, "Use default").clicked() {
                                m.color = None;
                            }
                            if ui.selectable_label(own, "Custom").clicked() && !own {
                                m.color = Some(default_colour);
                            }
                            let mut shown = m.color.unwrap_or(default_colour);
                            if own {
                                if ui.color_edit_button_srgb(&mut shown).changed() {
                                    m.color = Some(shown);
                                }
                            } else {
                                // The default, shown as a swatch.
                                let (r, _) = ui.allocate_exact_size(
                                    egui::Vec2::splat(metrics::ICON_COMPACT),
                                    Sense::hover(),
                                );
                                ui.painter().rect_filled(r, 3.0, canvas::rgb(shown));
                                ui.painter().rect_stroke(
                                    r,
                                    3.0,
                                    egui::Stroke::new(1.0, t.border),
                                    egui::StrokeKind::Inside,
                                );
                            }
                        })
                        .response
                    });
                    f.row_dimmed(
                        ui,
                        "Mat colour (hex)",
                        "color",
                        Setting::MatColourHex,
                        m.color.is_none().then_some(MAT_COLOUR_DEFAULT_WHY),
                        |ui| {
                            let own = m.color.is_some();
                            if !*hex_editing {
                                *hex_text = hex(m.color.unwrap_or(default_colour));
                            }
                            let r = ui.add_enabled(
                                own,
                                egui::TextEdit::singleline(hex_text).desired_width(90.0),
                            );
                            *hex_editing = r.has_focus();
                            if own
                                && (r.changed() || r.lost_focus())
                                && let Some(c) = parse_hex(hex_text)
                            {
                                m.color = Some(c);
                            }
                            r
                        },
                    );
                });
        });
        mat_drawing(ui, m, default_colour, t);
    });
    if m.width_mm > MAX_SIZE_MM || m.height_mm > MAX_SIZE_MM {
        ui.label(RichText::new(format!("Mats up to {MAX_SIZE_MM} mm.")).color(t.text_dim));
    }
}

/// The fields of mat `a` that differ from mat `b`, as the mat form keys them.
fn mat_differences(a: &Media, b: &Media) -> Vec<String> {
    let (ga, gb) = (&a.grid, &b.grid);
    [
        ("name", a.name != b.name),
        ("kind", a.kind != b.kind),
        ("width", a.width_mm != b.width_mm),
        ("height", a.height_mm != b.height_mm),
        ("origin_x", ga.origin_x_mm != gb.origin_x_mm),
        ("origin_y", ga.origin_y_mm != gb.origin_y_mm),
        ("grid_width", ga.width_mm != gb.width_mm),
        ("grid_height", ga.height_mm != gb.height_mm),
        ("calibrated", a.calibrated != b.calibrated),
        ("color", a.color != b.color),
    ]
    .into_iter()
    .filter(|(_, differs)| *differs)
    .map(|(k, _)| k.to_string())
    .collect()
}

/// The physical mat in its colour, the grid area and the origin, to scale.
fn mat_drawing(ui: &mut Ui, m: &Media, default_colour: [u8; 3], t: &Tokens) {
    let mat_colour = m.color.unwrap_or(default_colour);
    let size = vec2(150.0, 200.0);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let (w, h) = (m.width_mm, m.height_mm);
    if !(w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0) {
        return;
    }
    let scale = (f64::from(size.x) / w).min(f64::from(size.y) / h) as f32;
    let mat = egui::Rect::from_min_size(rect.min, vec2(w as f32 * scale, h as f32 * scale));
    let [r, g, b] = mat_colour;
    let painter = ui.painter_at(rect);
    painter.rect_filled(mat, 2.0, Color32::from_rgb(r, g, b));
    let [cr, cg, cb] = canvas::contrast_colour(mat_colour);
    let ink = Color32::from_rgb(cr, cg, cb);
    let gr = &m.grid;
    let grid = egui::Rect::from_min_size(
        mat.min + vec2(gr.origin_x_mm as f32, gr.origin_y_mm as f32) * scale,
        vec2(gr.width_mm as f32, gr.height_mm as f32) * scale,
    );
    let colour = if m.validate().is_ok() { ink } else { t.danger };
    // The grid is the cutting area: a light tint sets it off from the
    // margin of the physical mat.
    painter.rect_filled(grid, 0.0, ink.gamma_multiply(0.18));
    painter.rect_stroke(
        grid,
        0.0,
        egui::Stroke::new(1.0, colour),
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(grid.min, 3.0, t.accent_cut);
    painter.text(
        grid.min + vec2(5.0, 3.0),
        egui::Align2::LEFT_TOP,
        "0,0",
        fonts::medium(metrics::TEXT_SMALL),
        ink,
    );
}

/// The plain names of three technical settings; their cards explain the
/// technical term.
pub const STEADY_FEED: &str = "Steady feed";
pub const TURN_IN_PLACE: &str = "Turn in place";
pub const CUT_PAST_CORNERS: &str = "Cut past corners (mm)";

/// Why "Save notes" is dimmed when the notes did not change.
pub const NOTES_UNCHANGED: &str = "The notes did not change, so there is nothing to save.";

/// The notes of a preset, under its form. They are always the person's
/// own, so the field is open on a built-in preset too: there "Save notes"
/// stores them beside the preset, which stays as it ships. On a user
/// preset "Save preset" stores them with the rest, and on one without a
/// parent (where Save preset is dimmed) "Save notes" writes them into its
/// file.
fn notes_field<T: PresetNotes + PartialEq>(
    ui: &mut Ui,
    kind: Kind,
    d: &mut Draft<T>,
) -> Option<Request> {
    ui.add_space(metrics::SPACE_8);
    ui.label(RichText::new("Notes").font(metrics::heading()));
    let mut text = d.edit.notes().cloned().unwrap_or_default();
    let r = ui.add(
        egui::TextEdit::multiline(&mut text)
            .hint_text("What worked, what to watch out for...")
            .desired_rows(4)
            .desired_width(f32::INFINITY),
    );
    set_name(ui, &r, "Preset notes");
    super::groups::card(&r, "Notes", Setting::PresetNotes.card(), None, false);
    if r.changed() {
        *d.edit.notes_mut() = (!text.is_empty()).then_some(text);
    }
    // A user preset with a parent saves its notes with "Save preset"; one
    // without a parent cannot use that, so it gets "Save notes" too.
    if !d.system && d.parent.is_some() {
        return None;
    }
    let changed = d.edit.notes() != d.saved.notes();
    let b = ui.add_enabled(changed, egui::Button::new("Save notes"));
    let what = if d.system {
        "Stores your notes on this built-in preset in your own settings folder. The preset itself stays as it ships."
    } else {
        "Stores your notes in this preset's file. Nothing else in it changes."
    };
    action_card(
        &b,
        "Save notes",
        what,
        (!changed).then_some(NOTES_UNCHANGED),
    );
    b.clicked().then(|| Request::SaveNotes {
        kind,
        id: d.id.clone(),
        name: d.saved.name().to_string(),
        notes: d.edit.notes().cloned().unwrap_or_default(),
    })
}

/// The notes of the draft were stored as `saved`: they count as saved now,
/// and every other edit of the draft stays as it is.
fn notes_saved<T: PresetNotes>(d: &mut Draft<T>, saved: Option<String>) {
    *d.saved.notes_mut() = saved.clone();
    *d.edit.notes_mut() = saved;
}

/// The notes of a plotter preset.
trait PresetNotes {
    fn notes(&self) -> Option<&String>;
    fn notes_mut(&mut self) -> &mut Option<String>;
    fn name(&self) -> &str;
}

impl PresetNotes for PlotterProfile {
    fn notes(&self) -> Option<&String> {
        self.notes.as_ref()
    }
    fn notes_mut(&mut self) -> &mut Option<String> {
        &mut self.notes
    }
    fn name(&self) -> &str {
        &self.name
    }
}

fn save_as_dialog(
    ctx: &egui::Context,
    st: &mut ProfilesState,
    view: &View,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let Some(dialog) = st.save_as.as_mut() else {
        return;
    };
    let Some(kind) = dialog.kind else {
        st.save_as = None;
        return;
    };
    let mut close = false;
    egui::Modal::new(egui::Id::unique("flatcraft-profiles-save-as")).show(ctx, |ui| {
        ui.set_width(metrics::SMALL_DIALOG_W);
        ui.label(RichText::new(SAVE_AS_TITLE).font(metrics::title()));
        ui.add_space(metrics::SPACE_4);
        let r = ui.text_edit_singleline(&mut dialog.name);
        set_name(ui, &r, "Preset name");
        action_card(
            &r,
            "Preset name",
            "The name of the new preset. FlatCraft makes its file name from it.",
            None,
        );
        if let Some(e) = &dialog.error {
            ui.label(RichText::new(e).color(t.danger));
        }
        ui.add(egui::Label::new(RichText::new(SAVE_AS_LINE).color(t.text_dim)).wrap());
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        ui.horizontal(|ui| {
            let c = ui.button("Create");
            action_card(
                &c,
                "Create",
                "Saves your new preset under this name. The name needs at least one letter or digit. Its file is named after it, starting with user-, so it never clashes with a built-in preset.",
                None,
            );
            if c.clicked() || enter {
                let name = dialog.name.trim().to_string();
                let same_kind = match kind {
                    Kind::Plotter => &view.plotters,
                };
                // A file that can't be read keeps its id taken.
                let taken: Vec<&str> = same_kind
                    .iter()
                    .map(|p| p.id.as_str())
                    .chain(view.broken_ids(kind))
                    .collect();
                let id = new_preset_id(&name, &taken);
                if id.is_empty() {
                    dialog.error =
                        Some("Give the preset a name with at least one letter or digit.".into());
                } else if let Some(r) =
                    save_as_request(st_draft(kind, &st.plotter), &view.plotters, id, name)
                {
                    actions.push(Action::Profiles(r));
                    close = true;
                }
            }
            let r = ui.button("Cancel");
            action_card(&r, "Cancel", "Closes this dialog and saves nothing.", None);
            if r.clicked() {
                close = true;
            }
        });
    });
    if close {
        st.save_as = None;
    }
}

/// The draft to save from, as the plotter request input.
enum Source<'a> {
    Plotter(&'a Draft<PlotterProfile>),
}

fn st_draft<'a>(kind: Kind, plotter: &'a Option<Draft<PlotterProfile>>) -> Option<Source<'a>> {
    match kind {
        Kind::Plotter => plotter.as_ref().map(Source::Plotter),
    }
}

/// A copy of an own preset inherits from the built-in one at its root and
/// never from another own one, which would change it later. Without a root
/// it is a whole preset.
fn save_as_request(
    src: Option<Source<'_>>,
    listed: &[PresetInfo],
    id: String,
    name: String,
) -> Option<Request> {
    Some(match src? {
        Source::Plotter(d) => {
            let mut p = d.edit.clone();
            p.id = id;
            p.name = name;
            p.inherits = machines::built_in_root(listed, &d.id).map(str::to_string);
            Request::SavePlotter {
                parent: p.inherits.clone(),
                profile: Box::new(p),
                new: true,
            }
        }
    })
}

fn delete_dialog(
    ctx: &egui::Context,
    st: &mut ProfilesState,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let Some((kind, id, name)) = st.confirm_delete.clone() else {
        return;
    };
    let d = super::dialog::Dialog::new(
        "profiles-delete",
        super::dialog::Kind::Warning,
        format!("Delete {name}?"),
    )
    .body("Its file is removed. This cannot be undone.")
    .secondary("Yes, delete", false)
    .secondary_hint("Removes the preset file for good. This cannot be undone.")
    .cancel("Keep it")
    .cancel_hint("Closes this question and keeps the preset.");
    match d.show(ctx, t, |_| {}) {
        Some(super::dialog::Answer::Secondary) => {
            actions.push(Action::Profiles(Request::Delete(kind, id.clone())));
            st.confirm_delete = None;
        }
        Some(_) => st.confirm_delete = None,
        None => {}
    }
}

/// Saves a copy of the preset `id` for one machine, as "Save as my own
/// preset..." would: with the same name, id and values, inheriting from the
/// built-in preset at its root ([`save_as_request`]).
pub(crate) fn make_copy(
    s: &mut flatcraft_engine::session::Session,
    id: &str,
) -> Result<super::toasts::CopyMade, String> {
    let listed = presets(s);
    let mut p = s
        .profiles
        .plotter_unchecked(id)
        .map_err(|e| e.to_string())?;
    let system = listed.iter().any(|i| i.id == id && i.system);
    let name = copy_name(&p.name, system, &listed);
    let mut taken: Vec<&str> = listed.iter().map(|i| i.id.as_str()).collect();
    // A file that can't be read keeps its id taken.
    let broken = s.profiles.diagnostics().iter();
    taken.extend(broken.filter_map(|d| d.path.file_stem()?.to_str()));
    let new = new_preset_id(&name, &taken);
    p.id.clone_from(&new);
    p.name.clone_from(&name);
    p.inherits = machines::built_in_root(&listed, id).map(str::to_string);
    keep_limits(&s.profiles, &mut p);
    store_plotter(&mut s.profiles, &p).map_err(|e| format!("Cannot save {name}: {e}"))?;
    let stored = s.profiles.plotter_unchecked(&new);
    Ok(super::toasts::CopyMade {
        id: new,
        stored: Box::new(stored.map_err(|e| e.to_string())?),
    })
}

/// Writes what the size limits of the new copy `p` count from into it, when
/// the preset it was made from says it only by its blade offset (a file of
/// 0.3) and the built-in one has a value of its own, which would win now.
fn keep_limits(store: &flatcraft_device::ProfileStore, p: &mut PlotterProfile) {
    let root = p.inherits.as_ref();
    let own = root.is_some_and(|id| {
        let root = store.plotter_unchecked(id);
        root.is_ok_and(|r| r.detail_offset_mm.is_some())
    });
    if own && p.detail_offset_mm.is_none() && p.blade_offset_mm > 0.0 {
        p.detail_offset_mm = Some(p.limit_offset_mm());
    }
}

/// Writes the preset `p` against what it inherits from, or whole.
fn store_plotter(
    store: &mut flatcraft_device::ProfileStore,
    p: &PlotterProfile,
) -> Result<(), flatcraft_device::ProfileError> {
    match &p.inherits {
        Some(parent) => store.save_user_plotter(p, parent),
        None => store.save_whole_plotter(p),
    }
}

/// Deletes the copy `copy` again while it is what it was when it was made:
/// no value, name or note of it changed, none is waiting to be saved, and
/// nothing uses it. Else it stays, without a word: it is a preset of the
/// person's like any other.
pub(crate) fn drop_copy(app: &mut FlatCraftApp, copy: &super::toasts::CopyMade) {
    let id = copy.id.as_str();
    let st = &mut app.ui.profiles;
    keep_typed(st);
    let open = st.plotter.as_ref().is_some_and(|d| d.id == id);
    if open && unsaved(st) {
        return;
    }
    {
        let mut s = lock(&app.session);
        let now = s.profiles.plotter_unchecked(id);
        let changed = !now.is_ok_and(|now| now == *copy.stored);
        let on_it = |p: &str| flatcraft_device::imitated_or_self(p) == id;
        let used = !s.machines.users_of(id).is_empty()
            || on_it(&s.prefs.default_plotter)
            || s.docs.iter().any(|d| on_it(&d.document.job.plotter_id));
        // The store keeps a preset that others inherit from.
        if changed || used || s.profiles.delete_user_plotter(id).is_err() {
            return;
        }
    }
    if open {
        forget_open(app);
    }
}

/// The open preset is deleted: the tabs go back to the preset of the picked
/// machine.
fn forget_open(app: &mut FlatCraftApp) {
    let st = &mut app.ui.profiles;
    st.plotter = None;
    st.want_plotter = None;
    st.leave = None;
    app.ui.manage.followed = None;
}

/// Runs a request of the window. Every write happens under the session
/// lock in one short step.
pub fn apply(app: &mut FlatCraftApp, req: Request) {
    match req {
        Request::SavePlotter {
            profile,
            parent,
            new,
        } => {
            let result = {
                let mut s = lock(&app.session);
                let problems = plotter_problems(&profile);
                let drops_used = mats_in_use(&s)
                    .iter()
                    .any(|(p, m)| *p == profile.id && !profile.media.iter().any(|x| x.id == *m));
                if !problems.is_empty() {
                    Err(problems.join(" "))
                } else if drops_used {
                    Err(MAT_IN_USE.to_string())
                } else if new
                    && (s.profiles.plotters().iter().any(|p| p.id == profile.id)
                        || s.profiles.broken_plotter_file(&profile.id).is_some())
                {
                    Err(format!(
                        "A preset with the id '{}' already exists.",
                        profile.id
                    ))
                } else {
                    let mut profile = *profile.clone();
                    profile.inherits = parent;
                    if new {
                        keep_limits(&s.profiles, &mut profile);
                    }
                    store_plotter(&mut s.profiles, &profile).map_err(|e| e.to_string())
                }
            };
            saved(app, Kind::Plotter, &profile.id, &profile.name, result);
        }
        Request::Delete(kind, id) => delete(app, kind, &id),
        Request::SaveNotes {
            kind,
            id,
            name,
            notes,
        } => {
            let result = {
                let mut s = lock(&app.session);
                match kind {
                    Kind::Plotter => s.profiles.set_plotter_notes(&id, &notes),
                }
            };
            match result {
                Ok(()) => {
                    // Only the notes are stored: the draft keeps every
                    // other edit that is not saved yet.
                    let saved = {
                        let t = notes.trim_end();
                        (!t.trim().is_empty()).then(|| t.to_string())
                    };
                    let st = &mut app.ui.profiles;
                    match kind {
                        Kind::Plotter => {
                            if let Some(d) = st.plotter.as_mut().filter(|d| d.id == id) {
                                notes_saved(d, saved);
                            }
                        }
                    }
                    app.toast(Toast::info(format!("Saved the notes of {name}.")));
                }
                Err(e) => app.toast(Toast::error(format!(
                    "Cannot save the notes of {name}: {e}"
                ))),
            }
        }
        Request::ReloadPresets => {
            let result = lock(&app.session).profiles.reload();
            match result {
                Ok(()) => {
                    // Load the selected presets again from the new store,
                    // unless they hold unsaved edits.
                    let st = &mut app.ui.profiles;
                    if let Some(d) = st.plotter.as_ref().filter(|d| !d.changed()) {
                        st.want_plotter = Some(d.id.clone());
                    }
                    app.toast(Toast::info("Presets reloaded."));
                }
                Err(e) => app.toast(Toast::error(format!("Cannot reload the presets: {e}"))),
            }
        }
    }
}

fn saved(app: &mut FlatCraftApp, kind: Kind, id: &str, name: &str, result: Result<(), String>) {
    match result {
        Ok(()) => {
            let st = &mut app.ui.profiles;
            match kind {
                Kind::Plotter => st.want_plotter = Some(id.to_string()),
            }
            app.toast(Toast::info(format!("Saved {name}.")));
        }
        Err(e) => app.toast(Toast::error(format!("Cannot save {name}: {e}"))),
    }
}

fn delete(app: &mut FlatCraftApp, kind: Kind, id: &str) {
    let (name, result) = {
        let mut s = lock(&app.session);
        // The toasts name the preset as the person knows it.
        let name = match kind {
            Kind::Plotter => s.profiles.plotter(id).map(|p| p.name).ok(),
        }
        .unwrap_or_else(|| id.to_string());
        let in_use = s.docs.iter().any(|d| {
            let job = &d.document.job;
            match kind {
                Kind::Plotter => flatcraft_device::imitated_or_self(&job.plotter_id) == id,
            }
        }) || match kind {
            Kind::Plotter => flatcraft_device::imitated_or_self(&s.prefs.default_plotter) == id,
        };
        // A machine that cuts with it would lose its preset.
        let machine = match kind {
            Kind::Plotter => s
                .machines
                .list
                .iter()
                .find(|m| m.profile_id == id)
                .map(|m| m.name.clone()),
        };
        let result = if in_use {
            Err(
                "It is in use by an open document or as the default, so it was not deleted. Pick another preset there first."
                    .to_string(),
            )
        } else if let Some(name) = machine {
            Err(format!(
                "The machine {name} uses it, so it was not deleted. Pick another preset for {name} in the Machine tab first."
            ))
        } else {
            match kind {
                Kind::Plotter => s.profiles.delete_user_plotter(id),
            }
            .map_err(|e| e.to_string())
        };
        (name, result)
    };
    match result {
        Ok(()) => {
            match kind {
                Kind::Plotter => forget_open(app),
            }
            app.toast(Toast::info(format!("Deleted {name}.")));
        }
        Err(e) => app.toast(Toast::error(format!("Cannot delete {name}: {e}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slug_makes_kebab_ids() {
        assert_eq!(slug("My Cameo"), "my-cameo");
        assert_eq!(slug("  Cameo 2 -- fast!! "), "cameo-2-fast");
        assert_eq!(slug("!!!"), "");
        assert_eq!(new_preset_id("Vellum", &["vellum"]), "user-vellum");
        assert_eq!(
            new_preset_id("Vellum", &["user-vellum", "user-vellum-2"]),
            "user-vellum-3"
        );
        assert_eq!(new_preset_id("!!!", &[]), "");
    }

    #[test]
    fn a_copy_is_offered_a_free_name() {
        let preset = |name: &str| PresetInfo {
            id: slug(name),
            name: name.into(),
            system: false,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let all = ["Cameo", "My Cameo", "my cameo (2)", "File (HPGL)"].map(preset);
        for (name, system, offered) in [
            ("Cameo", true, "My Cameo (3)"),
            ("Portrait", true, "My Portrait"),
            ("My Cameo", false, "My Cameo (3)"),
            ("My Cameo (2)", false, "My Cameo (3)"),
            ("File (HPGL)", false, "File (HPGL) (2)"),
        ] {
            assert_eq!(copy_name(name, system, &all), offered, "{name}");
        }
    }

    #[test]
    fn hex_roundtrip() {
        assert_eq!(parse_hex("#336699"), Some([0x33, 0x66, 0x99]));
        assert_eq!(parse_hex("336699"), Some([0x33, 0x66, 0x99]));
        assert_eq!(parse_hex("#3366"), None);
        assert_eq!(hex([0x33, 0x66, 0x99]), "#336699");
    }

    #[test]
    fn system_presets_pass_the_checks() {
        let dir = tempfile::tempdir().unwrap();
        let store = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        for p in store.plotters() {
            let p = store.plotter(&p.id).unwrap();
            assert_eq!(plotter_problems(&p), Vec::<String>::new(), "{}", p.id);
        }
    }

    #[test]
    fn export_protocol_card_names_a_gpgl_and_an_hpgl_preset() {
        let dir = tempfile::tempdir().unwrap();
        let store = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        for id in ["file-output-gpgl-cameo2", "file-output-hpgl"] {
            let name = store.plotter(id).unwrap().name;
            assert!(
                EXPORT_PROTOCOL_FIXED.contains(&name),
                "{name}: {EXPORT_PROTOCOL_FIXED}"
            );
        }
        assert!(!EXPORT_PROTOCOL_FIXED.contains('\u{2014}'));
    }

    #[test]
    fn reverse_alternate_passes_has_a_hover_card() {
        let card = Setting::ReverseAlternatePasses.card();
        assert!(card.contains("every second pass"), "{card}");
        assert!(card.contains("lift"), "{card}");
        assert!(!card.contains('\u{2014}'), "{card}");
    }

    #[test]
    fn fresh_ids_skip_taken_ones() {
        assert_eq!(fresh_mat_id("my-mat", &["my-mat", "my-mat-2"]), "my-mat-3");
        assert_eq!(fresh_mat_id("a", &[]), "a");
    }
}
