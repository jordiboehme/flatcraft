//! The plotter presets and the mats of each plotter: the tabs Presets and
//! Mats of Machines (see [`super::machines::view`], which draws the tabs
//! and what goes around them).
//!
//! Every value can be changed. The files of the built-in presets never do:
//! their changes are saved in a preset of the person's own that inherits
//! from them ([`super::machines::save_bar`]). The widgets only edit a draft
//! in [`ProfilesState`] and push [`Request`]s; [`apply`] writes presets
//! under the session lock, one short step each, so the MCP thread never
//! sees half a change. The Presets and Mats tabs edit the same plotter
//! draft, and saving stores both.

use super::tools::Setting;
use crate::ui::metrics;
use egui::{Color32, Response, RichText, Sense, Ui, vec2};
use flatcraft_core::names::plain_letters;
use flatcraft_core::numexpr::{Field, Kind as NumKind};
use flatcraft_device::gpgl::command::FC_MAX;
use flatcraft_device::profile::MAX_SIZE_MM;
use flatcraft_device::{
    GpglDialect, Grid, HPGL_SPEED_RANGE, HpglVariant, KnifeCompensation, Media, MediaField,
    MediaKind, NoCornerSpeed, PlotterProfile, PresetInfo, Protocol, RingDirection, TransportSpec,
};

use flatcraft_engine::machine_tools::half_of_blade_size;
use flatcraft_engine::machines;

use super::calc::{self, Number};
use super::inspector::blocks;
use super::machines::blade_picker::size_hint;
use super::machines::save_bar::{Asked, Bar, Way};
use super::machines::uses::{EXPORT_NO_VALUES, Uses};
use super::machines::values::{self, Group, MatValue, Part, Value};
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
/// What the card of Slow down at corners adds on a Vevor EH-720TS, whose
/// preset has it off (hpgl.md question 14).
pub const CORNERS_STORED: &str = "This cutter stores every speed in its panel. Nobody knows yet if that wears it out, so this starts off.";
/// What the card of Slow down at corners adds while two steps are missing.
pub const CORNERS_THEN_SPEED: &str = "Then turn on Send speed (VS).";
/// What the card of Slow down at corners says at once on an HPGL preset.
pub const CORNERS_PANEL_NOTE: &str =
    "Some cutters listen only to the speed on their panel. Then this changes nothing.";
/// Its rest on an HPGL preset, with the line break before it: shorter than the setting's own one to have
/// room for what a stopped job leaves behind.
pub const CORNERS_PANEL_MORE: &str = "\nGood for small text and stars. The cut takes longer, and never goes faster than your speed. At the lowest speed nothing changes. After a stopped job, look at the panel: it can be at the slow corner speed.";

/// What the Blade offset card adds where the size limits count from a value
/// of their own (`detail_offset_mm`).
pub const BLADE_ALONE: &str =
    "How small a detail may be is counted separately, so this does not change it (0 means a pen).";
/// What it adds where they count from the blade offset.
pub const BLADE_AND_DETAILS: &str = "How small a detail may be counts from it too: a bigger value warns about small shapes sooner and skips more very thin ones.";

/// The card of Blade offset: whether the size limits count from a value of
/// their own (`separate`) or from it.
pub fn offset_card(separate: bool) -> String {
    let more = if separate {
        BLADE_ALONE
    } else {
        BLADE_AND_DETAILS
    };
    super::groups::with_more(Setting::BladeOffset.card(), more)
}

/// The card of Knife compensation.
pub fn knife_card(hpgl: bool) -> String {
    let card = Setting::KnifeCompensation.card();
    match hpgl {
        true => super::groups::with_more(card, HPGL_NO_FIRMWARE),
        false => card.to_string(),
    }
}

/// The card of Slow down at corners: `panel` for an HPGL cutter it works on,
/// `stored` for one that stores every speed it gets. Such a cutter listens
/// to the speeds, so its card does not say that some do not.
pub fn corner_card(panel: bool, stored: bool) -> String {
    let card = Setting::CornerSpeed.card();
    let card = match panel {
        true => format!("{}{CORNERS_PANEL_MORE}", super::groups::parts(card).0),
        false => card.to_string(),
    };
    let note = match (stored, panel) {
        (true, _) => CORNERS_STORED,
        (false, true) => CORNERS_PANEL_NOTE,
        (false, false) => return card,
    };
    super::groups::with_note(&card, &format!(" {note}"))
}

/// Why a machine cannot get a preset whose values cannot be read.
pub const FIX_PROBLEMS_FIRST: &str =
    "A value of this preset needs a fix first. It is marked in red.";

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
    /// The preset this one inherits from; an own preset saves against it,
    /// and one without a parent is saved whole.
    pub parent: Option<String>,
    pub saved: T,
    pub edit: T,
    /// The built-in preset at its root, itself for a built-in one: what the
    /// dots compare with and the arrows go back to.
    pub root: Option<Box<T>>,
}

impl<T: PartialEq> Draft<T> {
    pub fn changed(&self) -> bool {
        self.saved != self.edit
    }

    /// Its notes have a button of their own: it is built-in, or a whole
    /// preset.
    fn own_notes(&self) -> bool {
        self.system || self.parent.is_none()
    }

    /// What the dots compare with: the built-in root, else what is stored.
    fn base(&self) -> &T {
        self.root.as_deref().unwrap_or(&self.saved)
    }
}

/// The way to a preset under a name of the person's choice.
pub const SAVE_AS: &str = "Save as a new preset...";
/// The title of its dialog.
pub const SAVE_AS_TITLE: &str = "Save as a new preset";

/// The card of [`SAVE_AS`] on a built-in preset, and on one of the person's.
pub const SAVE_AS_CARD: &str = "Saves this preset under a new name as your own preset. It inherits from this one, so everything you leave alone keeps up with it.";
pub const SAVE_AS_OWN_CARD: &str = "Saves this preset under a new name as another preset of your own, with the same values.\nLater changes to this one do not change the copy.";

/// What the dialog says about the machines.
pub const SAVE_AS_LINE: &str = "This makes a new plotter preset. Your machines stay as they are until you pick it for one of them.";

/// The headings of the preset list.
pub const FOR_THIS_MACHINE: &str = "For this machine";
pub const BUILT_IN: &str = "Built-in";
pub const YOURS: &str = "Yours";
/// The id of the fold with the presets for other machines, and its card.
pub const OTHERS: &str = "presets.others";
const OTHERS_CARD: &str = "The built-in presets for other machines.";

/// The heading of the fold with `n` presets.
pub fn other_presets(n: usize) -> String {
    format!("Other presets ({n})")
}
/// Under "Yours" while the person has no preset of their own.
pub const NONE_YET: &str = "None yet. Make one from a built-in preset.";

/// The open "Save as a new preset" dialog.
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
    /// The machine that was picked when the open preset got its changes.
    /// They stay that machine's, whichever is picked later
    /// ([`super::machines`], `keep_changes`).
    pub(crate) made_for: Option<machines::MachineId>,
    /// Changes an Undo brings back when the page draws next.
    again: Option<Typed>,
    /// The draft with the number being typed in it, as leaving its field
    /// now would store it there ([`keep_typed`]).
    typed: Option<PlotterProfile>,
    /// Why the number being typed cannot be read.
    unread: Option<String>,
    /// The save bar shows. Until this pass it stays while nothing counts as
    /// changed: a click on it waits for the number being typed.
    bar: Option<u64>,
    /// A message for a toast, from a widget that cannot reach the app.
    notice: Option<String>,
    /// "Save notes" of a system preset was clicked in a form, which has no
    /// way to the actions; the page sends it.
    notes_request: Option<Request>,
    /// The text of the hex colour field while it has the keyboard.
    hex: String,
    hex_editing: bool,
}

/// The changes of a page: the preset `id` with the values `edit`, for
/// `machine`. What differs from `saved`, the preset as it was stored then,
/// was typed.
#[derive(Debug, Clone, PartialEq)]
pub struct Typed {
    pub id: String,
    pub saved: PlotterProfile,
    pub edit: PlotterProfile,
    pub machine: machines::MachineId,
    /// The preset that was asked for before the page drew them.
    pub then: Option<String>,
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
    /// true for a new one: an existing id is refused then.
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
    /// No blade cuts with the offset of the preset that shows any more.
    offset_unused: bool,
}

