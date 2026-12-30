//! The Settings window: the app preferences. It opens from the Settings
//! button and the Settings menu item (Cmd+,).
//!
//! - The header has the title, a search field (Cmd+F, Ctrl+F elsewhere)
//!   and a ×. The sidebar lists the pages under group headings. Each page
//!   starts with its title and one sentence on what it is for, then
//!   collapsible sections with a label on the left and the control on the
//!   right.
//! - Preference changes are staged in a draft copy of [`Preferences`].
//!   Apply and OK store the fields the draft changed (read-modify-write
//!   through `Session::store_prefs`), Cancel, × and Escape drop them. When
//!   that fails the window stays open with all of it. The theme shows at once while it is staged; Cancel takes it back.
//! - The plotter presets and the mats are in Machines
//!   ([`super::machines`]); the Machines row has their words for the search.
//!
//! Every preference has a row in [`ROWS`]: the sidebar pages, the ⓘ
//! cards, search and "Restore page defaults" read it. No registry command
//! changes the preferences: this window is the only way (agent limit).

use crate::ui::metrics;
use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use egui::{
    Align, Color32, Key, Layout, Modifiers, Rect, Response, RichText, Sense, Ui, Vec2, pos2, vec2,
};
use flatcraft_core::auto_arrange::SPACING_MM;
use flatcraft_core::document::CutStrategy;
use flatcraft_engine::prefs::{
    HoverCards, JOBS_LIST_RANGE, JobsListLimit, PanelUser, Preferences, ROLL_START_GAP_MM,
    SNAP_DISTANCE_PX, Theme, default_ribbon_pins,
};

use super::calc;
use super::icons::{self, Icon};
use super::profiles_window;
use super::settings::set_name;
use super::settings_handwriting as hand;
use super::theme::{self, Tokens};
use super::toasts::Toast;
use super::tools::Setting;
use super::{Action, FlatCraftApp, fonts, help, lock};

/// The card of Restore page defaults.
pub const RESTORE: &str = "Puts the settings of this page back to how a new install has them. Other pages keep their values. Apply or OK stores it.";
/// Its card on the General page, which holds the hints.
pub const RESTORE_GENERAL: &str = "Puts the settings of this page back to how a new install has them, and turns every hint on again. Other pages keep their values. Apply or OK stores it.";

/// The button that turns every hint on again.
pub const SHOW_ALL: &str = "Show all hints";
/// Its card.
pub const SHOW_ALL_CARD: &str = "Turns every hint of this list on again, and asks again about every machine whose blade is still not known. Apply or OK stores it.";
/// Why it is dimmed.
pub const ALL_SHOWN: &str = "Every hint is on already.";
/// The line under the hint checkboxes.
pub const WARNINGS_NOTE: &str = "Warnings about a design can only be hidden in that project.";
/// The group of the advice and its card.
const TIPS_GROUP: (&str, &str) = (
    "Tips",
    "Advice that is true for every design. A ticked tip shows where it belongs. The X on a tip unticks it here.",
);
/// The group of the hints about a design that can be switched off.
const KNOW_GROUP: (&str, &str) = (
    "Good to know",
    "Hints about a design that leave nothing out of the cut. Untick one to switch that kind off in every project.",
);

/// The switch that lets Tab reach the start check's start button.
pub const KEYBOARD_START: &str = "Reach the start button with the keyboard";
/// The switch that offers to save a design with changes before a send.
pub const OFFER_SAVE: &str = "Offer to save before sending";

/// The card of how many jobs Recent shows in Jobs.
pub const JOBS_LIST_CARD: &str = "How many ended jobs show under Recent in Jobs. For each that can run again, FlatCraft keeps a file: lines, picture, settings, names, notes and where your project file is. Next to it lies the design with the files you imported, so you can put the job together with others. No agent and no debug report gets that file or the design. A job that leaves the list, also by a smaller number, loses both for good. The journal keeps every job with its name and where its project file is, and a debug report has the newest 20.";

/// How a hover card starts: the row and its section.
pub const HOVER_CARDS: &str = "Hover cards";
/// What its first choice says under the row.
pub const SHORT_FIRST_SAYS: &str = "A card says what the thing does. Rest the pointer for two more seconds and it grows to the full text.";
/// Its card.
pub const HOVER_CARDS_CARD: &str = "How much a card like this says at first. Short first: what the thing does, the rest two seconds later. Always full: everything at once.";

/// The accessible name of the × at the top right.
pub const CLOSE_NAME: &str = "Close settings";
/// The accessible name of the search field.
pub const SEARCH_NAME: &str = "Search settings";

/// How long a row a search jumped to stays highlighted.
pub const HIGHLIGHT_FOR: Duration = Duration::from_millis(2500);

/// The pages of the window, in sidebar order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, PartialOrd, Ord)]
pub enum Page {
    #[default]
    General,
    Appearance,
    Panels,
    Cutting,
    Handwriting,
    Agents,
    Shortcuts,
}

impl Page {
    pub const ALL: [Page; 7] = [
        Page::General,
        Page::Appearance,
        Page::Panels,
        Page::Cutting,
        Page::Handwriting,
        Page::Agents,
        Page::Shortcuts,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Appearance => "Appearance",
            Page::Panels => "Panels",
            Page::Cutting => "Jobs",
            Page::Handwriting => "Handwriting",
            Page::Agents => "Agents",
            Page::Shortcuts => "Shortcuts",
        }
    }

    /// The group heading the page sits under in the sidebar.
    pub fn group(self) -> &'static str {
        match self {
            Page::General => "GENERAL",
            Page::Appearance | Page::Panels => "LOOK",
            Page::Cutting | Page::Handwriting | Page::Agents => "WORK",
            Page::Shortcuts => "INPUT",
        }
    }

    /// The word search still finds the page's rows by: the name it had
    /// before.
    fn old_name(self) -> &'static str {
        match self {
            Page::Cutting => "cutting",
            _ => "",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Page::General => Icon::Settings,
            Page::Appearance => Icon::Palette,
            Page::Panels => Icon::Panels,
            Page::Cutting => Icon::Jobs,
            Page::Handwriting => Icon::Handwriting,
            Page::Agents => Icon::Bot,
            Page::Shortcuts => Icon::Keyboard,
        }
    }

    /// One sentence on what the page is for, under its title.
    pub fn purpose(self) -> &'static str {
        match self {
            Page::General => {
                "The hints and hover cards you see, what FlatCraft does when a file changes on disk, and the developer switch."
            }
            Page::Appearance => {
                "How FlatCraft looks. You see a change at once, and Cancel takes it back."
            }
            Page::Panels => "Which side panels stay open and which actions sit on the ribbon.",
            Page::Cutting => {
                "What new documents start with, how arranging treats a selection, how dragging snaps, and how a job starts."
            }
            Page::Handwriting => hand::PURPOSE,
            Page::Agents => {
                "Let an AI agent drive FlatCraft over MCP, and decide how far it may go."
            }
            Page::Shortcuts => "Every keyboard shortcut FlatCraft knows. Fewer clicks, more cuts.",
        }
    }
}

/// The text of a row's hover card.
#[derive(Debug, Clone, Copy)]
pub enum Card {
    Text(&'static str),
    /// A card the ribbon or the panels show too.
    Setting(Setting),
}

impl Card {
    pub fn text(self) -> &'static str {
        match self {
            Card::Text(s) => s,
            Card::Setting(s) => s.card(),
        }
    }
}

/// One setting of the window.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub id: &'static str,
    pub page: Page,
    pub section: &'static str,
    /// The label on the left.
    pub label: &'static str,
    pub card: Card,
    /// More words search finds it by.
    pub words: &'static str,
    /// The `Preferences` field the row edits.
    pub field: Option<&'static str>,
}

const fn pref(
    id: &'static str,
    page: Page,
    section: &'static str,
    label: &'static str,
    card: Card,
    words: &'static str,
) -> Row {
    Row {
        id,
        page,
        section,
        label,
        card,
        words,
        field: Some(id),
    }
}

/// The snap distance row: its id is the control's name, its preference is
/// `snap`, of which the window edits only the distance (the ribbon keeps
/// the switch and the targets).
const fn snap_distance_row() -> Row {
    Row {
        id: "snap_distance_px",
        page: Page::Cutting,
        section: "Snapping",
        label: "Snap distance",
        card: Card::Setting(Setting::SnapDistance),
        words: "snap magnet grid guide distance pixel tolerance spacing size",
        field: Some("snap"),
    }
}

const fn other(
    id: &'static str,
    page: Page,
    section: &'static str,
    label: &'static str,
    card: Card,
    words: &'static str,
) -> Row {
    Row {
        id,
        page,
        section,
        label,
        card,
        words,
        field: None,
    }
}

/// A checkbox of Settings > General > Hints: its id is the id in
/// `Preferences.hidden_tips` that switches the hint off.
const fn hint_row(
    id: &'static str,
    label: &'static str,
    card: &'static str,
    words: &'static str,
) -> Row {
    Row {
        id,
        page: Page::General,
        section: "Hints",
        label,
        card: Card::Text(card),
        words,
        field: Some("hidden_tips"),
    }
}

/// The default distance between objects, in Arranging.
pub const OBJECT_DISTANCE: &str = "Distance between objects";
pub const OBJECT_DISTANCE_CARD: &str = "The room FlatCraft leaves between objects when it arranges them. 5 mm is enough to cut the pieces apart with scissors. Large pieces, for example signs, are easier to handle with 20 mm. With 0 the pieces touch. A new number counts everywhere again, also where you typed another one. Groups you already have keep theirs. 5 mm by default.";

/// The setting is stored, the file of the machines could not be.
pub const CUTS_DID_NOT_FOLLOW: &str = "The new distance between objects is saved, but the distance to earlier cuts stayed as it was. You can change it under \"Place next to earlier cuts\".";

/// The default distance on a roll, in Rolls.
pub const ROLL_GAP: &str = "Distance from the edge on a roll";
pub const ROLL_GAP_CARD: &str = "How much room Start at the origin leaves between the edge of the roll and the first cut. 0 starts right where the knife waits. A few millimetres help the knife to start cleanly and forgive a crooked edge. A project can have its own distance in Prepare. 5 mm by default.";

