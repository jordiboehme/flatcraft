//! App preferences, stored as `preferences.toml` in the config dir.

use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use flatcraft_core::auto_arrange::{DEFAULT_SPACING_MM, SPACING_MM};
use flatcraft_core::document::CutStrategy;
use serde::{Deserialize, Serialize};

pub use crate::handwriting::hands::HandwritingPrefs;
use crate::handwriting::own;

/// A strategy this version knows, else the default: one unknown value
/// never resets every other preference.
fn lenient_strategy<'de, D: serde::Deserializer<'de>>(d: D) -> Result<CutStrategy, D::Error> {
    let value = toml::Value::deserialize(d)?;
    Ok(CutStrategy::deserialize(value).unwrap_or_default())
}

/// A limit of Recent in Jobs this version knows, held inside [`JOBS_LIST_RANGE`],
/// else the default: one unknown or broken value never resets every other
/// preference.
fn lenient_jobs_list<'de, D: serde::Deserializer<'de>>(d: D) -> Result<JobsListLimit, D::Error> {
    let value = toml::Value::deserialize(d)?;
    Ok(JobsListLimit::deserialize(value)
        .map(JobsListLimit::clamped)
        .unwrap_or_default())
}

/// A distance from the edge on a roll, held inside [`ROLL_START_GAP_MM`],
/// else the default: a value that is no number never resets every other
/// preference.
fn lenient_gap<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(held_gap(number(d)?))
}

/// The number in the file, NaN for anything else.
fn number<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(match toml::Value::deserialize(d)? {
        toml::Value::Float(v) => v,
        toml::Value::Integer(v) => v as f64,
        _ => f64::NAN,
    })
}

fn held_gap(mm: f64) -> f64 {
    if mm.is_finite() {
        mm.clamp(*ROLL_START_GAP_MM.start(), *ROLL_START_GAP_MM.end())
    } else {
        DEFAULT_ROLL_START_GAP_MM
    }
}

/// The distance between objects, [`DEFAULT_SPACING_MM`] for one that is not
/// offered: a broken value never resets every other preference.
fn lenient_distance<'de, D: serde::Deserializer<'de>>(d: D) -> Result<f64, D::Error> {
    Ok(held_distance(number(d)?))
}

fn held_distance(mm: f64) -> f64 {
    match SPACING_MM.contains(&mm) {
        true => mm,
        false => DEFAULT_SPACING_MM,
    }
}

/// The distance between the pieces of the cut list as this version offers
/// it, none for a value that is no number, as with [`lenient_gap`].
fn lenient_cut_list_gap<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
    let mm = number(d)?;
    Ok(mm.is_finite().then(|| held_cut_list_gap(mm)))
}

fn held_cut_list_gap(mm: f64) -> f64 {
    let range = crate::cut_list::sheet::GAP_MM;
    mm.clamp(*range.start(), *range.end())
}

/// How a hover card starts as this version knows it, else the default: one
/// unknown value never resets every other preference.
fn lenient_hover_cards<'de, D: serde::Deserializer<'de>>(d: D) -> Result<HoverCards, D::Error> {
    let value = toml::Value::deserialize(d)?;
    Ok(HoverCards::deserialize(value).unwrap_or_default())
}

/// On, unless the file says "false" plainly: a broken value never resets
/// every other preference.
fn lenient_on<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    Ok(toml::Value::deserialize(d)? != toml::Value::Boolean(false))
}

/// The list of hands as far as it can be read: a broken value never resets
/// every other preference, and never names a file outside the folder of the
/// models.
fn lenient_handwriting<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<HandwritingPrefs, D::Error> {
    let value = toml::Value::deserialize(d)?;
    Ok(HandwritingPrefs::from_toml(&value))
}

/// The range of the distance from the edge on a roll, mm.
pub const ROLL_START_GAP_MM: std::ops::RangeInclusive<f64> = 0.0..=100.0;

/// That distance on a new install: room for the warm-up cut and a lead-in.
const DEFAULT_ROLL_START_GAP_MM: f64 = 5.0;

/// The keys in [`Preferences::tool_cards`] of the fields that start with
/// [`Preferences::object_distance`]: the command and its parameter.
pub const DISTANCE_CARDS: [&str; 3] = [
    "arrange.auto spacing_mm",
    "object.copies gap_x_mm",
    "object.copies gap_y_mm",
];

/// The counts the limit of Recent in Jobs takes: jobs or days.
pub const JOBS_LIST_RANGE: std::ops::RangeInclusive<u32> = 1..=365;

/// How many jobs that ended the Recent group of Jobs shows: the last `n`
/// jobs, or the jobs of the last `n` days. Only these keep the data to run
/// them again on disk ([`crate::jobs::stored`]). Every job stays in the
/// journal either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobsListLimit {
    Last(u32),
    Days(u32),
}

impl Default for JobsListLimit {
    fn default() -> Self {
        JobsListLimit::Last(7)
    }
}

impl JobsListLimit {
    /// The count, jobs or days.
    pub fn count(self) -> u32 {
        match self {
            JobsListLimit::Last(n) | JobsListLimit::Days(n) => n,
        }
    }

    /// The same kind with the count `n`.
    pub fn with_count(self, n: u32) -> Self {
        match self {
            JobsListLimit::Last(_) => JobsListLimit::Last(n),
            JobsListLimit::Days(_) => JobsListLimit::Days(n),
        }
    }

    /// The count held inside [`JOBS_LIST_RANGE`].
    pub fn clamped(self) -> Self {
        self.with_count(
            self.count()
                .clamp(*JOBS_LIST_RANGE.start(), *JOBS_LIST_RANGE.end()),
        )
    }
}

