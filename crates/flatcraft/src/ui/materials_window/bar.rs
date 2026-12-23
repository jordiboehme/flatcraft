//! The Materials bar, right of the workspace tile: a panel as tall as the
//! tile, drawn like the Jobs bar and the Journal's (groups with footers,
//! folding through [`collapse::show`]), without a Debug switch.
//!
//! - View: List over Graph.
//! - Values for: the machine the numbers are for over the units they show
//!   in.
//! - Find: the search field and Shown over Type and Brand.
//! - Yours: "New material..." and "Make my own copy" of the picked one.
//!
//! Yours gives way first, then View goes icon-only, then Values for gets
//! narrow and becomes its tile; Find gets narrow last. View and Find never
//! become tiles.

use egui::{Id, Ui, vec2};
use flatcraft_engine::materials;

use super::list::Units;
use super::{Do, Frame, MaterialsWindowState, View, text};
use crate::ui::collapse::{self, Fold, Group, Mode};
use crate::ui::cut_bar::{self, COMBO_NARROW, LIST_W, block, sized};
use crate::ui::frame::FrameCx;
use crate::ui::groups::{self, card};
use crate::ui::icons::Icon;
use crate::ui::journal::bar::{button, field, named, widest};
use crate::ui::metrics::{
    self, BUTTON_GAP, COMPACT_HEIGHT, CUT_ROW, CUT_TOOLS_ROW, GROUP_GAP, RIBBON_PAD,
};
use crate::ui::ribbon;
use crate::ui::settings::set_name;
use crate::ui::theme;

/// The widths of the controls (fixed sizes, see docs/design/ui-rules.md):
/// the machine; the search field, with Type as wide under it; Shown, with
/// Brand as wide under it. While a group is folded its combos are
/// [`COMBO_NARROW`].
const MACHINE_W: f32 = 184.0;
const SEARCH_W: f32 = 240.0;
const SHOWN_W: f32 = 168.0;
/// The search field and Type while Find is folded.
const SEARCH_NARROW: f32 = 136.0;

// ---------------------------------------------------------------- groups

/// The groups of the bar, left to right.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MaterialsGroup {
    View,
    ValuesFor,
    Find,
    Yours,
}

/// The groups in the bar's order.
pub const GROUPS: [MaterialsGroup; 4] = [
    MaterialsGroup::View,
    MaterialsGroup::ValuesFor,
    MaterialsGroup::Find,
    MaterialsGroup::Yours,
];

impl MaterialsGroup {
    pub fn title(self) -> &'static str {
        match self {
            MaterialsGroup::View => "View",
            MaterialsGroup::ValuesFor => "Values for",
            MaterialsGroup::Find => "Find",
            MaterialsGroup::Yours => "Yours",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            MaterialsGroup::View => Icon::Layers,
            MaterialsGroup::ValuesFor => Icon::Machines,
            MaterialsGroup::Find => Icon::Search,
            MaterialsGroup::Yours => Icon::Plus,
        }
    }

    /// The card of the group's footer and of its tile.
    pub fn card(self) -> &'static str {
        match self {
            MaterialsGroup::View => {
                "List or graph: the materials with their best settings, or where they cut."
            }
            MaterialsGroup::ValuesFor => {
                "The machine the numbers are for, and the units they show in."
            }
            MaterialsGroup::Find => {
                "Search, and show only some materials: of a type, a brand, or by what you know about them."
            }
            MaterialsGroup::Yours => {
                "Your own materials: make a new one, or a copy of the picked one to change its facts."
            }
        }
    }

    /// Its place in the bar's fold order (see the module's text).
    fn fold(self) -> Fold {
        let (icons, tile) = match self {
            MaterialsGroup::Yours => (1, Some(2)),
            MaterialsGroup::View => (3, None),
            MaterialsGroup::ValuesFor => (4, Some(5)),
            MaterialsGroup::Find => (6, None),
        };
        Fold { icons, tile }
    }

    /// The accessible id of its footer and its tile.
    fn id(self) -> Id {
        Id::unique(("flatcraft-materials-bar-group", self))
    }

    fn draw(self) -> fn(&mut Ui, Mode, &mut BarCx) {
        match self {
            MaterialsGroup::View => |ui, m, cx| group(ui, m, MaterialsGroup::View, cx),
            MaterialsGroup::ValuesFor => |ui, m, cx| group(ui, m, MaterialsGroup::ValuesFor, cx),
            MaterialsGroup::Find => |ui, m, cx| group(ui, m, MaterialsGroup::Find, cx),
            MaterialsGroup::Yours => |ui, m, cx| group(ui, m, MaterialsGroup::Yours, cx),
        }
    }
}

