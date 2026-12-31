//! Draws the bar of the Prepare workspace (`Workspace::Prepare`).
//!
//! The Prepare bar: the Prepare workspace's row of settings, drawn like the
//! Layout ribbon (groups with footers, folding Full -> Icons -> Tile) in
//! the place the ribbon takes in Layout.
//!
//! - Machine: the machine the job goes to (yours, a Simulator, or a kind
//!   to add) and the mat.
//! - Material: the material, its speed, force and passes (with the change
//!   dot against the material and a reset in the field's card), and the
//!   blade depth for plotters whose blade is set by hand.
//! - Mirror: how the cut is mirrored for material cut from the back
//!   (Off, the whole layout, each group in place).
//! - Cut order: the cut strategy.
//! - Weeding: the weed box and the weed lines (with the change dot against
//!   the defaults).
//! - Show: what the canvas draws of the planned cut.
//!
//! Each group's footer opens a list of the values used less often: where
//! the job goes (Machine), the material's other values and "Edit
//! material..." (Material), the strategy comparison (Cut order), the box
//! margin, one box per object and the line spacing (Weeding), the Show
//! switches with their names (Show). Every value writes through the same
//! registry commands as Layout's Job panel, one undo step each.

use egui::containers::menu::{MenuState, SubMenu, SubMenuButton};
use egui::{Id, Response, RichText, Ui};
use flatcraft_core::document::{CutStrategy, Mirror, WeedLines, WeedSettings};
use flatcraft_core::numexpr::{Field, Kind};
use flatcraft_device::{PlotterProfile, PresetInfo, Protocol, TransportSpec};
use flatcraft_engine::jobs::JobRunner;
use flatcraft_engine::machine_preset::{PRESET_BUSY, PRESET_MARKED};
use flatcraft_engine::machines::{self, Machine, MachineId, SaveTo};
use flatcraft_engine::materials::{force_of, speed_of};
use flatcraft_engine::session::Session;
use flatcraft_engine::start::{MAX_START_GAP_MM, Stay, wanted};
use serde_json::json;
use std::borrow::Cow;
use std::collections::HashSet;
use std::path::PathBuf;

use super::calc::{self, Number};
use super::collapse::{self, Fold, Group, Mode};
use super::cut::{CutState, StartDrag, fit_text};
use super::groups;
use super::icons::Icon;
use super::inspector::blocks::SourceValue;
use super::inspector::{blocks, job};
use super::manage_machines::keep_in_view;
use super::metrics::{
    self, COMPACT_HEIGHT, CUT_ROW, CUT_TOOLS_ROW, GROUP_GAP, RIBBON_PAD, SIZE_GRID_GAP,
};
use super::prepare::{PrepareState, Snapshot};
use super::settings::{WEED_LINES_HINTS, set_name, weed_lines_name};
use super::settings_window::strategy_name;
use super::theme::Tokens;
use super::tools::Setting;
use super::{Action, materials};

/// The width of a combo box of the bar (plotter, mat, material, cut order).
pub const COMBO_W: f32 = 168.0;
/// The same while its group is icon-only.
pub const COMBO_NARROW: f32 = 112.0;
/// The width of a footer list.
pub const LIST_W: f32 = 296.0;
/// The widest value a number field shows as wide as it is.
const WIDEST_NUMBER: &str = "000";

/// What the bar draws with and works on.
pub struct BarCx<'a> {
    pub cut: &'a mut CutState,
    pub prepare: &'a mut PrepareState,
    pub snap: &'a Snapshot,
    pub show_debug: &'a mut bool,
    pub actions: &'a mut Vec<Action>,
}

impl BarCx<'_> {
    fn run(&mut self, cmd: &'static str, params: serde_json::Value) {
        self.actions
            .push(Action::run(self.snap.doc_id, cmd, params));
    }
}

/// The groups of the bar, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BarGroup {
    Machine,
    Material,
    Mirror,
    CutOrder,
    Weeding,
    Show,
}

/// The groups in the bar's order.
pub const GROUPS: [BarGroup; 6] = [
    BarGroup::Machine,
    BarGroup::Material,
    BarGroup::Mirror,
    BarGroup::CutOrder,
    BarGroup::Weeding,
    BarGroup::Show,
];

impl BarGroup {
    pub fn title(self) -> &'static str {
        match self {
            BarGroup::Machine => "Machine",
            BarGroup::Material => "Material",
            BarGroup::Mirror => "Mirror",
            BarGroup::CutOrder => "Cut order",
            BarGroup::Weeding => "Weeding",
            BarGroup::Show => "Show",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            BarGroup::Machine => Icon::Plotter,
            BarGroup::Material => Icon::Layers,
            BarGroup::Mirror => Icon::Mirror,
            BarGroup::CutOrder => Icon::RouteTravel,
            BarGroup::Weeding => WEED_BOX_ICON,
            BarGroup::Show => Icon::Eye,
        }
    }

    /// The card of the group's footer and of its tile.
    pub fn card(self) -> Cow<'static, str> {
        let text = match self {
            BarGroup::Machine => {
                "The machine this job goes to and the mat the material sits on. A click shows where the job goes."
            }
            BarGroup::Material => {
                "What you cut and how hard: the material, its speed, force and passes.\nA click shows the material's other values (blade depth, overcut, track enhancing, corner mode), its tips and your last cut with it."
            }
            BarGroup::Mirror => MIRROR_CARD,
            BarGroup::CutOrder => {
                "In which order the shapes are cut. A click compares the orders side by side in the simulation."
            }
            BarGroup::Weeding => {
                let click = "A click shows all values.";
                return groups::with_more(super::settings::WEEDING_HINT, click).into();
            }
            BarGroup::Show => {
                "What the mat shows of the planned cut. It changes nothing in the cut itself. A click shows the same switches with their names."
            }
        };
        text.into()
    }

    /// Its place in the bar's fold order: Show folds first, then Weeding,
    /// then Cut order, then Mirror, then Material; Machine is the last to
    /// go icon-only and never becomes a tile.
    fn fold(self) -> Fold {
        match self {
            BarGroup::Show => Fold {
                icons: 1,
                tile: Some(2),
            },
            BarGroup::Weeding => Fold {
                icons: 3,
                tile: Some(4),
            },
            BarGroup::CutOrder => Fold {
                icons: 5,
                tile: Some(6),
            },
            BarGroup::Mirror => Fold {
                icons: 7,
                tile: Some(8),
            },
            BarGroup::Material => Fold {
                icons: 9,
                tile: Some(11),
            },
            BarGroup::Machine => Fold {
                icons: 10,
                tile: None,
            },
        }
    }

    fn id(self) -> Id {
        Id::unique(("flatcraft-cut-bar-group", self))
    }

    fn draw(self) -> fn(&mut Ui, Mode, &mut BarCx) {
        match self {
            BarGroup::Machine => |ui, m, cx| group(ui, m, BarGroup::Machine, cx),
            BarGroup::Material => |ui, m, cx| group(ui, m, BarGroup::Material, cx),
            BarGroup::Mirror => |ui, m, cx| group(ui, m, BarGroup::Mirror, cx),
            BarGroup::CutOrder => |ui, m, cx| group(ui, m, BarGroup::CutOrder, cx),
            BarGroup::Weeding => |ui, m, cx| group(ui, m, BarGroup::Weeding, cx),
            BarGroup::Show => |ui, m, cx| group(ui, m, BarGroup::Show, cx),
        }
    }
}

/// The place of `g` in the bar's fold order.
pub fn fold_of(g: BarGroup) -> Fold {
    g.fold()
}

/// The id of the bar, for [`collapse::level`].
pub fn bar_id() -> Id {
    Id::unique("flatcraft-cut-bar")
}

/// The accessible name of the footer button of `g`.
pub fn footer_name(g: BarGroup) -> String {
    format!("{} list", g.title())
}

/// The hover card of the Debug panel switch.
pub const DEBUG_CARD: &str = "For the curious: what the app planned and what goes to the plotter. You do not need it to cut.";

/// Draws the bar: a panel as tall as the workspace tile with the groups,
/// and the Debug panel switch at the right, icon-only (its name and
/// [`DEBUG_CARD`] are its hover card), a tool for developers that should not take the groups'
/// room. The switch is drawn first, so the groups get the room that is
/// left.
pub fn show(ui: &mut Ui, cx: &mut BarCx) {
    super::theme::tight(ui.style_mut());
    super::theme::cut_selection(ui.visuals_mut());
    let t = Tokens::of(ui.visuals());
    let mut full = ui.available_rect_before_wrap();
    full.set_height(metrics::TILE_HEIGHT);
    ui.painter().rect(
        full,
        t.ribbon_radius,
        t.panel,
        egui::Stroke::new(metrics::HAIRLINE, t.border),
        egui::StrokeKind::Inside,
    );
    let inner = full.shrink2(RIBBON_PAD);
    let row = egui::Rect::from_min_size(inner.min, egui::vec2(inner.width(), CUT_ROW));
    let debug = ui
        .scope_builder(
            egui::UiBuilder::new()
                .max_rect(row)
                .layout(egui::Layout::right_to_left(egui::Align::Center)),
            |ui| {
                super::ribbon::toggle(
                    ui,
                    Mode::Icons,
                    Icon::Debug,
                    "Debug panel",
                    DEBUG_CARD,
                    cx.show_debug,
                );
            },
        )
        .response
        .rect;
    ui.spacing_mut().item_spacing.x = metrics::BUTTON_GAP;
    let gap = ui.spacing().item_spacing.x;
    let mut rest = inner;
    rest.set_right((debug.left() - gap).max(inner.left()));
    let sig = signature(cx.snap);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rest)
            .layout(egui::Layout::left_to_right(egui::Align::Min)),
        |ui| {
            let groups: Vec<Group<BarCx>> = GROUPS
                .iter()
                .map(|g| Group {
                    title: g.title(),
                    keep: g.fold().tile.is_none(),
                    tile: g
                        .fold()
                        .tile
                        .is_some()
                        .then(|| groups::tile_width(ui, g.title())),
                    draw: g.draw(),
                    fold: Some(g.fold()),
                })
                .collect();
            collapse::show(ui, bar_id(), sig, CUT_TOOLS_ROW, &groups, cx);
        },
    );
    ui.advance_cursor_after_rect(full);
}

/// What the widths of the groups depend on, besides the window: whether
/// the Blade line shows, and its text.
fn signature(snap: &Snapshot) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    blade_text(snap).hash(&mut h);
    h.finish()
}

/// A group: its fields in a row [`CUT_ROW`] tall with its footer button
/// under them, or only its tile. The footer and the tile open the
/// group's list.
fn group(ui: &mut Ui, mode: Mode, g: BarGroup, cx: &mut BarCx) {
    if matches!(mode, Mode::Collapsed | Mode::List) {
        let resp = groups::tile_of(ui, g.id(), g.icon(), g.title(), CUT_TOOLS_ROW);
        groups::card(&resp, g.title(), &card_of(g, cx.snap), None, false);
        list_popup(&resp, |ui| {
            super::theme::cut_selection(ui.visuals_mut());
            fields(ui, Mode::List, g, cx);
            // Show's list is its switches, shown already.
            if g != BarGroup::Show {
                ui.separator();
                footer_list(ui, g, cx);
            }
        });
        return;
    }
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = GROUP_GAP;
        let top = ui
            .allocate_ui_with_layout(
                egui::vec2(ui.available_width(), CUT_ROW),
                egui::Layout::left_to_right(egui::Align::Min),
                |ui| {
                    ui.set_min_height(CUT_ROW);
                    fields(ui, mode, g, cx);
                },
            )
            .response
            .rect;
        let resp = groups::footer_button(ui, g.id(), footer_title(g, cx.snap), top.width());
        set_name(ui, &resp, &footer_name(g));
        groups::card(&resp, g.title(), &card_of(g, cx.snap), None, false);
        list_popup(&resp, |ui| {
            super::theme::cut_selection(ui.visuals_mut());
            footer_list(ui, g, cx);
        });
    });
}

/// What a group's footer says: its title, or for Mirror while the
/// question is open, [`CHOOSE_ONE`].
fn footer_title(g: BarGroup, snap: &Snapshot) -> &'static str {
    if g == BarGroup::Mirror && snap.mirror.asks() {
        CHOOSE_ONE
    } else {
        g.title()
    }
}