/// A `#RRGGBB` colour in the file, with the profile files' parser. One that
/// does not parse gives the theme's default (`DARK`), so a hand-edit never
/// resets every other preference.
mod hex_colour {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(c: &[u8; 3], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&flatcraft_device::hex_colour(*c))
    }

    pub fn lenient<'de, D: Deserializer<'de>, const DARK: bool>(d: D) -> Result<[u8; 3], D::Error> {
        let default = if DARK {
            flatcraft_device::DEFAULT_MAT_COLOR_DARK
        } else {
            flatcraft_device::DEFAULT_MAT_COLOR_LIGHT
        };
        let v = toml::Value::deserialize(d)?;
        Ok(v.as_str()
            .and_then(|s| flatcraft_device::parse_hex_colour(s).ok())
            .unwrap_or(default))
    }
}

/// File name of the preferences inside the config dir.
pub const FILE_NAME: &str = "preferences.toml";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Theme {
    Dark,
    Light,
    /// Follows the operating system's appearance, live. The default of a
    /// new install.
    #[default]
    System,
}

/// How a hover card starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoverCards {
    /// With what the thing does. The card grows to the full text while the
    /// pointer rests.
    #[default]
    ShortFirst,
    /// With the full text.
    AlwaysFull,
}

/// What the person chose for a side panel: nothing yet (the panel follows
/// the window width), collapsed to its rail, or open. A choice wins over
/// the width until the person uses the opposite control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanelUser {
    #[default]
    None,
    Collapsed,
    Open,
}