/// The id of the bar, for [`collapse::level`].
pub fn bar_id() -> Id {
    Id::unique("flatcraft-materials-bar")
}

// ---------------------------------------------------------------- drawing

/// What the bar draws with and works on.
struct BarCx<'a> {
    st: &'a mut MaterialsWindowState,
    f: &'a Frame,
}

/// Draws the bar in a frame as tall as the workspace tile. What was asked
/// for is done after the frame drew
/// ([`crate::ui::FlatCraftApp::materials_workspace`]).
pub fn show(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    theme::tight(ui.style_mut());
    let t = cx.app.tokens;
    let mut full = ui.available_rect_before_wrap();
    full.set_height(metrics::TILE_HEIGHT);
    ui.painter().rect(
        full,
        t.ribbon_radius,
        t.panel,
        egui::Stroke::new(metrics::HAIRLINE, t.border),
        egui::StrokeKind::Inside,
    );
    ui.spacing_mut().item_spacing.x = BUTTON_GAP;
    let st = &mut cx.app.ui.materials;
    // Taken for the drawing: the controls write into the rest of the state.
    if let Some(now) = st.drawn_from.take() {
        let sig = signature(st, &now.0.frame);
        let mut bar = BarCx {
            st,
            f: &now.0.frame,
        };
        ui.scope_builder(
            egui::UiBuilder::new()
                .max_rect(full.shrink2(RIBBON_PAD))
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
                collapse::show(ui, bar_id(), sig, CUT_TOOLS_ROW, &groups, &mut bar);
            },
        );
        st.drawn_from = Some(now);
    }
    ui.advance_cursor_after_rect(full);
}

/// The Units choice in the machine's numbers: its short name.
fn machine_units(st: &MaterialsWindowState) -> &str {
    let conv = st.cache.conv.as_ref();
    conv.map_or(text::MACHINE_UNITS, |c| c.short.as_str())
}

/// What the widths of the groups depend on, besides the window: the short
/// name of the machine's units and the machine's name.
fn signature(st: &MaterialsWindowState, f: &Frame) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (machine_units(st), &f.machine_name).hash(&mut h);
    h.finish()
}

/// A group: its controls in a row [`CUT_ROW`] tall with its footer under
/// them, or only its tile. The footer and the tile open the same controls
/// as a list.
fn group(ui: &mut Ui, mode: Mode, g: MaterialsGroup, cx: &mut BarCx) {
    if matches!(mode, Mode::Collapsed | Mode::List) {
        let resp = groups::tile_of(ui, g.id(), g.icon(), g.title(), CUT_TOOLS_ROW);
        card(&resp, g.title(), g.card(), None, false);
        list(&resp, g, cx);
        return;
    }
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing.y = GROUP_GAP;
        let top = ui
            .allocate_ui_with_layout(
                vec2(ui.available_width(), CUT_ROW),
                egui::Layout::left_to_right(egui::Align::Min),
                |ui| {
                    ui.set_min_height(CUT_ROW);
                    controls(ui, mode, g, cx);
                },
            )
            .response
            .rect;
        let resp = groups::footer_button(ui, g.id(), g.title(), top.width());
        card(&resp, g.title(), g.card(), None, false);
        list(&resp, g, cx);
    });
}

/// The list the footer or the tile `resp` of `g` opens. Values for and
/// Find stay open while the person types and picks there; a click in View
/// or Yours does it and closes the list.
fn list(resp: &egui::Response, g: MaterialsGroup, cx: &mut BarCx) {
    match g {
        MaterialsGroup::View | MaterialsGroup::Yours => {
            crate::ui::jobs::bar::list_popup(resp, |ui| controls(ui, Mode::List, g, cx));
        }
        MaterialsGroup::ValuesFor | MaterialsGroup::Find => {
            cut_bar::list_popup(resp, |ui| controls(ui, Mode::List, g, cx));
        }
    }
}

fn controls(ui: &mut Ui, mode: Mode, g: MaterialsGroup, cx: &mut BarCx) {
    ui.spacing_mut().interact_size.y = COMPACT_HEIGHT;
    match g {
        MaterialsGroup::View => view(ui, mode, cx),
        MaterialsGroup::ValuesFor => values_for(ui, mode, cx),
        MaterialsGroup::Find => find(ui, mode, cx),
        MaterialsGroup::Yours => yours(ui, mode, cx),
    }
}