/// The list a footer or a tile opens: it stays open while its values are
/// changed, also when a combo box in it opens over it and a value is
/// picked there, and closes on a click on the window outside it, on its
/// footer again, or Escape. Its open state is its own, not egui's one
/// open popup, so a combo box inside it does not close it.
pub(crate) fn list_popup(resp: &Response, add: impl FnOnce(&mut Ui)) {
    let id = resp.id.with("list-open");
    let ctx = resp.ctx.clone();
    let mut open: bool = ctx.data(|d| d.get_temp(id)).unwrap_or(false);
    let was_open = open;
    if resp.clicked() {
        open = !open;
    }
    let shown = egui::Popup::menu(resp)
        .open_bool(&mut open)
        .style(super::theme::tight_menu)
        // Not justified as egui's menus are: texts would be stretched.
        .layout(egui::Layout::top_down(egui::Align::Min))
        .close_behavior(egui::PopupCloseBehavior::IgnoreClicks)
        .show(|ui| {
            ui.set_width(LIST_W);
            add(ui);
        });
    // A click on the window outside the list closes it; a click in a
    // popup over it (a combo box's list, a card) does not.
    if was_open
        && open
        && !resp.clicked()
        && let Some(list) = shown.map(|s| s.response.rect)
    {
        let outside = ctx.input(|i| {
            i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|p| !list.contains(p))
        });
        let on_window = ctx
            .input(|i| i.pointer.interact_pos())
            .and_then(|p| ctx.layer_id_at(p))
            .is_none_or(|l| matches!(l.order, egui::Order::Background | egui::Order::Middle));
        if outside && on_window {
            open = false;
        }
    }
    ctx.data_mut(|d| d.insert_temp(id, open));
    if open {
        let pass = ctx.cumulative_pass_nr();
        ctx.data_mut(|d| d.insert_temp(list_open_id(), pass));
    }
}

/// Where the pass a footer list was last open in is kept.
fn list_open_id() -> egui::Id {
    egui::Id::unique("flatcraft-cut-bar-list-open")
}

/// Whether a footer list (or a tile's list) is open in this pass. Their
/// open state is their own, so egui's popups do not know of them.
pub fn list_open(ctx: &egui::Context) -> bool {
    let pass = ctx.cumulative_pass_nr();
    ctx.data(|d| d.get_temp::<u64>(list_open_id())) == Some(pass)
}

/// The fields of a group in `mode`.
fn fields(ui: &mut Ui, mode: Mode, g: BarGroup, cx: &mut BarCx) {
    match g {
        BarGroup::Machine => machine(ui, mode, cx),
        BarGroup::Material => material(ui, mode, cx),
        BarGroup::Mirror => mirror_choices(ui, mode, cx),
        BarGroup::CutOrder => order(ui, mode, cx),
        BarGroup::Weeding => weeding(ui, mode, cx),
        BarGroup::Show => show_switches(ui, mode, cx),
    }
}

/// The width of a combo box in `mode`.
fn combo_w(ui: &Ui, mode: Mode) -> f32 {
    match mode {
        Mode::Full => COMBO_W,
        Mode::List => ui.available_width().max(COMBO_W),
        Mode::Icons | Mode::Collapsed => COMBO_NARROW,
    }
}

/// A combo box `w` wide in a grid cell. A combo box grows to the room it
/// is given, and a grid gives a cell the width its column had last
/// frame, so without this a combo box would keep its Full width when its
/// group goes icon-only.
pub(crate) fn sized<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui(egui::vec2(w, ui.spacing().interact_size.y), |ui| {
        ui.set_max_width(w);
        add(ui)
    })
    .inner
}

/// A field's label: its text, dimmed when the field is, with the field's
/// card. Painted only, so its name never clashes with the field's.
pub(crate) fn label(ui: &mut Ui, text: &str, card: &str, why: Option<&str>) {
    let color = if why.is_none() {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let (rect, r) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
    ui.painter().galley(rect.left_top(), galley, color);
    groups::card(&r, text, card, why, false);
}

/// The label of the value a group's other values follow (Material),
/// in the heading size, a step above the bar's labels.
fn lead_label(ui: &mut Ui, text: &str, card: &str, why: Option<&str>) {
    let color = if why.is_none() {
        ui.visuals().text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), metrics::heading(), color);
    let (rect, r) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
    ui.painter().galley(rect.left_top(), galley, color);
    groups::card(&r, text, card, why, false);
}

/// A column of `rows` rows of the bar, [`COMPACT_HEIGHT`] each and
/// [`SIZE_GRID_GAP`] apart, in the middle of the bar's row (a grid does
/// not centre itself in a row). In a list it starts at the top.
pub(crate) fn block<R>(ui: &mut Ui, mode: Mode, rows: usize, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = SIZE_GRID_GAP.y;
        if mode != Mode::List {
            let n = rows.max(1) as f32;
            let h = n * COMPACT_HEIGHT + (n - 1.0) * SIZE_GRID_GAP.y;
            ui.add_space(((CUT_ROW - h) / 2.0).max(0.0));
        }
        add(ui)
    })
    .inner
}

/// A grid of two columns (label, field) for a group's rows, as a
/// [`block`] of two rows: a column with one row sits in the top row, like
/// the ribbon's % above the Angle.
fn grid(ui: &mut Ui, mode: Mode, id: &str, add: impl FnOnce(&mut Ui)) {
    block(ui, mode, 2, |ui| {
        egui::Grid::new(id)
            .num_columns(2)
            .min_col_width(0.0)
            .min_row_height(COMPACT_HEIGHT)
            .spacing(SIZE_GRID_GAP)
            .show(ui, add);
    });
}

/// The machine's card in the bar.
pub const MACHINE_CARD: &str = "Where this job goes: to a plotter that cuts it, into a file, or to a Simulator that plays it without cutting anything.\nThe machine's plotter sets the speed and force ranges and the mats. An export writes a file for another program's cutting software. Pick \"Add\" for a kind you have no machine of yet.";

/// The heading of the simulators in the machine list.
pub const SIMULATORS: &str = "SIMULATORS";

/// The heading of your machines in the machine list.
pub const YOUR_MACHINES: &str = "YOUR MACHINES";

/// The card of the simulators' heading.
const SIMULATORS_CARD: &str = "A simulator plays the job of the plotter it is named after. Nothing is cut and no file is written.\nIt has that plotter's ranges and settings. There is one for every plotter model among your machines.";

/// The card of the kinds to add.
pub const ADD_CARD: &str = "Kinds of machine you have none of yet. Pick one to add it and use it for this job. You can rename it later.";

/// The switch beside the Mat, only on a roll.
pub const START: &str = "Start at the origin";

/// Its card.
pub const START_CARD: &str = "Moves the whole job to the corner of the roll where the cut starts, so no material is wasted.\nYour objects in Layout stay where they are. Turn it off for a roll that is partly used. Set the origin again before the next job.";

/// The project's own distance, in the Machine group's list.
pub const START_GAP: &str = "Distance from the edge";

/// Its card; `default` is the distance of Settings ("5 mm"). Where FlatCraft
/// steers the blade, `ahead` is how far in the design lies with 0
/// ("0.28 mm").
pub fn start_gap_card(default: &str, ahead: Option<&str>) -> String {
    let zero = match ahead {
        Some(ahead) => format!(
            "With 0 the design still lies {ahead} in, as the knife holder runs a little ahead of the tip."
        ),
        None => "0 starts right at the origin.".into(),
    };
    format!(
        "How much room stays between the edge of the roll and the first cut.\nEmpty takes {default}, your default from Settings > Jobs. {zero} More room only goes along the feed."
    )
}

/// Why the distance is dimmed while the switch is off.
pub const START_GAP_OFF: &str =
    "The job is cut where Layout shows it. Turn on Start at the origin to set a distance.";

/// Added to the card when the job leaves less room than wanted.
pub fn start_gap_smaller(wanted: &str, along: &str, across: &str) -> String {
    format!(
        "No room for {wanted}: the first cut lies {along} from the start and {across} from the side."
    )
}

/// The caption over the presets of a machine in the machine list, and its
/// card.
pub const PRESETS: &str = "PLOTTER PRESET";
pub const PRESETS_CARD: &str =
    "The values FlatCraft uses for this machine. Pick another one to change it.";

/// What a screen reader says of a machine with more than one preset.
pub fn line_description(preset: &str) -> String {
    format!("Uses {preset}. Right arrow shows its presets.")
}

/// The card of a preset that a pick gives to `machine`.
pub fn pick_card(machine: &str, preset: &str) -> String {
    let machine = crate::ui::groups::kept(machine);
    let preset = crate::ui::groups::kept(preset);
    format!("{machine} works with {preset} from now on. Jobs you sent already stay as they are.")
}

/// The card of the preset `machine` uses already.
pub fn in_use_card(machine: &str) -> String {
    let machine = crate::ui::groups::kept(machine);
    format!("{machine} uses this preset now. Pick it and this job goes there.")
}

/// Machine: the machine (yours, then the simulators, then the kinds to
/// add) above the mat.
fn machine(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let snap = cx.snap;
    let w = combo_w(ui, mode);
    let mut picked = None;
    let mut mat = None;
    let mut start = false;
    grid(ui, mode, "flatcraft-cut-bar-machine", |ui| {
        label(ui, "Machine", MACHINE_CARD, None);
        picked = sized(ui, w, |ui| machine_combo(ui, snap, w));
        ui.end_row();
        let card = super::prepare::mat_card(snap);
        label(ui, "Mat", &card, None);
        mat = if snap.roll.is_some() {
            // The switch takes its room from the Mat: the group stays as wide.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
                let w = w - groups::COMPACT_SWITCH_W - metrics::SPACE_4;
                let mat = sized(ui, w, |ui| mat_combo(ui, snap, w));
                start = start_switch(ui, snap);
                mat
            })
            .inner
        } else {
            sized(ui, w, |ui| mat_combo(ui, snap, w))
        };
        ui.end_row();
    });
    if let Some(p) = picked {
        cx.actions.push(pick_action(p, snap));
    }
    if let Some(id) = mat {
        cx.run("job.set_media", json!({ "id": id }));
    }
    if start {
        cx.run(SET_START, json!({ "on": !snap.job.start_at_origin }));
    }
}

pub(super) const SET_START: &str = "job.set_start_at_origin";

/// Why the job cannot start at the origin on this machine: it writes a file
/// for another app.
fn start_why(snap: &Snapshot) -> Option<String> {
    snap.start_stay.filter(|s| *s == Stay::Export)?.why()
}

/// The switch's card, with what keeps the job where it is.
pub(super) fn start_card(snap: &Snapshot) -> String {
    match snap.start_stay {
        Some(stay @ Stay::TooLarge(large)) => {
            // By how much shows at once, what to do is the rest. The sizes
            // are in the hint of the Plan panel.
            let why = stay.why().unwrap_or_default();
            let too = why.split_once(". ").map_or(why.as_str(), |(too, _)| too);
            let card = groups::with_more(START_CARD, &large.advice());
            groups::with_note(&card, &format!("\n\n{too}."))
        }
        Some(stay @ Stay::Nothing) => {
            let why = stay.why().unwrap_or_default();
            groups::with_note(START_CARD, &format!("\n\n{why}"))
        }
        _ => START_CARD.into(),
    }
}

/// The switch beside the Mat, only its icon. Returns whether it was clicked.
fn start_switch(ui: &mut Ui, snap: &Snapshot) -> bool {
    let why = start_why(snap);
    let on = snap.job.start_at_origin;
    let r = groups::compact_switch(ui, Icon::StartAtOrigin, START, false, why.is_none(), on);
    groups::card(&r, START, &start_card(snap), why.as_deref(), false);
    r.clicked()
}