/// Unknown keys in the file are ignored.
///
/// A field with `serde(skip)` would be lost in [`Preferences::update`] when
/// two windows store at once: `carried_over` compares what is in the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub allow_agent_cuts: bool,
    pub default_plotter: String,
    pub default_material: String,
    pub theme: Theme,
    pub recent_projects: Vec<PathBuf>,
    /// Show the developer machines (the test machine). Off by default; only
    /// the Settings window writes it (a UI preference); no registry command
    /// reads or changes it.
    pub developer: bool,
    /// "Reach the start button with the keyboard": the start check's start
    /// button takes the keyboard focus (Tab) and Enter or Space presses
    /// it. Off by default: only a click starts the knife. Only the
    /// Settings window writes it (a UI preference); no registry command
    /// reads or changes it.
    pub keyboard_start: bool,
    /// Reload changed linked files without asking (the GUI checks on project
    /// open and when the window gets focus). Only the `changed` ids of
    /// `document.check_sources` are reloaded, never `missing` or
    /// `unreadable`. Off by default.
    pub auto_reload: bool,
    /// The window's "Each object" switch: rotate and mirror turn each
    /// selected object about its own centre instead of the selection as one
    /// group. Only the window writes it (a UI preference, ruling R16); no
    /// registry command reads or changes it. Off by default.
    pub rotate_each: bool,
    /// The window's "Material colours" switch: Layout and Prepare fill the
    /// shapes of a step that has a material colour in it. Only the window
    /// writes it (a UI preference); no registry command reads or changes
    /// it. On by default, also for a file without the key (0.1.0 to 0.3.x).
    pub show_material_colours: bool,
    /// The ribbon actions pinned as buttons, by id (see
    /// [`RIBBON_PIN_IDS`]), for every group on every tab. Only the window
    /// writes it (a UI preference); no registry command reads or changes it.
    /// A file without the key gets [`default_ribbon_pins`].
    pub ribbon_pins: Vec<String>,
    /// Which new buttons [`ribbon_pins`](Self::ribbon_pins) has seen, see
    /// [`PINS_VERSION`]. A file without the key has seen none.
    #[serde(default)]
    pub ribbon_pins_version: u32,
    /// The values the window's tool cards last ran with, by
    /// "command parameter" ("arrange.auto spacing_mm", "object.copies
    /// layout.grid.columns") or by a card's own field ("pattern.rectangular
    /// rows"), each as JSON text. A card opens with them, and the one-click
    /// Arrange once uses the card's spacing. Only the window writes it (a
    /// UI memory); no registry command reads or changes it.
    pub tool_cards: std::collections::BTreeMap<String, String>,
    /// What the person chose for the Layout Objects panel, the Layout
    /// Object and Job panel and the Prepare workspace's Plan panel. Only the
    /// window writes them (UI preferences); no registry command reads or
    /// changes them.
    pub panel_objects: PanelUser,
    pub panel_settings: PanelUser,
    pub panel_cut: PanelUser,
    /// What the person chose for the Machines panel. Only the window
    /// writes it (a UI preference); no registry command reads or changes
    /// it. A file without the key (0.1.0 and 0.2.0) gets Auto.
    pub panel_machines: PanelUser,
    /// What the person chose for the Jobs panel. Only the window writes it
    /// (a UI preference); no registry command reads or changes it. A file
    /// without the key (0.1.0 to 0.3.x) gets Auto.
    pub panel_jobs: PanelUser,
    /// What the person chose for the Details panel of the Journal. Only
    /// the window writes it (a UI preference); no registry command reads
    /// or changes it. A file without the key (0.1.0 to 0.3.x) gets Auto.
    pub panel_journal: PanelUser,
    /// What the person chose for the list of machines in Machines. Only
    /// the window writes it (a UI preference); no registry command reads
    /// or changes it. A file without the key (0.1.0 to 0.3.x) gets Auto.
    pub panel_machine_list: PanelUser,
    /// What the person chose for the details of the picked material in
    /// Materials. Only the window writes it (a UI preference); no registry
    /// command reads or changes it. A file without the key (0.1.0 to
    /// 0.3.x) gets Auto.
    pub panel_material_details: PanelUser,
    /// The cut strategy new documents start with. Only the Settings window
    /// writes it (a UI preference); no registry command reads or changes
    /// it. A file without the key, or with a value this version does not
    /// know (a strategy that was renamed), gets Quality; the rest of the
    /// file still loads.
    #[serde(deserialize_with = "lenient_strategy")]
    pub default_strategy: CutStrategy,
    /// What the Home page says about each recent project: when it was
    /// last opened and the workspace it was last in. Kept in step with
    /// `recent_projects` (which holds the order) by the window, which is
    /// the only writer; no registry command reads or changes it. A file
    /// without the key has no details yet.
    pub recent_details: Vec<RecentDetail>,
    /// Which sections of the side panels are open, by section id (for
    /// example `job.weeding`). A section without an entry uses its own
    /// default; ids this version does not know are ignored. Only the
    /// window writes it (a UI preference); no registry command reads or
    /// changes it.
    pub panel_sections: std::collections::BTreeMap<String, bool>,
    /// The tips (hint cards) the person hid with their X, by id. They
    /// stay hidden until the Settings window shows them again. Only the
    /// window writes it; no registry command reads or changes it.
    pub hidden_tips: std::collections::BTreeSet<String>,
    /// How a hover card starts. Only the Settings window writes it (a UI
    /// preference); no registry command reads or changes it. A file without
    /// the key (0.1.0 to 0.5.0) or with a value this version does not know
    /// gets "Short first".
    #[serde(deserialize_with = "lenient_hover_cards")]
    pub hover_cards: HoverCards,
    /// The mat colour on the canvas in the light theme, for every mat that
    /// has no colour of its own. White by default. Only the Settings window
    /// writes it; no registry command reads or changes it.
    #[serde(
        serialize_with = "hex_colour::serialize",
        deserialize_with = "hex_colour::lenient::<_, false>"
    )]
    pub mat_color_light: [u8; 3],
    /// The same for the dark theme: a dimmed light grey by default.
    #[serde(
        serialize_with = "hex_colour::serialize",
        deserialize_with = "hex_colour::lenient::<_, true>"
    )]
    pub mat_color_dark: [u8; 3],
    /// Only the window writes it (a UI preference); no registry command reads
    /// or changes it.
    pub snap: SnapPrefs,
    /// How many jobs that ended the Recent group of Jobs shows ("Recent
    /// jobs" in Settings). Only the Settings window writes it (a UI
    /// preference); no registry command reads or changes it. A file without the key (0.1.0 and 0.2.0) gets the last
    /// 7 jobs.
    #[serde(deserialize_with = "lenient_jobs_list")]
    pub jobs_list: JobsListLimit,
    /// "Offer to save before sending": the save area in the start check and
    /// above Send. On by default; a file without the key gets true. Only the
    /// Settings window writes it.
    pub offer_save: bool,
    /// The folder a project was saved in last, by the window's Save, Save as
    /// or the save offer: where the save offer puts a design without a file.
    /// Only the window writes it (history, not a setting). A file without the
    /// key has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_save_folder: Option<PathBuf>,
    /// "Distance from the edge on a roll", mm: how far a job that starts at
    /// the origin keeps from the edge of the roll, unless its project has a
    /// distance of its own. Only the Settings window writes it; commands
    /// read it and never change it. A file without the key (0.1.0 to 0.3.x)
    /// or with a value that is no number gets 5. Read it with
    /// [`Preferences::roll_start_gap`].
    #[serde(deserialize_with = "lenient_gap")]
    pub roll_start_gap_mm: f64,
    /// "Distance between objects", mm: the room between objects wherever
    /// FlatCraft arranges them and nobody gave another one. Only the Settings
    /// window writes it; commands read it and never change it. A file without
    /// the key (up to 0.5.0), with a value that is no number or with one out
    /// of [`SPACING_MM`] gets 5. Read it with
    /// [`Preferences::object_distance`], change it with
    /// [`Preferences::set_object_distance`].
    #[serde(deserialize_with = "lenient_distance")]
    pub object_distance_mm: f64,
    /// The least distance in mm between two pieces of the cut list on one
    /// sheet. The foot of the cut list in Jobs writes it; no registry
    /// command changes it. `None` (a file without the key, up to 0.5.0, or
    /// with a value that is no number): the person typed none since
    /// [`Preferences::object_distance`] changed, so it is that one. Read it
    /// with [`Preferences::cut_list_gap`].
    #[serde(
        deserialize_with = "lenient_cut_list_gap",
        skip_serializing_if = "Option::is_none"
    )]
    pub cut_list_gap_mm: Option<f64>,
    /// Whether FlatCraft may turn a piece of the cut list by 90 degrees to
    /// save room. As [`Preferences::cut_list_gap_mm`]; on in a file without
    /// the key.
    #[serde(deserialize_with = "lenient_on")]
    pub cut_list_turn: bool,
    /// The handwriting models the person added, and the one used last. Only
    /// the window writes it; no registry command changes it. A file without
    /// the key (0.1.0 to 0.4.0) or with a broken value gets only the
    /// built-in one, and the one model of 0.5.0 is a list of one.
    #[serde(
        deserialize_with = "lenient_handwriting",
        skip_serializing_if = "HandwritingPrefs::is_default"
    )]
    pub handwriting: HandwritingPrefs,
}

/// The range of the snap distance, in screen pixels.
pub const SNAP_DISTANCE_PX: std::ops::RangeInclusive<f64> = 2.0..=20.0;

/// Whether dragging snaps, to what, and from how far away.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SnapPrefs {
    /// The master switch. Off keeps the other choices.
    pub on: bool,
    pub targets: crate::snapping::Targets,
    /// How close, in screen pixels, a target must be to pull.
    pub distance_px: f64,
}

impl Default for SnapPrefs {
    fn default() -> Self {
        Self {
            on: true,
            targets: crate::snapping::Targets::default(),
            distance_px: 8.0,
        }
    }
}