/// Every setting the window shows: each preference (by field name), plus
/// the rows of the other pages search can jump to.
pub const ROWS: [Row; 44] = [
    hint_row(
        super::materials::TEST_CUT_TIP,
        "Start with a test cut",
        "A card in the Plan panel for a material you have not cut yet. For example: You have not cut Kraft paper yet. Cut the peel test first, then the design.",
        "tip test cut peel material first hint hide hidden show again",
    ),
    hint_row(
        super::recall::LAST_GOOD_TIP,
        "Different from your last good cut",
        "A card in the Plan panel when your values differ from your last cut of this material that you rated Worked. For example: Force 18 (last good: 14).",
        "tip recall worked last time values force speed hint hide hidden show again",
    ),
    hint_row(
        super::machines::tools::ANGLE_TIP,
        "How a blade angle is counted",
        "A line in Add a tool under a blade angle you type. It says that the angle is counted from the material, so 60° is the steep blade.",
        "tip angle blade tool hint hide hidden show again",
    ),
    hint_row(
        flatcraft_engine::machine_tools::BLADE_TIP,
        super::blade_question::HINT_LABEL,
        super::blade_question::HINT_CARD,
        "tip blade angle 45 60 degrees which machine question ask hint hide hidden show again",
    ),
    hint_row(
        "hint.strokes_cut_once",
        "Strokes cut once",
        "A hint about strokes that are cut once along their middle. For example: 'Logo': 3 strokes are thinner than 1.5 mm, so they are cut once along their middle.",
        "good to know stroke width middle line hint hide hidden show again",
    ),
    hint_row(
        "hint.objects_overlap",
        "Objects overlap",
        "A hint about two objects that cross or lie on each other. For example: 'Star' and 'Moon' overlap, so the knife cuts through both.",
        "good to know overlap pair hint hide hidden show again",
    ),
    hint_row(
        "hint.group_objects_close",
        "Close objects in a group",
        "A hint about parts of one group that sit very close, like letters. For example: 3 pairs of objects in 'Title' are very close or overlap.",
        "good to know group letters kerning near hint hide hidden show again",
    ),
    hint_row(
        "hint.weld_split",
        "Merged outline in pieces",
        "A hint about a merged outline that comes out as separate pieces. For example: The merged outline of 'Logo' has parts that meet only along a strip too thin to cut around.",
        "good to know weld merge pieces hint hide hidden show again",
    ),
    hint_row(
        "hint.offset_band_thin",
        "Thin band",
        "A hint about a two-sided outline with a narrow band. For example: The band of 'Logo' is 0.8 mm wide.",
        "good to know outline offset band narrow hint hide hidden show again",
    ),
    other(
        "show_all_hints",
        Page::General,
        "Hints",
        SHOW_ALL,
        Card::Text(SHOW_ALL_CARD),
        "tip hint hide hidden show again reset dismiss",
    ),
    pref(
        "hover_cards",
        Page::General,
        HOVER_CARDS,
        HOVER_CARDS,
        Card::Text(HOVER_CARDS_CARD),
        "hover tooltip hint card help popup short full text",
    ),
    pref(
        "auto_reload",
        Page::General,
        "Files",
        "Auto reload",
        Card::Text(
            "When an imported file changes on disk, FlatCraft reloads it and keeps your placement and cut settings. Off: FlatCraft lists the file as changed and you reload it yourself.",
        ),
        "reload watch linked changed disk",
    ),
    pref(
        "developer",
        Page::General,
        "Developer",
        "Developer machines",
        Card::Text(super::manage_machines::DEVELOPER_CARD),
        "developer test machine workbench fake pretend screenshot debug",
    ),
    pref(
        "theme",
        Page::Appearance,
        "Theme",
        "Theme",
        Card::Text(
            "Dark, Light, or System, which follows your computer's appearance. You see the change at once, and Cancel takes it back.",
        ),
        "dark light mode colour color night appearance",
    ),
    pref(
        "mat_color_light",
        Page::Appearance,
        "Mat",
        "Mat colour, light theme",
        Card::Text(
            "The colour of the cutting mat on the canvas while the Light theme is on. It is the colour of every mat that has none of its own: a mat can still have its own colour, in Machines under Mats. White by default. Pick a tint that looks like your real mat. It only changes how the canvas looks, never the cut.",
        ),
        "mat colour color canvas white cream paper background swatch",
    ),
    pref(
        "mat_color_dark",
        Page::Appearance,
        "Mat",
        "Mat colour, dark theme",
        Card::Text(
            "The colour of the cutting mat on the canvas while the Dark theme is on. It is a light grey by default, a little dimmed so it does not glare in a dim workshop. Make it brighter for contrast or darker if your eyes tire. It only changes how the canvas looks, never the cut.",
        ),
        "mat colour color canvas grey gray dim glare swatch night",
    ),
    pref(
        "show_material_colours",
        Page::Appearance,
        "Mat",
        "Material colours",
        Card::Text(super::tools::MATERIAL_COLOURS_CARD),
        "material colour color sheet vinyl fill layer multicolour preview",
    ),
    pref(
        "panel_objects",
        Page::Panels,
        "Side panels",
        "Objects panel",
        Card::Text(
            "The list of objects on the left of Layout. Auto opens it when the window is wide enough and folds it to a slim rail when it is not. Open and Collapsed keep your choice at every width.",
        ),
        "left sidebar rail fold layout",
    ),
    pref(
        "panel_settings",
        Page::Panels,
        "Side panels",
        "Object and Job panel",
        Card::Text(
            "The settings of the selected object and the job, on the right of Layout. Auto opens it when the window is wide enough and folds it to a slim rail when it is not. Open and Collapsed keep your choice at every width.",
        ),
        "cut and job settings right sidebar rail fold layout",
    ),
    pref(
        "panel_cut",
        Page::Panels,
        "Side panels",
        "Plan panel",
        Card::Text(
            "The panel on the right of Prepare, with the hints, the details of the job and the Send button. Auto opens it when the window is wide enough and folds it to a slim rail when it is not. Open and Collapsed keep your choice at every width.",
        ),
        "cut prepare workspace sidebar rail fold layout",
    ),
    pref(
        "panel_machines",
        Page::Panels,
        "Side panels",
        "Machines panel",
        Card::Text(
            "The panel with your machines and their jobs, left of the right panel. Auto opens it when the window is wide enough and folds it to a slim rail when it is not. Open and Collapsed keep your choice at every width. The machines button in the title bar opens and folds it too.",
        ),
        "printer machines queue jobs sidebar rail fold layout",
    ),
    pref(
        "panel_jobs",
        Page::Panels,
        "Side panels",
        "Jobs panel",
        Card::Text(
            "The list of jobs on the right of Jobs. Auto opens it when the window is wide enough and folds it to a slim rail when it is not. Open and Collapsed keep your choice at every width. While a job waits for you at its start check or for a folder, the panel shows anyway, so you never miss it.",
        ),
        "jobs queue recent right sidebar rail fold layout",
    ),
    pref(
        "panel_journal",
        Page::Panels,
        "Side panels",
        "Details panel",
        Card::Text(
            "The details of the picked job, on the right of the Journal. Auto keeps it open. Open and Collapsed keep your choice at every width.",
        ),
        "journal details history right sidebar rail fold layout",
    ),
    pref(
        "panel_machine_list",
        Page::Panels,
        "Side panels",
        "Your machines panel",
        Card::Text(
            "The list of your machines on the left of Machines. Auto opens it when the window is wide enough and folds it to a slim rail when it is not. Open and Collapsed keep your choice at every width.",
        ),
        "machines list left sidebar rail fold layout",
    ),
    pref(
        "panel_material_details",
        Page::Panels,
        "Side panels",
        "Material details panel",
        Card::Text(
            "The details of the picked material, on the right of Materials. Auto opens it when the window is wide enough and folds it to a slim rail when it is not. Open and Collapsed keep your choice at every width.",
        ),
        "materials details right sidebar rail fold layout",
    ),
    pref(
        "ribbon_pins",
        Page::Panels,
        "Ribbon",
        "Pinned actions",
        Card::Text(
            "Pinned actions show as buttons on the ribbon; the others wait in their group's list. Reset pins brings back the buttons of a new install.",
        ),
        "toolbar buttons pin unpin reset ribbon",
    ),
    pref(
        "default_plotter",
        Page::Cutting,
        "New documents",
        "Default device",
        Card::Text(
            "The plotter new documents start with. File Output writes the plotter's commands to a file, and nothing is cut.",
        ),
        "plotter machine cameo start",
    ),
    pref(
        "default_material",
        Page::Cutting,
        "New documents",
        "Default material",
        Card::Text("The material new documents start with. It gives the speed, force and passes."),
        "paper vinyl card start",
    ),
    pref(
        "default_strategy",
        Page::Cutting,
        "New documents",
        "Cut strategy",
        Card::Text(
            "The order new documents cut in. Quality cleans up the corners, Fast keeps the travel short, and Outlines last cuts every outline after the holes and inner pieces. An open document keeps its own.",
        ),
        "order quality fast outlines last travel strategy",
    ),
    pref(
        "object_distance_mm",
        Page::Cutting,
        "Arranging",
        OBJECT_DISTANCE,
        Card::Text(OBJECT_DISTANCE_CARD),
        "spacing gap room apart arrange layout group copies import side by side cut list earlier cuts signs",
    ),
    pref(
        "roll_start_gap_mm",
        Page::Cutting,
        "Rolls",
        ROLL_GAP,
        Card::Text(ROLL_GAP_CARD),
        "roll vinyl origin edge margin distance gap waste start zero jinka",
    ),
    pref(
        "rotate_each",
        Page::Cutting,
        "Transform",
        "Each object",
        Card::Setting(Setting::EachObject),
        "rotate mirror scale own centre center",
    ),
    snap_distance_row(),
    other(
        "machines",
        Page::Cutting,
        "Machines",
        "Machines",
        Card::Text(super::manage_machines::OPEN_HINT),
        "machine plotter file output export cricut silhouette scanncut folder rename add remove manage preset presets profile profiles plotters knife compensation corner corners blade tip trail offset offset (mm) fc firmware host pivot hpgl plt form layout pen select line vinyl cutter send speed (vs) units per mm steps resolution scale size mat mats grid origin x (mm) printed calibration calibrate wizard assistant slow down at corners curve brake",
    ),
    other(
        "materials",
        Page::Cutting,
        "Machines",
        "Materials",
        Card::Text(super::materials_window::text::SETTINGS_ROW_HINT),
        "materials vinyl paper card setting suggestion force ladder",
    ),
    pref(
        "keyboard_start",
        Page::Cutting,
        "Machines",
        "Start button",
        Card::Text(
            "On: Tab reaches the start button of the picked card in Jobs, and Enter or Space presses it, for people who work with the keyboard. Enter on its own does nothing. Off: only a click starts the machine, so a stray key never moves the knife or the pen.",
        ),
        "keyboard tab enter space start check knife focus click accessibility",
    ),
    pref(
        "jobs_list",
        Page::Cutting,
        "Jobs",
        "Recent jobs",
        Card::Text(JOBS_LIST_CARD),
        "jobs recent list history latest days count limit journal",
    ),
    pref(
        "offer_save",
        Page::Cutting,
        "Jobs",
        "Save offer",
        Card::Text(
            "On: before a job starts, FlatCraft offers to save a design that has no file yet or has unsaved changes, so the journal always points to the file you cut from. Off: jobs go without the offer, as before.",
        ),
        "save file project journal unsaved changes copy new file before send start offer",
    ),
    pref(
        "handwriting",
        Page::Handwriting,
        hand::SECTION,
        hand::HANDS,
        Card::Text(hand::HANDS_CARD),
        hand::SEARCH,
    ),
    other(
        "handwriting_add",
        Page::Handwriting,
        hand::SECTION,
        hand::ADD,
        Card::Text(hand::ADD_CARD),
        hand::SEARCH,
    ),
    pref(
        "allow_agent_cuts",
        Page::Agents,
        "Agent jobs",
        "Agent jobs",
        Card::Text(
            "Lets agents start a job, continue it to its next step and resume a paused job, without you at the window. Agents can always pause, stop and cancel.",
        ),
        "ai mcp usb cut cuts cutting allow permission ask confirm start resume step trust",
    ),
    other(
        "mcp",
        Page::Agents,
        "Connect an agent",
        "Connect an agent",
        Card::Text(
            "FlatCraft speaks MCP, the protocol AI agents use for tools. Your agent's client starts FlatCraft itself, so there is no server, no port and no token.",
        ),
        "mcp claude ai agent setup stdio server config",
    ),
    other(
        "shortcuts",
        Page::Shortcuts,
        "Keyboard",
        "Keyboard shortcuts",
        Card::Text(
            "The keys that save clicks, from Save to nudging the selection. On a Mac they use Cmd, elsewhere Ctrl.",
        ),
        "keys hotkeys keyboard cmd ctrl",
    ),
    other(
        "calculations",
        Page::Shortcuts,
        "Calculations",
        help::CALC_TITLE,
        Card::Text(
            "Every number field takes a calculation, like 100/3 or 2in. The examples show what you can type.",
        ),
        "calculate math formula expression units inch mm",
    ),
];

/// The row with this id.
pub fn row(id: &str) -> &'static Row {
    ROWS.iter()
        .find(|r| r.id == id)
        .unwrap_or_else(|| panic!("no settings row {id}"))
}

/// Whether the window has a row for this setting.
pub fn has_pref(id: &str) -> bool {
    ROWS.iter().any(|r| r.id == id)
}

/// The rows that match every word of `query` in their label, section,
/// page (its old name too), card or search words, best first: label hits
/// before others, then the row's own words before those only its card has.
pub fn search(query: &str) -> Vec<&'static Row> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    let mut hits: Vec<(usize, usize, &'static Row)> = ROWS
        .iter()
        .filter_map(|r| {
            let label = r.label.to_lowercase();
            let own = format!(
                "{label} {} {} {} {}",
                r.section.to_lowercase(),
                r.page.name().to_lowercase(),
                r.page.old_name(),
                r.words
            );
            let card = r.card.text().to_lowercase();
            let missing = |text: &str| words.iter().filter(|w| !text.contains(w.as_str())).count();
            words
                .iter()
                .all(|w| own.contains(w.as_str()) || card.contains(w.as_str()))
                .then(|| (missing(&label), missing(&own), r))
        })
        .collect();
    hits.sort_by_key(|(label, own, r)| (*label, *own, r.page));
    hits.into_iter().map(|(.., r)| r).collect()
}

