//! The Cut bar: the Cut workspace's row of settings, drawn like the
//! Prepare ribbon (groups with footers, folding Full -> Icons -> Tile) in
//! the place the ribbon takes in Prepare.
//!
//! - Machine: the plotter and the mat.
//! - Material: the material, its speed, force and passes (with the change
//!   dot against the material and a reset in the field's card), and the
//!   blade depth for plotters whose blade is set by hand.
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
//! registry commands as Prepare's Job panel, one undo step each.

use egui::{Id, Response, RichText, Ui};
use flatcraft_core::document::{CutStrategy, WeedLines, WeedSettings};
use flatcraft_core::numexpr::{Field, Kind};
use serde_json::json;

use super::calc::{self, Number};
use super::collapse::{self, Fold, Group, Mode};
use super::cut::CutState;
use super::groups;
use super::icons::Icon;
use super::inspector::{blocks, job};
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
    CutOrder,
    Weeding,
    Show,
}

/// The groups in the bar's order.
pub const GROUPS: [BarGroup; 5] = [
    BarGroup::Machine,
    BarGroup::Material,
    BarGroup::CutOrder,
    BarGroup::Weeding,
    BarGroup::Show,
];

impl BarGroup {
    pub fn title(self) -> &'static str {
        match self {
            BarGroup::Machine => "Machine",
            BarGroup::Material => "Material",
            BarGroup::CutOrder => "Cut order",
            BarGroup::Weeding => "Weeding",
            BarGroup::Show => "Show",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            BarGroup::Machine => Icon::Plotter,
            BarGroup::Material => Icon::Layers,
            BarGroup::CutOrder => Icon::RouteTravel,
            BarGroup::Weeding => WEED_BOX_ICON,
            BarGroup::Show => Icon::Eye,
        }
    }

    /// The card of the group's footer and of its tile.
    pub fn card(self) -> &'static str {
        match self {
            BarGroup::Machine => {
                "The plotter that cuts this job and the mat the material sits on. Click for where the job goes."
            }
            BarGroup::Material => {
                "What you cut and how hard: the material, its speed, force and passes. Click for the material's other values (blade depth, overcut, track enhancing, corner mode), its tips and your last cut with it."
            }
            BarGroup::CutOrder => {
                "In which order the shapes are cut. Click to compare the orders side by side in the simulation."
            }
            BarGroup::Weeding => {
                "Extra cuts through the waste, so it peels off in small pieces after cutting (that is weeding): a box around your design and lines across the waste. Click for the box margin, one box per object and the line spacing."
            }
            BarGroup::Show => {
                "What the mat shows of the planned cut. It changes nothing in the cut itself. Click for the same switches with their names."
            }
        }
    }

    /// Its place in the bar's fold order: Show folds first, then Weeding,
    /// then Cut order, then Material; Machine is the last to go
    /// icon-only and never becomes a tile.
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
            BarGroup::Material => Fold {
                icons: 7,
                tile: Some(9),
            },
            BarGroup::Machine => Fold {
                icons: 8,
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

/// Draws the bar: a panel as tall as the workspace tile with the groups,
/// and the Debug panel switch at the right, icon-only (its name is its
/// tooltip), a tool for developers that should not take the groups'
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
                super::ribbon::toggle(ui, Mode::Icons, Icon::Debug, "Debug panel", cx.show_debug);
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
        groups::card(&resp, g.title(), g.card(), None, false);
        list_popup(&resp, |ui| {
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
        let resp = groups::footer_button(ui, g.id(), g.title(), top.width());
        set_name(ui, &resp, &footer_name(g));
        groups::card(&resp, g.title(), g.card(), None, false);
        list_popup(&resp, |ui| footer_list(ui, g, cx));
    });
}