impl SnapPrefs {
    /// The snap distance in pixels, held inside `SNAP_DISTANCE_PX`. A value
    /// that is not a number gives the default.
    pub fn distance(&self) -> f64 {
        if self.distance_px.is_finite() {
            self.distance_px
                .clamp(*SNAP_DISTANCE_PX.start(), *SNAP_DISTANCE_PX.end())
        } else {
            8.0
        }
    }
}

/// The colour a mat shows on the canvas: its own when it has one, else the
/// Settings default of the theme in use. Every place that draws or picks a
/// contrast colour from the mat takes it from here, never from the raw
/// `Media::color`.
pub fn resolved_mat_colour(
    media: &flatcraft_device::Media,
    prefs: &Preferences,
    dark: bool,
) -> [u8; 3] {
    media.color_or(prefs.mat_default(dark))
}

/// What a new write stores in [`RecentDetail::workspace`] for Layout.
pub const RECENT_LAYOUT: &str = "layout";
/// What a new write stores in [`RecentDetail::workspace`] for Prepare.
pub const RECENT_PREPARE: &str = "prepare-job";

/// The Home page's details of one recent project (see
/// [`Preferences::recent_details`]).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RecentDetail {
    pub path: PathBuf,
    /// When the window last opened or saved it, in seconds since 1970
    /// (UTC). 0 when unknown.
    pub opened_unix_s: u64,
    /// The workspace it was last in: `RECENT_LAYOUT` or `RECENT_PREPARE`.
    /// Files from 0.1.0 to 0.3.x hold "Prepare" (now Layout) or "Cut" (now
    /// Prepare); `Workspace::from_saved` reads both. Empty when unknown.
    pub workspace: String,
}

impl Preferences {
    /// The details of the recent project `path`, if any.
    pub fn recent_detail(&self, path: &Path) -> Option<&RecentDetail> {
        self.recent_details.iter().find(|d| d.path == path)
    }

    /// Drops the details of projects that are no longer in the recent
    /// list, and repeats.
    pub fn prune_recent_details(&mut self) {
        let mut seen: Vec<PathBuf> = Vec::new();
        let recent = &self.recent_projects;
        self.recent_details.retain(|d| {
            let keep = recent.contains(&d.path) && !seen.contains(&d.path);
            if keep {
                seen.push(d.path.clone());
            }
            keep
        });
    }
}

/// Every id `ribbon_pins` can hold, in the order of the ribbon's table
/// (`flatcraft::ui::tools::TOOLS`). An Align id carries what it lines up
/// with: `align.left.selection` and `align.left.area` are two pins.
pub const RIBBON_PIN_IDS: [&str; 71] = [
    "import",
    "trace",
    "reload",
    "export",
    "text",
    "handwriting",
    "shapes",
    "shapes.menu",
    "shape.line",
    "shape.rectangle",
    "shape.ellipse",
    "shape.polygon",
    "shape.star",
    "shape.heart",
    "test_pattern",
    "bridge",
    "bridge.auto",
    "duplicate",
    "copies",
    "pattern.rectangular",
    "pattern.circular",
    "offset",
    "edit_shapes",
    "break_apart",
    "convert_to_paths",
    "split_by_colour",
    "cut",
    "copy",
    "paste",
    "paste_in_place",
    "paste_here",
    "delete",
    "move_copy",
    "rotate",
    "rotate.left",
    "rotate.right",
    "mirror.horizontal",
    "mirror.vertical",
    "align.left.selection",
    "align.centre.selection",
    "align.right.selection",
    "align.top.selection",
    "align.middle.selection",
    "align.bottom.selection",
    "align.left.area",
    "align.centre.area",
    "align.right.area",
    "align.top.area",
    "align.middle.area",
    "align.bottom.area",
    "distribute.horizontal",
    "distribute.vertical",
    "auto_arrange",
    "auto_arrange.panel",
    "group",
    "ungroup",
    "auto_arrange_group",
    "auto_copy_group",
    "make_plain_group",
    "order.front",
    "order.forward",
    "order.backward",
    "order.back",
    "zoom.fit",
    "zoom.100",
    "view.grid",
    "view.rulers",
    "view.kept",
    "view.material_colours",
    "panel.objects",
    "panel.settings",
];

/// The pins of a new install, in table order: the buttons the ribbon
/// showed before pins were there for every group (nothing a person used
/// disappears), plus Offset for the Edit group and Arrange once and Group
/// for the Arrange group. The Files group shows Import, Trace and Reload;
/// Export waits in its list. The Create group shows Text, the Shapes
/// split button, Test pattern and Bridge; the six shapes wait in its list.
const DEFAULT_PINS: [&str; 28] = [
    "import",
    "trace",
    "reload",
    "text",
    "handwriting",
    "shapes",
    "test_pattern",
    "bridge",
    "duplicate",
    "copies",
    "pattern.rectangular",
    "offset",
    "delete",
    "move_copy",
    "rotate.left",
    "rotate.right",
    "mirror.horizontal",
    "mirror.vertical",
    "auto_arrange",
    "group",
    "zoom.fit",
    "zoom.100",
    "view.grid",
    "view.rulers",
    "view.kept",
    "view.material_colours",
    "panel.objects",
    "panel.settings",
];

/// The pins of a new install: the buttons the ribbon showed before pins
/// were there for every group, so nothing disappears, plus Offset, Auto
/// arrange and Group.
pub fn default_ribbon_pins() -> Vec<String> {
    DEFAULT_PINS.map(String::from).to_vec()
}

/// Rises with a new button that is pinned for people who have preferences
/// already: 1 is Handwriting.
pub const PINS_VERSION: u32 = 1;