/// Copies preference `field` from `from` into `to`. Unknown names do
/// nothing (a test checks every row's field is known).
pub fn copy_field(field: &str, from: &Preferences, to: &mut Preferences) {
    match field {
        "allow_agent_cuts" => to.allow_agent_cuts = from.allow_agent_cuts,
        "default_plotter" => to.default_plotter.clone_from(&from.default_plotter),
        "default_material" => to.default_material.clone_from(&from.default_material),
        "theme" => to.theme = from.theme,
        "auto_reload" => to.auto_reload = from.auto_reload,
        "rotate_each" => to.rotate_each = from.rotate_each,
        "show_material_colours" => to.show_material_colours = from.show_material_colours,
        "developer" => to.developer = from.developer,
        "keyboard_start" => to.keyboard_start = from.keyboard_start,
        "jobs_list" => to.jobs_list = from.jobs_list,
        "offer_save" => to.offer_save = from.offer_save,
        "ribbon_pins" => to.ribbon_pins.clone_from(&from.ribbon_pins),
        "panel_objects" => to.panel_objects = from.panel_objects,
        "panel_settings" => to.panel_settings = from.panel_settings,
        "panel_cut" => to.panel_cut = from.panel_cut,
        "panel_machines" => to.panel_machines = from.panel_machines,
        "panel_jobs" => to.panel_jobs = from.panel_jobs,
        "panel_journal" => to.panel_journal = from.panel_journal,
        "panel_machine_list" => to.panel_machine_list = from.panel_machine_list,
        "panel_material_details" => to.panel_material_details = from.panel_material_details,
        "default_strategy" => to.default_strategy = from.default_strategy,
        "hover_cards" => to.hover_cards = from.hover_cards,
        "hidden_tips" => to.hidden_tips.clone_from(&from.hidden_tips),
        "mat_color_light" => to.mat_color_light = from.mat_color_light,
        "mat_color_dark" => to.mat_color_dark = from.mat_color_dark,
        "object_distance_mm" => to.object_distance_mm = from.object_distance_mm,
        "roll_start_gap_mm" => to.roll_start_gap_mm = from.roll_start_gap_mm,
        "handwriting" => to.handwriting.clone_from(&from.handwriting),
        "snap" => to.snap.distance_px = from.snap.distance_px,
        _ => {}
    }
}

/// Whether two pin lists pin the same actions. Their order does not
/// count: the ribbon shows pins in table order.
pub fn same_pins(a: &[String], b: &[String]) -> bool {
    let sorted = |v: &[String]| {
        let mut v = v.to_vec();
        v.sort();
        v.dedup();
        v
    };
    sorted(a) == sorted(b)
}

/// Whether `a` and `b` differ in preference `field`.
fn differs(field: &str, a: &Preferences, b: &Preferences) -> bool {
    if field == "ribbon_pins" {
        return !same_pins(&a.ribbon_pins, &b.ribbon_pins);
    }
    let mut x = b.clone();
    copy_field(field, a, &mut x);
    x != *b
}

fn fields() -> impl Iterator<Item = &'static str> {
    ROWS.iter().filter_map(|r| r.field)
}

/// Writes into `into` the fields `draft` changed against `base`, and only
/// those, so a preference stored meanwhile by someone else is kept.
pub fn merge(draft: &Preferences, base: &Preferences, into: &mut Preferences) {
    for f in fields() {
        if !differs(f, draft, base) {
            continue;
        }
        if f == "hidden_tips" {
            // One by one: a tip hidden or shown with an X meanwhile stays.
            for id in draft.hidden_tips.difference(&base.hidden_tips) {
                into.hidden_tips.insert(id.clone());
            }
            for id in base.hidden_tips.difference(&draft.hidden_tips) {
                into.hidden_tips.remove(id);
            }
        } else if f == "handwriting" {
            // Hand by hand: one that another window added is no less there.
            into.handwriting
                .merge(&draft.handwriting, &base.handwriting);
        } else if f == "object_distance_mm" {
            // What was typed elsewhere goes with the old one.
            into.set_object_distance(draft.object_distance_mm);
        } else {
            copy_field(f, draft, into);
        }
    }
}

/// What Restore page defaults gives in place of `d`. The list of hands
/// stays as it is: it has no defaults, and the person may not have the
/// original files any more.
fn defaults_for(d: &Preferences) -> Preferences {
    let mut def = Preferences::default();
    def.handwriting.clone_from(&d.handwriting);
    // Ids of hidden tips this version does not know stay.
    def.hidden_tips = d.hidden_tips.clone();
    show_all(&mut def.hidden_tips);
    def
}

/// Turns every hint this version knows on again.
fn show_all(hidden: &mut BTreeSet<String>) {
    hidden.retain(|id| !super::inspector::hide::known(id));
}

/// Whether any preference of `page` differs from the defaults.
fn page_differs(page: Page, d: &Preferences) -> bool {
    let def = defaults_for(d);
    ROWS.iter()
        .filter(|r| r.page == page)
        .filter_map(|r| r.field)
        .any(|f| differs(f, &def, d))
}

/// Puts the preferences of `page` back to their defaults in `d`.
pub fn restore_page(page: Page, d: &mut Preferences) {
    let def = defaults_for(d);
    for f in ROWS
        .iter()
        .filter(|r| r.page == page)
        .filter_map(|r| r.field)
    {
        copy_field(f, &def, d);
    }
}

/// The name of a cut strategy, as the window and the panel show it.
pub fn strategy_name(s: CutStrategy) -> &'static str {
    match s {
        CutStrategy::Quality => "Quality",
        CutStrategy::Fast => "Fast",
        CutStrategy::OutlinesLast => "Outlines last",
    }
}

/// Why the buttons to Machines and Materials are dimmed while a change waits for Apply.
pub const STORE_FIRST: &str =
    "You changed something here that is not stored yet. Press Apply first, or Cancel to drop it.";

/// Under "Allow agents to start jobs" while the file still says yes.
pub const AGENTS_OFF_NOT_SAVED: &str = "Off until FlatCraft closes. It could not be saved.";

/// What the window shows besides the session.
#[derive(Debug, Default)]
pub struct SettingsState {
    pub page: Page,
    /// The staged preferences: the edits wait here for Apply or OK.
    pub draft: Option<Preferences>,
    /// The preferences when the window opened or the last Apply ran.
    pub base: Option<Preferences>,
    pub search: String,
    /// The row a search jumped to, and when.
    pub highlight: Option<(&'static str, Instant)>,
    /// The row to scroll into view on the next frame.
    scroll_to: Option<&'static str>,
    /// Sections the person folded, as "page/section".
    collapsed: BTreeSet<String>,
    /// The staged theme, shown while the window is open.
    pub preview_theme: Option<Theme>,
    /// The Handwriting page: the file it checks and its sample.
    pub handwriting: hand::HandwritingPage,
    /// Why the last store failed: nothing of the draft is saved then.
    failed: Option<String>,
    /// Agents may start no jobs here, and the file still says they may.
    agents_off: bool,
    focus_search: bool,
    /// "Show all hints" was clicked: the store also asks again about the
    /// machines whose blade is not known.
    ask_blades: bool,
    /// There is such a machine, and its question was put away.
    blades_left: bool,
}

impl SettingsState {
    /// Whether staged preferences wait for Apply or OK.
    pub fn dirty(&self) -> bool {
        match (&self.draft, &self.base) {
            (Some(d), Some(b)) => self.ask_blades || fields().any(|f| differs(f, d, b)),
            _ => false,
        }
    }

    /// The tips `ids` were hidden (or shown again) and stored while the
    /// window is open: its staged preferences follow, and keep what the
    /// person changed.
    pub fn tips_stored(&mut self, ids: &BTreeSet<String>, hidden: bool) {
        for p in [&mut self.draft, &mut self.base].into_iter().flatten() {
            for id in ids {
                if hidden {
                    p.hidden_tips.insert(id.clone());
                } else {
                    p.hidden_tips.remove(id);
                }
            }
        }
    }

    /// Opens the page of `row`, unfolds its section and highlights it.
    pub fn jump(&mut self, row: &'static Row, now: Instant) {
        self.page = row.page;
        self.collapsed
            .remove(&format!("{}/{}", row.page.name(), row.section));
        self.highlight = Some((row.id, now));
        self.scroll_to = Some(row.id);
        self.search.clear();
    }

    fn reset(&mut self) {
        let page = self.page;
        let collapsed = std::mem::take(&mut self.collapsed);
        let handwriting = std::mem::take(&mut self.handwriting);
        *self = Self {
            page,
            collapsed,
            handwriting,
            ..Self::default()
        };
    }
}

/// What the footer asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Footer {
    Restore,
    Cancel,
    Apply,
    Ok,
}

/// The size of the window on a screen of `screen`: room for the pages,
/// never more than the screen minus a margin.
pub fn window_size(screen: egui::Vec2) -> egui::Vec2 {
    SIZE.min(screen - vec2(2.0 * MARGIN, 2.0 * MARGIN))
}

/// The window's size on a large screen (a fixed size, see
/// docs/design/ui-rules.md).
const SIZE: Vec2 = vec2(1040.0, 760.0);
/// Room between the window and the screen's edge.
const MARGIN: f32 = metrics::SPACE_16;
const HEADER: f32 = metrics::WINDOW_BAR;
const FOOTER: f32 = metrics::WINDOW_BAR;
/// The page list (a fixed size, see docs/design/ui-rules.md).
const SIDEBAR: f32 = 196.0;
const PAD: f32 = metrics::WINDOW_PAD;
/// The label column of a page (a fixed size, see docs/design/ui-rules.md).
const LABEL_W: f32 = 200.0;