impl View {
    /// The ids no new preset of `kind` can have: a file that cannot be read
    /// keeps its own.
    fn taken(&self, kind: Kind) -> Vec<&str> {
        let listed = match kind {
            Kind::Plotter => self.plotters.iter().map(|p| p.id.as_str()),
        };
        listed.chain(self.broken_ids(kind)).collect()
    }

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

/// The prefix of every id of a new preset. No built-in preset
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
/// single hyphens ("My Cameo 2" -> "my-cameo-2"), a letter with a mark as
/// plain ones ("Küche" -> "kueche").
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in plain_letters(name).chars().flat_map(char::to_lowercase) {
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
    let all = problems(p, p).into_iter();
    all.map(|(_, text)| text).collect()
}

/// The problems of `p`, each with the value it is about; `None` for the
/// mats. `good` is a preset without problems, to find that value with.
fn problems(p: &PlotterProfile, good: &PlotterProfile) -> Vec<(Option<Value>, String)> {
    let mut out = Vec::new();
    let mut add = |v: Option<Value>, text: String| {
        // One line for each value.
        if v.is_none() || out.iter().all(|(has, _)| *has != v) {
            out.push((v, text));
        }
    };
    let pos = |v: f64| v.is_finite() && v > 0.0;
    if p.name.trim().is_empty() {
        add(Some(Value::Name), "Give the preset a name.".into());
    }
    if !pos(p.units_per_mm) {
        let text = "Units per mm must be above 0.".into();
        add(Some(Value::Units), text);
    }
    for (v, scale) in [(Value::ScaleX, p.scale_x), (Value::ScaleY, p.scale_y)] {
        if !pos(scale) {
            add(Some(v), "The scale must be above 0.".into());
        }
    }
    if !(p.blade_offset_mm.is_finite() && p.blade_offset_mm >= 0.0) {
        let text = "The blade offset must not be negative.".into();
        add(Some(Value::BladeOffset), text);
    }
    let backwards =
        |what: &str| format!("The {what} range must start at 1 or more and not run backwards.");
    if p.speed_range[0] > p.speed_range[1] || p.speed_range[0] == 0 {
        add(Some(Value::SpeedMax), backwards("speed"));
    }
    if p.force_range[0] > p.force_range[1] || p.force_range[0] == 0 {
        add(Some(Value::ForceMax), backwards("force"));
    }
    if p.passes_range[0] > p.passes_range[1] || p.passes_range[0] == 0 {
        add(Some(Value::PassesMax), backwards("passes"));
    }
    if let TransportSpec::File { extension, .. } = &p.transport
        && extension.trim().is_empty()
    {
        let text = "File Output needs a file extension.".into();
        add(Some(Value::Extension), text);
    }
    if let Err(e) = p.validate_values() {
        add(Value::culprit(p, good), sentence(&e));
    }
    if p.media.is_empty() {
        add(None, "Keep at least one mat.".into());
    }
    if p.media.iter().any(|m| m.validate().is_err()) {
        add(None, MATS_NEED_A_FIX.into());
    } else if let Err(e) = flatcraft_device::store::validate_media(&p.id, p) {
        add(None, e.to_string());
    }
    out
}

/// A mat of the preset has a problem; its row on the Mats tab says which.
const MATS_NEED_A_FIX: &str =
    "A mat has a problem. Check the mats marked \"needs a fix\" on the Mats tab.";

/// The unreadable preset files and "Reload presets", over a preset page.
pub(crate) fn diagnostics(ui: &mut Ui, view: &View, t: &Tokens, actions: &mut Vec<Action>) {
    for d in &view.diagnostics {
        ui.label(
            RichText::new(format!("This preset file can't be read: {}", d.reason)).color(t.danger),
        )
        .on_hover_text(d.path.display().to_string());
    }
    if !view.diagnostics.is_empty() {
        let b = ui.button("Reload presets");
        super::groups::card(
            &b,
            "Reload presets",
            "Fixed the file? This reads the preset folder again.",
            None,
            false,
        );
        if b.clicked() {
            actions.push(Action::Profiles(Request::ReloadPresets));
        }
    }
}

/// Whether a preset draft holds edits that are not saved. A draft that is
/// about to be loaded again (after a save or Discard) holds none.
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
    if let Some(back) = st.again.as_mut() {
        // Its changes come first, then the question about them.
        back.then = (back.id != id).then_some(id);
    } else if !unsaved(st) {
        st.leave = None;
        st.want_plotter = Some(id);
    } else if st.plotter.as_ref().is_some_and(|d| d.id == id) {
        // It shows already, with its changes.
        st.leave = None;
    } else {
        st.leave = Some(Leave::Plotter(id));
    }
}

/// Undo of a save: the changes `typed` come back into their page, not
/// saved.
pub(crate) fn type_again(st: &mut ProfilesState, typed: Typed) {
    st.leave = None;
    st.want_plotter = Some(typed.id.clone());
    st.again = Some(typed);
}

/// The changes of the open preset went into the preset `id`: that one shows
/// now, and nothing is left to ask about.
pub(crate) fn saved_elsewhere(st: &mut ProfilesState, id: String) {
    st.typed = None;
    if let Some(d) = st.plotter.as_mut() {
        d.edit = d.saved.clone();
    }
    st.leave = None;
    st.want_plotter = Some(id);
}

/// The stored preset changed from `old` to `new` behind its open page: what
/// is not saved there stays, and all else follows.
pub(crate) fn follow_stored(st: &mut ProfilesState, old: &PlotterProfile, new: &PlotterProfile) {
    let Some(d) = st.plotter.as_mut().filter(|d| d.id == new.id) else {
        return;
    };
    if d.changed() {
        values::follow(&mut d.edit, old, new);
        d.saved = new.clone();
    } else {
        st.want_plotter = Some(new.id.clone());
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
        let back = st.again.take().filter(|b| b.id == id);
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
                // The preset may be read, but its root may be gone.
                let root = machines::built_in_root(&plotters, &id)
                    .and_then(|r| s.profiles.plotter_unchecked(r).ok());
                st.plotter = Some(Draft {
                    id: id.clone(),
                    system: info.system,
                    parent: info.inherits.clone(),
                    saved: p.clone(),
                    edit: p,
                    root: root.map(Box::new),
                });
                if let Some(back) = back
                    && let Some(d) = st.plotter.as_mut()
                {
                    // The preset may have changed since: only what was
                    // typed comes back.
                    values::type_onto(&mut d.edit, &back.saved, back.edit);
                    st.made_for = Some(back.machine);
                    st.leave = back.then.map(Leave::Plotter);
                }
                st.load_error = None;
            }
            (_, Err(e)) => {
                st.plotter = None;
                st.load_error = Some((Kind::Plotter, id, e.to_string()));
                // The preset that was asked for since shows next.
                st.want_plotter = back.and_then(|b| b.then);
            }
            (None, Ok(_)) => st.plotter = None,
        }
    }
    View {
        mats_in_use: mats_in_use(&s),
        plotters,
        diagnostics: s.profiles.diagnostics().to_vec(),
        mat_default: (s.prefs.mat_color_light, s.prefs.mat_color_dark),
        offset_unused: (st.plotter.as_ref()).is_some_and(|d| s.preset_offset_unused(&d.id)),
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
    ui.label(RichText::new(origin).color(t.text_dim));
    ui.add_space(metrics::SPACE_4);
}

/// What a row's card says beyond its setting: why the row is dimmed, and
/// its text where the setting's own one does not do.
#[derive(Clone, Copy, Default)]
struct CardExtra<'a> {
    reason: Option<&'a str>,
    text: Option<&'a str>,
}

/// The rows of a page: the label, a dot while the value differs from the
/// built-in one, the value, and the arrow that puts it back.
struct Form<'a, T, P> {
    t: &'a Tokens,
    /// What the values are compared with: `None` for a mat only this preset
    /// has.
    base: Option<&'a T>,
    /// The name of the built-in preset `base` is of; `None` when it is what
    /// is stored.
    of: Option<&'a str>,
    /// What is wrong, under the row of each value.
    problems: &'a [(P, String)],
}

/// The card of the arrow of a row.
fn back_card(value: &str, of: Option<&str>) -> String {
    match of {
        Some(name) => format!("Back to {value}, the value of {name}."),
        None => format!("Back to {value}, the stored value."),
    }
}