/// Pins the buttons that are new since the `version` of `pins`, once: who
/// takes one off again keeps it off. Handwriting comes after Text, for
/// everybody who has that one.
fn pin_new_buttons(pins: &mut Vec<String>, version: u32) {
    if version < 1
        && !pins.iter().any(|p| p == "handwriting")
        && let Some(at) = pins.iter().position(|p| p == "text")
    {
        pins.insert(at + 1, "handwriting".into());
    }
}

/// Pins of earlier versions whose button left the ribbon: dropped
/// quietly, but known, so a list of only these stays empty. The Debug
/// toggle left in 0.4.0; it lives at the right end of the Prepare bar.
const RETIRED_PINS: [&str; 1] = ["panel.debug"];

/// Ribbon pins as stored: unknown and retired ids and repeats are
/// dropped, the order is kept. A list of only unknown ids gets
/// [`default_ribbon_pins`]; an empty list, or one of only retired ids,
/// stays empty.
pub fn clean_ribbon_pins(pins: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut known = false;
    for p in pins {
        if RETIRED_PINS.contains(&p.as_str()) {
            known = true;
        } else if RIBBON_PIN_IDS.contains(&p.as_str()) {
            known = true;
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
    }
    if !known && !pins.is_empty() {
        return default_ribbon_pins();
    }
    out
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            allow_agent_cuts: false,
            default_plotter: "file-output-gpgl-cameo2".into(),
            default_material: "copy-paper".into(),
            theme: Theme::System,
            recent_projects: Vec::new(),
            developer: false,
            keyboard_start: false,
            auto_reload: false,
            rotate_each: false,
            show_material_colours: true,
            ribbon_pins: default_ribbon_pins(),
            ribbon_pins_version: PINS_VERSION,
            tool_cards: std::collections::BTreeMap::new(),
            panel_objects: PanelUser::None,
            panel_settings: PanelUser::None,
            panel_cut: PanelUser::None,
            panel_machines: PanelUser::None,
            panel_jobs: PanelUser::None,
            panel_journal: PanelUser::None,
            panel_machine_list: PanelUser::None,
            panel_material_details: PanelUser::None,
            default_strategy: CutStrategy::Quality,
            recent_details: Vec::new(),
            panel_sections: std::collections::BTreeMap::new(),
            hidden_tips: std::collections::BTreeSet::new(),
            hover_cards: HoverCards::default(),
            mat_color_light: flatcraft_device::DEFAULT_MAT_COLOR_LIGHT,
            mat_color_dark: flatcraft_device::DEFAULT_MAT_COLOR_DARK,
            snap: SnapPrefs::default(),
            jobs_list: JobsListLimit::default(),
            offer_save: true,
            last_save_folder: None,
            roll_start_gap_mm: DEFAULT_ROLL_START_GAP_MM,
            object_distance_mm: DEFAULT_SPACING_MM,
            cut_list_gap_mm: None,
            cut_list_turn: true,
            handwriting: HandwritingPrefs::default(),
        }
    }
}

impl Preferences {
    /// The mat colour of the theme for a mat without a colour of its own.
    pub fn mat_default(&self, dark: bool) -> [u8; 3] {
        if dark {
            self.mat_color_dark
        } else {
            self.mat_color_light
        }
    }

    /// [`Preferences::roll_start_gap_mm`], held inside [`ROLL_START_GAP_MM`].
    pub fn roll_start_gap(&self) -> f64 {
        held_gap(self.roll_start_gap_mm)
    }

    /// [`Preferences::object_distance_mm`], always in [`SPACING_MM`].
    pub fn object_distance(&self) -> f64 {
        held_distance(self.object_distance_mm)
    }

    /// The person changed the distance between objects: it counts at the cut
    /// list and in the tool cards from now on, in place of what was typed
    /// there before. The machines have theirs in a file of their own
    /// ([`crate::earlier::follow_setting`]).
    pub fn set_object_distance(&mut self, mm: f64) {
        self.object_distance_mm = held_distance(mm);
        self.cut_list_gap_mm = None;
        for key in DISTANCE_CARDS {
            self.tool_cards.remove(key);
        }
    }

    /// [`Preferences::cut_list_gap_mm`], held inside
    /// [`crate::cut_list::sheet::GAP_MM`], else
    /// [`Preferences::object_distance`].
    pub fn cut_list_gap(&self) -> f64 {
        let typed = self.cut_list_gap_mm.filter(|mm| mm.is_finite());
        typed.map_or_else(|| self.object_distance(), held_cut_list_gap)
    }

    /// Loads the preferences. A missing file gives the defaults; a broken file
    /// gives the defaults and a warning on stderr.
    pub fn load(config_dir: &Path) -> Self {
        Self::load_reporting(config_dir).0
    }

    /// Like [`Preferences::load`], and also returns a one-line warning
    /// about a broken or unreadable file for a window to show
    /// ([`crate::session::Session::note_prefs_warning`]). The full text,
    /// with the parser's details, goes to stderr.
    pub fn load_reporting(config_dir: &Path) -> (Self, Option<String>) {
        match Self::read(config_dir) {
            Ok(prefs) => (prefs, None),
            Err(e) => (
                Self::default(),
                Some(warning(&e, "Using default preferences.")),
            ),
        }
    }

    /// Reads the preferences. A missing file gives the defaults; a file that
    /// cannot be read or parsed is an error that names it.
    pub fn read(config_dir: &Path) -> Result<Self, String> {
        let path = config_dir.join(FILE_NAME);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        let broken = |e: toml::de::Error| format!("{} is broken: {e}", path.display());
        let table: toml::Table = toml::from_str(&text).map_err(broken)?;
        let mut prefs: Self = Self::deserialize(table).map_err(broken)?;
        prefs.ribbon_pins = clean_ribbon_pins(&prefs.ribbon_pins);
        pin_new_buttons(&mut prefs.ribbon_pins, prefs.ribbon_pins_version);
        prefs.ribbon_pins_version = PINS_VERSION;
        Ok(prefs)
    }