/// The list a footer or a tile opens: it stays open while its values are
/// changed, also when a combo box in it opens over it and a value is
/// picked there, and closes on a click on the window outside it, on its
/// footer again, or Escape. Its open state is its own, not egui's one
/// open popup, so a combo box inside it does not close it.
fn list_popup(resp: &Response, add: impl FnOnce(&mut Ui)) {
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
fn sized<R>(ui: &mut Ui, w: f32, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.allocate_ui(egui::vec2(w, ui.spacing().interact_size.y), |ui| {
        ui.set_max_width(w);
        add(ui)
    })
    .inner
}

/// A field's label: its text, dimmed when the field is, with the field's
/// card. Painted only, so its name never clashes with the field's.
fn label(ui: &mut Ui, text: &str, card: &str, why: Option<&str>) {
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
fn lead_label(ui: &mut Ui, text: &str, card: &str) {
    let color = ui.visuals().text_color();
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), metrics::heading(), color);
    let (rect, r) = ui.allocate_exact_size(galley.size(), egui::Sense::hover());
    ui.painter().galley(rect.left_top(), galley, color);
    groups::card(&r, text, card, None, false);
}

/// A column of `rows` rows of the bar, [`COMPACT_HEIGHT`] each and
/// [`SIZE_GRID_GAP`] apart, in the middle of the bar's row (a grid does
/// not centre itself in a row). In a list it starts at the top.
fn block<R>(ui: &mut Ui, mode: Mode, rows: usize, add: impl FnOnce(&mut Ui) -> R) -> R {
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

/// The plotter's card in the bar.
pub const PLOTTER_CARD: &str = "The machine that cuts this job. It sets the speed and force ranges and how the job is sent. Pick File Output to write a file instead of cutting, or a Simulator to play the job without cutting anything.";

/// The heading of the simulators in the plotter list.
pub const SIMULATORS: &str = "SIMULATORS";

/// Machine: the plotter (the plotters, then the simulators) above the mat.
fn machine(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let snap = cx.snap;
    let w = combo_w(ui, mode);
    let mut plotter = None;
    let mut mat = None;
    grid(ui, mode, "flatcraft-cut-bar-machine", |ui| {
        label(ui, "Plotter", PLOTTER_CARD, None);
        plotter = sized(ui, w, |ui| plotter_combo(ui, snap, w));
        ui.end_row();
        let card = super::prepare::mat_card(snap);
        label(ui, "Mat", &card, None);
        mat = sized(ui, w, |ui| mat_combo(ui, snap, w));
        ui.end_row();
    });
    if let Some(id) = plotter {
        cx.run("job.set_plotter", json!({ "id": id }));
    }
    if let Some(id) = mat {
        cx.run("job.set_media", json!({ "id": id }));
    }
}

/// The plotter combo. Returns the picked plotter's id.
fn plotter_combo(ui: &mut Ui, snap: &Snapshot, w: f32) -> Option<String> {
    let current = &snap.job.plotter_id;
    let full = snap
        .plotter
        .as_ref()
        .map_or(current.as_str(), |p| p.name.as_str());
    let name = job::fitting_plotter_name(ui, snap, w);
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt("flatcraft-cut-bar-plotter")
        .selected_text(name)
        .width(w)
        .truncate()
        .show_ui(ui, |ui| {
            let (sims, real): (Vec<_>, Vec<_>) = snap.plotters.iter().partition(|p| p.simulator);
            for p in &real {
                let r = ui.selectable_label(&p.id == current, &p.name);
                if r.clicked() && &p.id != current {
                    picked = Some(p.id.clone());
                }
            }
            if !sims.is_empty() {
                ui.separator();
                let h = ui.label(
                    RichText::new(SIMULATORS)
                        .font(metrics::caption())
                        .color(ui.visuals().weak_text_color()),
                );
                groups::card(
                    &h,
                    "Simulators",
                    "A simulator plays the job of the plotter it is named after, with that plotter's ranges and settings. Nothing is cut and no file is written.",
                    None,
                    true,
                );
                for p in &sims {
                    let r = ui.selectable_label(&p.id == current, &p.name);
                    if r.clicked() && &p.id != current {
                        picked = Some(p.id.clone());
                    }
                }
            }
        })
        .response;
    set_name(ui, &r, "Plotter");
    groups::card(
        &r,
        "Plotter",
        &format!("{PLOTTER_CARD} Now: {full}."),
        None,
        false,
    );
    picked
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

/// The blade depth the Material group shows: the material's hint, only
/// for a plotter whose blade depth is set by hand (no automatic blade).
pub fn blade_text(snap: &Snapshot) -> Option<String> {
    let p = snap.plotter.as_ref()?;
    if p.capabilities.auto_blade {
        return None;
    }
    let m = snap.material.as_ref()?;
    Some(
        m.blade_depth_hint
            .as_deref()
            .map(str::trim)
            .filter(|h| !h.is_empty())
            .unwrap_or("no hint")
            .to_string(),
    )
}

/// The card of the Blade line.
pub const BLADE_CARD: &str = "How deep to set the blade by hand on this plotter, as the material suggests. Turn the blade's cap to this number before you cut. It comes from the material; change it in Settings, in the presets.";

/// Why the cut values are dimmed.
pub const PICK_FIRST: &str = "Pick a plotter and a material first: they give the cut values.";

/// Material: the material (and the blade depth under it), then speed
/// above force, and passes.
fn material(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let snap = cx.snap;
    let t = Tokens::of(ui.visuals());
    let w = combo_w(ui, mode);
    let mut picked = None;
    grid(ui, mode, "flatcraft-cut-bar-material", |ui| {
        // The material leads its group: the decision the rest follows.
        lead_label(ui, "Material", &materials::picker_card(snap));
        let r = ui
            .allocate_ui(egui::vec2(w, ui.spacing().interact_size.y), |ui| {
                ui.set_width(w);
                materials::picker(ui, snap, &t)
            })
            .inner;
        set_name(ui, &r.0, "Material");
        groups::card(&r.0, "Material", &materials::picker_card(snap), None, false);
        picked = r.1;
        ui.end_row();
        if let Some(blade) = blade_text(snap) {
            label(ui, "Blade", BLADE_CARD, None);
            // A read-only value named "Blade", as in the panels.
            let color = ui.visuals().text_color();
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
            });
            groups::card(&r, "Blade", BLADE_CARD, None, false);
            ui.end_row();
        }
    });
    if let Some(id) = picked {
        cx.run("job.set_material", json!({ "id": id }));
    }
    let values = match (&snap.plotter, &snap.material) {
        (Some(p), Some(m)) => Some((p.clone(), m.clone())),
        _ => None,
    };
    let job = snap.job.clone();
    let mut set = Vec::new();
    let rows = |p: &flatcraft_device::PlotterProfile, m: &flatcraft_device::MaterialProfile| {
        [
            (
                "Speed",
                "speed",
                Setting::Speed,
                job.primary().speed.map(f64::from),
                f64::from(m.speed),
                (f64::from(p.speed_range[0]), f64::from(p.speed_range[1])),
            ),
            (
                "Force",
                "force",
                Setting::Force,
                job.primary().force.map(f64::from),
                f64::from(m.force),
                (f64::from(p.force_range[0]), f64::from(p.force_range[1])),
            ),
            (
                "Passes",
                "passes",
                Setting::Passes,
                job.primary().passes.map(f64::from),
                f64::from(m.passes),
                (
                    f64::from(p.passes_range[0].max(1)),
                    f64::from(p.passes_range[1]),
                ),
            ),
        ]
    };
    let all = values.as_ref().map(|(p, m)| rows(p, m));
    let names = [("Speed", "speed"), ("Force", "force"), ("Passes", "passes")];
    // A typed speed above the plotter's top is clamped; the field's card
    // says so while the clamped speed is still the job's (as in the Job
    // panel).
    let eleven = job::eleven_shown(cx.prepare, snap).then_some(super::settings::ELEVEN);
    let mut over: Option<(bool, f64)> = None;
    let mut column = |ui: &mut Ui, id: &str, which: &[usize]| {
        grid(ui, mode, id, |ui| {
            for &i in which {
                match &all {
                    Some(rows) => {
                        let (name, key, setting, value, preset, range) = rows[i];
                        let note = (setting == Setting::Speed).then_some(eleven).flatten();
                        let n = bar_number(ui, name, setting, value, preset, range, note);
                        if let Some(v) = n.set {
                            set.push((key, v));
                        }
                        if let Some(o) = n.over {
                            over = Some((o, range.1));
                        }
                    }
                    None => {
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
            material_id: snap.job.primary().material_id.clone(),
            speed: top as u32,
        });
    }
    for (key, v) in set {
        // null removes this override only.
        let value = match v {
            Some(n) => json!(n.round() as u32),
            None => serde_json::Value::Null,
        };
        cx.run("job.set_overrides", json!({ key: value }));
    }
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
/// while `value` differs from the material's `preset`. `note` is a line
/// the card adds in the warning colour (the clamped speed). The field's card
/// says what it does and its range; while it is changed, the card also
/// has a button that puts the preset back.
pub fn bar_number(
    ui: &mut Ui,
    label_text: &str,
    setting: Setting,
    value: Option<f64>,
    preset: f64,
    (lo, hi): (f64, f64),
    note: Option<&str>,
) -> BarNumber {
    let shown = value.unwrap_or(preset);
    let changed = value.is_some_and(|v| v != preset);
    let card = format!(
        "{} From {lo} to {hi}. {}",
        setting.card(),
        calc::hint(Kind::Plain)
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
        let spec = Number::new(field).width(width);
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
        if typed && v.round() != shown.round() {
            out = Some(Some(v.round()));
        }
        change_dot(ui, changed);
        let reset = changed.then(|| Reset {
            says: format!("the material says {preset}"),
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

/// The cut strategies, in the order the combo lists them.
const STRATEGIES: [CutStrategy; 3] = [
    CutStrategy::Quality,
    CutStrategy::Fast,
    CutStrategy::OutlinesLast,
];

/// Cut order: the cut strategy.
fn order(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let current = cx.snap.job.primary().strategy;
    let w = combo_w(ui, mode);
    let mut picked = None;
    block(ui, mode, 1, |ui| {
        let r = egui::ComboBox::from_id_salt("flatcraft-cut-bar-strategy")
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
            .response;
        set_name(ui, &r, "Strategy");
        groups::card(&r, "Strategy", job::STRATEGY_CARD, None, false);
    });
    if let Some(s) = picked {
        cx.run(
            "job.set_strategy",
            json!({ "strategy": flatcraft_engine::simulate::strategy_name(s) }),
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
    for tip in [
        egui::Tooltip::for_enabled(r),
        egui::Tooltip::for_disabled(r),
    ] {
        tip.show(|ui| {
            let t = Tokens::of(ui.visuals());
            groups::card_ui(ui, title, card, None);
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
    }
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
    let w = cx.snap.job.primary().weed;
    let default = WeedSettings::default();
    let labelled = matches!(mode, Mode::Full | Mode::List);
    let lines_w = if mode == Mode::List {
        combo_w(ui, mode).max(weed_lines_width(ui))
    } else {
        weed_lines_width(ui)
    };
    let mut set = None;
    block(ui, mode, 2, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = metrics::SPACE_2;
            let changed = w.weed_box != default.weed_box;
            // Its width never changes with its state: no jump on a click.
            let r =
                groups::compact_switch(ui, WEED_BOX_ICON, "Weed box", labelled, true, w.weed_box);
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
            if card_with_reset(&r, "Weed box", Setting::WeedBox.card(), None, reset) {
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
            if card_with_reset(&r, "Weed lines", Setting::WeedLines.card(), None, reset) {
                set = Some(json!({ "lines": job::weed_lines_key(default.lines) }));
            }
        });
    });
    if let Some(params) = set {
        cx.run("job.set_weeding", params);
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
pub const SHOW_NAMES: [&str; 5] = [
    "Grid",
    "Order numbers",
    "Travel",
    "Weed paths",
    "Kept and waste",
];

const SWITCHES: [Switch; 5] = [
    Switch {
        name: SHOW_NAMES[0],
        icon: Icon::Grid,
        card: "Shows the grid printed on the mat, to check where things sit. It is the same switch as Grid in Prepare.",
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
        card: "Shows the weed box and weed lines on the mat, dashed blue: extra cuts through the waste so it peels off easily. This switch only shows or hides them here and never changes the cut. Turn weeding on or off in the Weeding group.",
    },
    Switch {
        name: SHOW_NAMES[4],
        icon: Icon::Layers,
        card: "Shows what you keep after cutting as plain paper and the waste, the part you throw away, with a light hatch. Each object's Keep setting in Prepare decides it.",
    },
];

/// Why the Show switches of the plan are dimmed while there is none.
pub const NO_PLAN: &str = "There is no planned cut to show yet. Import or turn on something to cut, or fix what the Cut panel names.";

/// Why the Show switches of the plan are dimmed in the simulation view.
pub const IN_SIMULATION: &str =
    "The simulation shows its own lines. Go back to the job to use these.";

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
            0 => None,
            _ if sim => Some(IN_SIMULATION),
            _ if !planned && cx.cut.planning() => Some(super::cut::PLANNING_SEND),
            _ if !planned => Some(NO_PLAN),
            3 => weed_why,
            _ => None,
        };
        let on = *switch_value(cx, i);
        let r = groups::compact_switch(ui, s.icon, s.name, labelled, why.is_none(), on);
        groups::card(&r, s.name, s.card, why, false);
        if r.clicked() {
            let v = switch_value(cx, i);
            *v = !*v;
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
pub const SENDS_TO_CARD: &str =
    "Where the job goes: over USB to the plotter, as a file into this folder, or to the simulator.";

/// What a group's footer opens.
fn footer_list(ui: &mut Ui, g: BarGroup, cx: &mut BarCx) {
    let t = Tokens::of(ui.visuals());
    blocks::panel_spacing(ui);
    match g {
        BarGroup::Machine => {
            blocks::labels(ui, &["Sends to"]);
            match &cx.snap.plotter {
                Some(p) => {
                    let to = super::cut::transport_text(&p.transport, cx.snap);
                    blocks::data_row(ui, "Sends to", SENDS_TO_CARD, &to, None);
                }
                None => {
                    blocks::note(ui, "Pick a plotter first.", t.text_dim);
                }
            }
        }
        BarGroup::Material => material_list(ui, cx, &t),
        BarGroup::CutOrder => job::compare_link(ui, cx.actions),
        BarGroup::Weeding => {
            job::weeding_values(ui, cx.snap, sheet_kept(cx), &t, cx.actions);
        }
        BarGroup::Show => show_switches(ui, Mode::List, cx),
    }
}

/// The name of the button that opens the material in Settings.
pub const EDIT_MATERIAL: &str = "Edit material...";

/// The Material list: the material's values that are changed in its
/// preset (blade depth, overcut, track enhancing, corner mode), its tips
/// and notes, the last cut with it, and "Edit material...".
fn material_list(ui: &mut Ui, cx: &mut BarCx, t: &Tokens) {
    let snap = cx.snap;
    let Some(m) = &snap.material else {
        blocks::note(ui, "Pick a material first.", t.text_dim);
        return;
    };
    job::advanced_rows(ui, snap, t);
    materials::skipped_note(ui, snap, t);
    job::tips_body(ui, snap, t);
    job::last_time(ui, snap, t, cx.actions);
    ui.add_space(metrics::SPACE_4);
    let b = ui.button(EDIT_MATERIAL);
    groups::card(
        &b,
        EDIT_MATERIAL,
        &format!(
            "Opens {} in Settings, in the presets, where you change its values, its tips and your notes.",
            m.name
        ),
        None,
        false,
    );
    if b.clicked() {
        cx.actions.push(Action::EditMaterial(m.id.clone()));
        ui.close();
    }
}