/// The Machine group's list on a roll: the switch with its name and the
/// project's own distance from the edge.
fn start_rows(ui: &mut Ui, cx: &mut BarCx) {
    let snap = cx.snap;
    let on = snap.job.start_at_origin;
    let export = start_why(snap);
    if blocks::switch_row(ui, START, &start_card(snap), on, export.as_deref()).clicked() {
        cx.run(SET_START, json!({ "on": !on }));
    }
    let mm = |v: f64| format!("{} mm", super::tools::trim_number(v));
    let default = f64::from_bits(snap.roll_gap);
    let own = snap.job.start_gap_mm;
    let ahead =
        (snap.place.start.as_ref()).and_then(|s| (s.ahead_mm > 0.0).then(|| mm(s.ahead_mm)));
    let mut card = start_gap_card(&mm(default), ahead.as_deref());
    if let Some(start) = &snap.place.start {
        let (along, across) = wanted(&snap.job, default);
        // The one of the two that did not fit.
        let short = |real: f64, wanted: f64| (real < wanted - 0.01).then_some(wanted);
        let missed = short(start.along_mm, along).or_else(|| short(start.across_mm, across));
        if let Some(missed) = missed {
            let real = start_gap_smaller(&mm(missed), &mm(start.along_mm), &mm(start.across_mm));
            card = crate::ui::groups::with_note(&card, &format!(" {real}"));
        }
    }
    let card = calc::with_hint(&card, Kind::Length);
    let off = export.or_else(|| (!on).then(|| START_GAP_OFF.into()));
    let source = SourceValue {
        label: "your default".into(),
        value: mm(default),
        changed: own.is_some(),
        reset: Action::run(snap.doc_id, SET_START, json!({ "distance_mm": null })),
    };
    let mut set = None;
    // While the band on the canvas is dragged, the distance it stands at.
    let live = cx.cut.start_drag.as_ref().map(StartDrag::gap);
    let gap = live.unwrap_or(own);
    let row = blocks::row_dimmed(ui, START_GAP, &card, off.as_deref(), Some(source), |ui| {
        let mut v = gap.unwrap_or(default);
        let empty = std::cell::Cell::new(false);
        let w = ui.available_width() - job::mm_unit_width(ui) - ui.spacing().item_spacing.x;
        let spec = Number::new(Field::length().range(0.0, MAX_START_GAP_MM))
            .unit("mm")
            .width(w)
            .empty(default)
            .dim(gap.is_none());
        let salt = "flatcraft-start-gap";
        let (r, typed) = calc::number_seen(ui, salt, off.is_none(), &mut v, &spec, |n| {
            empty.set(n.is_nan());
        });
        if empty.get() {
            set = own.map(|_| None);
        } else if typed {
            set = Some(Some(v));
        }
        r
    });
    if let Some(mm) = set {
        cx.run(SET_START, json!({ "distance_mm": mm }));
    }
    cx.actions.extend(row.reset);
}

/// What a pick in the machine list does, in the Prepare bar and on Layout's
/// Job card alike: a machine or a simulator becomes where the job goes
/// ([`Action::PickMachine`]), a kind to add adds a machine of it.
pub fn pick_action(picked: Picked, snap: &Snapshot) -> Action {
    match picked {
        Picked::Machine(m) => Action::PickMachine {
            doc_id: snap.doc_id,
            machine: Some(m.id.clone()),
            plotter_id: m.profile_id.clone(),
        },
        Picked::Preset { machine, preset } => Action::PickPreset {
            doc_id: snap.doc_id,
            machine: machine.id,
            preset,
        },
        Picked::Simulator(id) => Action::PickMachine {
            doc_id: snap.doc_id,
            machine: None,
            plotter_id: id,
        },
        Picked::Add(preset_id) => Action::AddMachine {
            doc_id: snap.doc_id,
            preset_id,
        },
    }
}

/// The name of where the job goes, as the Machine list shows it: your
/// machine's own name, else the plotter preset's (a simulator).
pub fn machine_name(snap: &Snapshot) -> String {
    let simulating = snap
        .plotter
        .as_ref()
        .is_some_and(|p| p.transport == TransportSpec::Simulator);
    match (&snap.choice.machine, simulating) {
        (Some(m), false) => m.name.clone(),
        _ => snap
            .plotter
            .as_ref()
            .map_or(snap.job.plotter_id.clone(), |p| p.name.clone()),
    }
}

/// The preset the job is planned with on your machine, by its name, while it
/// is one of your own: the machine's, or for a file the design's.
fn own_preset(snap: &Snapshot) -> Option<&str> {
    let simulating = snap
        .plotter
        .as_ref()
        .is_some_and(|p| p.transport == TransportSpec::Simulator);
    snap.choice.machine.as_ref().filter(|_| !simulating)?;
    let planned = snap.choice.cut_plotter.as_ref()?;
    let info = snap.plotters.iter().find(|p| p.id == planned.id)?;
    (!info.system).then_some(info.name.as_str())
}

/// Between a machine and its preset.
const BESIDE: &str = " \u{b7} ";

/// Where the job goes, as the closed Machine list means it: the machine,
/// with its preset while that is one of your own.
pub fn machine_and_preset(snap: &Snapshot) -> String {
    let name = machine_name(snap);
    match own_preset(snap) {
        Some(preset) => format!("{name}{BESIDE}{preset}"),
        None => name,
    }
}

/// The card of the Machine combo, here and on Layout's Job card.
pub fn machine_card_now(snap: &Snapshot) -> String {
    crate::ui::groups::with_note(
        MACHINE_CARD,
        &format!(" Now: {}.", machine_and_preset(snap)),
    )
}

/// What the closed list says in a combo box `width` wide, for a machine
/// with an own preset: one whole thing instead of two halves. The preset
/// alone when its name has the machine's in it ("My Cameo 2" of "Cameo 2"),
/// both while both fit, else the machine, cut at its end when it must be.
fn closed_text(ui: &Ui, machine: &str, preset: &str, width: f32) -> String {
    // The combo's arrow, the gap before it and its padding.
    let s = ui.spacing();
    let room = width - s.icon_width - s.icon_spacing - 2.0 * s.button_padding.x;
    if names(preset, machine) {
        return fit_text(ui, preset, room);
    }
    let both = format!("{machine}{BESIDE}{preset}");
    if fit_text(ui, &both, room) == both {
        both
    } else {
        fit_text(ui, machine, room)
    }
}

/// Whether `text` has all of `name` in it, as whole words, in any case.
fn names(text: &str, name: &str) -> bool {
    let words = |t: &str| -> Vec<String> {
        t.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_lowercase)
            .collect()
    };
    let (text, name) = (words(text), words(name));
    !name.is_empty() && text.windows(name.len()).any(|w| w == name)
}

/// What the person picked in the machine list.
pub enum Picked {
    Machine(Box<Machine>),
    /// Another plotter preset for a machine, which the job goes to then.
    Preset {
        machine: Box<Machine>,
        preset: String,
    },
    /// A simulator's plotter id.
    Simulator(String),
    /// A plotter preset to add a machine of.
    Add(String),
}

/// What a machine is, for its card: the kind and where it saves.
fn machine_card(m: &Machine, snap: &Snapshot) -> String {
    let preset = snap
        .plotters
        .iter()
        .find(|p| p.id == m.profile_id)
        .map_or(m.profile_id.as_str(), |p| p.name.as_str());
    let preset = groups::kept(preset);
    let name = groups::kept(&m.name);
    let saves = match &m.saving() {
        SaveTo::Ask => " It asks where to save at every send.".to_string(),
        SaveTo::Remember(Some(p)) => format!(
            " It saves into {}.",
            crate::ui::groups::kept(&p.display().to_string())
        ),
        SaveTo::Remember(None) => String::new(),
    };
    if let Some(own) = design_preset(m, snap) {
        let own = groups::kept(own);
        let card = format!("Your machine {name}. Pick it to go back to its preset {preset}.");
        let now = format!(" This design writes its file with the plotter preset {own}.");
        return groups::with_note(&groups::with_note(&card, &now), &saves);
    }
    let card = format!("Your machine {name}. Pick it and this job goes there.");
    let now = format!(" It uses the plotter preset {preset}.");
    groups::with_note(&groups::with_note(&card, &now), &saves)
}

/// The preset of the design that machine `m` writes its file with, by its
/// name, while the job goes there and the machine's Format is another one.
fn design_preset<'a>(m: &Machine, snap: &'a Snapshot) -> Option<&'a str> {
    let choice = &snap.choice;
    choice.machine.as_ref().filter(|c| c.id == m.id)?;
    let planned = choice.cut_plotter.as_ref()?;
    (planned.id != m.profile_id).then_some(planned.name.as_str())
}

/// A section heading of the machine list, with its card.
fn heading(ui: &mut Ui, text: &str, card: &str) {
    let h = ui.label(
        RichText::new(text)
            .font(metrics::caption())
            .color(ui.visuals().weak_text_color()),
    );
    groups::card(&h, text, card, None, true);
}

/// The machine combo of the Prepare bar, named "Machine" with its card.
/// Returns what was picked.
fn machine_combo(ui: &mut Ui, snap: &Snapshot, w: f32) -> Option<Picked> {
    let (r, picked) = machine_list(ui, snap, w, "flatcraft-cut-bar-machine");
    set_name(ui, &r, "Machine");
    groups::card(&r, "Machine", &machine_card_now(snap), None, false);
    picked
}

/// The widest name in the machine list and in the presets of a machine: the
/// two stand side by side in the smallest window. The card has the whole
/// name.
const NAME_W: f32 = 264.0;

/// How strong the tick is drawn.
const TICK_LINE: f32 = 1.5;

/// A tick, drawn like the one of a checkbox, in the room every entry keeps
/// for it.
pub(super) fn tick(ui: &Ui, on: bool) -> egui::Atom<'static> {
    egui::Atom::paint(
        egui::Vec2::splat(ui.spacing().icon_width),
        move |ui, args| {
            if on {
                let r = egui::Rect::from_center_size(args.rect.center(), args.rect.size() * 0.55);
                let line = vec![
                    egui::pos2(r.left(), r.center().y),
                    egui::pos2(r.center().x, r.bottom()),
                    egui::pos2(r.right(), r.top()),
                ];
                let stroke = egui::Stroke::new(TICK_LINE, args.fallback_text_color);
                ui.painter().add(super::lines::line(line, false, stroke));
            }
        },
    )
}

/// A machine with more than one preset: a click or Enter on the line picks
/// the machine with the preset it uses, and its presets stand in a submenu
/// that opens under the pointer or with the right arrow. `on`: the job goes
/// there already.
fn machine_with_presets(
    ui: &mut Ui,
    snap: &Snapshot,
    m: &Machine,
    on: bool,
    presets: &[PresetInfo],
) -> Option<Picked> {
    let mut picked = None;
    let there = || (!on).then(|| Picked::Machine(Box::new(m.clone())));
    let id = SubMenu::id_from_widget_id(ui.next_auto_id());
    let open = MenuState::from_ui(ui, |state, _| state.open_item == Some(id));
    let r = ui
        .scope(|ui| {
            if open {
                let w = &mut ui.style_mut().visuals.widgets;
                w.inactive = w.open;
            }
            let arrow = SubMenuButton::arrow_atom(None);
            let name = fit_text(ui, &m.name, NAME_W);
            ui.add(egui::Button::selectable(on, name).right_text(arrow))
        })
        .inner;
    set_name(ui, &r, &m.name);
    let used = presets.iter().find(|p| p.id == m.profile_id);
    let used = used.map_or(m.profile_id.as_str(), |p| p.name.as_str());
    describe(ui, &r, &line_description(used));
    keep_in_view(&r);
    // The submenu asks only whether the pointer is over the line. A line
    // that is scrolled out of the list lies under other things.
    let mut seen = r.clone();
    seen.rect = r.rect.intersect(ui.clip_rect());
    if !seen.rect.is_positive() {
        seen.rect = egui::Rect::NOTHING;
    }
    SubMenu::new().show(ui, &seen, |ui| {
        heading(ui, PRESETS, PRESETS_CARD);
        let room = ui.ctx().content_rect().height() - 4.0 * metrics::SPACE_24;
        egui::ScrollArea::vertical()
            .max_height(room)
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                let held = snap.choice.held.iter().find(|(id, _)| id == &m.id);
                for p in presets {
                    let uses = p.id == m.profile_id;
                    let why = held.filter(|_| !uses).map(|(_, why)| *why);
                    let name = match p.system {
                        true => format!("{} (built-in)", p.name),
                        false => p.name.clone(),
                    };
                    let text = (tick(ui, uses), fit_text(ui, &name, NAME_W));
                    let r = ui.add_enabled(why.is_none(), egui::Button::selectable(uses, text));
                    set_name(ui, &r, &name);
                    if let Some(why) = why {
                        describe(ui, &r, why);
                    }
                    keep_in_view(&r);
                    let text = match uses {
                        true => in_use_card(&m.name),
                        false => pick_card(&m.name, &p.name),
                    };
                    groups::card(&r, &name, &text, why, true);
                    if r.clicked() {
                        picked = match uses {
                            true => there(),
                            false => Some(Picked::Preset {
                                machine: Box::new(m.clone()),
                                preset: p.id.clone(),
                            }),
                        };
                        ui.close();
                    }
                }
            });
    });
    groups::card(&r, &m.name, &machine_card(m, snap), None, true);
    if r.clicked() {
        picked = there();
        // egui keeps a list open on a click on a line with a submenu.
        ui.close();
    }
    picked
}