    /// Modification time and size of the preferences file, `None` when it
    /// is missing. The size catches a change within one tick of a coarse
    /// file system clock.
    pub fn stamp(config_dir: &Path) -> Option<(Option<std::time::SystemTime>, u64)> {
        let m = std::fs::metadata(config_dir.join(FILE_NAME)).ok()?;
        Some((m.modified().ok(), m.len()))
    }

    /// Writes the preferences crash-safely (temp file, sync, rename). A file
    /// there that does not parse is copied to `preferences.toml.bak-<time>`
    /// first, so nothing the person wrote by hand is lost. Returns the
    /// warning about that copy (also printed on stderr), for a window to
    /// show.
    pub fn save(&self, config_dir: &Path) -> io::Result<Option<String>> {
        std::fs::create_dir_all(config_dir)?;
        let path = config_dir.join(FILE_NAME);
        let mut warning = None;
        if let Ok(text) = std::fs::read_to_string(&path)
            && toml::from_str::<Preferences>(&text).is_err()
        {
            let backup = back_up(config_dir, text.as_bytes())?;
            let w = format!(
                "{} was broken. FlatCraft keeps a copy as {} and writes a new one.",
                path.display(),
                backup.display()
            );
            eprintln!("warning: {w}");
            warning = Some(w);
        }
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        flatcraft_device::fsio::write_atomic(&path, text.as_bytes())?;
        Ok(warning)
    }

    /// Changes only what `change` touches: re-reads the file, applies
    /// `change`, writes it and returns the fresh copy, so a change another
    /// FlatCraft process stored meanwhile is kept. `current` (the caller's
    /// copy) is the base when the file is missing or cannot be read or
    /// parsed; a broken file is backed up by [`Preferences::save`]. The
    /// returned copy holds the change even when writing failed. The result
    /// carries the warning of [`Preferences::save`], if any.
    pub fn update(
        config_dir: &Path,
        current: &Preferences,
        change: impl FnOnce(&mut Preferences),
    ) -> (Preferences, io::Result<Option<String>>) {
        Self::update_with(
            config_dir,
            current,
            change,
            &own::gate_to_store,
            &Self::save,
        )
    }

    /// [`Preferences::update`] with another way to get the gate of the
    /// handwriting models ([`own::gate_to_store`]) and to write.
    fn update_with(
        config_dir: &Path,
        current: &Preferences,
        change: impl FnOnce(&mut Preferences),
        gate: &dyn Fn(&Path, Duration) -> Option<File>,
        save: &dyn Fn(&Preferences, &Path) -> io::Result<Option<String>>,
    ) -> (Preferences, io::Result<Option<String>>) {
        // Two that store at once would lose a hand, or bring a removed one
        // back.
        let mut lock = gate(config_dir, WAIT);
        let there = || config_dir.join(FILE_NAME).try_exists().unwrap_or(false);
        let stored = there().then(|| Self::read(config_dir).ok()).flatten();
        let base = stored.unwrap_or_else(|| current.clone());
        let mut fresh = base.clone();
        change(&mut fresh);
        if lock.is_none() && fresh.handwriting != base.handwriting {
            lock = gate(config_dir, WAIT_FOR_HANDS);
        }
        let mut before = base.handwriting.clone();
        // Without the lock another window may have stored something.
        if there()
            && let Ok(now) = Self::read(config_dir)
            && now != base
        {
            before = now.handwriting.clone();
            fresh = carried_over(&base, fresh, now);
        }
        let given_up = own::give_up(config_dir, &before, &fresh.handwriting);
        let written = save(&fresh, config_dir);
        match written {
            Ok(_) if lock.is_some() => {
                own::wanted(config_dir, fresh.handwriting.hands.iter().map(|h| &h.id));
            }
            // Another window may have removed one of these just now, so their
            // marks stay: the next sweep clears those of the list. And one
            // that swept may have cleared a mark set above.
            Ok(_) => drop(own::give_up(config_dir, &before, &fresh.handwriting)),
            Err(_) => own::wanted(config_dir, &given_up),
        }
        drop(lock);
        (fresh, written)
    }
}

/// How long a store waits for another FlatCraft that has the lock of the
/// handwriting models. The window stands still meanwhile, and the other one
/// writes a small file at most.
const WAIT: Duration = Duration::from_millis(50);
/// The same for a change of the hands: a model may be somebody's only copy.
const WAIT_FOR_HANDS: Duration = Duration::from_secs(2);

/// What made `fresh` out of `base`, done to `now`: field by field, and hand
/// by hand in the list of hands.
fn carried_over(base: &Preferences, fresh: Preferences, mut now: Preferences) -> Preferences {
    now.handwriting.merge(&fresh.handwriting, &base.handwriting);
    let hands = now.handwriting.clone();
    let table = |p: &Preferences| toml::Table::try_from(p);
    let (Ok(old), Ok(new), Ok(mut to)) = (table(base), table(&fresh), table(&now)) else {
        eprintln!("warning: cannot compare the preferences with what another FlatCraft stored");
        return Preferences {
            handwriting: hands,
            ..fresh
        };
    };
    for key in old.keys().chain(new.keys()) {
        if old.get(key) != new.get(key) {
            match new.get(key) {
                Some(value) => to.insert(key.clone(), value.clone()),
                None => to.remove(key),
            };
        }
    }
    let carried = Preferences::deserialize(to).unwrap_or_else(|e| {
        eprintln!("warning: a preference another FlatCraft stored is lost: {e}");
        fresh
    });
    // With the samples, which are in no file.
    Preferences {
        handwriting: hands,
        ..carried
    }
}