// ---------------------------------------------------------------- View

/// List over Graph; the one that shows is pressed.
fn view(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    block(ui, mode, 2, |ui| {
        for (v, icon, name) in [
            (View::List, Icon::Layers, text::LIST),
            (View::Graph, Icon::RouteTravel, text::GRAPH),
        ] {
            let mut on = cx.st.view == v;
            ribbon::toggle(ui, mode, icon, name, text::VIEW_HINT, &mut on);
            if on {
                cx.st.view = v;
            }
        }
    });
}

// ---------------------------------------------------------------- Values for

/// The machine over the units.
fn values_for(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    if mode == Mode::List {
        let name_w = widest(ui, [text::MACHINE, text::UNITS].into_iter());
        let w = LIST_W - name_w - ui.spacing().item_spacing.x;
        block(ui, mode, 1, |ui| {
            named(ui, name_w, (text::MACHINE, text::MACHINE_HINT), |ui| {
                machine(ui, w, cx);
            });
            named(ui, name_w, (text::UNITS, text::UNITS_HINT), |ui| {
                units(ui, cx);
            });
        });
        return;
    }
    let w = if mode == Mode::Full {
        MACHINE_W
    } else {
        COMBO_NARROW
    };
    block(ui, mode, 2, |ui| {
        machine(ui, w, cx);
        ui.horizontal(|ui| units(ui, cx));
    });
}

/// The machine combo, `w` wide.
fn machine(ui: &mut Ui, w: f32, cx: &mut BarCx) {
    let (st, f) = (&mut *cx.st, cx.f);
    let r = sized(ui, w, |ui| {
        egui::ComboBox::from_id_salt("flatcraft-materials-machine")
            .selected_text(&f.machine_name)
            .width(w)
            .truncate()
            .show_ui(ui, |ui| {
                for (id, name) in &f.machines {
                    let on = f.machine.as_ref() == Some(id);
                    if ui.selectable_label(on, name).clicked() {
                        st.machine = Some(id.clone());
                    }
                }
            })
            .response
    });
    set_name(ui, &r, text::MACHINE);
    card(&r, text::MACHINE, text::MACHINE_HINT, None, false);
}

/// The machine's numbers or grams and mm/s; an export machine has grams
/// only.
fn units(ui: &mut Ui, cx: &mut BarCx) {
    let why = cx.f.export.then_some(text::UNITS_EXPORT_WHY);
    let now = cx.f.units(cx.st.units);
    let short = machine_units(cx.st).to_string();
    for (u, name) in [
        (Units::Machine, short.as_str()),
        (Units::GramsMmS, text::GRAMS),
    ] {
        let r = ui.add_enabled(why.is_none(), egui::Button::selectable(now == u, name));
        card(&r, text::UNITS, text::UNITS_HINT, why, false);
        if r.clicked() {
            cx.st.units = u;
        }
    }
}

// ---------------------------------------------------------------- Find

/// The combo `name`, `w` wide: picks one of `choices` into `value`; a
/// choice may have a card of its own.
fn combo<T: PartialEq + Clone>(
    ui: &mut Ui,
    (name, hint): (&str, &str),
    w: f32,
    value: &mut T,
    choices: &[(T, &str, Option<&str>)],
) {
    let shown = choices
        .iter()
        .find(|(v, ..)| v == value)
        .or(choices.first())
        .map_or("", |(_, n, _)| n);
    let r = sized(ui, w, |ui| {
        egui::ComboBox::from_id_salt(("flatcraft-materials-filter", name))
            .selected_text(shown)
            .width(w)
            .truncate()
            .show_ui(ui, |ui| {
                for (v, n, hint) in choices {
                    let r = ui.selectable_label(v == value, *n);
                    if let Some(hint) = hint {
                        card(&r, n, hint, None, true);
                    }
                    if r.clicked() {
                        *value = v.clone();
                    }
                }
            })
            .response
    });
    set_name(ui, &r, name);
    card(&r, name, hint, None, false);
}

fn search(ui: &mut Ui, w: f32, cx: &mut BarCx) {
    let r = ui.add(field(&mut cx.st.query, w).hint_text(text::SEARCH_PLACEHOLDER));
    set_name(ui, &r, text::SEARCH);
    card(&r, text::SEARCH, text::SEARCH_HINT, None, false);
}