/// The room for the labels of the rows, the dot after them not counted (a
/// fixed size, see docs/design/ui-rules.md): the lines of all groups line
/// up.
const LABEL_W: f32 = 144.0;

impl<T, P: Part<T>> Form<'_, T, P> {
    /// The value `part` of the built-in preset, when `v` has another one.
    fn differs(&self, part: P, v: &T) -> Option<String> {
        let (base, now) = (part.shown(self.base?)?, part.shown(v)?);
        (base != now).then_some(base)
    }

    /// A row with its accessible name and the hover card of `setting`. Every
    /// row has one.
    fn row(
        &self,
        ui: &mut Ui,
        label: &str,
        part: P,
        setting: Setting,
        v: &mut T,
        add: impl FnOnce(&mut Ui, &mut T) -> Response,
    ) {
        self.row_noted(ui, label, part, setting, CardExtra::default(), v, add);
    }

    /// Like [`Self::row`], for a widget that `reason` says is dimmed.
    #[allow(clippy::too_many_arguments)]
    fn row_dimmed(
        &self,
        ui: &mut Ui,
        label: &str,
        part: P,
        setting: Setting,
        reason: Option<&str>,
        v: &mut T,
        add: impl FnOnce(&mut Ui, &mut T) -> Response,
    ) {
        let extra = CardExtra { reason, text: None };
        self.row_noted(ui, label, part, setting, extra, v, add);
    }

    /// Like [`Self::row_dimmed`], with the text of `extra` as the
    /// card's text.
    #[allow(clippy::too_many_arguments)]
    fn row_noted(
        &self,
        ui: &mut Ui,
        label: &str,
        part: P,
        setting: Setting,
        extra: CardExtra<'_>,
        v: &mut T,
        add: impl FnOnce(&mut Ui, &mut T) -> Response,
    ) {
        self.line(ui, label, label, part, setting, extra, v, add);
    }

    /// A checkbox where the other rows have their value, with the hover
    /// card of `setting`. Every checkbox has one.
    fn check(
        &self,
        ui: &mut Ui,
        label: &str,
        part: P,
        setting: Setting,
        v: &mut T,
        of: impl FnOnce(&mut T) -> &mut bool,
    ) {
        self.check_noted(ui, label, part, setting, CardExtra::default(), v, of);
    }

    /// Like [`Self::check`], dimmed while `extra` has a reason, with its
    /// text as the card's text.
    #[allow(clippy::too_many_arguments)]
    fn check_noted(
        &self,
        ui: &mut Ui,
        label: &str,
        part: P,
        setting: Setting,
        extra: CardExtra<'_>,
        v: &mut T,
        of: impl FnOnce(&mut T) -> &mut bool,
    ) {
        self.line(ui, "", label, part, setting, extra, v, |ui, v| {
            ui.add_enabled_ui(extra.reason.is_none(), |ui| ui.checkbox(of(v), label))
                .inner
        });
    }

    /// One row: `text` in the label column, the value named `label`, and
    /// what is wrong with it under them. It takes the same number of ids
    /// with and without a problem or an arrow, so a field below that is
    /// being typed into stays the same field.
    #[allow(clippy::too_many_arguments)]
    fn line(
        &self,
        ui: &mut Ui,
        text: &str,
        label: &str,
        part: P,
        setting: Setting,
        extra: CardExtra<'_>,
        v: &mut T,
        add: impl FnOnce(&mut Ui, &mut T) -> Response,
    ) {
        let back = self.differs(part, v);
        let mut reset = false;
        ui.horizontal(|ui| {
            label_cell(ui, text, back.as_ref().map(|_| self.t.changed));
            let r = add(ui, v);
            let name = match back {
                Some(_) => format!("{label} (modified)"),
                None => label.to_string(),
            };
            set_name(ui, &r, &name);
            self.card(&r, label, setting, extra);
            if let Some(value) = &back {
                let name = format!("Reset {}", label.to_lowercase());
                let r = blocks::reset_button(ui, &name);
                action_card(&r, &name, &back_card(value, self.of), None);
                reset = r.clicked();
            }
        });
        match self.problems.iter().find(|(p, _)| *p == part) {
            Some((_, wrong)) => {
                ui.horizontal(|ui| {
                    label_cell(ui, "", None);
                    ui.add(egui::Label::new(RichText::new(wrong).color(self.t.danger)).wrap());
                });
            }
            None => ui.skip_ahead_auto_ids(1),
        }
        if reset && let Some(base) = self.base {
            part.put(v, base);
        }
    }

    /// The hover card of `setting` on `r`.
    fn card(&self, r: &Response, label: &str, setting: Setting, extra: CardExtra<'_>) {
        let base = extra.text.unwrap_or(setting.card());
        let text = match setting.number_kind() {
            Some(kind) => calc::with_hint(base, kind),
            None => base.to_string(),
        };
        super::groups::card(r, label, &text, extra.reason, false);
    }

    /// A value nobody changes, as plain text. For a screen reader it is a
    /// label named after the row.
    fn text(&self, ui: &mut Ui, label: &str, setting: Setting, value: &str) {
        ui.horizontal(|ui| {
            label_cell(ui, label, None);
            let r = ui.add(egui::Label::new(value).sense(Sense::hover()));
            set_name(ui, &r, label);
            self.card(&r, label, setting, CardExtra::default());
        });
        ui.skip_ahead_auto_ids(1);
    }
}

/// The label column of a row, painted without an accessibility node, so the
/// widget next to it is the only node with that name. `dot` marks a value
/// that differs.
fn label_cell(ui: &mut Ui, text: &str, dot: Option<Color32>) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = ui.visuals().text_color();
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let size = vec2(LABEL_W + metrics::DOT_SLOT, metrics::CONTROL);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let at = rect.left_center() - vec2(0.0, galley.size().y / 2.0);
    ui.painter().galley(at, galley, color);
    if let Some(c) = dot {
        let at = rect.right_center() - vec2(metrics::DOT_SLOT / 2.0, 0.0);
        ui.painter().circle_filled(at, 3.5, c);
    }
}

/// The spacing of the rows of a page: a control and the gap to the next.
fn row_spacing(ui: &mut Ui) {
    ui.spacing_mut().interact_size.y = metrics::CONTROL;
    ui.spacing_mut().item_spacing = vec2(metrics::SPACE_8, metrics::ROW_GAP);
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

/// A group of the preset list.
struct ListGroup<'a> {
    heading: String,
    presets: Vec<&'a PresetInfo>,
    /// It opens and folds.
    folds: bool,
}

/// The groups of the preset list: the presets `mine` that fit the picked
/// machine, the other ones of the person, and all the rest folded. Without
/// a machine (`mine` is empty) the person's and the built-in ones. No preset
/// is in two of them, and a group without one is left out, but for "Yours"
/// while there is no machine: it says how to make one.
fn groups<'a>(presets: &'a [PresetInfo], mine: &[String]) -> Vec<ListGroup<'a>> {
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
    let group = |heading: &str, presets| ListGroup {
        heading: heading.to_string(),
        presets,
        folds: false,
    };
    if fits.is_empty() {
        return vec![group(YOURS, rest(false)), group(BUILT_IN, rest(true))];
    }
    let others = rest(true);
    let mut out = vec![
        group(FOR_THIS_MACHINE, fits),
        group(YOURS, rest(false)),
        ListGroup {
            heading: other_presets(others.len()),
            presets: others,
            folds: true,
        },
    ];
    out.retain(|g| !g.presets.is_empty());
    out
}