/// Sets what a screen reader says after the name of `r`.
fn describe(ui: &Ui, r: &Response, text: &str) {
    ui.ctx()
        .accesskit_node_builder(r.id, |node| node.set_description(text));
}

/// The machine list, `w` wide, with the id `salt`: your machines, then
/// the simulators, then the kinds to add (the USB kinds dimmed with why).
/// A machine with more than one plotter preset has them in a submenu. The
/// Prepare bar and Layout's Job card show the same list. Returns the combo
/// and what was picked.
pub fn machine_list(
    ui: &mut Ui,
    snap: &Snapshot,
    w: f32,
    salt: &str,
) -> (egui::Response, Option<Picked>) {
    let choice = &snap.choice;
    let current = &snap.job.plotter_id;
    let simulating = snap
        .plotter
        .as_ref()
        .is_some_and(|p| p.transport == TransportSpec::Simulator);
    let name = match (&choice.machine, simulating) {
        (Some(m), false) => match own_preset(snap) {
            Some(preset) => closed_text(ui, &m.name, preset, w),
            None => m.name.clone(),
        },
        _ => job::fitting_plotter_name(ui, snap, w),
    };
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt(salt)
        .selected_text(name)
        .width(w)
        .truncate()
        .show_ui(ui, |ui| {
            heading(
                ui,
                YOUR_MACHINES,
                "The machines you send jobs to. Pick one to send this job there.",
            );
            for m in &choice.machines {
                let on = !simulating && choice.machine.as_ref().is_some_and(|c| c.id == m.id);
                if let Some((_, presets)) = choice.presets.iter().find(|(id, _)| id == &m.id) {
                    if let Some(p) = machine_with_presets(ui, snap, m, on, presets) {
                        picked = Some(p);
                    }
                    continue;
                }
                let r = ui.selectable_label(on, &m.name);
                keep_in_view(&r);
                groups::card(&r, &m.name, &machine_card(m, snap), None, true);
                // A design with a preset of its own takes the machine's back.
                if r.clicked() && (!on || design_preset(m, snap).is_some()) {
                    picked = Some(Picked::Machine(Box::new(m.clone())));
                }
            }
            if !choice.simulators.is_empty() {
                ui.separator();
                heading(ui, SIMULATORS, SIMULATORS_CARD);
                for p in &choice.simulators {
                    let r = ui.selectable_label(&p.id == current, &p.name);
                    keep_in_view(&r);
                    groups::card(
                        &r,
                        &p.name,
                        "Plays this job as that plotter would cut it. Nothing is cut and no file is written. Handy to check the cut first.",
                        None,
                        true,
                    );
                    if r.clicked() && &p.id != current {
                        picked = Some(Picked::Simulator(p.id.clone()));
                    }
                }
            }
            if !choice.add.is_empty() {
                ui.separator();
                heading(ui, ADD_HEADING, ADD_CARD);
                let mut add_entry = |ui: &mut Ui, p: &PresetInfo| {
                    let usb = choice.add_usb.contains(&p.id);
                    let r = ui.add_enabled(!usb, egui::Button::selectable(false, &p.name));
                    let add = format!("Add {}", p.name);
                    set_name(ui, &r, &add);
                    keep_in_view(&r);
                    groups::card(
                        &r,
                        &add,
                        &format!("Adds a machine called {} and picks it for this job. You can rename it later.", groups::kept(&p.name)),
                        usb.then_some(super::manage_machines::USB_WHY),
                        true,
                    );
                    if r.clicked() && !usb {
                        picked = Some(Picked::Add(p.id.clone()));
                    }
                };
                let (hpgl, plain): (Vec<&PresetInfo>, Vec<&PresetInfo>) =
                    choice.add.iter().partition(|p| choice.add_hpgl.contains(&p.id));
                for p in plain {
                    add_entry(ui, p);
                }
                // The HPGL forms in one submenu, as in Add machine.
                if !hpgl.is_empty() {
                    let dim = ui.visuals().weak_text_color();
                    super::manage_machines::hpgl_menu(ui, dim, |ui| {
                        for p in hpgl {
                            add_entry(ui, p);
                        }
                    });
                }
            }
        })
        .response;
    if own_preset(snap).is_some() {
        // The whole of it, not what fits.
        let whole = machine_and_preset(snap);
        ui.ctx()
            .accesskit_node_builder(r.id, |node| node.set_value(whole));
    }
    (r, picked)
}

/// The mat combo, with the fallback mat marked. Returns the picked mat.
fn mat_combo(ui: &mut Ui, snap: &Snapshot, w: f32) -> Option<String> {
    let fallback = snap.mat_warning.is_some();
    let shown = snap.mat.as_ref().map(|m| m.id.clone());
    let mark = |id: &str, name: &str| {
        if fallback && shown.as_deref() == Some(id) {
            format!("{name} (fallback)")
        } else {
            name.to_string()
        }
    };
    let text = snap
        .mat
        .as_ref()
        .map_or(snap.job.media_id.clone(), |m| mark(&m.id, &m.name));
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt("flatcraft-cut-bar-mat")
        .selected_text(text)
        .width(w)
        .truncate()
        .show_ui(ui, |ui| {
            for m in snap.plotter.iter().flat_map(|p| &p.media) {
                let r = ui.selectable_label(shown.as_ref() == Some(&m.id), mark(&m.id, &m.name));
                if r.clicked() && m.id != snap.job.media_id {
                    picked = Some(m.id.clone());
                }
            }
        })
        .response;
    set_name(ui, &r, "Mat");
    groups::card(&r, "Mat", &super::prepare::mat_card(snap), None, false);
    picked
}

/// The step's own cap setting, while its blade has a cap.
fn step_cap(snap: &Snapshot) -> Option<u8> {
    let capless = snap.material.as_ref().is_some_and(|m| m.no_cap);
    snap.step().blade_setting.filter(|_| !capless)
}

/// The blade depth the Material group shows: the step's own setting, else
/// the depth the material resolved to, only for a plotter whose blade depth is set by
/// hand (no automatic blade) on a cap with numbers. A pen step shows it dimmed
/// ([`blade_why`]).
pub fn blade_text(snap: &Snapshot) -> Option<String> {
    let p = snap.plotter.as_ref()?;
    if p.capabilities.auto_blade {
        return None;
    }
    if let Some(n) = step_cap(snap) {
        return Some(n.to_string());
    }
    let m = snap.material.as_ref()?;
    if m.no_cap {
        return None;
    }
    Some(
        m.blade_depth
            .map_or_else(|| "not known".to_string(), |d| format!("blade {d}")),
    )
}

/// Why the cut order and weeding are dimmed for a pen step: a pen draws
/// every line once, as it is.
pub const PEN_NO_ORDER: &str = "This step draws with a pen: it draws every line once, as it is, so there is no cut order or weeding to set. Switch the step's tool to Blade in Layout to use them.";

/// [`PEN_NO_ORDER`] while the step being edited is a pen step.
pub fn pen_why(snap: &Snapshot) -> Option<&'static str> {
    (snap.step().tool == flatcraft_core::document::Tool::Pen).then_some(PEN_NO_ORDER)
}

/// The card of the Blade line while it shows the material's suggestion.
pub const BLADE_CARD: &str = "How deep to set the blade by hand, as the material suggests. Turn the blade's cap to this number before you cut.\nIt is your setting for the material, else FlatCraft's suggestion. For another depth in one step, set the step's blade setting in Layout. Materials shows the material's values with each blade setting.";

/// The card of the Blade line while it shows the step's own setting.
pub const BLADE_STEP_CARD: &str = "How deep to set the blade by hand for this step. Turn the blade's cap to this number before you cut.\nThis step has its own blade setting; change it in Layout, in the step's settings, or pick From the material there.";

/// The card of the Blade line: whose number it shows.
pub fn blade_card(snap: &Snapshot) -> &'static str {
    if step_cap(snap).is_some() {
        BLADE_STEP_CARD
    } else {
        BLADE_CARD
    }
}

/// Why the Blade line is dimmed: the step draws with a pen.
pub fn blade_why(snap: &Snapshot) -> Option<&'static str> {
    (snap.step().tool == flatcraft_core::document::Tool::Pen)
        .then_some(super::inspector::job::PEN_NO_BLADE)
}

/// Why the cut values are dimmed.
pub const PICK_FIRST: &str = "Pick a machine and a material first: they give the cut values.";