fn shown(ui: &mut Ui, w: f32, cx: &mut BarCx) {
    let choices = [
        materials::Shown::Everything,
        materials::Shown::HasMySetting,
        materials::Shown::TriedHere,
        materials::Shown::StartingGuessesOnly,
    ]
    .map(|s| {
        let (name, hint) = shown_label(s);
        (s, name, Some(hint))
    });
    combo(
        ui,
        (text::SHOWN, text::SHOWN_HINT),
        w,
        &mut cx.st.shown,
        &choices,
    );
}

fn shown_label(s: materials::Shown) -> (&'static str, &'static str) {
    match s {
        materials::Shown::Everything => (text::EVERYTHING, text::EVERYTHING_HINT),
        materials::Shown::HasMySetting => (text::HAS_MY_SETTING, text::HAS_MY_SETTING_HINT),
        materials::Shown::TriedHere => (text::TRIED_HERE, text::TRIED_HERE_HINT),
        materials::Shown::StartingGuessesOnly => (text::STARTING_ONLY, text::STARTING_ONLY_HINT),
    }
}

fn of_type(ui: &mut Ui, w: f32, cx: &mut BarCx) {
    let mut choices = vec![(None, text::ALL_TYPES, None)];
    choices.extend((cx.f.lists.types.iter()).map(|(id, n)| (Some(id.clone()), n.as_str(), None)));
    combo(
        ui,
        (text::TYPE, text::TYPE_HINT),
        w,
        &mut cx.st.type_filter,
        &choices,
    );
}

fn brand(ui: &mut Ui, w: f32, cx: &mut BarCx) {
    let mut choices = vec![(None, text::ALL_BRANDS, None)];
    choices.extend((cx.f.lists.brands.iter()).map(|b| (Some(b.clone()), b.as_str(), None)));
    combo(
        ui,
        (text::BRAND, text::BRAND_HINT),
        w,
        &mut cx.st.brand_filter,
        &choices,
    );
}

/// The search field and Shown over Type and Brand; in the list one per
/// line, the combos with their names.
fn find(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    if mode == Mode::List {
        let name_w = widest(ui, [text::SHOWN, text::TYPE, text::BRAND].into_iter());
        let w = LIST_W - name_w - ui.spacing().item_spacing.x;
        block(ui, mode, 1, |ui| {
            search(ui, ui.available_width(), cx);
            for (name, hint, add) in [
                (
                    text::SHOWN,
                    text::SHOWN_HINT,
                    shown as fn(&mut Ui, f32, &mut BarCx),
                ),
                (text::TYPE, text::TYPE_HINT, of_type),
                (text::BRAND, text::BRAND_HINT, brand),
            ] {
                named(ui, name_w, (name, hint), |ui| add(ui, w, cx));
            }
        });
        return;
    }
    let (left, right) = if mode == Mode::Full {
        (SEARCH_W, SHOWN_W)
    } else {
        (SEARCH_NARROW, COMBO_NARROW)
    };
    block(ui, mode, 2, |ui| {
        ui.horizontal(|ui| {
            search(ui, left, cx);
            shown(ui, right, cx);
        });
        ui.horizontal(|ui| {
            of_type(ui, left, cx);
            brand(ui, right, cx);
        });
    });
}

// ---------------------------------------------------------------- Yours

/// "New material..." and "Make my own copy" of the picked material.
fn yours(ui: &mut Ui, mode: Mode, cx: &mut BarCx) {
    let labelled = mode == Mode::Full;
    let r = button(ui, mode, labelled, Icon::Plus, text::NEW_MATERIAL, true);
    card(&r, text::NEW_MATERIAL, text::NEW_MATERIAL_HINT, None, false);
    if r.clicked() {
        cx.st.asked.push(Do::NewMaterial);
    }
    let why = match cx.st.detail() {
        None if cx.st.selected.is_some() => Some(text::NO_NUMBERS),
        None => Some(text::PICK_ONE),
        Some(d) if d.material.own => Some(materials::ALREADY_YOURS),
        Some(_) => None,
    };
    let r = button(
        ui,
        mode,
        labelled,
        Icon::Duplicate,
        text::COPY,
        why.is_none(),
    );
    card(&r, text::COPY, text::COPY_HINT, why, false);
    if r.clicked() && why.is_none() {
        cx.st.asked.push(Do::Copy);
    }
}