/// The preset list: the groups under their headings. A folded group still
/// shows the preset that is open. Returns the preset that was clicked.
fn preset_list(
    ui: &mut Ui,
    groups: &[ListGroup<'_>],
    selected: Option<&str>,
    t: &Tokens,
) -> Option<String> {
    let mut picked = None;
    for g in groups {
        let mut open = true;
        if g.folds {
            open = blocks::section(ui, OTHERS, &g.heading, OTHERS_CARD, "", false, |_| {}, None);
        } else {
            ui.label(
                RichText::new(&g.heading)
                    .font(metrics::section_title())
                    .color(t.text_dim),
            );
        }
        for p in &g.presets {
            let on = selected == Some(p.id.as_str());
            if !open && !on {
                continue;
            }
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
        if g.presets.is_empty() {
            ui.label(RichText::new(NONE_YET).color(t.text_dim));
        }
        ui.add_space(metrics::SPACE_8);
    }
    picked
}

/// A preset's row in the list: its short name, then what the brackets
/// held, dimmed ("Cardstock" and "heavy, about 250-300 g/m2"), so the
/// names line up and the weight or type reads as a detail. The number of a
/// copy keeps its brackets: "My Cameo (2)".
pub fn list_name(ui: &Ui, name: &str, t: &Tokens) -> egui::text::LayoutJob {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let mut job = egui::text::LayoutJob::default();
    // The number of a copy stays as it is typed, at the end.
    let number = name
        .rfind(" (")
        .filter(|at| name[at + 2..].strip_suffix(')').is_some_and(is_number));
    let (rest, number) = name.split_at(number.unwrap_or(name.len()));
    let (short, detail) = match rest.split_once(" (") {
        Some((a, b)) => (a.to_string(), b.strip_suffix(')')),
        None => (name.to_string(), None),
    };
    job.append(&short, 0.0, egui::TextFormat::simple(font.clone(), t.text));
    if let Some(d) = detail {
        job.append(
            &format!("{d}{number}"),
            metrics::SPACE_4,
            egui::TextFormat::simple(metrics::secondary(), t.text_dim),
        );
    }
    job
}

/// Digits only: what [`copy_name`] puts into the brackets.
fn is_number(n: &str) -> bool {
    !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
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
        name.strip_suffix(')')
            .and_then(|n| n.rsplit_once(" ("))
            .filter(|(_, n)| is_number(n))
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

/// What the page of a preset does after it drew, from what was clicked in
/// its save bar.
struct Page<'a, 'b> {
    st: &'a mut ProfilesState,
    view: &'a View,
    asked: &'a mut Vec<Do>,
    actions: &'b mut Vec<Action>,
}

/// The save bar of the open preset: it shows while something in it is
/// changed, also by the number that is being typed. Where the notes have a
/// button of their own they do not count.
fn bar_shows(ctx: &egui::Context, st: &mut ProfilesState) -> Option<usize> {
    let d = st.plotter.as_ref()?;
    let mut now = st.typed.as_ref().unwrap_or(&d.edit).clone();
    if d.own_notes() {
        now.notes.clone_from(&d.saved.notes);
    }
    let changed = now != d.saved;
    let pass = ctx.cumulative_pass_nr();
    // The click on Save leaves the field first and counts two passes
    // later, also when the field then takes its text back.
    let typing = st.bar.is_some() && calc::editing(ctx).is_some();
    if changed || typing {
        st.bar = Some(pass + 2);
    } else if st.bar.is_some_and(|until| until < pass) {
        st.bar = None;
    }
    st.bar.map(|_| values::changes(&d.saved, &now))
}

/// Where the save bar stands: in the place of the line that says who uses
/// the preset, and as tall with and without it. So nothing below moves when
/// it comes, and the click that brought it lands where it was aimed.
fn save_slot(
    ui: &mut Ui,
    page: &mut Page<'_, '_>,
    uses: Option<&Uses>,
    wrong: &[(Option<Value>, String)],
    t: &Tokens,
) {
    let count = bar_shows(ui.ctx(), page.st);
    let Some(d) = page.st.plotter.as_ref() else {
        return;
    };
    let note = uses.and_then(Uses::note);
    let mut height = metrics::ROW;
    if let Some(note) = &note {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let w = ui.available_width();
        let text = ui.painter().layout(note.clone(), font, t.text_dim, w);
        height += ui.spacing().item_spacing.y + text.size().y;
    }
    let size = vec2(ui.available_width(), height);
    let mut clicked = None;
    ui.allocate_ui_with_layout(size, egui::Layout::top_down(egui::Align::Min), |ui| {
        ui.set_min_height(height);
        ui.spacing_mut().interact_size.y = metrics::CONTROL;
        let Some(count) = count else {
            if let Some(uses) = uses {
                uses.line(ui, t, page.asked);
            }
            return;
        };
        let root = d.root.as_deref();
        let way = match uses {
            Some(uses) => uses.way(&d.edit, root),
            None if d.system => Way::New,
            None => Way::Stored,
        };
        let copy = copy_name(&d.edit.name, d.system, &page.view.plotters);
        clicked = Bar {
            count,
            way,
            only: uses.and_then(|u| u.only(&d.edit, root)),
            note: note.as_deref(),
            why: wrong.first().map(|(_, text)| text.as_str()),
            name: &d.saved.name,
            copy: &copy,
            system: d.system,
        }
        .show(ui, t);
    });
    if let Some(clicked) = clicked {
        page.bar_clicked(clicked);
    }
}

impl Page<'_, '_> {
    fn bar_clicked(&mut self, clicked: Asked) {
        let Some(d) = self.st.plotter.as_mut() else {
            return;
        };
        match clicked {
            Asked::Revert => {
                let notes = d.own_notes().then(|| d.edit.notes.clone());
                d.edit = d.saved.clone();
                if let Some(notes) = notes {
                    d.edit.notes = notes;
                }
                self.st.typed = None;
                self.st.hex_editing = false;
                self.st.bar = None;
            }
            Asked::Named => {
                self.st.save_as = Some(SaveAs {
                    kind: Some(Kind::Plotter),
                    name: copy_name(&d.edit.name, d.system, &self.view.plotters),
                    error: None,
                });
            }
            // The number that was being typed took its text back.
            _ if !d.changed() => {}
            Asked::Stored => {
                let save = Request::SavePlotter {
                    profile: Box::new(d.edit.clone()),
                    parent: d.parent.clone(),
                    new: false,
                };
                self.actions.push(Action::Profiles(save));
            }
            Asked::For(id) => self.asked.push(Do::SaveFor(id)),
            Asked::New => {
                let name = copy_name(&d.edit.name, d.system, &self.view.plotters);
                let id = new_preset_id(&name, &self.view.taken(Kind::Plotter));
                let copy = save_as_request(d, &self.view.plotters, id, name);
                self.actions.push(Action::Profiles(copy));
            }
        }
    }
}

/// The name, origin and save bar of the selected plotter preset with the
/// machines that use it, then `body` with the draft and what is wrong in
/// it. The Presets and the Mats tab share it.
fn plotter_page(
    ui: &mut Ui,
    st: &mut ProfilesState,
    view: &View,
    fits: Fits<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
    body: impl FnOnce(&mut Ui, &mut ProfilesState, &View, &[(Option<Value>, String)], &Tokens),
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
        let wrong = problems(&d.edit, d.base());
        ui.vertical(|ui| {
            if let Some(d) = &st.plotter {
                // The parent by its name, as the list shows it.
                let based_on = d.parent.as_deref().map(|id| {
                    let info = view.plotters.iter().find(|p| p.id == id);
                    info.map_or(id, |p| p.name.as_str())
                });
                header(ui, &d.saved.name, based_on, d.system, t);
            }
            let mut page = Page {
                st: &mut *st,
                view,
                asked: &mut *fits.asked,
                actions,
            };
            save_slot(ui, &mut page, fits.uses, &wrong, t);
            if let Some(uses) = fits.uses {
                let changed = st.plotter.as_ref().is_some_and(Draft::changed);
                uses.offer(ui, t, changed, fits.asked);
            }
            ui.add_space(metrics::SPACE_4);
            with_typed(ui, st, |ui, st| body(ui, st, view, &wrong, t));
        });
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
    plotter_page(ui, st, view, fits, t, actions, |ui, st, view, wrong, t| {
        // What is wrong on the other tab: no row here says it.
        for (_, text) in wrong.iter().filter(|(v, _)| v.is_none()) {
            ui.label(RichText::new(text).color(t.danger));
        }
        let Some(d) = st.plotter.as_mut() else { return };
        let out = &mut st.notes_request;
        let delete = &mut st.confirm_delete;
        egui::ScrollArea::vertical()
            .id_salt("flatcraft-profiles-plotter-form")
            .max_height(ui.available_height())
            .show(ui, |ui| {
                plotter_form(ui, d, view, wrong, t);
                *out = notes_field(ui, Kind::Plotter, d).or(out.take());
                if !d.system {
                    ui.add_space(metrics::SPACE_16);
                    let r = ui.button("Delete preset");
                    action_card(
                        &r,
                        "Delete preset",
                        "Removes your preset's file, after you say yes.\nA preset that an open document or the default uses is not deleted, and neither is one that other presets inherit from.",
                        None,
                    );
                    if r.clicked() {
                        *delete = Some((Kind::Plotter, d.id.clone(), d.saved.name.clone()));
                    }
                }
            });
    });
    if let Some(req) = st.notes_request.take() {
        actions.push(Action::Profiles(req));
    }
}

/// The Mats tab: the preset list and the mats of the selected plotter
/// preset, which are saved with it.
pub(crate) fn mats_page(
    ui: &mut Ui,
    st: &mut ProfilesState,
    view: &View,
    fits: Fits<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    plotter_page(ui, st, view, fits, t, actions, |ui, st, view, wrong, t| {
        for (_, text) in wrong.iter().filter(|(v, _)| v.is_none()) {
            if text != MATS_NEED_A_FIX {
                ui.label(RichText::new(text).color(t.danger));
            }
        }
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
                        of: root_name(d, view),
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
            });
    });
}

/// A group of the page. One with a value that needs a fix opens.
fn group(
    ui: &mut Ui,
    g: Group,
    summary: &str,
    wrong: &[(Value, String)],
    body: impl FnOnce(&mut Ui),
) {
    if wrong.iter().any(|(v, _)| v.group() == Some(g))
        && !blocks::is_open(ui.ctx(), g.id(), g != Group::Connection)
    {
        blocks::set_open(ui.ctx(), g.id(), true);
    }
    let open = g != Group::Connection;
    blocks::section(ui, g.id(), g.title(), g.card(), summary, open, body, None);
}

fn plotter_form(
    ui: &mut Ui,
    d: &mut Draft<PlotterProfile>,
    view: &View,
    wrong: &[(Option<Value>, String)],
    t: &Tokens,
) {
    // The whole form means nothing here: the reason stands in its place.
    // An own one keeps its rows: its name and its file ending do count.
    if d.system && matches!(d.edit.protocol, Protocol::Export { .. }) {
        ui.add(egui::Label::new(RichText::new(EXPORT_NO_VALUES).color(t.text_dim)).wrap());
        ui.add_space(metrics::SPACE_16);
        return;
    }
    let of = root_name(d, view);
    let wrong: Vec<(Value, String)> = wrong
        .iter()
        .filter_map(|(v, text)| Some(((*v)?, text.clone())))
        .collect();
    let base = d.base().clone();
    let f = Form {
        t,
        base: Some(&base),
        of: of.as_deref(),
        problems: &wrong,
    };
    let system = d.system;
    let p = &mut d.edit;
    row_spacing(ui);
    if !system {
        // Its name is its own: nothing to compare it with.
        let name = Form { base: None, ..f };
        name.row(ui, "Name", Value::Name, Setting::PresetName, p, |ui, p| {
            ui.add(egui::TextEdit::singleline(&mut p.name).desired_width(TEXT_W))
        });
    }
    let unused = view.offset_unused.then_some(OFFSET_UNUSED);
    group(ui, Group::Blade, "", &wrong, |ui| {
        blade_rows(ui, &f, p, unused);
    });
    group(ui, Group::Speed, "", &wrong, |ui| speed_rows(ui, &f, p));
    group(ui, Group::Size, "", &wrong, |ui| {
        f.row(ui, "Scale x", Value::ScaleX, Setting::ScaleX, p, |ui, p| {
            num(ui, true, &mut p.scale_x, 5, NumKind::Plain)
        });
        f.row(ui, "Scale y", Value::ScaleY, Setting::ScaleY, p, |ui, p| {
            num(ui, true, &mut p.scale_y, 5, NumKind::Plain)
        });
    });
    group(ui, Group::Direction, "", &wrong, |ui| {
        f.check(ui, "Mirror x", Value::MirrorX, Setting::MirrorX, p, |p| {
            &mut p.axis.mirror_x
        });
        f.check(ui, "Mirror y", Value::MirrorY, Setting::MirrorY, p, |p| {
            &mut p.axis.mirror_y
        });
        let rings = [RingDirection::Ccw, RingDirection::Cw].map(|r| (r, values::ring(r)));
        f.row(
            ui,
            "Ring direction",
            Value::Ring,
            Setting::RingDirection,
            p,
            |ui, p| combo(ui, "ring-direction", &mut p.ring_direction, &rings),
        );
    });
    let said = [Value::Language, Value::Transport].map(|v| v.shown(p).unwrap_or_default());
    group(ui, Group::Connection, &said.join(" · "), &wrong, |ui| {
        connection_rows(ui, &f, p, system);
    });
}

/// Why the offsets of a preset are dimmed.
pub const OFFSET_UNUSED: &str = "Your blades have their own offset. Change it on the Machine tab.";

/// The width of a text field of a page (a fixed size, see
/// docs/design/ui-rules.md).
const TEXT_W: f32 = 176.0;

/// The name of the built-in preset the values of `d` go back to.
fn root_name(d: &Draft<PlotterProfile>, view: &View) -> Option<String> {
    d.root.as_ref()?;
    let id = machines::built_in_root(&view.plotters, &d.id)?;
    let info = view.plotters.iter().find(|p| p.id == id);
    info.map(|p| p.name.clone())
}

type PlotterForm<'a> = Form<'a, PlotterProfile, Value>;

fn blade_rows(ui: &mut Ui, f: &PlotterForm<'_>, p: &mut PlotterProfile, unused: Option<&str>) {
    knife(ui, f, p, unused);
    // An offset of 0 is a pen, and then the limits are its own.
    let separate = p.detail_offset_mm.is_some() && p.blade_offset_mm != 0.0;
    let extra = CardExtra {
        reason: unused,
        text: Some(&offset_card(separate)),
    };
    f.row_noted(
        ui,
        "Blade offset (mm)",
        Value::BladeOffset,
        Setting::BladeOffset,
        extra,
        p,
        |ui, p| {
            let on = unused.is_none();
            num(ui, on, &mut p.blade_offset_mm, 3, NumKind::Length)
        },
    );
    corners(ui, f, p);
}

fn speed_rows(ui: &mut Ui, f: &PlotterForm<'_>, p: &mut PlotterProfile) {
    type Range = fn(&mut PlotterProfile) -> &mut u8;
    let ranges: [(&str, Value, Setting, Range); 4] = [
        (
            "Speed min",
            Value::SpeedMin,
            Setting::SpeedRange,
            |p: &mut PlotterProfile| &mut p.speed_range[0],
        ),
        (
            "Speed max",
            Value::SpeedMax,
            Setting::SpeedRange,
            |p: &mut PlotterProfile| &mut p.speed_range[1],
        ),
        (
            "Force min",
            Value::ForceMin,
            Setting::ForceRange,
            |p: &mut PlotterProfile| &mut p.force_range[0],
        ),
        (
            "Force max",
            Value::ForceMax,
            Setting::ForceRange,
            |p: &mut PlotterProfile| &mut p.force_range[1],
        ),
    ];
    for (label, value, setting, of) in ranges {
        f.row(ui, label, value, setting, p, |ui, p| int(ui, true, of(p)));
    }
    for (i, label, value) in [
        (0, "Passes min", Value::PassesMin),
        (1, "Passes max", Value::PassesMax),
    ] {
        f.row(ui, label, value, Setting::PassesRange, p, |ui, p| {
            int(ui, true, &mut p.passes_range[i])
        });
    }
    if matches!(p.protocol, Protocol::Hpgl { .. }) {
        sent_speed(ui, f, p);
    }
    f.check(
        ui,
        STEADY_FEED,
        Value::SteadyFeed,
        Setting::TrackEnhancingSupport,
        p,
        |p| &mut p.capabilities.track_enhancing,
    );
}

/// How FlatCraft talks to the plotter, and what else nobody changes often.
fn connection_rows(ui: &mut Ui, f: &PlotterForm<'_>, p: &mut PlotterProfile, system: bool) {
    if system {
        f.text(ui, "Vendor", Setting::Vendor, &p.vendor);
        f.text(ui, "Model", Setting::Model, &p.model);
    } else {
        f.row(ui, "Vendor", Value::Vendor, Setting::Vendor, p, |ui, p| {
            ui.add(egui::TextEdit::singleline(&mut p.vendor).desired_width(TEXT_W))
        });
        f.row(ui, "Model", Value::Model, Setting::Model, p, |ui, p| {
            ui.add(egui::TextEdit::singleline(&mut p.model).desired_width(TEXT_W))
        });
    }
    // Fixed for an export and an HPGL preset; the card says why.
    let fixed = match &p.protocol {
        Protocol::Export { format, .. } => Some((
            match format {
                flatcraft_device::profile::ExportFile::Svg => "Export (SVG file)",
                flatcraft_device::profile::ExportFile::Dxf => "Export (DXF file)",
            },
            EXPORT_PROTOCOL_FIXED,
        )),
        Protocol::Hpgl { .. } => Some(("HPGL", HPGL_PROTOCOL_FIXED)),
        Protocol::Gpgl { .. } => None,
    };
    f.row_dimmed(
        ui,
        "Protocol",
        Value::Language,
        Setting::Protocol,
        fixed.map(|(_, why)| why),
        p,
        |ui, _| match fixed {
            Some((text, _)) => ui.add_enabled(false, egui::Label::new(text).sense(Sense::hover())),
            None => combo(ui, "protocol", &mut 0, &[(0, "GPGL")]),
        },
    );
    if matches!(p.protocol, Protocol::Gpgl { .. }) {
        let dialects = [
            GpglDialect::Cameo12,
            GpglDialect::Cameo3Plus,
            GpglDialect::Cameo4Plus,
        ]
        .map(|d| (d, values::dialect_name(d)));
        f.row(
            ui,
            "Dialect",
            Value::Dialect,
            Setting::Dialect,
            p,
            |ui, p| {
                let mut other = GpglDialect::Cameo12;
                let dialect = match &mut p.protocol {
                    Protocol::Gpgl { dialect } => dialect,
                    _ => &mut other,
                };
                combo(ui, "dialect", dialect, &dialects)
            },
        );
    }
    let usb_hpgl = p.is_send_only();
    let hpgl = matches!(p.protocol, Protocol::Hpgl { .. });
    if hpgl {
        // A cutter over USB lists every form.
        let forms: &[HpglVariant] = if usb_hpgl {
            &HpglVariant::ALL
        } else {
            &[
                HpglVariant::Plain,
                HpglVariant::PenSelect,
                HpglVariant::LinePerCommand,
            ]
        };
        let forms: Vec<(HpglVariant, &str)> = forms.iter().map(|v| (*v, v.label())).collect();
        f.row(
            ui,
            "HPGL form",
            Value::HpglForm,
            Setting::HpglForm,
            p,
            |ui, p| {
                let mut other = HpglVariant::Plain;
                let variant = match &mut p.protocol {
                    Protocol::Hpgl { variant, .. } => variant,
                    _ => &mut other,
                };
                combo(ui, "hpgl-form", variant, &forms)
            },
        );
    }
    let mut usb = matches!(p.transport, TransportSpec::Usb { .. });
    // An HPGL preset keeps its transport: a file, or the USB
    // ids of the printer-class cutters FlatCraft knows.
    let fixed = match (hpgl, usb_hpgl) {
        (true, true) => Some(flatcraft_device::store::HPGL_USB_IDS_ONLY),
        (true, false) => Some(HPGL_FILE_ONLY),
        _ => None,
    };
    let was_usb = usb;
    f.row_dimmed(
        ui,
        "Transport",
        Value::Transport,
        Setting::Transport,
        fixed,
        p,
        |ui, _| {
            ui.add_enabled_ui(!hpgl, |ui| {
                combo(ui, "transport", &mut usb, &[(true, "USB"), (false, "File")])
            })
            .inner
        },
    );
    if usb != was_usb {
        p.transport = match usb {
            true => TransportSpec::Usb {
                vid: 0x0b4d,
                pid: 0x112b,
            },
            false => TransportSpec::File {
                extension: "gpgl".into(),
            },
        };
    }
    // The ids of a known cutter stay: the Transport card's
    // advice cannot be followed on these rows.
    let ids_fixed = fixed.map(|_| HPGL_USB_IDS_FIXED);
    match p.transport {
        TransportSpec::Usb { .. } => {
            f.row_dimmed(
                ui,
                "USB vendor id",
                Value::UsbVendor,
                Setting::UsbVendorId,
                ids_fixed,
                p,
                |ui, p| match &mut p.transport {
                    TransportSpec::Usb { vid, .. } => hex_id(ui, fixed.is_none(), vid),
                    _ => ui.label(""),
                },
            );
            f.row_dimmed(
                ui,
                "USB product id",
                Value::UsbProduct,
                Setting::UsbProductId,
                ids_fixed,
                p,
                |ui, p| match &mut p.transport {
                    TransportSpec::Usb { pid, .. } => hex_id(ui, fixed.is_none(), pid),
                    _ => ui.label(""),
                },
            );
        }
        TransportSpec::File { .. } => f.row(
            ui,
            "File extension",
            Value::Extension,
            Setting::FileExtension,
            p,
            |ui, p| match &mut p.transport {
                TransportSpec::File { extension } => {
                    ui.add(egui::TextEdit::singleline(extension).desired_width(TEXT_W))
                }
                _ => ui.label(""),
            },
        ),
        // The test machine keeps its transport.
        _ => {}
    }
    f.row_dimmed(
        ui,
        "Units per mm",
        Value::Units,
        Setting::UnitsPerMm,
        hpgl.then_some(HPGL_UNITS_FIXED),
        p,
        |ui, p| num(ui, !hpgl, &mut p.units_per_mm, 3, NumKind::Plain),
    );
    f.check(
        ui,
        "Registration marks",
        Value::Marks,
        Setting::RegistrationMarks,
        p,
        |p| &mut p.capabilities.registration_marks,
    );
    f.check(
        ui,
        "Auto blade",
        Value::AutoBlade,
        Setting::AutoBlade,
        p,
        |p| &mut p.capabilities.auto_blade,
    );
    f.row(
        ui,
        "Flatten tolerance (mm)",
        Value::Flatten,
        Setting::FlattenTolerance,
        p,
        |ui, p| num(ui, true, &mut p.flatten_tolerance_mm, 4, NumKind::Length),
    );
}

/// Whether an HPGL preset sends a speed (`VS`), and that speed, dimmed
/// while none is sent. A cutter over USB takes a speed only when its range
/// is known (`vs_range`); a file takes any.
fn sent_speed(ui: &mut Ui, f: &PlotterForm<'_>, p: &mut PlotterProfile) {
    let usb = p.is_send_only();
    let Protocol::Hpgl {
        speed, vs_range, ..
    } = p.protocol
    else {
        return;
    };
    let [lo, hi] = vs_range.filter(|_| usb).unwrap_or(HPGL_SPEED_RANGE);
    let unknown = usb && vs_range.is_none() && speed.is_none();
    let first = HPGL_SPEED_DEFAULT.clamp(lo, hi);
    let set = |p: &mut PlotterProfile, to: Option<u16>| {
        if let Protocol::Hpgl { speed, .. } = &mut p.protocol {
            *speed = to;
        }
    };
    let extra = CardExtra {
        reason: unknown.then_some(SPEED_UNKNOWN),
        text: None,
    };
    let label = "Send speed (VS)";
    let (part, setting) = (Value::SendSpeed, Setting::HpglSpeed);
    f.line(ui, "", label, part, setting, extra, p, |ui, p| {
        let mut send = speed.is_some();
        let r = ui
            .add_enabled_ui(!unknown, |ui| ui.checkbox(&mut send, label))
            .inner;
        if send != speed.is_some() {
            set(p, send.then_some(first));
        }
        r
    });
    let send = match p.protocol {
        Protocol::Hpgl { speed, .. } => speed,
        _ => None,
    };
    let why = if unknown { SPEED_UNKNOWN } else { SPEED_OFF };
    f.row_dimmed(
        ui,
        "Speed (VS)",
        Value::SentSpeed,
        Setting::HpglSpeed,
        send.is_none().then_some(why),
        p,
        |ui, p| {
            let salt = ui.next_auto_id();
            let field = Field {
                min: f64::from(lo),
                max: f64::from(hi),
                ..Field::plain()
            };
            let mut v = send.unwrap_or(first);
            let r = number(ui, salt, send.is_some(), &mut v, &Number::new(field));
            if send.is_some() {
                set(p, Some(v));
            }
            r
        },
    );
}

/// The speed Send speed (VS) starts with.
const HPGL_SPEED_DEFAULT: u16 = 20;

fn knife(ui: &mut Ui, f: &PlotterForm<'_>, p: &mut PlotterProfile, unused: Option<&str>) {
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
        Value::Knife,
        Setting::KnifeCompensation,
        CardExtra {
            reason: None,
            text: Some(&knife_card(hpgl)),
        },
        p,
        |ui, _| combo(ui, "knife", &mut k, choices),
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
    match p.knife_compensation {
        KnifeCompensation::Firmware { mut fc } => {
            f.row(ui, "FC value", Value::Fc, Setting::FcValue, p, |ui, p| {
                let salt = ui.next_auto_id();
                let field = Field::plain().range(0.0, FC_MAX.into());
                let r = number(ui, salt, true, &mut fc, &Number::new(field));
                p.knife_compensation = KnifeCompensation::Firmware { fc };
                r
            });
        }
        KnifeCompensation::Host { .. } => {
            type Of = fn(&mut PlotterProfile) -> Option<&mut f64>;
            let offset: Of = |p| match &mut p.knife_compensation {
                KnifeCompensation::Host { offset_mm, .. } => Some(offset_mm),
                _ => None,
            };
            let pivot: Of = |p| match &mut p.knife_compensation {
                KnifeCompensation::Host {
                    pivot_threshold_deg,
                    ..
                } => Some(pivot_threshold_deg),
                _ => None,
            };
            f.row_dimmed(
                ui,
                "Host offset (mm)",
                Value::HostOffset,
                Setting::HostOffset,
                unused,
                p,
                |ui, p| {
                    let on = unused.is_none();
                    num(ui, on, offset(p).unwrap_or(&mut 0.0), 3, NumKind::Length)
                },
            );
            let half = (offset(p).copied()).filter(|_| unused.is_none());
            match half.and_then(|mm| half_of_blade_size(p, mm)) {
                Some(half) => {
                    ui.horizontal_top(|ui| {
                        label_cell(ui, "", None);
                        ui.vertical(|ui| {
                            if size_hint(ui, f.t, half)
                                && let Some(mm) = offset(p)
                            {
                                *mm = half;
                            }
                        });
                    });
                }
                None => ui.skip_ahead_auto_ids(1),
            }
            f.row(
                ui,
                "Pivot threshold (deg)",
                Value::Pivot,
                Setting::PivotThreshold,
                p,
                |ui, p| num(ui, true, pivot(p).unwrap_or(&mut 0.0), 1, NumKind::Angle),
            );
        }
        KnifeCompensation::None => {}
    }
}

/// The switch that slows the plotter down at corners. Where it cannot apply
/// it has no tick, and the choice of the person stays in the preset.
fn corners(ui: &mut Ui, f: &PlotterForm<'_>, p: &mut PlotterProfile) {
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
    // A copy keeps the vendor and the model of its preset.
    let stored = (p.vendor.as_str(), p.model.as_str()) == ("Vevor", "EH-720TS");
    let extra = CardExtra {
        reason: reason.as_deref(),
        text: Some(&corner_card(hpgl && reason.is_none(), stored)),
    };
    let label = "Slow down at corners";
    let (part, setting) = (Value::Corners, Setting::CornerSpeed);
    let free = reason.is_none();
    f.line(ui, "", label, part, setting, extra, p, |ui, p| {
        let mut on = p.corner_speed && free;
        let r = ui
            .add_enabled_ui(free, |ui| ui.checkbox(&mut on, label))
            .inner;
        if free {
            p.corner_speed = on;
        }
        r
    });
}

/// An id not used by any mat in `taken`, from `base`.
pub(crate) fn fresh_mat_id(base: &str, taken: &[&str]) -> String {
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
    /// The name of the built-in preset at the root.
    of: Option<String>,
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
        of,
        default_colour,
    } = view;
    let MatsState {
        notice,
        selected,
        hex_text,
        hex_editing,
    } = state;
    let base = d.base().media.clone();
    let base = |id: &str| base.iter().find(|m| m.id == id);
    ui.label(
        RichText::new("Measure twice, cut once. The grid's 0,0 is FlatCraft's 0,0.")
            .color(t.text_dim),
    );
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
            if base(&m.id).is_some_and(|b| values::mat_differs(b, m)) {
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
    ui.horizontal(|ui| {
            let owned: Vec<String> = media
                .iter()
                .chain(parent.iter())
                .map(|m| m.id.clone())
                .collect();
            let taken: Vec<&str> = owned.iter().map(String::as_str).collect();
            let r = ui.button("Add mat");
            action_card(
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
                    free_edge_mm: None,
                    lies: None,
                });
                *selected = Some(id);
            }
            let sel = selected
                .as_ref()
                .and_then(|s| media.iter().position(|m| &m.id == s));
            let r = ui.add_enabled(sel.is_some(), egui::Button::new("Copy mat"));
            action_card(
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
                action_card(
                    &r,
                    "Delete mat",
                    "Removes this mat of your own. Built-in mats cannot be deleted, only hidden.\nA mat in use is not deleted: pick another mat in the job first.",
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
    ui.add_space(metrics::SPACE_4);

    let Some(id) = selected.clone() else {
        return;
    };
    let is_builtin = builtin(&id);
    let at = media.iter().position(|m| m.id == id);
    if is_builtin {
        let mut hide = at.is_none();
        let r = ui.checkbox(&mut hide, "Hidden");
        set_name(ui, &r, "Hidden");
        action_card(&r, "Hidden", Setting::HiddenMat.card(), None);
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
        ui.label(RichText::new("Built-in mats can be hidden, never deleted.").color(t.text_dim));
    }
    let Some(i) = media.iter().position(|m| m.id == id) else {
        if is_builtin {
            ui.label(
                RichText::new("This mat is hidden. Turn off Hidden to use it again.")
                    .color(t.text_dim),
            );
        }
        return;
    };
    let m = &mut media[i];
    // The error goes under the row it is about.
    let wrong: Vec<(MatValue, String)> = mat_problem(m)
        .and_then(|(field, text)| Some((MatValue::of(field)?, text)))
        .into_iter()
        .collect();
    let f = Form {
        t,
        base: base(&id),
        of: of.as_deref(),
        problems: &wrong,
    };
    let grid_before = (m.grid.width_mm, m.grid.height_mm);
    // The drawing goes beside the fields when there is room, else under them.
    let layout = if ui.available_width() >= 540.0 {
        egui::Layout::left_to_right(egui::Align::Min)
    } else {
        egui::Layout::top_down(egui::Align::Min)
    };
    ui.with_layout(layout, |ui| {
        ui.vertical(|ui| {
            row_spacing(ui);
            mat_rows(ui, &f, m, grid_before);
            colour_rows(ui, &f, m, default_colour, (hex_text, hex_editing));
        });
        mat_drawing(ui, m, default_colour, t);
    });
    if m.width_mm > MAX_SIZE_MM || m.height_mm > MAX_SIZE_MM {
        ui.label(RichText::new(format!("Mats up to {MAX_SIZE_MM} mm.")).color(t.text_dim));
    }
}

/// The rows of a mat but for its colour. `grid_before`: the size of its
/// grid before this frame.
fn mat_rows(ui: &mut Ui, f: &Form<'_, Media, MatValue>, m: &mut Media, grid_before: (f64, f64)) {
    use MatValue as V;
    f.row(ui, "Mat name", V::Name, Setting::MatName, m, |ui, m| {
        ui.add(egui::TextEdit::singleline(&mut m.name).desired_width(160.0))
    });
    f.row(ui, "Mat kind", V::Kind, Setting::MatKind, m, |ui, m| {
        combo(
            ui,
            "mat-kind",
            &mut m.kind,
            &[(MediaKind::Mat, "Mat"), (MediaKind::Roll, "Roll")],
        )
    });
    type Of = fn(&mut Media) -> &mut f64;
    let sizes: [(&str, V, Setting, Of); 6] = [
        ("Physical width (mm)", V::Width, Setting::MatWidth, |m| {
            &mut m.width_mm
        }),
        ("Physical height (mm)", V::Height, Setting::MatHeight, |m| {
            &mut m.height_mm
        }),
        (
            "Grid origin x (mm)",
            V::OriginX,
            Setting::GridOriginX,
            |m| &mut m.grid.origin_x_mm,
        ),
        (
            "Grid origin y (mm)",
            V::OriginY,
            Setting::GridOriginY,
            |m| &mut m.grid.origin_y_mm,
        ),
        ("Grid width (mm)", V::GridWidth, Setting::GridWidth, |m| {
            &mut m.grid.width_mm
        }),
        (
            "Grid height (mm)",
            V::GridHeight,
            Setting::GridHeight,
            |m| &mut m.grid.height_mm,
        ),
    ];
    for (label, value, setting, of) in sizes {
        f.row(ui, label, value, setting, m, |ui, m| {
            let r = num(ui, true, of(m), 2, NumKind::Length);
            // A mat code was set for the old grid size. A resized grid
            // derives its code again (or has none), never keeps a code that
            // was meant for another mat.
            if (m.grid.width_mm, m.grid.height_mm) != grid_before {
                m.mat_code = None;
            }
            r
        });
    }
    f.check(
        ui,
        "Calibrated",
        V::Calibrated,
        Setting::Calibrated,
        m,
        |m| &mut m.calibrated,
    );
}

/// The two rows of a mat's colour. `hex`: the text of the hex field and
/// whether it has the keyboard.
fn colour_rows(
    ui: &mut Ui,
    f: &Form<'_, Media, MatValue>,
    m: &mut Media,
    default_colour: [u8; 3],
    (hex_text, hex_editing): (&mut String, &mut bool),
) {
    let (value, border) = (MatValue::Colour, f.t.border);
    f.row(ui, "Mat colour", value, Setting::MatColour, m, |ui, m| {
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
                let size = egui::Vec2::splat(metrics::ICON_COMPACT);
                let (r, _) = ui.allocate_exact_size(size, Sense::hover());
                ui.painter().rect_filled(r, 3.0, canvas::rgb(shown));
                ui.painter().rect_stroke(
                    r,
                    3.0,
                    egui::Stroke::new(1.0, border),
                    egui::StrokeKind::Inside,
                );
            }
        })
        .response
    });
    let why = m.color.is_none().then_some(MAT_COLOUR_DEFAULT_WHY);
    // The same value again, in digits: the row above has its arrow.
    let digits = Form { base: None, ..*f };
    digits.row_dimmed(
        ui,
        "Mat colour (hex)",
        value,
        Setting::MatColourHex,
        why,
        m,
        |ui, m| {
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
/// own and make no copy of a built-in preset: there "Save notes" stores
/// them beside the preset, which stays as it ships. On an own preset "Save"
/// stores them with the rest, and on one without a parent "Save notes"
/// writes them alone into its file.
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
    if !d.own_notes() {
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
                "Saves your new preset under this name. The name needs at least one letter or digit.\nIts file is named after it, starting with user-, so it never clashes with a built-in preset.",
                None,
            );
            if c.clicked() || enter {
                let name = dialog.name.trim().to_string();
                let id = new_preset_id(&name, &view.taken(kind));
                if id.is_empty() {
                    dialog.error =
                        Some("Give the preset a name with at least one letter or digit.".into());
                } else if let Some(d) = &st.plotter {
                    let copy = save_as_request(d, &view.plotters, id, name);
                    actions.push(Action::Profiles(copy));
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

/// A copy of an own preset inherits from the built-in one at its root and
/// never from another own one, which would change it later. Without a root
/// it is a whole preset. What its size limits count from stays that of the
/// stored preset, whatever its blade offset is now ([`keep_limits`]).
fn save_as_request(
    d: &Draft<PlotterProfile>,
    listed: &[PresetInfo],
    id: String,
    name: String,
) -> Request {
    let mut p = d.edit.clone();
    p.id = id;
    p.name = name;
    p.inherits = machines::built_in_root(listed, &d.id).map(str::to_string);
    keep_limits(&mut p, &d.saved, d.root.as_deref());
    Request::SavePlotter {
        parent: p.inherits.clone(),
        profile: Box::new(p),
        new: true,
    }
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

/// Saves a copy of the preset `id` with `change` in it, for one machine: as
/// "Save as a new preset..." would, inheriting from the built-in preset at
/// its root. A name that `change` gives it is its name, else the one the
/// person knows from Save as.
pub(crate) fn make_copy(
    s: &mut flatcraft_engine::session::Session,
    id: &str,
    change: impl FnOnce(&mut PlotterProfile),
) -> Result<super::toasts::CopyMade, String> {
    let listed = presets(s);
    let stored = s
        .profiles
        .plotter_unchecked(id)
        .map_err(|e| e.to_string())?;
    let mut p = stored.clone();
    change(&mut p);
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
    let root = p.inherits.as_ref();
    let root = root.and_then(|r| s.profiles.plotter_unchecked(r).ok());
    keep_limits(&mut p, &stored, root.as_ref());
    let cannot = |e: String| format!("Cannot save {name}: {e}");
    if let Some(wrong) = plotter_problems(&p).into_iter().next() {
        return Err(cannot(wrong));
    }
    store_plotter(&mut s.profiles, &p).map_err(|e| cannot(e.to_string()))?;
    let stored = s.profiles.plotter_unchecked(&new);
    Ok(super::toasts::CopyMade {
        id: new,
        stored: Box::new(stored.map_err(|e| e.to_string())?),
        typed: None,
    })
}

/// Changes the own preset `id` in its file. Returns it as it was and as it
/// is now.
pub(crate) fn change_stored(
    s: &mut flatcraft_engine::session::Session,
    id: &str,
    change: impl FnOnce(&mut PlotterProfile),
) -> Result<(PlotterProfile, PlotterProfile), String> {
    let read = |s: &flatcraft_engine::session::Session| {
        let p = s.profiles.plotter_unchecked(id);
        p.map_err(|e| e.to_string())
    };
    let before = read(s)?;
    let mut p = before.clone();
    change(&mut p);
    if p == before {
        return Ok((before, p));
    }
    // What the designs cut with was allowed until now.
    s.note_in_use();
    p.id = id.to_string();
    let infos = s.profiles.plotters();
    let info = infos.into_iter().find(|i| i.id == id);
    p.inherits = info.and_then(|i| i.inherits);
    let cannot = |e: String| format!("Cannot save {}: {e}", before.name);
    if let Some(wrong) = plotter_problems(&p).into_iter().next() {
        return Err(cannot(wrong));
    }
    store_plotter(&mut s.profiles, &p).map_err(|e| cannot(e.to_string()))?;
    let after = read(s)?;
    Ok((before, after))
}

/// Writes what the size limits of the new copy `p` count from into it: what
/// they count from in the preset `stored` it was made from. A file of 0.3
/// says that only by its blade offset, and the copy may have another one, or
/// the built-in preset `root` a value of its own, which would win. For HPGL
/// they follow the blade.
fn keep_limits(p: &mut PlotterProfile, stored: &PlotterProfile, root: Option<&PlotterProfile>) {
    let separate = match root {
        Some(root) => root.detail_offset_mm.is_some(),
        None => matches!(p.protocol, Protocol::Gpgl { .. }),
    };
    if separate && p.detail_offset_mm.is_none() && stored.blade_offset_mm > 0.0 {
        p.detail_offset_mm = Some(stored.limit_offset_mm());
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
/// person's like any other. The changes that were saved in it are back in
/// their page then; while another page has some that are not saved it stays
/// too, so neither are lost.
pub(crate) fn drop_copy(app: &mut FlatCraftApp, copy: &super::toasts::CopyMade) {
    let id = copy.id.as_str();
    let st = &mut app.ui.profiles;
    keep_typed(st);
    let open = st.plotter.as_ref().is_some_and(|d| d.id == id);
    if (open || copy.typed.is_some()) && unsaved(st) {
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
    if let Some(typed) = &copy.typed {
        app.ui.manage.selected = Some(typed.machine.clone());
        app.ui.manage.keep_preset = true;
        type_again(&mut app.ui.profiles, (**typed).clone());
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
        assert_eq!(slug("Cameo Küche, groß"), "cameo-kueche-gross");
        assert_eq!(slug("Ku\u{308}che Atelier Zoé"), "kueche-atelier-zoe");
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