/// Material: the material (and the blade depth under it), then speed
/// above force, and passes.
fn material(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let snap = cx.snap;
    let t = Tokens::of(ui.visuals());
    let w = combo_w(ui, mode);
    let mut picked = None;
    // An export machine: the other program's software sets these.
    let export = export_reason(snap);
    let export = export.as_deref();
    let mut tool_pick = None;
    grid(ui, mode, "flatcraft-cut-bar-material", |ui| {
        // The material leads its group: the decision the rest follows.
        lead_label(ui, "Material", &materials::picker_card(snap), export);
        let r = ui
            .allocate_ui(egui::vec2(w, ui.spacing().interact_size.y), |ui| {
                ui.set_width(w);
                ui.add_enabled_ui(export.is_none(), |ui| materials::picker(ui, snap, &t))
                    .inner
            })
            .inner;
        set_name(ui, &r.0, "Material");
        groups::card(
            &r.0,
            "Material",
            &materials::picker_card(snap),
            export,
            false,
        );
        picked = r.1.filter(|_| export.is_none());
        ui.end_row();
        if snap.tool.has_list() {
            let name = snap.tool.row();
            let card = snap.tool.list_card();
            label(ui, name, &card, None);
            tool_pick = sized(ui, w, |ui| super::step_tool::list(ui, snap, w));
            ui.end_row();
        } else if let Some(blade) = blade_text(snap) {
            let card = match &snap.tool.only {
                Some(only) => crate::ui::groups::with_note(blade_card(snap), &format!(" {only}")),
                None => blade_card(snap).to_string(),
            };
            let card = card.as_str();
            let why = blade_why(snap);
            label(ui, "Blade", card, why);
            // A read-only value named "Blade", as in the panels.
            let color = if why.is_none() {
                ui.visuals().text_color()
            } else {
                ui.visuals().weak_text_color()
            };
            let font = egui::TextStyle::Body.resolve(ui.style());
            let galley = ui.painter().layout_no_wrap(blade.clone(), font, color);
            let (rect, r) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
            ui.painter().galley(rect.left_top(), galley, color);
            r.widget_info(|| {
                egui::WidgetInfo::labeled(egui::accesskit::Role::TextInput, true, "Blade")
            });
            ui.ctx().accesskit_node_builder(r.id, |node| {
                node.set_read_only();
                node.set_value(blade.as_str());
                if why.is_some() {
                    node.set_disabled();
                }
            });
            groups::card(&r, "Blade", card, why, false);
            ui.end_row();
        }
    });
    if let Some(id) = tool_pick {
        cx.run(
            "steps.set",
            json!({ "id": snap.step().id.0, "tool_id": id }),
        );
    }
    match picked {
        Some(materials::Pick::Material(id)) => cx.run(
            "job.set_material",
            job::with_step(snap, json!({ "id": id })),
        ),
        Some(p @ materials::Pick::Browse) => {
            cx.actions.extend(p.browse_action(&snap.step().material_id));
        }
        None => {}
    }
    let values = match (&snap.plotter, &snap.material) {
        (Some(p), Some(m)) => Some((p.clone(), m.clone())),
        _ => None,
    };
    // Passes by hand are a change against the material's own passes, not
    // against those of the pool they pick (as in the Job panel).
    let base_passes = snap.material_default.as_ref().map(|m| m.passes);
    let step = snap.step().clone();
    let mut set = Vec::new();
    let rows = |p: &flatcraft_device::PlotterProfile, m: &flatcraft_materials::MaterialProfile| {
        [
            (
                "Speed",
                "speed",
                Setting::Speed,
                step.speed.map(f64::from),
                f64::from(m.speed),
                (f64::from(p.speed_range[0]), f64::from(p.speed_range[1])),
            ),
            (
                "Force",
                "force",
                Setting::Force,
                step.force.map(f64::from),
                f64::from(m.force),
                (f64::from(p.force_range[0]), f64::from(p.force_range[1])),
            ),
            (
                "Passes",
                "passes",
                Setting::Passes,
                step.passes.map(f64::from),
                f64::from(base_passes.unwrap_or(m.passes)),
                (
                    f64::from(p.passes_range[0].max(1)),
                    f64::from(p.passes_range[1]),
                ),
            ),
        ]
    };
    // Unset, a field shows what the step cuts with: for passes that is
    // its own pool's value (a step with its own blade setting), as in the
    // Job panel; the change dot still compares with the material's own. A
    // pen draws with its own speed and force.
    let unset = |i: usize| match (i, &values) {
        (0, Some((_, m))) => Some(f64::from(speed_of(&step, m))),
        (1, Some((_, m))) => Some(f64::from(force_of(&step, m))),
        (2, Some((_, m))) => Some(f64::from(m.passes)),
        _ => None,
    };
    let all = values.as_ref().map(|(p, m)| rows(p, m));
    let names = [("Speed", "speed"), ("Force", "force"), ("Passes", "passes")];
    // A typed speed above the plotter's top is clamped; the field's card
    // says so while the clamped speed is still the job's (as in the Job
    // panel).
    let eleven = job::eleven_shown(cx.prepare, snap).then_some(super::settings::ELEVEN);
    // An HPGL machine: speed and force are what the file holds, and the
    // cutter's panel sets the rest. Passes change the file and stay.
    let hpgl = |i: usize| {
        let p = written_with(snap)?;
        let value = [CutValue::Speed, CutValue::Force].get(i).copied()?;
        Some((hpgl_reason(p, value)?, hpgl_shown(p, value), hpgl_card(p)))
    };
    let mut over: Option<(bool, f64)> = None;
    let mut column = |ui: &mut Ui, id: &str, which: &[usize]| {
        grid(ui, mode, id, |ui| {
            for &i in which {
                match (&all, export) {
                    (Some(rows), Some(why)) => {
                        // Shown as the job holds it, dimmed: the other
                        // program's settings count.
                        let (name, _, _, value, preset, _) = rows[i];
                        label(ui, name, EXPORT_CARD, Some(why));
                        let shown = format!("{}", value.or(unset(i)).unwrap_or(preset).round());
                        dimmed_value(ui, name, &shown, EXPORT_CARD, why);
                    }
                    (Some(_), None) if let Some((why, shown, text)) = hpgl(i) => {
                        let (name, _) = names[i];
                        label(ui, name, text, Some(&why));
                        dimmed_value(ui, name, &shown, text, &why);
                    }
                    (Some(rows), None) => {
                        let (name, key, setting, value, preset, range) = rows[i];
                        let note = (setting == Setting::Speed).then_some(eleven).flatten();
                        // Typed again, the same number says whose it is.
                        let again = snap.unsettled.is_some() && value.is_some();
                        let value = (value, unset(i), again);
                        // A picked pen's speed and force are compared
                        // with the pen's, not the material's.
                        let pen = snap.tool.pen_values.as_ref().and_then(|p| {
                            let v = match setting {
                                Setting::Speed => p.1,
                                Setting::Force => p.2,
                                _ => None,
                            };
                            Some((p.0.as_str(), f64::from(v?)))
                        });
                        let against = pen.unwrap_or(("the material", preset));
                        let n = bar_number(ui, name, setting, value, against, range, note);
                        if let Some(v) = n.set {
                            let value = match v {
                                Some(n) => json!(n.round() as u32),
                                // The arrow: null removes this override only.
                                None if setting == Setting::Passes => serde_json::Value::Null,
                                None => snap.tool.reset_to(&step, Some(against.1 as u8)),
                            };
                            set.push((key, value));
                        }
                        if let Some(o) = n.over {
                            over = Some((o, range.1));
                        }
                    }
                    (None, _) => {
                        let (name, _) = names[i];
                        label(ui, name, PICK_FIRST, Some(PICK_FIRST));
                        let r = ui.add_enabled(false, egui::Label::new("-"));
                        set_name(ui, &r, name);
                        groups::card(&r, name, PICK_FIRST, Some(PICK_FIRST), false);
                    }
                }
                ui.end_row();
            }
        });
    };
    if mode == Mode::List {
        column(ui, "flatcraft-cut-bar-values", &[0, 1, 2]);
    } else {
        column(ui, "flatcraft-cut-bar-speed-force", &[0, 1]);
        column(ui, "flatcraft-cut-bar-passes", &[2]);
    }
    if let Some((o, top)) = over {
        cx.prepare.speed_eleven = o.then(|| super::prepare::Eleven {
            doc_id: snap.doc_id,
            plotter_id: snap.job.plotter_id.clone(),
            material_id: snap.step().material_id.clone(),
            speed: top as u32,
        });
    }
    for (key, value) in set {
        cx.run(
            "job.set_overrides",
            job::with_step(snap, json!({ key: value })),
        );
    }
}

/// A value that does not apply now, dimmed, named `name`, with `card` and
/// `why` in its card: read-only and disabled for screen readers too.
fn dimmed_value(ui: &mut Ui, name: &str, value: &str, card: &str, why: &str) {
    let r = dimmed_text(ui, name, value);
    groups::card(&r, name, card, Some(why), false);
}

/// A read-only value, dimmed, named `name`, disabled for screen readers
/// too; the caller gives it its card.
pub(crate) fn dimmed_text(ui: &mut Ui, name: &str, value: &str) -> Response {
    let color = ui.visuals().weak_text_color();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(value.to_string(), font, color);
    let (rect, r) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
    ui.painter().galley(rect.left_top(), galley, color);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::TextInput, false, name));
    ui.ctx().accesskit_node_builder(r.id, |node| {
        node.set_read_only();
        node.set_disabled();
        node.set_value(value);
    });
    r
}

/// What a [`bar_number`] did this frame.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BarNumber {
    /// `Some(Some(v))` for a typed value, `Some(None)` for the reset.
    pub set: Option<Option<f64>>,
    /// A typed speed was above the top (`true`, clamped) or not.
    pub over: Option<bool>,
}

/// A number field of the bar: its label, the field, and the change dot
/// while `value` differs from `preset`, the number of `from` (the material,
/// or the step's picked pen). Unset, the field
/// shows `unset` when given (what the step cuts with), else `preset`.
/// With `again`, the number typed again counts as typed. `note` is a line
/// the card adds in the warning colour (the clamped speed). The field's card
/// says what it does and its range; while it is changed, the card also
/// has a button that puts the preset back.
pub fn bar_number(
    ui: &mut Ui,
    label_text: &str,
    setting: Setting,
    (value, unset, again): (Option<f64>, Option<f64>, bool),
    (from, preset): (&str, f64),
    (lo, hi): (f64, f64),
    note: Option<&str>,
) -> BarNumber {
    let shown = value.or(unset).unwrap_or(preset);
    let changed = value.is_some_and(|v| v != preset);
    let card = calc::with_hint(
        &crate::ui::groups::with_note(setting.card(), &format!(" From {lo} to {hi}.")),
        Kind::Plain,
    );
    label(ui, label_text, &card, None);
    let mut out = None;
    let over = std::cell::Cell::new(None::<bool>);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = metrics::SPACE_2;
        let mut v = shown;
        let field = Field::plain().integer().range(lo, hi);
        let width = super::ribbon::field_width(ui, &format!("{}", shown.round()))
            .max(super::ribbon::field_width(ui, WIDEST_NUMBER));
        let spec = Number::new(field).width(width).again(again);
        let spec = if setting == Setting::Speed {
            spec.clamp()
        } else {
            spec
        };
        let (r, typed) = calc::number_seen(
            ui,
            ("flatcraft-cut-bar", label_text),
            true,
            &mut v,
            &spec,
            |n| {
                if setting == Setting::Speed {
                    over.set(Some(n.round() > hi));
                }
            },
        );
        let name = if changed {
            format!("{label_text} (modified)")
        } else {
            label_text.to_string()
        };
        set_name(ui, &r, &name);
        if typed && (v.round() != shown.round() || again) {
            out = Some(Some(v.round()));
        }
        change_dot(ui, changed);
        let reset = changed.then(|| Reset {
            says: format!("{from} says {preset}"),
            value: preset.to_string(),
        });
        if card_with_reset(&r, label_text, &card, note, reset) {
            out = Some(None);
        }
    });
    BarNumber {
        set: out,
        over: over.get(),
    }
}

// ---------------------------------------------------------------- mirror

/// The Mirror group's card.
pub const MIRROR_CARD: &str = "Mirrors the cut (flips it left to right) for material cut from the back, like iron-on vinyl.\nSuch material lies face down on the mat. The Layout canvas stays the right way round: only the cut is flipped, as you see in the cut preview here. A click shows what the job's materials need.";

/// The Mirror group's card on an export machine: its file is written the
/// right way round.
pub const MIRROR_EXPORT_CARD: &str = "This machine writes the file the right way round: for iron-on vinyl and the like, turn on Mirror in the other app before you cut.\nMaterial cut from the back must be cut mirrored (flipped left to right). The Layout canvas stays the right way round.";

/// True when the snapshot's machine writes a file for another app.
fn exports(snap: &Snapshot) -> bool {
    snap.plotter
        .as_ref()
        .is_some_and(|p| matches!(p.protocol, Protocol::Export { .. }))
}

/// The card of a group's footer and tile for `snap`: Mirror says on an
/// export machine that the file is not flipped.
pub fn card_of(g: BarGroup, snap: &Snapshot) -> Cow<'static, str> {
    if g == BarGroup::Mirror && exports(snap) {
        MIRROR_EXPORT_CARD.into()
    } else {
        g.card()
    }
}

/// The footer of the Mirror group while nobody chose yet.
pub const CHOOSE_ONE: &str = "Choose one";

/// The Off button.
pub const MIRROR_OFF: &str = "Off";
/// The Whole layout button.
pub const MIRROR_LAYOUT: &str = "Whole layout";
/// The Each group in place button.
pub const MIRROR_EACH_GROUP: &str = "Each group in place";
/// The question card's Whole layout button: the usual choice.
pub const MIRROR_USUAL: &str = "Whole layout (usual)";

/// The card of Off.
pub const MIRROR_OFF_CARD: &str = "Cuts the design as you see it in Layout. Use it for material cut face up, or when you mirrored the design by hand.";
/// The card of Whole layout.
pub const MIRROR_LAYOUT_CARD: &str = "Flips the whole cut left to right across its middle, so it reads right once ironed on. The usual choice.\nLayers of several steps keep their places to each other.";
/// The card of Each group in place.
pub const MIRROR_EACH_GROUP_CARD: &str = "Flips each group, and each object in no group, across its own middle, so each stays where it is.\nUse it when the pieces go on separate scraps of material.";

/// One choice of the Mirror group: the answer, the button, its icon and
/// its card.
pub type MirrorChoice = (Mirror, &'static str, Icon, &'static str);

/// The choices of the Mirror group, in its order: the answer, the
/// button, its icon and its card.
pub const MIRROR_CHOICES: [MirrorChoice; 3] = [
    (Mirror::Off, MIRROR_OFF, Icon::MirrorOff, MIRROR_OFF_CARD),
    (
        Mirror::Layout,
        MIRROR_LAYOUT,
        Icon::MirrorLayout,
        MIRROR_LAYOUT_CARD,
    ),
    (
        Mirror::EachGroup,
        MIRROR_EACH_GROUP,
        Icon::MirrorEachGroup,
        MIRROR_EACH_GROUP_CARD,
    ),
];

/// The accessible name of a Mirror button of the bar (`label` is what it
/// shows): "Mirror off", "Mirror whole layout", "Mirror each group in
/// place", so it never reads like another "Off".
pub fn mirror_name(label: &str) -> String {
    format!("Mirror {}", label.to_lowercase())
}

/// The action that answers the mirror question with `m` in `snap`'s
/// document (`job.set_mirror`, one undo step).
pub fn set_mirror(snap: &Snapshot, m: Mirror) -> Action {
    Action::run(snap.doc_id, "job.set_mirror", json!({ "mirror": m.key() }))
}

/// What the Mirror group says under its buttons while nobody chose yet.
pub const NOT_CHOSEN: &str = "Not chosen yet";