/// Prints `error` with `then` on stderr in full and returns its first line
/// with `then`, for a toast: a parse error spans several lines.
pub(crate) fn warning(error: &str, then: &str) -> String {
    eprintln!("warning: {error}. {then}");
    let first = error.lines().next().unwrap_or_default().trim_end();
    format!("{}. {then}", first.trim_end_matches(['.', ':']))
}

/// Copies a broken preferences file to `preferences.toml.bak-<UTC time>`
/// (with `-2`, `-3` and so on when that name is taken) and returns the
/// copy's path. The name has no `:`, so every file system takes it.
fn back_up(config_dir: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    use std::io::Write;
    let stamp = crate::commands::sources::compact_utc(std::time::SystemTime::now())
        .unwrap_or_else(|| "unknown".into());
    for n in 1..=100 {
        let name = if n == 1 {
            format!("{FILE_NAME}.bak-{stamp}")
        } else {
            format!("{FILE_NAME}.bak-{stamp}-{n}")
        };
        let path = config_dir.join(name);
        match std::fs::File::options()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut f) => {
                f.write_all(bytes)?;
                f.sync_all()?;
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other(
        "no free name for a copy of the broken preferences",
    ))
}

/// The person's Documents folder, if the system has one: where the folder
/// picker of a machine without a folder starts. Only `main` calls this
/// and hands it to the window; library code and tests get a path.
pub fn documents_dir() -> Option<PathBuf> {
    directories::UserDirs::new().and_then(|u| u.document_dir().map(Path::to_path_buf))
}

/// The person's home folder, if the system knows one: a debug report
/// writes it as `~`. Only `main` calls this and hands it to the session.
pub fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|b| b.home_dir().to_path_buf())
}