/// Draws the window when it is open.
pub fn show(ctx: &egui::Context, app: &mut FlatCraftApp, actions: &mut Vec<Action>) {
    let choices = profiles_window::choices(app);
    if app.ui.settings.draft.is_none() {
        let p = lock(&app.session).prefs.clone();
        app.ui.hand_samples.follow(&p.handwriting);
        app.ui.settings.base = Some(p.clone());
        app.ui.settings.draft = Some(p);
    }
    let t = app.tokens;
    let now = (app.clock)();
    // Keys this window reads before its widgets take them.
    if ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
        app.ui.settings.focus_search = true;
    }
    // Esc in a number field only puts its value back (egui has already
    // dropped the focus, so ask whether one was being typed into).
    let idle = ctx.memory(|m| m.focused().is_none())
        && !egui::Popup::is_any_open(ctx)
        && calc::editing(ctx).is_none()
        && !app.ui.settings.handwriting.typing();
    let mut env = hand::Env {
        config_dir: &app.config_dir,
        handwriter: std::sync::Arc::clone(&lock(&app.session).handwriter),
        samples: &mut app.ui.hand_samples,
    };
    let st = &mut app.ui.settings;
    let active = st
        .highlight
        .filter(|(_, at)| now.saturating_duration_since(*at) < HIGHLIGHT_FOR);
    if let Some((_, at)) = active {
        ctx.request_repaint_after(HIGHLIGHT_FOR.saturating_sub(now.saturating_duration_since(at)));
    }
    let lit = active.map(|(id, _)| id);

    let mut draft = st.draft.take().unwrap_or_default();
    let mut base = st.base.take().unwrap_or_default();
    let end = st.handwriting.end(ctx);
    {
        let mut s = lock(&app.session);
        if end.is_some() {
            // A hand another window removed just now can be added again.
            s.refresh_prefs_now();
        }
        let now = &s.prefs.handwriting;
        if *now != base.handwriting {
            (st.handwriting).follow(now, &mut draft.handwriting, &mut base.handwriting);
        }
        if s.agents_off_not_stored() {
            // Off here and on in the file: both choices still have to be
            // stored.
            base.allow_agent_cuts = !draft.allow_agent_cuts;
        } else if st.agents_off {
            // Stored meanwhile, by another window or with something else.
            base.allow_agent_cuts = s.prefs.allow_agent_cuts;
        }
        st.agents_off = s.agents_off_not_stored();
        st.blades_left = s.blade_questions_left();
        st.ask_blades &= st.blades_left;
    }
    if let Some(end) = end
        && (st.handwriting).take(end, &mut draft.handwriting, env.samples)
    {
        lock(&app.session).follow_hand();
    }
    st.handwriting.next(ctx, &env, &draft.handwriting);
    let checking = st.handwriting.checking();
    st.base = Some(base.clone());
    let dirty = st.ask_blades || fields().any(|f| differs(f, &draft, &base));
    if !dirty {
        st.failed = None;
    }
    let size = window_size(ctx.content_rect().size());
    let mut footer: Option<Footer> = None;
    let mut close = false;
    let frame = egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(1.0, t.border))
        .corner_radius(t.ribbon_radius * 3)
        .inner_margin(0);
    let modal = egui::Modal::new(egui::Id::unique("flatcraft-settings"))
        .frame(frame)
        .show(ctx, |ui| {
            let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
            let header = Rect::from_min_size(rect.min, vec2(size.x, HEADER));
            let foot = Rect::from_min_max(pos2(rect.left(), rect.bottom() - FOOTER), rect.max);
            let side = Rect::from_min_max(
                pos2(rect.left(), header.bottom()),
                pos2(rect.left() + SIDEBAR, foot.top()),
            );
            let content = Rect::from_min_max(
                pos2(side.right(), header.bottom()),
                pos2(rect.right(), foot.top()),
            );
            paint_frame(ui, rect, header, side, foot, &t);
            let (x, enter) = header_ui(ui, header, st, &t);
            close |= x;
            if let Some(first) = enter {
                st.jump(first, now);
            }
            sidebar(ui, side, st, &t);
            let body = content.shrink2(vec2(PAD, metrics::SPACE_12));
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(body)
                    .layout(Layout::top_down(Align::Min)),
                |ui| {
                    ui.set_clip_rect(content);
                    if st.search.trim().is_empty() {
                        page_ui(ui, st, &mut draft, &choices, &mut env, lit, &t, actions);
                    } else {
                        results(ui, st, now, &t);
                    }
                },
            );
            let failed = st.failed.as_deref();
            footer = footer_ui(ui, foot, st.page, &draft, dirty, checking, failed, &t);
        });
    (st.handwriting).question(ctx, env.config_dir, &mut draft, &base, &t);
    let left = st.handwriting.leaving(ctx, &draft.handwriting, &t);
    // The staged theme shows while the window is open.
    st.preview_theme = (draft.theme != base.theme).then_some(draft.theme);
    st.draft = Some(draft);

    if idle && modal.is_top_modal && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
    {
        close = true;
    }
    match footer {
        Some(Footer::Restore) => {
            let page = app.ui.settings.page;
            if let Some(d) = app.ui.settings.draft.as_mut() {
                restore_page(page, d);
            }
        }
        Some(Footer::Apply) => {
            apply_staged(app, ctx);
        }
        Some(Footer::Ok) => {
            if apply_staged(app, ctx) {
                self::close(app);
            }
        }
        Some(Footer::Cancel) => close = true,
        None => {}
    }
    let st = &mut app.ui.settings;
    if close && st.failed.is_some() {
        // A copy may be the only one the person still has.
        let draft = st.draft.as_ref();
        close = !draft.is_some_and(|d| st.handwriting.asks_to_leave(&d.handwriting));
        ctx.request_repaint();
    }
    if close || left {
        self::close(app);
    }
}

/// Closes the window for a way out of it ([`FlatCraftApp::show_machines`],
/// [`FlatCraftApp::show_materials`]):
/// nothing staged is stored.
pub(crate) fn leave(app: &mut FlatCraftApp) {
    if app.ui.show_settings {
        close(app);
    }
}

fn close(app: &mut FlatCraftApp) {
    app.ui.settings.handwriting.close(&app.config_dir);
    app.ui.settings.reset();
    app.ui.show_settings = false;
}

/// Stores the staged preferences: only the fields the draft changed, read
/// again from the file first. The window state that mirrors preferences
/// (Each object, the side panels, the theme) follows at once. `false` when
/// that failed: then nothing is stored, all of it still waits in the draft,
/// and the footer says why.
pub fn apply_staged(app: &mut FlatCraftApp, ctx: &egui::Context) -> bool {
    let st = &mut app.ui.settings;
    let (Some(draft), Some(base)) = (st.draft.clone(), st.base.clone()) else {
        return true;
    };
    if !st.dirty() {
        return true;
    }
    let (result, fresh) = {
        let mut s = lock(&app.session);
        let mut result = s.store_prefs(|p| {
            merge(&draft, &base, p);
            (st.handwriting).keep_picked(&draft.handwriting, &mut p.handwriting);
        });
        if result.is_ok() && st.ask_blades {
            result = s.ask_blades_again();
        }
        (result, s.prefs.clone())
    };
    st.failed = result.err().map(|e| store_failed(&e));
    if st.failed.is_some() {
        return false;
    }
    let not_followed = differs("object_distance_mm", &draft, &base)
        .then(|| flatcraft_engine::earlier::follow_setting(&mut lock(&app.session)).err())
        .flatten();
    if differs("jobs_list", &draft, &base) {
        super::sweep_recent_jobs(app.config_dir.clone());
    }
    st.ask_blades = false;
    // The stored list keeps the models that were added, and the removed
    // ones are not needed any more.
    st.handwriting.applied();
    app.ui.hand_samples.follow(&fresh.handwriting);
    if differs("handwriting", &draft, &base) {
        hand::sweep(app.config_dir.clone());
    }
    st.draft = Some(fresh.clone());
    st.base = Some(fresh.clone());
    st.preview_theme = None;
    app.ui.prepare.fields.each = fresh.rotate_each;
    app.ui.prepare.show_material_colours = fresh.show_material_colours;
    app.ui.prepare.snapping = fresh.snap;
    app.ui.prepare.panels.adopt(&fresh);
    super::inspector::blocks::seed_tips(ctx, fresh.hidden_tips.clone());
    app.tokens = Tokens::for_theme(fresh.theme, ctx.system_theme());
    app.follows_system = fresh.theme == Theme::System;
    theme::apply(ctx, &app.tokens, app.follows_system);
    if let Some(why) = not_followed {
        app.toast(Toast::warning(CUTS_DID_NOT_FOLLOW).with_detail(why));
    }
    true
}

/// Why the settings could not be stored: plain words, and behind them those
/// of the system.
fn store_failed(e: &std::io::Error) -> String {
    match flatcraft_engine::save_file::plain(e) {
        Some(why) => {
            let (first, rest) = why.split_at(1);
            format!("{}{rest}: {e}", first.to_uppercase())
        }
        None => e.to_string(),
    }
}

/// The line in the footer after a store that failed, for the reason `why`.
pub fn not_saved(why: &str) -> String {
    format!("Nothing was saved. Press Apply to try again. {why}")
}
const NOT_SAVED_TITLE: &str = "Nothing was saved";
const NOT_SAVED_CARD: &str = "FlatCraft could not write the file with your settings. Your changes still wait here: solve what the message says, then press Apply or OK once more. Cancel drops them.";

// ---------------------------------------------------------------- frame

fn paint_frame(ui: &Ui, rect: Rect, header: Rect, side: Rect, foot: Rect, t: &Tokens) {
    let p = ui.painter();
    let r = t.ribbon_radius * 3;
    p.rect_filled(side, 0.0, t.rail);
    p.rect_filled(
        foot,
        egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: r,
            se: r,
        },
        t.rail,
    );
    let line = egui::Stroke::new(1.0, t.border);
    p.hline(rect.x_range(), header.bottom(), line);
    p.hline(rect.x_range(), foot.top(), line);
    p.vline(side.right(), side.y_range(), line);
}

fn icon_image(ui: &Ui, icon: Icon, size: f32, tint: Color32) -> egui::Image<'static> {
    let tex = icons::texture_colored(ui.ctx(), icon, size, tint);
    egui::Image::from_texture(egui::load::SizedTexture::new(
        tex.id(),
        egui::Vec2::splat(size),
    ))
}

/// Text painted without an accessibility node.
fn paint(
    ui: &Ui,
    at: egui::Pos2,
    align: egui::Align2,
    text: &str,
    font: egui::FontId,
    color: Color32,
) -> Rect {
    ui.painter().text(at, align, text, font, color)
}

/// Title, search and ×. Returns whether the × was clicked, and the best
/// search result when Enter was pressed in the search field.
fn header_ui(
    ui: &mut Ui,
    rect: Rect,
    st: &mut SettingsState,
    t: &Tokens,
) -> (bool, Option<&'static Row>) {
    let icon = Rect::from_min_size(
        pos2(
            rect.left() + PAD,
            rect.center().y - metrics::ICON_COMPACT / 2.0,
        ),
        egui::Vec2::splat(metrics::ICON_COMPACT),
    );
    icon_image(ui, Icon::Settings, metrics::ICON_COMPACT, t.icon_accent).paint_at(ui, icon);
    paint(
        ui,
        pos2(icon.right() + metrics::SPACE_8, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "Settings",
        metrics::title(),
        t.text,
    );
    let mut clicked = false;
    let mut enter = None;
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(metrics::CLOSE_INSET, 0.0)))
            .layout(Layout::right_to_left(Align::Center)),
        |ui| {
            let x = ui.add(egui::Button::image(icon_image(ui, Icon::Close, metrics::ICON_COMPACT, t.text_dim).alt_text(CLOSE_NAME)).frame_when_inactive(false));
            set_name(ui, &x, CLOSE_NAME);
            super::groups::card(&x, "Close", "Close Settings and drop the changes you did not apply.", None, false);
            clicked = x.clicked();
            ui.add_space(metrics::SPACE_8);
            let key = if cfg!(target_os = "macos") { "Cmd+F" } else { "Ctrl+F" };
            ui.label(RichText::new(key).color(t.text_dim).font(metrics::small()));
            let r = ui.add(
                egui::TextEdit::singleline(&mut st.search)
                    .id_salt("flatcraft-settings-search")
                    .hint_text(SEARCH_NAME)
                    .desired_width(220.0),
            );
            set_name(ui, &r, SEARCH_NAME);
            super::groups::card(
                &r,
                "Search settings",
                "Type a word, like theme or blade, then pick a result or press Enter. Search looks at the names and at the hover cards.",
                None,
                false,
            );
            if std::mem::take(&mut st.focus_search) {
                r.request_focus();
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                enter = search(&st.search).first().copied();
            }
        },
    );
    (clicked, enter)
}

/// The pages under their group headings.
fn sidebar(ui: &mut Ui, rect: Rect, st: &mut SettingsState, t: &Tokens) {
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(metrics::SPACE_8, metrics::SPACE_12)))
            .layout(Layout::top_down(Align::Min)),
        |ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
            let mut group = "";
            for page in Page::ALL {
                if page.group() != group {
                    group = page.group();
                    if page != Page::General {
                        ui.add_space(metrics::SPACE_8);
                    }
                    let (r, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), metrics::SPACE_16),
                        Sense::hover(),
                    );
                    paint(
                        ui,
                        r.left_center() + vec2(metrics::SPACE_8, 0.0),
                        egui::Align2::LEFT_CENTER,
                        group,
                        metrics::caption(),
                        t.text_dim,
                    );
                }
                let on = st.page == page;
                let (r, resp) = ui
                    .allocate_exact_size(vec2(ui.available_width(), metrics::ROW), Sense::click());
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::accesskit::Role::Tab, true, on, page.name())
                });
                let fill = if on {
                    t.accent_layout.gamma_multiply(0.2)
                } else if resp.hovered() {
                    t.surface
                } else {
                    Color32::TRANSPARENT
                };
                ui.painter().rect_filled(r, t.ribbon_radius, fill);
                if on {
                    ui.painter().rect_filled(
                        Rect::from_min_size(r.min, vec2(2.0, r.height())),
                        0.0,
                        t.accent_layout,
                    );
                }
                let color = if on { t.text } else { t.text_dim };
                let icon = Rect::from_center_size(
                    pos2(
                        r.left() + metrics::SPACE_8 + metrics::ICON_COMPACT / 2.0,
                        r.center().y,
                    ),
                    egui::Vec2::splat(metrics::ICON_COMPACT),
                );
                let tint = if on { t.icon_accent } else { t.text_dim };
                icon_image(ui, page.icon(), metrics::ICON_COMPACT, tint).paint_at(ui, icon);
                paint(
                    ui,
                    pos2(icon.right() + metrics::SPACE_8, r.center().y),
                    egui::Align2::LEFT_CENTER,
                    page.name(),
                    if on {
                        metrics::section_title()
                    } else {
                        fonts::medium(metrics::TEXT_SECTION)
                    },
                    color,
                );
                super::groups::card(&resp, page.name(), page.purpose(), None, true);
                if resp.clicked() {
                    st.page = page;
                    st.search.clear();
                }
            }
        },
    );
}