/// Mirror: three toggle buttons, one pressed at a time (none while the
/// question is open), as compact switches. Full, they sit icon-only in a
/// row with the name of the pressed one under them (each name is in its
/// card), so the bar keeps its room; icon-only without the name; one
/// under the other with their names in a tile's list.
fn mirror_choices(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let pressed = cx.snap.mirror.pressed();
    let mut picked = None;
    let mut one = |ui: &mut Ui, (m, name, icon, card): MirrorChoice| {
        let on = pressed == Some(m);
        let r = groups::compact_switch(ui, icon, name, mode == Mode::List, true, on);
        set_name(ui, &r, &mirror_name(name));
        groups::card(&r, name, card, None, false);
        if r.clicked() && !on {
            picked = Some(m);
        }
    };
    let row = |ui: &mut Ui, one: &mut dyn FnMut(&mut Ui, MirrorChoice)| {
        ui.horizontal(|ui| {
            for c in MIRROR_CHOICES {
                one(ui, c);
            }
        });
    };
    match mode {
        Mode::List => {
            ui.vertical(|ui| {
                for c in MIRROR_CHOICES {
                    one(ui, c);
                }
            });
        }
        Mode::Full => {
            let (text, dim) = match MIRROR_CHOICES.iter().find(|c| Some(c.0) == pressed) {
                Some(c) => (c.1, false),
                None => (NOT_CHOSEN, true),
            };
            block(ui, mode, 2, |ui| {
                row(ui, &mut one);
                ui.allocate_ui_with_layout(
                    egui::vec2(0.0, COMPACT_HEIGHT),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| value_label(ui, text, dim),
                );
            });
        }
        Mode::Icons | Mode::Collapsed => {
            block(ui, mode, 1, |ui| row(ui, &mut one));
        }
    }
    if let Some(m) = picked {
        cx.actions.push(set_mirror(cx.snap, m));
    }
}

/// A value shown under a group's buttons, in the small text: only
/// painted, so it never takes a button's name. `dim` while nothing is
/// chosen.
fn value_label(ui: &mut Ui, text: &str, dim: bool) {
    let color = if dim {
        ui.visuals().weak_text_color()
    } else {
        ui.visuals().text_color()
    };
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let (rect, _) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
    ui.painter().galley(rect.left_top(), galley, color);
}

/// The Mirror list: which steps are cut from the back, and what the
/// answer does to them.
fn mirror_list(ui: &mut Ui, cx: &mut BarCx, t: &Tokens) {
    blocks::note(ui, &mirror_note(cx.snap), t.text_dim);
}

/// What the Mirror list says about the job.
pub fn mirror_note(snap: &Snapshot) -> String {
    let f = &snap.mirror;
    let back = snap
        .steps
        .iter()
        .filter(|r| f.back.contains(&flatcraft_core::document::StepId(r.id)))
        .map(|r| r.name.as_str())
        .collect::<Vec<_>>();
    let how = match f.effective() {
        Some(Mirror::Layout) => Some(flatcraft_engine::mirror::LINE_LAYOUT),
        Some(Mirror::EachGroup) => Some(flatcraft_engine::mirror::LINE_EACH_GROUP),
        _ => None,
    };
    match (back.as_slice(), how) {
        ([], None) => "No material of this job is cut from the back, so nothing needs mirroring.".to_string(),
        ([], Some(_)) => "No material of this job is cut from the back, but you chose to mirror, so every step is cut mirrored.".to_string(),
        (_, _) if f.asks() => format!("Cut from the back: {}. Choose how to mirror the cut before you send it.", back.join(", ")),
        (_, None) => format!("Cut from the back: {}. Mirror is off, so these steps are cut as the Layout canvas shows them.", back.join(", ")),
        (_, Some(how)) => format!("Cut from the back: {}. {how}", back.join(", ")),
    }
}

/// The cut strategies, in the order the combo lists them.
const STRATEGIES: [CutStrategy; 3] = [
    CutStrategy::Quality,
    CutStrategy::Fast,
    CutStrategy::OutlinesLast,
];

/// Cut order: the cut strategy.
fn order(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let current = cx.snap.step().strategy;
    let why = pen_why(cx.snap);
    let w = combo_w(ui, mode);
    let mut picked = None;
    block(ui, mode, 1, |ui| {
        let r = ui
            .add_enabled_ui(why.is_none(), |ui| {
                egui::ComboBox::from_id_salt("flatcraft-cut-bar-strategy")
                    .selected_text(strategy_name(current))
                    .width(w)
                    .truncate()
                    .show_ui(ui, |ui| {
                        for (s, hint) in STRATEGIES.into_iter().zip(job::STRATEGY_HINTS) {
                            let r = ui.selectable_label(s == current, strategy_name(s));
                            groups::card(&r, strategy_name(s), hint, None, true);
                            if r.clicked() && s != current {
                                picked = Some(s);
                            }
                        }
                    })
                    .response
            })
            .inner;
        set_name(ui, &r, "Strategy");
        groups::card(&r, "Strategy", job::STRATEGY_CARD, why, false);
    });
    if let Some(s) = picked {
        cx.run(
            "job.set_strategy",
            job::with_step(
                cx.snap,
                json!({ "strategy": flatcraft_engine::simulate::strategy_name(s) }),
            ),
        );
    }
}

/// The change dot's slot after a bar value: always taken, so nothing
/// moves when the dot comes or goes; painted while `changed`.
fn change_dot(ui: &mut Ui, changed: bool) {
    let (dot, _) = ui.allocate_exact_size(
        egui::vec2(metrics::DOT_SLOT, metrics::DOT_SLOT),
        egui::Sense::hover(),
    );
    if changed {
        let t = Tokens::of(ui.visuals());
        ui.painter().circle_filled(dot.center(), 3.5, t.changed);
    }
}

/// What a changed bar value's card says and puts back.
struct Reset {
    /// "the material says 5", "FlatCraft's default is off".
    says: String,
    /// The value the reset puts back, for its button ("Back to 5").
    value: String,
}

/// The card of a bar value: its title and text, `note` in the warning
/// colour, and while it is changed (`reset`) a line that says so and a
/// button that puts the value back, named "Reset <title>". A card with a
/// button stays open while the pointer moves onto it. Returns whether
/// the reset was clicked.
fn card_with_reset(
    r: &Response,
    title: &str,
    card: &str,
    note: Option<&str>,
    reset: Option<Reset>,
) -> bool {
    let reset_name = format!("Reset {}", title.to_lowercase());
    let mut clicked = false;
    groups::card_with(r, title, card, |ui| {
        let t = Tokens::of(ui.visuals());
        if let Some(note) = note {
            ui.label(RichText::new(note).color(t.warn_text));
        }
        if let Some(reset) = &reset {
            ui.label(
                RichText::new(format!(
                    "Changed: {}. The orange dot marks a changed value.",
                    reset.says
                ))
                .color(t.text_dim),
            );
            let b = ui.button(format!("Back to {}", reset.value));
            set_name(ui, &b, &reset_name);
            if b.clicked() {
                clicked = true;
            }
        }
    });
    clicked
}

/// The text of the Weed lines combo for `l`.
pub fn weed_lines_text(l: WeedLines) -> String {
    format!("Lines: {}", weed_lines_name(l))
}

/// The width of the Weed lines combo: its longest text whole, plus the
/// arrow. The same for every choice, so nothing moves when it changes.
fn weed_lines_width(ui: &Ui) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let text = WEED_LINES_HINTS
        .iter()
        .map(|(l, _)| {
            ui.painter()
                .layout_no_wrap(
                    weed_lines_text(*l),
                    font.clone(),
                    egui::Color32::PLACEHOLDER,
                )
                .size()
                .x
        })
        .fold(0.0, f32::max);
    let s = ui.spacing();
    (text + s.icon_spacing + s.icon_width + 2.0 * s.button_padding.x + 2.0).ceil()
}

/// Weeding: the Weed box switch above the Weed lines combo, each with
/// the change dot against the defaults; no label column, so the group
/// stays narrow (the switch names itself, the combo says "Lines: ...").
/// Every change is one `job.set_weeding` step.
fn weeding(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let w = cx.snap.step().weed;
    let why = pen_why(cx.snap);
    let default = WeedSettings::default();
    let labelled = matches!(mode, Mode::Full | Mode::List);
    let lines_w = if mode == Mode::List {
        combo_w(ui, mode).max(weed_lines_width(ui))
    } else {
        weed_lines_width(ui)
    };
    let mut set = None;
    // A pen step has no weeding: both stay in place, dimmed.
    ui.add_enabled_ui(why.is_none(), |ui| {
        block(ui, mode, 2, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = metrics::SPACE_2;
                let changed = w.weed_box != default.weed_box;
                // Its width never changes with its state: no jump on a click.
                let r = groups::compact_switch(
                    ui,
                    WEED_BOX_ICON,
                    "Weed box",
                    labelled,
                    true,
                    w.weed_box,
                );
                let name = if changed {
                    "Weed box (modified)"
                } else {
                    "Weed box"
                };
                set_name(ui, &r, name);
                change_dot(ui, changed);
                let reset = changed.then(|| Reset {
                    says: format!("{} is off", job::DEFAULT_SOURCE),
                    value: "off".into(),
                });
                if card_with_reset(&r, "Weed box", Setting::WeedBox.card(), why, reset) {
                    set = Some(json!({ "box": default.weed_box }));
                } else if r.clicked() {
                    set = Some(json!({ "box": !w.weed_box }));
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = metrics::SPACE_2;
                let changed = w.lines != default.lines;
                let r = sized(ui, lines_w, |ui| {
                    egui::ComboBox::from_id_salt("flatcraft-cut-bar-weed-lines")
                        .selected_text(weed_lines_text(w.lines))
                        .width(lines_w)
                        .truncate()
                        .show_ui(ui, |ui| {
                            for (l, hint) in WEED_LINES_HINTS {
                                let r = ui.selectable_label(l == w.lines, weed_lines_name(l));
                                groups::card(&r, weed_lines_name(l), hint, None, true);
                                if r.clicked() && l != w.lines {
                                    set = Some(json!({ "lines": job::weed_lines_key(l) }));
                                }
                            }
                        })
                        .response
                });
                let name = if changed {
                    "Weed lines (modified)"
                } else {
                    "Weed lines"
                };
                set_name(ui, &r, name);
                change_dot(ui, changed);
                let off = weed_lines_name(default.lines);
                let reset = changed.then(|| Reset {
                    says: format!("{} is {}", job::DEFAULT_SOURCE, off.to_lowercase()),
                    value: off.to_string(),
                });
                if card_with_reset(&r, "Weed lines", Setting::WeedLines.card(), why, reset) {
                    set = Some(json!({ "lines": job::weed_lines_key(default.lines) }));
                }
            });
        })
    });
    if let Some(params) = set.filter(|_| why.is_none()) {
        cx.run("job.set_weeding", job::with_step(cx.snap, params));
    }
}

/// The icon of the Weed box switch and the Weeding group: a box being
/// cut. It differs from [`WEED_PATHS_ICON`], whose switch only shows the
/// weed cuts and never changes them.
pub const WEED_BOX_ICON: Icon = Icon::WeedBox;

/// The icon of the Show group's "Weed paths" switch.
pub const WEED_PATHS_ICON: Icon = Icon::AsGroup;

/// One Show switch: its name, icon, card and why it is dimmed.
struct Switch {
    name: &'static str,
    icon: Icon,
    card: &'static str,
}

/// The Show switches, in the bar's order.
pub const SHOW_NAMES: [&str; 6] = [
    "Grid",
    "Order numbers",
    "Travel",
    "Weed paths",
    "Kept and waste",
    "Material colours",
];

const SWITCHES: [Switch; 6] = [
    Switch {
        name: SHOW_NAMES[0],
        icon: Icon::Grid,
        card: "Shows the grid printed on the mat, to check where things sit. It is the same switch as Grid in Layout.",
    },
    Switch {
        name: SHOW_NAMES[1],
        icon: Icon::CircularPattern,
        card: "Shows the cut order on the mat: a number and a dot where each cut starts, and an arrow for the way it runs.",
    },
    Switch {
        name: SHOW_NAMES[2],
        icon: Icon::Move,
        card: "Shows the dotted lines where the knife moves up, from the end of one cut to the start of the next. Nothing is cut there.",
    },
    Switch {
        name: SHOW_NAMES[3],
        icon: WEED_PATHS_ICON,
        card: "Shows the weed box and weed lines on the mat, dashed blue. This switch never changes the cut.\nThey are extra cuts through the waste, so it peels off easily. Turn weeding on or off in the Weeding group.",
    },
    Switch {
        name: SHOW_NAMES[4],
        icon: Icon::Layers,
        card: super::tools::KEPT_WASTE_CARD,
    },
    Switch {
        name: SHOW_NAMES[5],
        icon: Icon::Palette,
        card: "Shows each step's shapes in the colour of the sheet it is made from. It is the same switch as Material colours in Layout.",
    },
];