/// The config dir: `FLATCRAFT_CONFIG_DIR` if set, else the platform config dir
/// for `io.github.jordiboehme.flatcraft`. Only `main` calls this; library code
/// gets the dir passed in.
pub fn config_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("FLATCRAFT_CONFIG_DIR").filter(|d| !d.is_empty()) {
        return PathBuf::from(dir);
    }
    directories::ProjectDirs::from("io.github", "jordiboehme", "FlatCraft")
        .map(|d| d.config_dir().to_path_buf())
        .unwrap_or_else(|| {
            let fallback = PathBuf::from(".flatcraft");
            eprintln!(
                "warning: no home directory found, so the config dir is {} (relative to the working directory). Set FLATCRAFT_CONFIG_DIR to choose one.",
                fallback.display()
            );
            fallback
        })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::fs;

    use super::*;
    use crate::handwriting::hands::{Hand, HandId};

    fn hand(id: &str) -> Hand {
        Hand {
            id: HandId::parse(id).unwrap(),
            name: id.into(),
            passed: 1,
            tries: 2,
            sample: None,
            letters_from: "x".into(),
            model: None,
        }
    }

    const ONE: &str = "111111111111";
    const TWO: &str = "222222222222";

    /// A config dir whose list has the hand `ONE`, with a model file.
    fn with_one() -> (tempfile::TempDir, Preferences) {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("handwriting")).unwrap();
        fs::write(own::path(dir.path(), &hand(ONE).id), b"model").unwrap();
        let mut p = Preferences::default();
        p.handwriting.add(hand(ONE));
        p.save(dir.path()).unwrap();
        (dir, p)
    }

    fn mark(dir: &Path) -> bool {
        dir.join("handwriting").join(format!("{ONE}.gone")).exists()
    }

    fn free(dir: &Path, _: Duration) -> Option<File> {
        own::gate_to_store(dir, Duration::ZERO)
    }

    /// Another window stores this, whoever has the lock.
    fn theirs(dir: &Path, change: impl FnOnce(&mut Preferences)) {
        let mut p = Preferences::read(dir).unwrap();
        change(&mut p);
        p.save(dir).unwrap();
    }

    /// Stores `change` here, and gives what the file says then.
    fn store(dir: &Path, p: &Preferences, change: impl FnOnce(&mut Preferences)) -> Preferences {
        let (fresh, r) = Preferences::update_with(dir, p, change, &free, &Preferences::save);
        r.unwrap();
        assert_eq!(Preferences::read(dir).unwrap(), fresh);
        fresh
    }

    /// Which times each store waits for the lock at most.
    #[test]
    fn only_a_change_of_the_hands_waits_long_for_the_lock() {
        let (dir, p) = with_one();
        let waits = |busy: bool, change: fn(&mut Preferences)| {
            let asked = std::cell::RefCell::new(Vec::new());
            let gate = |dir: &Path, wait: Duration| {
                asked.borrow_mut().push(wait);
                free(dir, wait).filter(|_| !busy)
            };
            Preferences::update_with(dir.path(), &p, change, &gate, &Preferences::save)
                .1
                .unwrap();
            asked.into_inner()
        };
        let other = |p: &mut Preferences| p.auto_reload = !p.auto_reload;
        assert_eq!(waits(false, other), [WAIT]);
        assert_eq!(waits(true, other), [WAIT]);
        assert_eq!(waits(false, |p| p.handwriting.add(hand(TWO))), [WAIT]);
        let remove = |p: &mut Preferences| p.handwriting.remove(&hand(TWO).id);
        assert_eq!(waits(true, remove), [WAIT, WAIT_FOR_HANDS]);
        assert!(WAIT <= Duration::from_millis(50));
        assert_eq!(Preferences::read(dir.path()).unwrap(), p);
    }

    /// The other window did not get the lock and stores between the read and
    /// the write of this one.
    #[test]
    fn a_setting_loses_no_hand_of_another_window() {
        let (dir, p) = with_one();
        let fresh = store(dir.path(), &p, |p| {
            p.auto_reload = true;
            theirs(dir.path(), |p| {
                p.theme = Theme::Light;
                p.handwriting.add(hand(TWO));
            });
        });
        assert_eq!(fresh.handwriting.hands, [hand(ONE), hand(TWO)]);
        assert!(fresh.auto_reload && fresh.theme == Theme::Light);
    }

    #[test]
    fn a_setting_brings_no_removed_hand_back() {
        let (dir, p) = with_one();
        let fresh = store(dir.path(), &p, |p| {
            p.auto_reload = true;
            theirs(dir.path(), |p| p.handwriting.remove(&hand(ONE).id));
        });
        assert!(fresh.auto_reload && fresh.handwriting.hands.is_empty());
    }

    #[test]
    fn a_new_hand_meets_what_another_window_stored() {
        let (dir, p) = with_one();
        let fresh = store(dir.path(), &p, |p| {
            p.auto_reload = true;
            p.handwriting.add(hand("333333333333"));
            theirs(dir.path(), |p| {
                p.theme = Theme::Light;
                p.last_save_folder = Some("/theirs".into());
                p.handwriting.add(hand(TWO));
            });
        });
        let ids: Vec<&str> = (fresh.handwriting.hands.iter())
            .map(|h| h.id.as_str())
            .collect();
        assert_eq!(ids, [ONE, TWO, "333333333333"]);
        assert!(fresh.auto_reload && fresh.theme == Theme::Light);
        assert_eq!(fresh.last_save_folder, Some("/theirs".into()));
    }

    /// Two windows of a new install, and the other one is first.
    #[test]
    fn a_file_that_came_meanwhile_stays() {
        let (dir, _) = with_one();
        fs::remove_file(dir.path().join(FILE_NAME)).unwrap();
        let fresh = store(dir.path(), &Preferences::default(), |p| {
            p.handwriting.add(hand(TWO));
            theirs(dir.path(), |p| p.handwriting.add(hand(ONE)));
        });
        assert_eq!(fresh.handwriting.hands, [hand(ONE), hand(TWO)]);
    }

    /// Somebody has the lock and does not give it back.
    #[test]
    fn the_wait_for_the_lock_ends() {
        let (dir, p) = with_one();
        let held = free(dir.path(), WAIT).expect("nobody has it");
        assert!(free(dir.path(), WAIT).is_none());
        let remove = |p: &mut Preferences| p.handwriting.remove(&hand(ONE).id);
        let save = &Preferences::save;
        Preferences::update_with(dir.path(), &p, remove, &free, save)
            .1
            .unwrap();
        assert!(
            Preferences::read(dir.path())
                .unwrap()
                .handwriting
                .hands
                .is_empty()
        );
        assert!(mark(dir.path()));
        drop(held);
        own::sweep(dir.path());
        assert!(!own::path(dir.path(), &hand(ONE).id).exists());
    }

    /// A crash right after the list is stored loses no mark.
    #[test]
    fn a_hand_is_given_up_before_the_list_is_stored() {
        let (dir, p) = with_one();
        let marked = Cell::new(false);
        let save = |p: &Preferences, dir: &Path| {
            marked.set(mark(dir));
            p.save(dir)
        };
        let remove = |p: &mut Preferences| p.handwriting.remove(&hand(ONE).id);
        Preferences::update_with(dir.path(), &p, remove, &free, &save)
            .1
            .unwrap();
        assert!(marked.get() && mark(dir.path()));
    }

    #[test]
    fn a_list_that_cannot_be_stored_gives_nothing_up() {
        let (dir, p) = with_one();
        let full = |_: &Preferences, dir: &Path| {
            assert!(mark(dir));
            Err(io::ErrorKind::StorageFull.into())
        };
        let remove = |p: &mut Preferences| p.handwriting.remove(&hand(ONE).id);
        let (_, r) = Preferences::update_with(dir.path(), &p, remove, &free, &full);
        assert!(r.is_err() && !mark(dir.path()));
        own::sweep(dir.path());
        assert!(own::path(dir.path(), &hand(ONE).id).exists());
    }

    /// Another window removes the hand while this one, which did not get
    /// the lock, stores a setting.
    #[test]
    fn a_store_without_the_lock_clears_no_mark() {
        let (dir, p) = with_one();
        let busy = |_: &Path, _: Duration| None;
        let save = |p: &Preferences, dir: &Path| {
            let r = p.save(dir);
            theirs(dir, |p| p.handwriting.remove(&hand(ONE).id));
            fs::write(dir.join("handwriting").join(format!("{ONE}.gone")), b"")?;
            r
        };
        let other = |p: &mut Preferences| p.auto_reload = !p.auto_reload;
        Preferences::update_with(dir.path(), &p, other, &busy, &save)
            .1
            .unwrap();
        assert!(mark(dir.path()));
    }

    /// Another window clears the mark while the stored list still has the
    /// hand.
    #[test]
    fn a_removal_without_the_lock_marks_once_more() {
        let (dir, p) = with_one();
        let busy = |_: &Path, _: Duration| None;
        let save = |p: &Preferences, dir: &Path| {
            own::sweep(dir);
            assert!(!mark(dir), "the sweep cleared it");
            p.save(dir)
        };
        let remove = |p: &mut Preferences| p.handwriting.remove(&hand(ONE).id);
        Preferences::update_with(dir.path(), &p, remove, &busy, &save)
            .1
            .unwrap();
        assert!(mark(dir.path()));
        own::sweep(dir.path());
        assert!(!own::path(dir.path(), &hand(ONE).id).exists());
    }
}