/// Restore page defaults on the left; Cancel, Apply and OK on the right.
/// Between them stands why the last store `failed`.
#[allow(clippy::too_many_arguments)]
fn footer_ui(
    ui: &mut Ui,
    rect: Rect,
    page: Page,
    draft: &Preferences,
    dirty: bool,
    checking: bool,
    failed: Option<&str>,
    t: &Tokens,
) -> Option<Footer> {
    let mut out = None;
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(PAD, 0.0)))
            .layout(Layout::left_to_right(Align::Center)),
        |ui| {
            let can_restore = page != Page::Shortcuts && page_differs(page, draft);
            let why = match page {
                Page::Shortcuts => {
                    "Shortcuts cannot be changed yet, so there is nothing to restore."
                }
                Page::Handwriting => {
                    "The list of your handwritings has no defaults, so there is nothing to restore."
                }
                _ => "This page already shows the defaults.",
            };
            let r = ui.add_enabled(can_restore, egui::Button::new("Restore page defaults"));
            let card = if page == Page::General {
                RESTORE_GENERAL
            } else {
                RESTORE
            };
            super::groups::card(
                &r,
                "Restore page defaults",
                card,
                (!can_restore).then_some(why),
                false,
            );
            if r.clicked() {
                out = Some(Footer::Restore);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (fill, ink) = t.prepare_button();
                let ok = ui.add_enabled(
                    !checking,
                    egui::Button::new(RichText::new("OK").color(ink).strong())
                        .fill(fill)
                        .min_size(vec2(metrics::BUTTON_MIN_W, 0.0)),
                );
                super::groups::card(
                    &ok,
                    "OK",
                    "Store your changes and close Settings.",
                    checking.then_some(hand::OK_WAITS),
                    false,
                );
                if calc::click(ui, &ok) {
                    out = Some(Footer::Ok);
                }
                let apply = ui.add_enabled(dirty, egui::Button::new("Apply"));
                let apply_why = "Nothing to store yet. Change a setting first.";
                super::groups::card(
                    &apply,
                    "Apply",
                    "Store your changes and keep Settings open.",
                    (!dirty).then_some(apply_why),
                    false,
                );
                if calc::click(ui, &apply) {
                    out = Some(Footer::Apply);
                }
                let cancel = ui.button("Cancel");
                super::groups::card(
                    &cancel,
                    "Cancel",
                    "Close Settings and drop the changes you did not apply.",
                    None,
                    false,
                );
                if cancel.clicked() {
                    out = Some(Footer::Cancel);
                }
                if let Some(why) = failed {
                    let line = not_saved(why);
                    let mut job = egui::text::LayoutJob::simple(
                        line,
                        metrics::secondary(),
                        t.warn_text,
                        ui.available_width() - metrics::SPACE_8,
                    );
                    job.wrap.max_rows = 2;
                    let r = ui.add(egui::Label::new(job).wrap().sense(Sense::hover()));
                    let card = super::groups::with_note(NOT_SAVED_CARD, &format!("\n\n{why}"));
                    super::groups::card(&r, NOT_SAVED_TITLE, &card, None, true);
                }
            });
        },
    );
    out
}

// ---------------------------------------------------------------- pages

/// What a preference page draws with.
pub(super) struct Cx<'a> {
    pub(super) t: &'a Tokens,
    page: Page,
    lit: Option<&'static str>,
    scroll_to: &'a mut Option<&'static str>,
    collapsed: &'a mut BTreeSet<String>,
    /// The person changed something that waits for Apply or OK.
    dirty: bool,
    /// [`SettingsState::agents_off`].
    agents_off: bool,
    /// [`SettingsState::blades_left`], and not staged yet.
    blades_left: bool,
    /// [`SettingsState::ask_blades`].
    ask_blades: &'a mut bool,
}

#[allow(clippy::too_many_arguments)]
fn page_ui(
    ui: &mut Ui,
    st: &mut SettingsState,
    draft: &mut Preferences,
    choices: &profiles_window::Choices,
    env: &mut hand::Env<'_>,
    lit: Option<&'static str>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let page = st.page;
    // The title is painted, so the sidebar tab keeps the only node with
    // the page's name.
    let (r, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), metrics::CONTROL), Sense::hover());
    paint(
        ui,
        r.left_center(),
        egui::Align2::LEFT_CENTER,
        page.name(),
        metrics::title(),
        t.text,
    );
    ui.add(egui::Label::new(RichText::new(page.purpose()).color(t.text_dim)).wrap());
    ui.add_space(metrics::SPACE_8);
    let base = st.base.as_ref();
    // A permission that only waits to be stored is no change of the person:
    // it stays off without this window, too.
    let waits = |f: &str| f == "allow_agent_cuts" && st.agents_off && !draft.allow_agent_cuts;
    let dirty =
        st.ask_blades || base.is_some_and(|b| fields().any(|f| differs(f, draft, b) && !waits(f)));
    let mut cx = Cx {
        dirty,
        agents_off: st.agents_off,
        blades_left: st.blades_left && !st.ask_blades,
        ask_blades: &mut st.ask_blades,
        t,
        page,
        lit,
        scroll_to: &mut st.scroll_to,
        collapsed: &mut st.collapsed,
    };
    let room = ui.available_height();
    egui::ScrollArea::vertical()
        .id_salt(("flatcraft-settings-page", page))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Rows carry their own room: a control is CONTROL tall and
            // two rows are ROW apart, as in the side panels.
            super::inspector::blocks::panel_spacing(ui);
            match page {
                Page::General => general(ui, &mut cx, draft),
                Page::Appearance => appearance(ui, &mut cx, draft),
                Page::Panels => panels(ui, &mut cx, draft),
                Page::Cutting => cutting(ui, &mut cx, draft, choices, actions),
                Page::Handwriting => {
                    hand::page(ui, &mut cx, &mut st.handwriting, draft, env, room, actions)
                }
                Page::Agents => agents(ui, &mut cx, draft),
                _ => shortcuts(ui, &mut cx),
            }
        });
}

/// A section: an uppercase heading with a rule, folded with its chevron.
fn section(ui: &mut Ui, cx: &mut Cx<'_>, title: &str, add: impl FnOnce(&mut Ui, &mut Cx<'_>)) {
    let key = format!("{}/{title}", cx.page.name());
    let open = !cx.collapsed.contains(&key);
    let t = cx.t;
    let (rect, resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), metrics::SECTION_HEADER),
        Sense::click(),
    );
    let name = format!("{title} section");
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
    ui.ctx()
        .accesskit_node_builder(resp.id, |n| n.set_expanded(open));
    let chevron = Rect::from_min_size(
        pos2(rect.left(), rect.center().y - metrics::ICON_SMALL / 2.0),
        egui::Vec2::splat(metrics::ICON_SMALL),
    );
    let icon = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let ink = if resp.hovered() { t.text } else { t.text_dim };
    icon_image(ui, icon, metrics::ICON_SMALL, ink).paint_at(ui, chevron);
    let text = paint(
        ui,
        pos2(chevron.right() + metrics::SPACE_4, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &title.to_uppercase(),
        metrics::caption(),
        ink,
    );
    ui.painter().hline(
        (text.right() + metrics::SPACE_8)..=rect.right(),
        rect.center().y,
        egui::Stroke::new(1.0, t.border),
    );
    let what = if open {
        "Click to fold this section away."
    } else {
        "Click to show this section again."
    };
    super::groups::card(&resp, title, what, None, false);
    if resp.clicked() {
        if open {
            cx.collapsed.insert(key);
        } else {
            cx.collapsed.remove(&key);
        }
    }
    if open {
        add(ui, cx);
    }
    ui.add_space(metrics::SPACE_8);
}

/// A row: the label with its ⓘ on the left, the control on the right. The
/// control's response gets the row's card.
fn row_ui(
    ui: &mut Ui,
    cx: &mut Cx<'_>,
    id: &'static str,
    control: impl FnOnce(&mut Ui) -> Option<Response>,
) {
    let r = row(id);
    let t = cx.t;
    let bg = ui.painter().add(egui::Shape::Noop);
    let inner = ui.horizontal_top(|ui| {
        let (lr, _) = ui.allocate_exact_size(vec2(LABEL_W, metrics::CONTROL), Sense::hover());
        let text = paint(
            ui,
            lr.left_center(),
            egui::Align2::LEFT_CENTER,
            r.label,
            egui::TextStyle::Body.resolve(ui.style()),
            t.text,
        );
        info(
            ui,
            Rect::from_center_size(
                pos2(
                    text.right() + metrics::SPACE_4 + metrics::ICON_SMALL / 2.0,
                    lr.center().y,
                ),
                egui::Vec2::splat(metrics::ICON_SMALL),
            ),
            r,
            t,
        );
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width().min(520.0));
            // Lines inside one control (a choice and its explanation).
            ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
            control(ui)
        })
        .inner
    });
    if let Some(resp) = inner.inner {
        // A number field says once that it takes a calculation.
        let text = match r.card {
            Card::Setting(s) => match s.number_kind() {
                Some(kind) => calc::with_hint(s.card(), kind),
                None => s.card().to_string(),
            },
            Card::Text(t) => t.to_string(),
        };
        super::groups::card(&resp, r.label, &text, None, false);
    }
    light(ui, cx, id, inner.response.rect, bg);
    ui.add_space(metrics::ROW_GAP);
}

/// A note on a whole section, under its rows: a little room above it, so
/// it does not read as part of the last row.
fn page_note(ui: &mut Ui, t: &Tokens, text: &str) {
    ui.add_space(metrics::SPACE_4);
    ui.add(egui::Label::new(RichText::new(text).color(t.text_dim)).wrap());
}

/// The ⓘ beside a label: hovering it shows the row's card.
fn info(ui: &mut Ui, rect: Rect, r: &Row, t: &Tokens) {
    let resp = ui.interact(
        rect,
        egui::Id::unique(("flatcraft-settings-info", r.id)),
        Sense::hover(),
    );
    let name = format!("About {}", r.label);
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &name));
    let tint = if resp.hovered() {
        t.icon_accent
    } else {
        t.text_dim
    };
    icon_image(ui, Icon::Info, metrics::ICON_SMALL, tint).paint_at(ui, rect);
    super::groups::card(&resp, r.label, r.card.text(), None, true);
}

/// Segmented buttons for a few choices, with the picked one's explanation
/// under them. Each segment is a radio button named "<name>: <option>"
/// and carries the row's card.
fn segmented<T: Copy + PartialEq>(
    ui: &mut Ui,
    t: &Tokens,
    row: &Row,
    value: &mut T,
    options: &[(T, &str, &str)],
    explain: bool,
) {
    let choices: Vec<(T, &str)> = options.iter().map(|(v, label, _)| (*v, *label)).collect();
    segments(ui, t, row.label, row.card.text(), value, &choices, None);
    if !explain {
        return;
    }
    if let Some((_, _, why)) = options.iter().find(|(v, _, _)| *v == *value) {
        ui.add(egui::Label::new(RichText::new(*why).color(t.text_dim)).wrap());
    }
}

/// The buttons of [`segmented`] alone, named "<name>: <option>", each with
/// the card `hint`; `dimmed` cannot be picked now, and why. True while one of
/// them has the keyboard focus.
pub(crate) fn segments<T: Copy + PartialEq>(
    ui: &mut Ui,
    t: &Tokens,
    name: &str,
    hint: &str,
    value: &mut T,
    options: &[(T, &str)],
    dimmed: Option<(T, &str)>,
) -> bool {
    let options: Vec<_> = options
        .iter()
        .map(|(v, label)| {
            let why = dimmed.filter(|(d, _)| d == v).map(|(_, why)| why);
            (*v, *label, hint, why)
        })
        .collect();
    let (_, focused) = segments_of(ui, t, name, value, &options, Some(name));
    focused
}