/// Why the Show switches of the plan are dimmed while there is none.
pub const NO_PLAN: &str = "There is no planned cut to show yet. Import or turn on something to cut, or fix what the Plan panel names.";

/// Why the Show switches of the plan are dimmed in the simulation view.
pub const IN_SIMULATION: &str =
    "The simulation shows its own lines. Go back to the job to use these.";

/// Why "Material colours" is dimmed in the simulation view.
pub const COLOURS_IN_SIMULATION: &str = "The simulation shows what is kept and what is waste, and a fill would hide it. Go back to the job, and the colours come back.";

/// Whether an object keeps the shared sheet, so there is nothing to
/// weed: the one value of this frame ([`super::cut::sheet_kept_now`], set
/// before the bar is drawn). The Show switches and the Weeding list both
/// read it here, so they never disagree while a plan is built.
fn sheet_kept(cx: &BarCx) -> bool {
    cx.prepare.sheet_kept
}

/// The value of the Show switch `i`.
fn switch_value<'a>(cx: &'a mut BarCx, i: usize) -> &'a mut bool {
    match i {
        0 => &mut cx.prepare.show_grid,
        1 => &mut cx.cut.show.order,
        2 => &mut cx.cut.show.travel,
        3 => &mut cx.cut.show.weed,
        5 => &mut cx.prepare.show_material_colours,
        _ => &mut cx.cut.show.kept,
    }
}

/// Show: icon toggles in two rows, lighter than the decisions beside
/// them (they change only the view); their names are in their cards and
/// in the footer's list.
fn show_switches(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let labelled = mode == Mode::List;
    let weed_why = super::cut::weed_why(cx.snap, sheet_kept(cx));
    // The plan shown (the one before while a new one is built, so the
    // switches do not blink).
    let planned = matches!(super::cut::shown_plan(cx.cut), Some(Ok(_)));
    // The simulation draws its own lines: these switches are for the plan.
    let sim = cx.cut.sim_view;
    let one = |ui: &mut Ui, i: usize, cx: &mut BarCx| {
        let s = &SWITCHES[i];
        let why = match i {
            // They need no plan: the grid and the design's own shapes.
            5 if sim => Some(COLOURS_IN_SIMULATION),
            0 | 5 => None,
            _ if sim => Some(IN_SIMULATION),
            _ if !planned && cx.cut.planning() => Some(super::cut::PLANNING_SEND),
            _ if !planned && cx.cut.export_only(cx.snap) => Some(super::cut::EXPORT_NO_PLAN),
            _ if !planned => Some(NO_PLAN),
            3 => weed_why,
            4 => super::cut::kept_why(cx.snap),
            _ => None,
        };
        let on = *switch_value(cx, i);
        let r = groups::compact_switch(ui, s.icon, s.name, labelled, why.is_none(), on);
        groups::card(&r, s.name, s.card, why, false);
        if r.clicked() {
            let v = switch_value(cx, i);
            *v = !*v;
            if i == 5 {
                let on = *v;
                cx.actions.push(Action::RememberMaterialColours(on));
            }
        }
    };
    if mode == Mode::List {
        ui.vertical(|ui| {
            for i in 0..SWITCHES.len() {
                one(ui, i, cx);
            }
        });
        return;
    }
    block(ui, mode, 2, |ui| {
        ui.horizontal(|ui| {
            for i in 0..3 {
                one(ui, i, cx);
            }
        });
        ui.horizontal(|ui| {
            for i in 3..SWITCHES.len() {
                one(ui, i, cx);
            }
        });
    });
}

// ---------------------------------------------------------------- lists

/// The card of the Sends to line.
pub const SENDS_TO_CARD: &str = "Where the job goes: over USB to the plotter, as a file into the machine's folder, or to the simulator.";

/// What a group's footer opens.
fn footer_list(ui: &mut Ui, g: BarGroup, cx: &mut BarCx) {
    let t = Tokens::of(ui.visuals());
    blocks::panel_spacing(ui);
    match g {
        BarGroup::Machine => {
            let roll = cx.snap.roll.is_some();
            if roll {
                blocks::labels_whole(ui, &["Sends to", START_GAP]);
            } else {
                blocks::labels(ui, &["Sends to"]);
            }
            match &cx.snap.plotter {
                Some(p) => {
                    let to = super::cut::transport_text(&p.transport, cx.snap);
                    blocks::data_row(ui, "Sends to", SENDS_TO_CARD, &to, None);
                }
                None => {
                    blocks::note(ui, "Pick a machine first.", t.text_dim);
                }
            }
            if roll {
                start_rows(ui, cx);
            }
        }
        BarGroup::Material => material_list(ui, cx, &t),
        BarGroup::Mirror => mirror_list(ui, cx, &t),
        BarGroup::CutOrder => {
            let why = pen_why(cx.snap);
            ui.add_enabled_ui(why.is_none(), |ui| job::compare_link(ui, why, cx.actions));
        }
        BarGroup::Weeding => {
            job::weeding_values(ui, cx.snap, sheet_kept(cx), &t, cx.actions);
        }
        BarGroup::Show => show_switches(ui, Mode::List, cx),
    }
}

/// The button that opens the material in Materials.
pub const EDIT_MATERIAL: &str = "Open in Materials...";

/// The card of [`EDIT_MATERIAL`] for the material `name`.
pub fn edit_material_card(name: &str) -> String {
    let name = crate::ui::groups::kept(name);
    format!(
        "Opens {name} in Materials: your setting, what FlatCraft suggests and how sure it is, its tips and your notes.\nMake your own copy there to change its facts."
    )
}

/// The Material list: the material's lines (your setting, the
/// suggestion), its values that are changed in its preset (blade depth,
/// overcut, track enhancing, corner mode) with Lower / Standard / Higher
/// and "Save as my setting", its tips and notes, the last cut with it,
/// and "Open in Materials...".
fn material_list(ui: &mut Ui, cx: &mut BarCx, t: &Tokens) {
    let snap = cx.snap;
    let Some(m) = &snap.material else {
        blocks::note(ui, "Pick a material first.", t.text_dim);
        return;
    };
    job::material_lines(ui, snap, t, cx.actions);
    job::advanced_rows(ui, snap, t, cx.actions);
    blocks::labels(ui, &[job::MATERIAL_COLOUR]);
    job::material_colour_row(ui, snap, t, cx.actions);
    job::tips_body(ui, snap, t);
    job::last_time(ui, snap, t, cx.actions);
    ui.add_space(metrics::SPACE_4);
    let b = ui.button(EDIT_MATERIAL);
    groups::card(&b, EDIT_MATERIAL, &edit_material_card(&m.name), None, false);
    if b.clicked() {
        cx.actions.push(Action::OpenMaterials {
            select: Some(snap.step().material_id.clone()),
        });
    }
}

// ---------------------------------------------------------------- machines

/// What the Machine combo offers and where a send goes, taken with the
/// snapshot.
#[derive(Debug, Clone, Default)]
pub struct MachineChoice {
    /// Your machines, as the combo lists them: test machines only while
    /// the developer switch is on.
    pub machines: Vec<Machine>,
    /// The machine a send goes to (`Session::destination`). `None` for a
    /// simulator or a preset without a machine.
    pub machine: Option<Machine>,
    /// "Simulator (<plotter>)", one per plotter model among your machines.
    pub simulators: Vec<PresetInfo>,
    /// The kinds you have no machine of, to add one.
    pub add: Vec<PresetInfo>,
    /// The ids in `add` of plotters over USB: listed and dimmed, because
    /// Machines adds the very plotter that is plugged in
    /// ([`super::manage_machines::USB_WHY`]).
    pub add_usb: Vec<String>,
    /// The ids in `add` of the HPGL File Output presets: they sit in one
    /// submenu ([`super::manage_machines::HPGL_MENU`]), as in Add machine.
    pub add_hpgl: Vec<String>,
    /// The plotter presets of each machine with more than one, the built-in
    /// one first ([`machines::Machines::presets_for`]). The other machines
    /// are left out: they stay plain lines.
    pub presets: Vec<(MachineId, Vec<PresetInfo>)>,
    /// Why the preset of one of these machines cannot change now
    /// ([`MachineChoice::with_jobs`]). A pick asks again inside its write.
    pub held: Vec<(MachineId, &'static str)>,
    /// How many jobs of the machine are not finished: a send now queues
    /// behind them.
    pub ahead: usize,
    /// The folder the machine's newest finished file job wrote into.
    pub written: Option<PathBuf>,
    /// The machine has no folder to save into (it always asks, has none
    /// yet, or its folder is gone): a send asks where to save.
    pub asks: bool,
    /// The preset a send plans with on [`MachineChoice::machine`]
    /// (`Session::destination`).
    /// What the job settings say the job does.
    pub cut_plotter: Option<PlotterProfile>,
}

impl MachineChoice {
    /// The choice for the document on `plotter_id` (`plotter` its preset)
    /// in the session `s`; `pick` is the machine picked in the bar. The
    /// jobs are filled in by [`MachineChoice::with_jobs`], off the lock.
    pub fn of(
        s: &Session,
        pick: Option<&MachineId>,
        plotter_id: &str,
        plotter: Option<&PlotterProfile>,
    ) -> Self {
        let plotters = s.profiles.plotters();
        let developer_presets = s.profiles.developer_plotters();
        let is_test = |m: &Machine| developer_presets.iter().any(|p| p.id == m.profile_id);
        let developer = s.prefs.developer;
        let machines: Vec<Machine> = s
            .machines
            .list
            .iter()
            .filter(|m| developer || !is_test(m))
            .cloned()
            .collect();
        // Where the job goes, as every plan and send has it.
        let goes = s.destination_of(pick, plotter_id).ok();
        let machine = goes.as_ref().and_then(|to| to.machine.clone());
        let every: Vec<&PresetInfo> = plotters.iter().chain(&developer_presets).collect();
        // The simulator of a preset and the plotter model it is of: its own or
        // that of a preset it inherits from (File Output is a Cameo 2, a copy
        // is of the model of the preset it was made from).
        let simulator_of = |id: &str| -> Option<(String, &PresetInfo)> {
            let mut own = None;
            let mut model = None;
            let mut at = Some(id.to_string());
            for _ in 0..8 {
                let Some(id) = at.take() else { break };
                let sim = flatcraft_device::profile::simulator_id(&id);
                if let Some(p) = plotters.iter().find(|p| p.simulator && p.id == sim) {
                    own = own.or(Some(p));
                    model = Some(id.clone());
                }
                at = every
                    .iter()
                    .find(|p| p.id == id)
                    .and_then(|p| p.inherits.clone());
            }
            model.zip(own)
        };
        // One for each model: the one the design is on, else that of its
        // machine, else that of the first machine of the model.
        let first = [
            flatcraft_device::imitated(plotter_id),
            machine.as_ref().map(|m| m.profile_id.as_str()),
        ];
        let first: Vec<_> = first
            .into_iter()
            .flatten()
            .filter_map(simulator_of)
            .collect();
        let mut models: Vec<String> = Vec::new();
        let mut simulators: Vec<PresetInfo> = Vec::new();
        for m in &machines {
            let Some((model, sim)) = simulator_of(&m.profile_id) else {
                continue;
            };
            if !models.contains(&model) {
                let sim = first
                    .iter()
                    .find(|(of, _)| *of == model)
                    .map_or(sim, |f| f.1);
                simulators.push(sim.clone());
                models.push(model);
            }
        }
        // A kind you have a machine of, also on another preset of the same
        // plotter model (a copy): each machine's model is resolved once.
        let roots: Vec<(&str, Option<String>)> = s
            .machines
            .list
            .iter()
            .map(|m| {
                let root = machines::family_root(&s.profiles, &m.profile_id);
                (m.profile_id.as_str(), root)
            })
            .collect();
        let have = |id: &str| {
            let root = machines::family_root(&s.profiles, id);
            roots
                .iter()
                .any(|(p, r)| *p == id || (root.is_some() && *r == root))
        };
        let add: Vec<PresetInfo> = plotters
            .iter()
            .filter(|p| !p.simulator)
            .chain(developer_presets.iter().filter(|_| developer))
            .filter(|p| !have(&p.id))
            .cloned()
            .collect();
        let add_usb = add
            .iter()
            .filter(|p| {
                s.profiles
                    .plotter(&p.id)
                    .is_ok_and(|x| machines::kind(&x) == machines::MachineKind::Usb)
            })
            .map(|p| p.id.clone())
            .collect();
        let add_hpgl = add
            .iter()
            .filter(|p| {
                s.profiles.plotter(&p.id).is_ok_and(|x| {
                    machines::kind(&x) == machines::MachineKind::File
                        && matches!(x.protocol, Protocol::Hpgl { .. })
                })
            })
            .map(|p| p.id.clone())
            .collect();
        // Only a preset of the person's own makes a second one of a model.
        let own = plotters.iter().any(|p| !p.system && !p.simulator);
        let presets: Vec<(MachineId, Vec<PresetInfo>)> = machines
            .iter()
            .filter(|_| own)
            .map(|m| (m.id.clone(), s.machines.presets_for(&s.profiles, &m.id)))
            .filter(|(_, presets)| presets.len() > 1)
            .collect();
        let asks = machine.as_ref().is_some_and(|m| {
            plotter.is_some_and(|p| matches!(p.transport, TransportSpec::File { .. }))
                && machines::needs_a_pick(m)
        });
        let cut_plotter = goes.map(|to| to.plotter);
        Self {
            machines,
            machine,
            simulators,
            add,
            add_usb,
            add_hpgl,
            presets,
            held: Vec::new(),
            ahead: 0,
            written: None,
            asks,
            cut_plotter,
        }
    }