/// [`segments`] whose options each have a card of their own, titled with the
/// option: its value, its label, its card, and why it cannot be picked now.
/// Gives the response of all of them together too.
pub(crate) fn segments_with<T: Copy + PartialEq>(
    ui: &mut Ui,
    t: &Tokens,
    name: &str,
    value: &mut T,
    options: &[(T, &str, &str, Option<&str>)],
) -> (egui::Response, bool) {
    let out = segments_of(ui, t, name, value, options, None);
    out.0
        .widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::RadioGroup, true, name));
    out
}

fn segments_of<T: Copy + PartialEq>(
    ui: &mut Ui,
    t: &Tokens,
    name: &str,
    value: &mut T,
    options: &[(T, &str, &str, Option<&str>)],
    title: Option<&str>,
) -> (egui::Response, bool) {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, label, ..)| {
            ui.painter()
                .layout_no_wrap(label.to_string(), font.clone(), t.text)
                .size()
                .x
                + metrics::SPACE_24
        })
        .collect();
    let total: f32 = widths.iter().sum();
    let (rect, all) = ui.allocate_exact_size(vec2(total, metrics::CONTROL), Sense::hover());
    let mut x = rect.left();
    let mut focused = false;
    let mut ring = None;
    for (i, ((v, label, hint, why), w)) in options.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(*w, rect.height()));
        x += w;
        let why = *why;
        let sense = match why {
            Some(_) => Sense::hover(),
            None => Sense::click(),
        };
        let id = egui::Id::unique(("flatcraft-segment", name, i));
        let resp = ui.interact(r, id, sense);
        let on = *value == *v;
        let full = format!("{name}: {label}");
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::Role::RadioButton, why.is_none(), on, &full)
        });
        focused |= resp.has_focus();
        if resp.has_focus() {
            ring = Some(r);
        }
        let fill = if on {
            t.accent_layout.gamma_multiply(0.25)
        } else if resp.hovered() && why.is_none() {
            t.surface
        } else {
            Color32::TRANSPARENT
        };
        ui.painter()
            .rect_filled(r.shrink(1.0), t.ribbon_radius, fill);
        if i > 0 {
            ui.painter()
                .vline(r.left(), r.y_range(), egui::Stroke::new(1.0, t.border));
        }
        let ink = match why {
            Some(_) => ui.visuals().disable(t.text_dim),
            None if on => t.text,
            None => t.text_dim,
        };
        let f = if on {
            fonts::semibold(font.size)
        } else {
            font.clone()
        };
        paint(ui, r.center(), egui::Align2::CENTER_CENTER, label, f, ink);
        super::groups::card(&resp, title.unwrap_or(label), hint, why, false);
        if resp.clicked() {
            *value = *v;
        }
    }
    ui.painter().rect_stroke(
        rect,
        t.ribbon_radius,
        egui::Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    // The keyboard sees where it is.
    if let Some(r) = ring {
        ui.painter().rect_stroke(
            r,
            t.ribbon_radius,
            ui.visuals().selection.stroke,
            egui::StrokeKind::Inside,
        );
    }
    (all, focused)
}

/// A checkbox per hint that can be switched off, on = it shows, in two
/// groups, then Show all hints.
fn hints(ui: &mut Ui, cx: &mut Cx<'_>, d: &mut Preferences) {
    let t = *cx.t;
    let rows = ROWS
        .iter()
        .filter(|r| r.section == "Hints" && r.field.is_some());
    let mut group = "";
    for r in rows {
        let tips = super::inspector::KNOWN_TIPS.contains(&r.id);
        let (name, card) = if tips { TIPS_GROUP } else { KNOW_GROUP };
        let first = group != name;
        if first && !group.is_empty() {
            ui.add_space(metrics::SPACE_8);
        }
        group = name;
        hint_line(ui, cx, r.id, first.then_some((name, card)), |ui| {
            let mut on = !d.hidden_tips.contains(r.id);
            let c = ui.checkbox(&mut on, r.label);
            super::groups::card(&c, r.label, r.card.text(), None, false);
            if !c.changed() {
                return;
            }
            if on {
                // A folded card opens up again too.
                let folded = format!("{}.folded/", r.id);
                d.hidden_tips
                    .retain(|id| id != r.id && !id.starts_with(&folded));
            } else {
                d.hidden_tips.insert(r.id.to_string());
            }
        });
    }
    ui.add_space(metrics::SPACE_4);
    let blades_left = cx.blades_left;
    let mut asks = false;
    hint_line(ui, cx, "show_all_hints", None, |ui| {
        let off = d
            .hidden_tips
            .iter()
            .any(|id| super::inspector::hide::known(id))
            || blades_left;
        let b = ui.add_enabled(off, egui::Button::new(SHOW_ALL));
        let why = (!off).then_some(ALL_SHOWN);
        super::groups::card(&b, SHOW_ALL, SHOW_ALL_CARD, why, false);
        if b.clicked() {
            show_all(&mut d.hidden_tips);
            asks = blades_left;
        }
    });
    *cx.ask_blades |= asks;
    ui.add_space(metrics::SPACE_8);
    hint_line(ui, cx, "", None, |ui| {
        ui.add(egui::Label::new(RichText::new(WARNINGS_NOTE).color(t.text_dim)).wrap());
    });
}

/// A line of the Hints section: the group's name (with its card) in the
/// label column of its first line, the control beside it. A search jumps
/// to the line `id` and lights it.
fn hint_line(
    ui: &mut Ui,
    cx: &mut Cx<'_>,
    id: &'static str,
    group: Option<(&str, &str)>,
    control: impl FnOnce(&mut Ui),
) {
    let bg = ui.painter().add(egui::Shape::Noop);
    let inner = ui.horizontal_top(|ui| {
        let (lr, _) = ui.allocate_exact_size(vec2(LABEL_W, metrics::CONTROL), Sense::hover());
        if let Some((name, card)) = group {
            let mut label = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(lr)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let r = label.label(name);
            super::groups::card(&r, name, card, None, false);
        }
        ui.vertical(|ui| {
            ui.set_max_width(ui.available_width().min(520.0));
            control(ui);
        });
    });
    light(ui, cx, id, inner.response.rect, bg);
}

/// Lights the line `id` in `rect` and scrolls to it after a search jumped
/// there.
pub(super) fn light(
    ui: &Ui,
    cx: &mut Cx<'_>,
    id: &'static str,
    rect: Rect,
    bg: egui::layers::ShapeIdx,
) {
    let t = cx.t;
    if cx.lit == Some(id) {
        let rr = rect.expand(4.0);
        ui.painter().set(
            bg,
            egui::Shape::rect_filled(rr, t.ribbon_radius, t.accent_layout.gamma_multiply(0.12)),
        );
        ui.painter().rect_stroke(
            rr,
            t.ribbon_radius,
            egui::Stroke::new(1.5, t.accent_layout),
            egui::StrokeKind::Outside,
        );
    }
    if *cx.scroll_to == Some(id) {
        ui.scroll_to_rect(rect, Some(Align::Center));
        *cx.scroll_to = None;
    }
}

fn general(ui: &mut Ui, cx: &mut Cx<'_>, d: &mut Preferences) {
    section(ui, cx, "Hints", |ui, cx| hints(ui, cx, d));
    section(ui, cx, HOVER_CARDS, |ui, cx| {
        let t = *cx.t;
        row_ui(ui, cx, "hover_cards", |ui| {
            segmented(
                ui,
                &t,
                row("hover_cards"),
                &mut d.hover_cards,
                &[
                    (HoverCards::ShortFirst, "Short first", SHORT_FIRST_SAYS),
                    (
                        HoverCards::AlwaysFull,
                        "Always full",
                        "A card shows its full text at once.",
                    ),
                ],
                true,
            );
            None
        });
    });
    section(ui, cx, "Files", |ui, cx| {
        let t = cx.t;
        row_ui(ui, cx, "auto_reload", |ui| {
            let r = ui.checkbox(&mut d.auto_reload, "Reload changed files automatically");
            ui.add(
                egui::Label::new(
                    RichText::new(profiles_window::AUTO_RELOAD_HELP).color(t.text_dim),
                )
                .wrap(),
            );
            Some(r)
        });
    });
    section(ui, cx, "Developer", |ui, cx| {
        row_ui(ui, cx, "developer", |ui| {
            Some(ui.checkbox(&mut d.developer, super::manage_machines::DEVELOPER_SWITCH))
        });
    });
}

fn appearance(ui: &mut Ui, cx: &mut Cx<'_>, d: &mut Preferences) {
    section(ui, cx, "Theme", |ui, cx| {
        let t = *cx.t;
        row_ui(ui, cx, "theme", |ui| {
            segmented(
                ui,
                &t,
                row("theme"),
                &mut d.theme,
                &[
                    (
                        Theme::Dark,
                        "Dark",
                        "Dark panels, easy on the eyes in a dim workshop.",
                    ),
                    (Theme::Light, "Light", "Light panels for a bright room."),
                    (Theme::System, "System", profiles_window::THEME_HELP),
                ],
                true,
            );
            None
        });
    });
    section(ui, cx, "Mat", |ui, cx| {
        let t = *cx.t;
        for (id, name, colour, default) in [
            (
                "mat_color_light",
                "Mat colour, light theme",
                &mut d.mat_color_light,
                flatcraft_device::DEFAULT_MAT_COLOR_LIGHT,
            ),
            (
                "mat_color_dark",
                "Mat colour, dark theme",
                &mut d.mat_color_dark,
                flatcraft_device::DEFAULT_MAT_COLOR_DARK,
            ),
        ] {
            row_ui(ui, cx, id, |ui| {
                ui.horizontal(|ui| {
                    let r = ui.color_edit_button_srgb(colour);
                    set_name(ui, &r, name);
                    ui.label(RichText::new(profiles_window::hex(*colour)).color(t.text_dim));
                    if *colour != default {
                        ui.label(RichText::new("(changed)").color(t.text_dim));
                    }
                    Some(r)
                })
                .inner
            });
        }
        row_ui(ui, cx, "show_material_colours", |ui| {
            Some(ui.checkbox(
                &mut d.show_material_colours,
                "Fill each step's shapes with its material colour",
            ))
        });
        page_note(
            ui,
            &t,
            "A mat can still have its own colour. Pick Custom on its Mat colour row in Machines, under Mats.",
        );
    });
}

/// What the side panel choices do, once under the panel rows.
pub const PANELS_HELP: &str = "Auto opens a panel when the window is wide enough and folds it to a slim rail when it is not. Open and Collapsed keep your choice at every width; click a rail to open it for a moment.";

const PANEL_CHOICES: [(PanelUser, &str, &str); 3] = [
    (
        PanelUser::None,
        "Auto",
        "Opens when the window is wide enough and folds to a rail when it is not.",
    ),
    (PanelUser::Open, "Open", "Stays open at every window width."),
    (
        PanelUser::Collapsed,
        "Collapsed",
        "Stays folded to a slim rail. Click the rail to open it for a moment.",
    ),
];

fn panels(ui: &mut Ui, cx: &mut Cx<'_>, d: &mut Preferences) {
    section(ui, cx, "Side panels", |ui, cx| {
        let t = *cx.t;
        for (id, v) in [
            ("panel_objects", &mut d.panel_objects),
            ("panel_settings", &mut d.panel_settings),
            ("panel_cut", &mut d.panel_cut),
            ("panel_machines", &mut d.panel_machines),
            ("panel_jobs", &mut d.panel_jobs),
            ("panel_journal", &mut d.panel_journal),
            ("panel_machine_list", &mut d.panel_machine_list),
            ("panel_material_details", &mut d.panel_material_details),
        ] {
            row_ui(ui, cx, id, |ui| {
                segmented(ui, &t, row(id), v, &PANEL_CHOICES, false);
                None
            });
        }
        // One explanation for all these rows.
        page_note(ui, &t, PANELS_HELP);
    });
    section(ui, cx, "Ribbon", |ui, cx| {
        let t = *cx.t;
        row_ui(ui, cx, "ribbon_pins", |ui| {
            let n = d.ribbon_pins.len();
            let all = flatcraft_engine::prefs::RIBBON_PIN_IDS.len();
            ui.label(format!("{n} of {all} actions are pinned to the ribbon."));
            let defaults = default_ribbon_pins();
            let differs = !same_pins(&d.ribbon_pins, &defaults);
            let r = ui.add_enabled(differs, egui::Button::new("Reset pins"));
            super::groups::card(
                &r,
                "Reset pins",
                "Pins the buttons a new install shows and unpins the rest.",
                (!differs).then_some("The ribbon already shows the buttons of a new install."),
                false,
            );
            if r.clicked() {
                d.ribbon_pins = defaults;
            }
            ui.add(
                egui::Label::new(
                    RichText::new("Pin or unpin one action from its group's list on the ribbon.")
                        .color(t.text_dim),
                )
                .wrap(),
            );
            None
        });
    });
}

fn combo(ui: &mut Ui, name: &str, value: &mut String, choices: &[(String, String)]) -> Response {
    let text = choices
        .iter()
        .find(|(id, _)| id == value)
        .map_or(value.as_str(), |(_, n)| n.as_str())
        .to_string();
    let r = egui::ComboBox::from_id_salt(("flatcraft-settings", name))
        .selected_text(text)
        .width(metrics::SETTINGS_COMBO_WIDTH)
        .show_ui(ui, |ui| {
            for (id, n) in choices {
                ui.selectable_value(value, id.clone(), n);
            }
        })
        .response;
    set_name(ui, &r, name);
    r
}

fn cutting(
    ui: &mut Ui,
    cx: &mut Cx<'_>,
    d: &mut Preferences,
    choices: &profiles_window::Choices,
    actions: &mut Vec<Action>,
) {
    section(ui, cx, "New documents", |ui, cx| {
        let t = *cx.t;
        let plotters: Vec<(String, String)> = choices
            .plotters
            .iter()
            .map(|p| (p.id.clone(), p.name.clone()))
            .collect();
        row_ui(ui, cx, "default_plotter", |ui| {
            Some(combo(
                ui,
                "Default device",
                &mut d.default_plotter,
                &plotters,
            ))
        });
        row_ui(ui, cx, "default_material", |ui| {
            let text = choices
                .material_cards
                .iter()
                .find(|c| c.id == d.default_material)
                .map_or(d.default_material.as_str(), |c| c.name.as_str());
            let (r, picked) = super::materials::grouped_combo(
                ui,
                egui::IdSalt::new(("flatcraft-settings", "Default material")),
                &d.default_material,
                text,
                &choices.material_cards,
                &super::materials::Picks::default(),
                &t,
                metrics::SETTINGS_COMBO_WIDTH,
                false,
            );
            if let Some(super::materials::Pick::Material(id)) = picked {
                d.default_material = id;
            }
            set_name(ui, &r, "Default material");
            Some(r)
        });
        row_ui(ui, cx, "default_strategy", |ui| {
            segmented(
                ui,
                &t,
                row("default_strategy"),
                &mut d.default_strategy,
                &[
                    (
                        CutStrategy::Quality,
                        strategy_name(CutStrategy::Quality),
                        "Clean corners first: few blade turns, and each cut starts on the waste side.",
                    ),
                    (
                        CutStrategy::Fast,
                        strategy_name(CutStrategy::Fast),
                        "Short travel first. Good for test cuts and simple shapes.",
                    ),
                    (
                        CutStrategy::OutlinesLast,
                        strategy_name(CutStrategy::OutlinesLast),
                        "Like Quality, but every outline comes last, so the sheet holds together until the end.",
                    ),
                ],
                true,
            );
            None
        });
        page_note(
            ui,
            &t,
            "New documents start with these. An open document keeps its own.",
        );
    });
    section(ui, cx, "Arranging", |ui, cx| {
        row_ui(ui, cx, "object_distance_mm", |ui| {
            let (lo, hi) = (*SPACING_MM.start(), *SPACING_MM.end());
            let field = flatcraft_core::numexpr::Field::length().range(lo, hi);
            let spec = calc::Number::new(field).unit("mm");
            let salt = ("flatcraft-settings", OBJECT_DISTANCE);
            let (r, _) = calc::number(ui, salt, true, &mut d.object_distance_mm, &spec);
            set_name(ui, &r, OBJECT_DISTANCE);
            Some(r)
        });
    });
    section(ui, cx, "Rolls", |ui, cx| {
        row_ui(ui, cx, "roll_start_gap_mm", |ui| {
            let (lo, hi) = (*ROLL_START_GAP_MM.start(), *ROLL_START_GAP_MM.end());
            let field = flatcraft_core::numexpr::Field::length().range(lo, hi);
            let spec = calc::Number::new(field).unit("mm");
            let salt = ("flatcraft-settings", ROLL_GAP);
            let (r, _) = calc::number(ui, salt, true, &mut d.roll_start_gap_mm, &spec);
            set_name(ui, &r, ROLL_GAP);
            Some(r)
        });
    });
    section(ui, cx, "Transform", |ui, cx| {
        row_ui(ui, cx, "rotate_each", |ui| {
            Some(ui.checkbox(
                &mut d.rotate_each,
                "Turn and scale each object about its own centre",
            ))
        });
    });
    section(ui, cx, "Snapping", |ui, cx| {
        row_ui(ui, cx, "snap_distance_px", |ui| {
            let setting = Setting::SnapDistance;
            let spec = calc::Number::new(
                flatcraft_core::numexpr::Field::plain()
                    .range(*SNAP_DISTANCE_PX.start(), *SNAP_DISTANCE_PX.end()),
            )
            .unit("px");
            let (track, field, _) = calc::slider(
                ui,
                ("flatcraft-settings", "Snap distance"),
                true,
                &mut d.snap.distance_px,
                SNAP_DISTANCE_PX,
                &spec,
            );
            set_name(ui, &track, "Snap distance");
            set_name(ui, &field, "Snap distance value");
            super::groups::card(&track, "Snap distance", setting.card(), None, false);
            Some(field)
        });
    });
    section(ui, cx, "Machines", |ui, cx| {
        let dirty = cx.dirty;
        row_ui(ui, cx, "machines", |ui| {
            use super::manage_machines::{OPEN_HINT, SETTINGS_OPEN};
            // Going there closes Settings, so nothing staged may be lost.
            let why = dirty.then_some(STORE_FIRST);
            let r = ui.add_enabled(!dirty, egui::Button::new(SETTINGS_OPEN));
            super::groups::card(&r, "Machines", OPEN_HINT, why, false);
            if r.clicked() {
                actions.push(Action::ManageMachines);
            }
            None
        });
        row_ui(ui, cx, "materials", |ui| {
            use super::materials_window::text::{SETTINGS_OPEN, SETTINGS_ROW_HINT, TITLE};
            // As the button above.
            let why = dirty.then_some(STORE_FIRST);
            let r = ui.add_enabled(!dirty, egui::Button::new(SETTINGS_OPEN));
            super::groups::card(&r, TITLE, SETTINGS_ROW_HINT, why, false);
            if r.clicked() {
                actions.push(Action::OpenMaterials { select: None });
            }
            None
        });
        row_ui(ui, cx, "keyboard_start", |ui| {
            Some(ui.checkbox(&mut d.keyboard_start, KEYBOARD_START))
        });
    });
    section(ui, cx, "Jobs", |ui, cx| {
        let t = *cx.t;
        row_ui(ui, cx, "jobs_list", |ui| {
            ui.horizontal(|ui| {
                // The segments pick the kind and keep the count; the
                // number field beside them sets the count.
                let mut days = matches!(d.jobs_list, JobsListLimit::Days(_));
                segmented(
                    ui,
                    &t,
                    row("jobs_list"),
                    &mut days,
                    &[(false, "Last jobs", ""), (true, "Last days", "")],
                    false,
                );
                let mut count = d.jobs_list.count();
                let spec =
                    calc::Number::new(flatcraft_core::numexpr::Field::plain().integer().range(
                        f64::from(*JOBS_LIST_RANGE.start()),
                        f64::from(*JOBS_LIST_RANGE.end()),
                    ));
                let (field, _) = calc::number(
                    ui,
                    ("flatcraft-settings", "Recent jobs count"),
                    true,
                    &mut count,
                    &spec,
                );
                set_name(ui, &field, "Recent jobs count");
                // The count's unit follows the choice.
                ui.label(RichText::new(if days { "days" } else { "jobs" }).color(t.text_dim));
                d.jobs_list = if days {
                    JobsListLimit::Days(count)
                } else {
                    JobsListLimit::Last(count)
                }
                .clamped();
                field
            })
            .inner
            .into()
        });
        row_ui(ui, cx, "offer_save", |ui| {
            Some(ui.checkbox(&mut d.offer_save, OFFER_SAVE))
        });
    });
}

/// The Claude Code command that adds FlatCraft, with the binary path in
/// double quotes for the shell (paths with spaces work).
pub fn claude_code_command(bin: &str) -> String {
    let mut quoted = String::from('"');
    for c in bin.chars() {
        if matches!(c, '"' | '\\' | '$' | '`') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    format!("claude mcp add flatcraft -- {quoted} mcp --window")
}

/// The Claude Desktop config entry, with the binary path as a JSON string.
pub fn claude_desktop_config(bin: &str) -> String {
    let command = serde_json::to_string(bin).unwrap_or_else(|_| "\"flatcraft\"".into());
    format!(
        "{{\n  \"mcpServers\": {{\n    \"flatcraft\": {{\n      \"command\": {command},\n      \"args\": [\"mcp\", \"--window\"]\n    }}\n  }}\n}}"
    )
}

/// The path of this FlatCraft binary for the setup snippets.
fn binary_path() -> String {
    std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "/path/to/flatcraft".into())
}

fn agents(ui: &mut Ui, cx: &mut Cx<'_>, d: &mut Preferences) {
    section(ui, cx, "Agent jobs", |ui, cx| {
        let t = *cx.t;
        let off = cx.agents_off;
        row_ui(ui, cx, "allow_agent_cuts", |ui| {
            let r = ui.checkbox(&mut d.allow_agent_cuts, "Allow agents to start jobs");
            let warn = if d.allow_agent_cuts {
                t.warn_text
            } else {
                t.text_dim
            };
            ui.add(
                egui::Label::new(RichText::new(profiles_window::AGENT_CUTS_WARNING).color(warn))
                    .wrap(),
            );
            if off {
                let note = RichText::new(AGENTS_OFF_NOT_SAVED).color(t.warn_text);
                ui.add(egui::Label::new(note).wrap());
            }
            Some(r)
        });
    });
    section(ui, cx, "Connect an agent", |ui, cx| {
        let t = *cx.t;
        row_ui(ui, cx, "mcp", |ui| {
            ui.add(
                egui::Label::new(
                    "FlatCraft speaks MCP over stdio. Your agent's client starts it, so there is no server to run, no port and no token.",
                )
                .wrap(),
            );
            let bin = binary_path();
            ui.add_space(metrics::SPACE_4);
            ui.label(RichText::new("For Claude Code:").strong());
            snippet(
                ui,
                &claude_code_command(&bin),
                "Copy the Claude Code command",
                &t,
            );
            ui.label(RichText::new("For Claude Desktop, in claude_desktop_config.json:").strong());
            snippet(
                ui,
                &claude_desktop_config(&bin),
                "Copy the Claude Desktop config",
                &t,
            );
            ui.add(
                egui::Label::new(
                    RichText::new(
                        "With --window you watch the agent work. An agent can never change these settings, and a USB job it starts waits for your click unless you allow it above.",
                    )
                    .color(t.text_dim),
                )
                .wrap(),
            );
            None
        });
    });
}

/// A block of text to paste somewhere else, with a Copy button.
fn snippet(ui: &mut Ui, text: &str, copy: &str, t: &Tokens) {
    egui::Frame::new()
        .fill(t.surface)
        .corner_radius(t.ribbon_radius)
        .inner_margin(egui::Margin::same(metrics::SPACE_8 as i8))
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(text)
                        .monospace()
                        .size(metrics::TEXT_SECONDARY),
                )
                .wrap(),
            );
        });
    let r = ui.button("Copy");
    set_name(ui, &r, copy);
    super::groups::card(
        &r,
        copy,
        "Copies the text above, so you can paste it into your agent's setup.",
        None,
        false,
    );
    if r.clicked() {
        ui.ctx().copy_text(text.to_string());
    }
}