    /// Fills in the machine's jobs from the runner
    /// (`JobRunner::machine_summary`), and which machines keep their preset
    /// now: by a job here or of another FlatCraft (`elsewhere`), or by a
    /// mark.
    pub fn with_jobs(mut self, runner: &JobRunner, elsewhere: &HashSet<MachineId>) -> Self {
        if let Some(m) = &self.machine {
            (self.ahead, self.written) = runner.machine_summary(&m.id);
        }
        // The one it goes to also for where its roll comes from.
        let there = self.machine.iter().map(|m| &m.id);
        let more = there.filter(|id| self.presets.iter().all(|(p, _)| p != *id));
        for id in self.presets.iter().map(|(id, _)| id).chain(more) {
            let busy =
                elsewhere.contains(id) || runner.sending_on(id) || runner.machine_summary(id).0 > 0;
            let marked = || {
                let mut all = self.machines.iter();
                all.any(|m| &m.id == id && m.has_mark())
            };
            if busy {
                self.held.push((id.clone(), PRESET_BUSY));
            } else if marked() {
                self.held.push((id.clone(), PRESET_MARKED));
            }
        }
        self
    }
}

/// What a [`MachineChoice`] was made from: it is made again only when one
/// of these changed (a preset, the machines, the developer switch, the
/// pick, the document's plotter, a job), never on every frame.
#[derive(Debug, Clone, PartialEq)]
pub struct ChoiceKey {
    pub doc_id: u64,
    pub profiles_rev: u64,
    pub developer: bool,
    pub pick: Option<MachineId>,
    pub plotter_id: String,
    pub machines: machines::Machines,
    /// The runner (its address) and its revision.
    pub runner: (usize, u64),
    /// The machines another FlatCraft sends to.
    pub elsewhere: HashSet<MachineId>,
}

impl ChoiceKey {
    /// True if `self` is the key of the session `s` now; compares the
    /// machines in place, without copying them.
    pub fn matches(
        &self,
        s: &Session,
        doc_id: u64,
        pick: Option<&MachineId>,
        plotter_id: &str,
        elsewhere: &HashSet<MachineId>,
    ) -> bool {
        self.doc_id == doc_id
            && &self.elsewhere == elsewhere
            && self.profiles_rev == s.profiles.revision()
            && self.developer == s.prefs.developer
            && self.pick.as_ref() == pick
            && self.plotter_id == plotter_id
            && self.runner == runner_key(&s.jobs)
            && self.machines == s.machines
    }

    /// The key of the session `s` now.
    pub fn of(
        s: &Session,
        doc_id: u64,
        pick: Option<&MachineId>,
        plotter_id: &str,
        elsewhere: &HashSet<MachineId>,
    ) -> Self {
        Self {
            doc_id,
            profiles_rev: s.profiles.revision(),
            developer: s.prefs.developer,
            pick: pick.cloned(),
            plotter_id: plotter_id.to_string(),
            machines: s.machines.clone(),
            runner: runner_key(&s.jobs),
            elsewhere: elsewhere.clone(),
        }
    }
}

/// The runner's address and revision, for a [`ChoiceKey`].
fn runner_key(runner: &std::sync::Arc<JobRunner>) -> (usize, u64) {
    (std::sync::Arc::as_ptr(runner) as usize, runner.revision())
}

impl MachineChoice {
    /// The folder the machine saves into, as it names it; `None` when it
    /// asks.
    pub fn folder(&self) -> Option<PathBuf> {
        match &self.machine.as_ref()?.saving() {
            SaveTo::Remember(p) => p.clone(),
            SaveTo::Ask => None,
        }
    }
}

/// The heading of the kinds to add in the Machine list.
pub const ADD_HEADING: &str = "ADD";

/// The cutting software that takes the files of an export preset of
/// `vendor`.
pub fn export_software(vendor: &str) -> Option<&'static str> {
    match vendor.trim().to_lowercase().as_str() {
        "cricut" => Some("Cricut Design Space"),
        "silhouette" => Some("Silhouette Studio"),
        "brother" => Some("CanvasWorkspace"),
        _ => None,
    }
}

/// The card of a value an export machine does not use.
pub const EXPORT_CARD: &str = "This machine writes a file for another program's cutting software. The material and its speed, force and passes do not change the file.";

/// A cut value an HPGL machine may leave to the cutter's panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CutValue {
    Speed,
    Force,
}

/// The card of Speed and Force on an HPGL machine that writes a file.
pub const HPGL_CARD: &str = "This machine writes an HPGL file. HPGL carries no force, and a speed only when its preset sends one. Your cutter's panel sets the rest.";
/// The card of Speed and Force on an HPGL cutter over USB.
pub const HPGL_USB_CARD: &str = "This cutter takes HPGL over USB. FlatCraft sends no force, and a speed only when its preset sends one. Set them on the cutter's panel.";

/// The card of Speed and Force on the HPGL machine `plotter`: a file
/// ([`HPGL_CARD`]) or a cutter over USB ([`HPGL_USB_CARD`]).
pub fn hpgl_card(plotter: &PlotterProfile) -> &'static str {
    if plotter.is_send_only() {
        HPGL_USB_CARD
    } else {
        HPGL_CARD
    }
}

/// Why Force is dimmed on an HPGL cutter over USB.
pub const USB_NO_FORCE: &str =
    "FlatCraft sends no force to this cutter. Set the force on its panel.";
/// Why Speed is dimmed on an HPGL cutter over USB whose speed unit
/// nobody knows yet (no `vs_range`).
pub const USB_NO_SPEED: &str =
    "FlatCraft sends no speed to this cutter. Set the speed on its panel.";
/// Why Speed is dimmed on an HPGL cutter over USB that could take a
/// speed, while its preset sends none.
pub const USB_NO_SPEED_YET: &str = "FlatCraft sends no speed to this cutter, so it cuts at the speed on its panel. Your own preset can send one (VS): set it in Machines, under Presets.";

/// Why Speed is dimmed on an HPGL cutter over USB whose preset sends
/// `VS{v}`.
pub fn usb_speed_sent(v: u16) -> String {
    format!(
        "FlatCraft sends speed VS{v} from this cutter's preset, instead of the speed on its panel. Change it in Machines, under Presets."
    )
}

/// Why `value` is dimmed on an HPGL machine; `None` for any other
/// machine. HPGL carries no force, and a speed (`VS`) only when the
/// preset sets one; the cutter's panel sets the rest. A cutter over USB
/// gets no file, so its texts speak of the panel only.
pub fn hpgl_reason(plotter: &PlotterProfile, value: CutValue) -> Option<String> {
    let Protocol::Hpgl {
        speed, vs_range, ..
    } = plotter.protocol
    else {
        return None;
    };
    if plotter.is_send_only() {
        return Some(match (value, speed) {
            (CutValue::Force, _) => USB_NO_FORCE.into(),
            (CutValue::Speed, None) if vs_range.is_none() => USB_NO_SPEED.into(),
            (CutValue::Speed, None) => USB_NO_SPEED_YET.into(),
            (CutValue::Speed, Some(v)) => usb_speed_sent(v),
        });
    }
    Some(match (value, speed) {
        (CutValue::Force, _) => {
            "An HPGL file has no force in it. Set the force on your cutter.".into()
        }
        (CutValue::Speed, None) => "This file sends no speed, so your cutter uses its own. Your own preset can send one (VS): set it in Machines, under Presets.".into(),
        (CutValue::Speed, Some(v)) => {
            format!("This file sends speed VS{v} from its preset. Change it in Machines, under Presets.")
        }
    })
}

/// The preset the job is written with: the machine's
/// ([`MachineChoice::cut_plotter`]; a File Output machine's Format decides
/// for a document on a shipped File Output preset), else the document's.
/// Speed and Force follow it, so they say what the file holds.
pub(crate) fn written_with(snap: &Snapshot) -> Option<&PlotterProfile> {
    snap.cut_plotter.as_ref().or(snap.plotter.as_ref())
}

/// What a dimmed `value` shows on an HPGL machine: what the file holds.
/// "-" when the file holds none, never the material's number.
pub(crate) fn hpgl_shown(plotter: &PlotterProfile, value: CutValue) -> String {
    match (value, &plotter.protocol) {
        (CutValue::Speed, Protocol::Hpgl { speed: Some(v), .. }) => v.to_string(),
        _ => "-".into(),
    }
}

/// Why Material, Speed, Force and Passes are dimmed for an export
/// machine; `None` for any other machine.
pub fn export_reason(snap: &Snapshot) -> Option<String> {
    let p = snap.plotter.as_ref()?;
    if !matches!(p.protocol, Protocol::Export { .. }) {
        return None;
    }
    let software = export_software(&p.vendor).unwrap_or("cutting software");
    Some(format!(
        "Your {software} sets the material and the cut settings."
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_device::ProfileStore;

    fn plotter(id: &str) -> PlotterProfile {
        let dir = tempfile::tempdir().unwrap();
        ProfileStore::load(dir.path())
            .unwrap()
            .plotter(id)
            .unwrap()
            .clone()
    }

    const FORCE: &str = "An HPGL file has no force in it. Set the force on your cutter.";
    const NO_SPEED: &str = "This file sends no speed, so your cutter uses its own. Your own preset can send one (VS): set it in Machines, under Presets.";

    #[test]
    fn hpgl_reason_names_what_the_file_leaves_to_the_cutter() {
        for id in ["silhouette-cameo-2", "cricut-design-space-svg"] {
            let p = plotter(id);
            assert_eq!(hpgl_reason(&p, CutValue::Speed), None, "{id}");
            assert_eq!(hpgl_reason(&p, CutValue::Force), None, "{id}");
        }
        let mut p = plotter("file-output-hpgl");
        let force = hpgl_reason(&p, CutValue::Force).unwrap();
        let no_speed = hpgl_reason(&p, CutValue::Speed).unwrap();
        assert_eq!(force, FORCE);
        assert_eq!(no_speed, NO_SPEED);
        assert_eq!(hpgl_shown(&p, CutValue::Speed), "-");
        assert_eq!(hpgl_shown(&p, CutValue::Force), "-");
        let Protocol::Hpgl { speed, .. } = &mut p.protocol else {
            panic!("{:?}", p.protocol)
        };
        *speed = Some(5);
        let vs = hpgl_reason(&p, CutValue::Speed).unwrap();
        assert_eq!(
            vs,
            "This file sends speed VS5 from its preset. Change it in Machines, under Presets."
        );
        assert_eq!(hpgl_reason(&p, CutValue::Force).unwrap(), FORCE);
        assert_eq!(hpgl_shown(&p, CutValue::Speed), "5");
        assert_eq!(hpgl_shown(&p, CutValue::Force), "-");
        for t in [HPGL_CARD, &force, &no_speed, &vs] {
            assert!(!t.contains('\u{2014}'), "{t}");
        }
    }
}