fn shortcuts(ui: &mut Ui, cx: &mut Cx<'_>) {
    section(ui, cx, "Keyboard", |ui, cx| {
        row_ui(ui, cx, "shortcuts", |ui| {
            egui::Grid::new("flatcraft-settings-shortcuts")
                .num_columns(2)
                .spacing([metrics::SPACE_16, metrics::SPACE_4])
                .show(ui, |ui| {
                    for s in help::SHORTCUTS.iter().filter(|s| s.here()) {
                        ui.label(RichText::new(s.keys()).monospace());
                        ui.add(egui::Label::new(s.what).wrap());
                        ui.end_row();
                    }
                });
            None
        });
    });
    section(ui, cx, "Calculations", |ui, cx| {
        row_ui(ui, cx, "calculations", |ui| {
            ui.vertical(|ui| {
                ui.add(egui::Label::new(help::CALC_INTRO).wrap());
                egui::Grid::new("flatcraft-settings-calculations")
                    .num_columns(2)
                    .spacing([metrics::SPACE_16, metrics::SPACE_4])
                    .show(ui, |ui| {
                        for (typed, what) in help::CALC_EXAMPLES {
                            ui.label(RichText::new(typed).monospace());
                            ui.add(egui::Label::new(what).wrap());
                            ui.end_row();
                        }
                    });
            });
            None
        });
    });
}

/// The search results in place of the page.
fn results(ui: &mut Ui, st: &mut SettingsState, now: Instant, t: &Tokens) {
    let hits = search(&st.search);
    let (r, _) =
        ui.allocate_exact_size(vec2(ui.available_width(), metrics::CONTROL), Sense::hover());
    paint(
        ui,
        r.left_center(),
        egui::Align2::LEFT_CENTER,
        "Search results",
        metrics::title(),
        t.text,
    );
    if hits.is_empty() {
        ui.label(
            RichText::new("Nothing found. Try another word, like theme, blade or folder.")
                .color(t.text_dim),
        );
        return;
    }
    ui.add_space(metrics::SPACE_4);
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt("flatcraft-settings-results")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for hit in hits {
                let name = format!("{} ({})", hit.label, hit.page.name());
                let (rect, resp) = ui.allocate_exact_size(
                    vec2(ui.available_width(), metrics::ROW + metrics::SPACE_16),
                    Sense::click(),
                );
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &name));
                if resp.hovered() {
                    ui.painter().rect_filled(rect, t.ribbon_radius, t.surface);
                }
                paint(
                    ui,
                    rect.left_top() + vec2(metrics::SPACE_8, metrics::SPACE_4),
                    egui::Align2::LEFT_TOP,
                    hit.label,
                    metrics::section_title(),
                    t.text,
                );
                paint(
                    ui,
                    rect.left_top() + vec2(metrics::SPACE_8, metrics::SPACE_24),
                    egui::Align2::LEFT_TOP,
                    &format!("{} > {}", hit.page.name(), hit.section),
                    fonts::medium(metrics::TEXT_SMALL),
                    t.text_dim,
                );
                super::groups::card(&resp, hit.label, hit.card.text(), None, true);
                if resp.clicked() {
                    picked = Some(hit);
                }
            }
        });
    if let Some(hit) = picked {
        st.jump(hit, now);
    }
}

#[cfg(test)]
mod tests {
    use flatcraft_engine::handwriting::hands;

    use super::*;

    #[test]
    fn a_failed_store_says_why_in_plain_words() {
        use std::io::{Error, ErrorKind};
        for (kind, plain) in [
            (ErrorKind::PermissionDenied, "FlatCraft may not write there"),
            (ErrorKind::StorageFull, "The disk is full"),
            (ErrorKind::QuotaExceeded, "The disk is full"),
            (ErrorKind::ReadOnlyFilesystem, "The disk is write protected"),
            (ErrorKind::NotFound, "Its folder is not there any more"),
        ] {
            let system = Error::from(kind).to_string();
            let line = not_saved(&store_failed(&kind.into()));
            assert!(
                line.ends_with(&format!("again. {plain}: {system}")),
                "{line}"
            );
        }
        assert_eq!(store_failed(&Error::other("odd")), "odd");
    }

    fn own_hand() -> flatcraft_engine::prefs::HandwritingPrefs {
        let id = hands::HandId::parse("0123456789ab");
        let hand = hands::Hand {
            id: id.clone().unwrap(),
            name: "mine".into(),
            passed: 37,
            tries: 40,
            sample: None,
            letters_from: "mine".into(),
            model: None,
        };
        flatcraft_engine::prefs::HandwritingPrefs {
            last: id,
            hands: vec![hand],
        }
    }

    /// Every key of the preferences file, from the defaults with every
    /// optional field set.
    fn pref_keys() -> Vec<String> {
        let p = Preferences {
            handwriting: own_hand(),
            ..Preferences::default()
        };
        let table: toml::Table = toml::from_str(&toml::to_string(&p).unwrap()).unwrap();
        table.keys().cloned().collect()
    }

    #[test]
    fn every_preference_has_a_row() {
        let rows: Vec<&str> = fields().collect();
        for key in pref_keys() {
            // The recent projects list and its details are history, not
            // settings; the open panel sections are where the person left
            // the panels, changed by a click on them; the tool card values
            // are what the cards last ran with, kept by the cards themselves;
            // the snapping switches are kept by the ribbon; the last save
            // folder is where a save went (history); the pins' version says
            // which new buttons they have seen; the gap and the turning of
            // the cut list stand at the foot of the Jobs panel.
            if matches!(
                key.as_str(),
                "recent_projects"
                    | "recent_details"
                    | "panel_sections"
                    | "tool_cards"
                    | "last_save_folder"
                    | "ribbon_pins_version"
                    | "cut_list_gap_mm"
                    | "cut_list_turn"
            ) {
                continue;
            }
            assert!(rows.contains(&key.as_str()), "no settings row for {key}");
        }
        for f in &rows {
            assert!(pref_keys().iter().any(|k| k == f), "{f} is no preference");
        }
    }

    #[test]
    fn pins_in_another_order_are_the_same_pins() {
        let mut d = Preferences::default();
        d.ribbon_pins.reverse();
        assert!(!differs("ribbon_pins", &d, &Preferences::default()));
        // Reset on the Panels page stays dimmed.
        assert!(!page_differs(Page::Panels, &d));
        d.ribbon_pins.pop();
        assert!(differs("ribbon_pins", &d, &Preferences::default()));
    }

    #[test]
    fn copy_field_knows_every_row() {
        let def = Preferences::default();
        let other = Preferences {
            allow_agent_cuts: true,
            default_plotter: "x".into(),
            default_material: "y".into(),
            theme: Theme::Light,
            recent_projects: Vec::new(),
            developer: true,
            keyboard_start: true,
            auto_reload: true,
            rotate_each: true,
            show_material_colours: false,
            ribbon_pins: Vec::new(),
            ribbon_pins_version: 1,
            tool_cards: Default::default(),
            panel_objects: PanelUser::Open,
            panel_settings: PanelUser::Collapsed,
            panel_cut: PanelUser::Open,
            panel_machines: PanelUser::Collapsed,
            panel_jobs: PanelUser::Open,
            panel_journal: PanelUser::Collapsed,
            panel_machine_list: PanelUser::Open,
            panel_material_details: PanelUser::Open,
            default_strategy: CutStrategy::Fast,
            recent_details: Vec::new(),
            panel_sections: Default::default(),
            hidden_tips: ["x".to_string()].into(),
            hover_cards: HoverCards::AlwaysFull,
            mat_color_light: [1, 2, 3],
            mat_color_dark: [4, 5, 6],
            snap: flatcraft_engine::prefs::SnapPrefs {
                distance_px: 12.0,
                ..Default::default()
            },
            jobs_list: JobsListLimit::Days(30),
            offer_save: false,
            last_save_folder: None,
            roll_start_gap_mm: 12.0,
            object_distance_mm: 12.0,
            cut_list_gap_mm: Some(12.0),
            cut_list_turn: false,
            handwriting: own_hand(),
        };
        for f in fields() {
            assert!(differs(f, &other, &def), "{f} is not copied");
        }
    }

    #[test]
    fn rows_have_plain_cards() {
        let mut ids = BTreeSet::new();
        for r in ROWS {
            assert!(ids.insert(r.id), "{} twice", r.id);
            let card = r.card.text();
            assert!(!card.is_empty(), "{}", r.id);
            assert!(card.ends_with('.'), "{}: {card}", r.id);
            assert!(card.starts_with(char::is_uppercase), "{}: {card}", r.id);
            for text in [card, r.label, r.section, r.page.purpose()] {
                assert!(!text.contains('\u{2014}'), "{}: em-dash", r.id);
            }
        }
        for p in Page::ALL {
            assert!(p.purpose().ends_with('.'));
        }
    }

    /// Another window added a hand while this one was open.
    #[test]
    fn merge_keeps_the_hand_of_another_window() {
        let base = Preferences::default();
        let mut draft = base.clone();
        draft.handwriting = own_hand();
        let mut stored = base.clone();
        let theirs = hands::Hand {
            id: hands::HandId::parse("ba9876543210").unwrap(),
            ..own_hand().hands[0].clone()
        };
        stored.handwriting.add(theirs);
        merge(&draft, &base, &mut stored);
        let names: Vec<&str> = (stored.handwriting.hands.iter())
            .map(|h| &*h.name)
            .collect();
        assert_eq!(names, ["mine", "mine 2"]);
        assert_eq!(stored.handwriting.last, draft.handwriting.last);
        // Restore page defaults leaves the list alone.
        let list = stored.handwriting.clone();
        assert!(!page_differs(Page::Handwriting, &stored));
        restore_page(Page::Handwriting, &mut stored);
        assert_eq!(stored.handwriting, list);
    }

    #[test]
    fn merge_writes_only_what_the_draft_changed() {
        let base = Preferences::default();
        let mut draft = base.clone();
        draft.theme = Theme::Light;
        // Someone else stored another field meanwhile.
        let mut stored = base.clone();
        stored.auto_reload = true;
        merge(&draft, &base, &mut stored);
        assert_eq!(stored.theme, Theme::Light);
        assert!(stored.auto_reload);
    }

    #[test]
    fn search_finds_by_label_and_by_card() {
        assert_eq!(search("theme")[0].id, "theme");
        assert_eq!(search("voltron")[0].id, "rotate_each");
        assert_eq!(search("trust")[0].id, "allow_agent_cuts");
        assert!(search("").is_empty());
        assert!(search("zzzz").is_empty());
    }

    #[test]
    fn restore_touches_only_its_page() {
        let mut d = Preferences {
            theme: Theme::Light,
            auto_reload: true,
            ..Preferences::default()
        };
        restore_page(Page::Appearance, &mut d);
        assert_eq!(d.theme, Theme::System);
        assert!(d.auto_reload);
    }

    #[test]
    fn setup_snippets_quote_a_path_with_spaces() {
        let bin = "/Applications/Flat Craft.app/Contents/MacOS/flatcraft";
        assert_eq!(
            claude_code_command(bin),
            "claude mcp add flatcraft -- \"/Applications/Flat Craft.app/Contents/MacOS/flatcraft\" mcp --window"
        );
        assert_eq!(
            claude_code_command("/a/\"$x\""),
            "claude mcp add flatcraft -- \"/a/\\\"\\$x\\\"\" mcp --window"
        );
        let json: serde_json::Value = serde_json::from_str(&claude_desktop_config(bin)).unwrap();
        assert_eq!(json["mcpServers"]["flatcraft"]["command"], bin);
        let windows = r"C:\Program Files\FlatCraft\flatcraft.exe";
        let json: serde_json::Value =
            serde_json::from_str(&claude_desktop_config(windows)).unwrap();
        assert_eq!(json["mcpServers"]["flatcraft"]["command"], windows);
    }

    #[test]
    fn the_window_fits_small_screens() {
        let s = window_size(vec2(900.0, 600.0));
        assert!(s.x <= 900.0 - 2.0 * MARGIN && s.y <= 600.0 - 2.0 * MARGIN);
        assert_eq!(window_size(vec2(1920.0, 1200.0)), vec2(1040.0, 760.0));
    }
}
