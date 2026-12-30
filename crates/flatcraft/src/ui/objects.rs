//! The Objects panel: a filter field, then one row per object with its
//! kind, name, a mark for linked copies, file status, an eye to show or
//! hide it and scissors to skip its cut. The two toggles are quiet until
//! the row is hovered, and clear when the object is hidden or skipped. The
//! filter only hides rows: the selection stays as it is, and the header
//! says how many selected objects it hides. At the bottom, the project's
//! notes, folded to their first words. What a selected object is (its
//! name, size, file and linked copies) is in the inspector on the right.
//!
//! With two or more steps the list works like layers: a heading per step
//! in cut order (colour dot, name, tool, object count, eye) with the
//! step's objects under it. A click makes the step active, a double-click
//! renames it in place, a heading dragged up or down changes the cut
//! order, and rows dropped on a heading move into its step. The header's
//! Add step button adds one after the active step. With one step there
//! is no heading and the list looks as it always did.

use std::collections::BTreeSet;

use egui::{Rect, RichText, Ui};
use serde_json::json;

use super::context_menu;
use super::icons::{self, Icon};
use super::jobs::tree::Swatch;
use super::prepare::{ObjView, PrepareState, Snapshot};
use super::rails::{Side, SidePanel};
use super::theme::Tokens;
use super::{Action, ICON_SIZE, metrics};

/// A small icon with an accessible name.
fn badge(ui: &mut Ui, icon: Icon, name: &str, colour: egui::Color32) {
    badge_icon(ui, icon, name, colour).on_hover_text(name);
}

fn badge_icon(ui: &mut Ui, icon: Icon, name: &str, colour: egui::Color32) -> egui::Response {
    let tex = icons::texture_colored(ui.ctx(), icon, metrics::ICON_COMPACT, colour);
    ui.add(
        egui::Image::from_texture(egui::load::SizedTexture::new(
            tex.id(),
            egui::Vec2::splat(metrics::ICON_COMPACT),
        ))
        .alt_text(name),
    )
}

/// [`badge`] with a hover card that says more than its name.
fn badge_with(ui: &mut Ui, icon: Icon, name: &str, card: &str, colour: egui::Color32) {
    let r = badge_icon(ui, icon, name, colour);
    super::groups::card(&r, name, card, None, false);
    // A screen reader has it without the pointer, too.
    let whole = super::groups::full(card);
    ui.ctx()
        .accesskit_node_builder(r.id, |n| n.set_description(whole));
}

/// The icon and kind name of `o`'s row.
pub fn kind_of(o: &ObjView) -> (Icon, &'static str) {
    if o.text.is_some() {
        (Icon::Text, "Text")
    } else if o.handwriting.is_some() {
        (Icon::Handwriting, "Handwriting")
    } else if o.is_bridge() {
        (Icon::Bridge, "Bridge")
    } else if let Some(shape) = &o.basic_shape {
        let kind = shape.kind();
        (super::shape_tool::icon(kind), kind.name())
    } else if o.raster() {
        (Icon::ImageFile, "Traced image")
    } else if o.kind == flatcraft_engine::commands::sources::FileKind::Pdf {
        (Icon::SvgFile, "PDF")
    } else if o.kind == flatcraft_engine::commands::sources::FileKind::Dxf {
        (Icon::SvgFile, "DXF")
    } else {
        (Icon::SvgFile, "SVG")
    }
}

pub fn show(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    super::inspector::blocks::panel_spacing(ui);
    let query = filter_text(st, snap).to_string();
    let shown = shown_rows(snap, &query);
    let note = shown.as_ref().map(|shown| {
        let objects = snap
            .objects
            .iter()
            .filter(|o| shown.contains(&o.id))
            .count();
        let out = snap
            .selection
            .iter()
            .filter(|id| !shown.contains(id))
            .count();
        let total = snap.objects.len();
        (
            filter_note(objects, total),
            filter_note_card(objects, total, out),
        )
    });
    let note = note.as_ref().map(|(n, c)| (n.as_str(), c.as_str()));
    let fold = super::rails::header_with_buttons(
        ui,
        SidePanel::Objects,
        Side::Left,
        "Objects",
        note,
        |ui| add_step_button(ui, snap, actions),
    );
    if fold {
        st.panels.set_collapsed(SidePanel::Objects, true);
    }
    filter_field(ui, st, snap);
    // The Notes sit at the bottom of the panel; the list fills the room
    // between the filter and them, and scrolls on its own.
    let panel_h = ui.available_height();
    egui::Panel::bottom("flatcraft-objects-notes")
        .resizable(false)
        .show_separator_line(false)
        .frame(egui::Frame::new())
        .show(ui, |ui| {
            super::inspector::blocks::panel_spacing(ui);
            notes(ui, st, snap, actions, panel_h * NOTES_MAX_SHARE);
        });
    egui::ScrollArea::vertical()
        .id_salt("flatcraft-objects-list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            super::inspector::blocks::panel_spacing(ui);
            if snap.objects.is_empty() {
                ui.label(
                    RichText::new("Nothing here yet. Import a design to get started.")
                        .color(t.text_dim),
                );
            } else if shown.as_ref().is_some_and(|s| s.is_empty()) {
                ui.add(
                    egui::Label::new(RichText::new(NO_MATCH).color(t.text_dim))
                        .wrap()
                        .selectable(false),
                );
            }
            if snap.several_steps() {
                // Like layers: a heading per step in cut order, its
                // objects under it.
                for (i, step) in snap.steps.iter().enumerate() {
                    step_heading(ui, st, snap, i, step, t, actions);
                    if !step_folded(st, snap, step.id) {
                        let only = Some(step.id);
                        tree_rows(ui, st, snap, t, actions, shown.as_ref(), only, None, 0);
                    }
                }
            } else {
                tree_rows(ui, st, snap, t, actions, shown.as_ref(), None, None, 0);
            }
            top_level_drop(ui, snap, t, actions);
        });
}

// ---------------------------------------------------------------- steps

/// The accessible name and title of the header's Add step button.
pub const ADD_STEP: &str = "Add step";
/// The accessible name of the field that renames a step in its heading.
pub const STEP_NAME_FIELD: &str = "Step name";

/// The accessible name of the heading of the step `name`.
pub fn step_heading_name(name: &str) -> String {
    format!("{name} (step)")
}

/// The card of the Add step button.
pub const ADD_STEP_CARD: &str = "Adds a step after the active one and makes it active, so new objects go into it.\nUse a step when part of the design needs another tool, material or force: a pen drawing first, then the blade cuts around it. Steps are cut one after the other, like layers.";
/// Why Add step is dimmed at the most steps.
pub const ADD_STEP_FULL: &str =
    "A project has at most 9 steps. Remove one first, or move its objects into another step.";
/// The card of a step heading.
pub const STEP_HEADING_CARD: &str = "These objects are cut together with one tool and one set of settings. A click makes the step active: new objects go into it.\nSteps are cut top to bottom. Click the active one to see all steps at full strength. Double-click renames. Drag it to change the order, drop objects on it to move them. Right-click for more.";
/// The card of a step's eye.
pub const STEP_EYE_CARD: &str = "Hides this step on the mat, so its lines are not in the way. A hidden step is still cut.\nIt is only a view, to work on the others.";
/// The card of the colour swatches of a step.
pub const STEP_COLOUR_CARD: &str = "The colour of this step's lines on the mat and in the preview. The plotter never sees it.\nIt only helps you tell the steps apart.";
/// The row label of a step's material colour.
pub const MATERIAL_COLOUR: &str = "Material colour";
/// The card of the material colour row and of its named colours.
pub const MATERIAL_COLOUR_CARD: &str = "The colour of the sheet this step is cut from, or of the pen it draws with. It changes no line of your design.\nLike red vinyl for step 1 and gold for step 2. FlatCraft shows it in Layout, Prepare and Jobs and asks for it at the step's turn. With one sheet, leave it at None.";
/// The card of the None choice of the material colour.
pub const MATERIAL_COLOUR_NONE_CARD: &str =
    "No colour: FlatCraft shows no swatch for this step and does not ask for a colour.";
/// The name of the button that picks any material colour.
pub const MATERIAL_COLOUR_OTHER: &str = "Other colour...";
/// The card of [`MATERIAL_COLOUR_OTHER`].
pub const MATERIAL_COLOUR_OTHER_CARD: &str =
    "Opens a picker with any colour, for a sheet that is not in the list.";

/// The accessible name of the material colour choice `name` ("None" or
/// one of `theme::MATERIAL_COLOUR_NAMES`).
pub fn material_colour_name(name: &str) -> String {
    format!("{MATERIAL_COLOUR} {name}")
}

/// The card of Rename in the heading menu.
pub const STEP_RENAME_CARD: &str = "Gives the step a name that says what it does, like \"Pen lines\" or \"Kiss cut\". Enter keeps it, Esc keeps the old one.";
/// The card of Add step after in the heading menu.
pub const ADD_STEP_AFTER_CARD: &str = "Adds a new step right after this one and makes it active. It starts with this step's material and settings.";
/// The card of Remove step in the heading menu.
pub const REMOVE_STEP_CARD: &str = "Removes this step. If it holds objects, FlatCraft asks whether they move into the step before it or go with it. Undo brings it back.";
/// Why Remove step is dimmed for the last step.
pub const REMOVE_LAST_WHY: &str = "The last step cannot be removed. A project always has one.";

/// The name of a projection's link mark: the step of its original.
pub fn projection_mark(from: Option<&str>) -> String {
    match from {
        Some(step) => format!("Projection from {step}"),
        None => "Projection".to_string(),
    }
}

/// The hover card of a projection's link mark: what a projection is.
pub const PROJECTION_CARD: &str = "A live copy of an object of another step. Its shape, place, turn and size follow the original, so moving either one moves both.\nIts cut settings and shape edits are its own, and it can have an outline of its own, like a sticker border. Step > Detach from original in its right-click menu makes it a plain object.";

/// A step heading dragged in the list: it changes the cut order.
#[derive(Debug, Clone)]
struct StepDrag {
    id: u32,
}

/// A step heading being renamed in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepRename {
    pub doc_id: u64,
    pub id: u32,
    pub name: String,
    /// The field has not had the keyboard yet.
    pub fresh: bool,
}

/// The question before a step with objects is removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveStepAsk {
    pub doc_id: u64,
    pub id: u32,
    pub name: String,
    pub objects: usize,
    /// The step its objects move into: the one before, or the one after
    /// for the first step (as `steps.remove` does).
    pub into: String,
}

/// The title of the Remove step question.
pub fn remove_step_title(name: &str, objects: usize) -> String {
    if objects == 1 {
        format!("Remove {name} with 1 object?")
    } else {
        format!("Remove {name} with {objects} objects?")
    }
}

/// The `steps.show` that makes `step` the active step.
fn activate_step(doc_id: u64, step: u32) -> Action {
    Action::run(doc_id, "steps.show", json!({ "id": step, "active": true }))
}

/// Whether the step `id` is folded away in the list.
fn step_folded(st: &PrepareState, snap: &Snapshot, id: u32) -> bool {
    st.folded_steps.contains(&(snap.doc_id, id))
}

/// The colour of the step colour `colour`, as the mat draws its lines.
pub(crate) fn step_colour(snap: &Snapshot, t: &Tokens, colour: u8) -> egui::Color32 {
    super::canvas::step_rgb(t, colour, snap.mat_colour)
}

/// Why no step can be added now, `None` when one can.
fn add_step_why(snap: &Snapshot) -> Option<&'static str> {
    (snap.steps.len() >= flatcraft_core::document::MAX_STEPS).then_some(ADD_STEP_FULL)
}

/// The header's Add step button: a step after the active one, made
/// active. Dimmed at the most steps.
fn add_step_button(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let why = add_step_why(snap);
    let b = metrics::ICON_BUTTON;
    let resp = ui
        .add_enabled_ui(why.is_none(), |ui| {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(b, b), egui::Sense::click());
            let enabled = ui.is_enabled();
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::accesskit::Role::Button, enabled, ADD_STEP)
            });
            if ui.is_rect_visible(rect) {
                let t = Tokens::of(ui.visuals());
                let lit = enabled && (resp.hovered() || resp.has_focus());
                if lit {
                    ui.painter().rect_filled(rect, t.radius, t.surface);
                }
                let ink = if lit { t.text } else { t.text_dim };
                let tex = icons::texture_colored(ui.ctx(), Icon::Plus, metrics::ICON_COMPACT, ink);
                let tint = if enabled {
                    egui::Color32::WHITE
                } else {
                    egui::Color32::WHITE.gamma_multiply(0.4)
                };
                ui.painter().image(
                    tex.id(),
                    Rect::from_center_size(rect.center(), egui::Vec2::splat(metrics::ICON_COMPACT)),
                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                    tint,
                );
            }
            resp
        })
        .inner;
    super::groups::card(&resp, ADD_STEP, ADD_STEP_CARD, why, false);
    if resp.clicked() && why.is_none() {
        actions.push(Action::AddStep {
            doc_id: snap.doc_id,
            after: snap.active_step.0,
        });
    }
}

/// The heading of the step `step` (number `i` in the cut order): the fold
/// arrow, the square of its material colour, or the dot of its step colour
/// when it has none, the name, the tool, the object count and the eye. The active step's heading is filled in its colour.
#[allow(clippy::too_many_arguments)]
fn step_heading(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    i: usize,
    step: &super::prepare::StepRow,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    let colour = step_colour(snap, t, step.colour);
    let folded = step_folded(st, snap, step.id);
    let renaming = st
        .step_rename
        .as_ref()
        .is_some_and(|r| r.doc_id == doc_id && r.id == step.id);
    let (rect, row) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        egui::Sense::click_and_drag(),
    );
    let label = step_heading_name(&step.name);
    row.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::accesskit::Role::Button,
            true,
            step.active,
            label.clone(),
        )
    });
    let over = row.contains_pointer();
    if !renaming {
        row.dnd_set_drag_payload(StepDrag { id: step.id });
    }
    let hover = heading_drop(&row, snap, i, step, actions);
    if ui.is_rect_visible(rect) {
        // A step with a square shows no second colour.
        let tint = step.material_colour.map_or(colour, |_| t.text_dim);
        let fill = if step.active {
            tint.gamma_multiply(0.2)
        } else if over {
            t.surface
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, t.radius, fill);
        paint_drop(ui, rect, hover, t);
    }
    // The fold arrow, a button of its own.
    let arrow = egui::Rect::from_center_size(
        egui::pos2(
            rect.left() + ROW_INSET + metrics::ICON_COMPACT / 2.0,
            rect.center().y,
        ),
        egui::Vec2::splat(metrics::ICON_BUTTON),
    );
    let fold = ui.interact(
        arrow,
        ui.make_persistent_id(("step-fold", doc_id, step.id)),
        egui::Sense::click(),
    );
    let fold_name = if folded {
        format!("Open step {}", step.name)
    } else {
        format!("Fold step {}", step.name)
    };
    fold.widget_info(|| {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, fold_name.clone())
    });
    super::groups::card(
        &fold,
        &fold_name,
        if folded {
            "Shows the objects of this step under its heading."
        } else {
            "Folds the objects of this step away, so the list is shorter. They stay on the mat and are still cut."
        },
        None,
        false,
    );
    if fold.clicked() {
        if folded {
            st.folded_steps.remove(&(doc_id, step.id));
        } else {
            st.folded_steps.insert((doc_id, step.id));
        }
    }
    let chevron = if folded {
        Icon::ChevronRight
    } else {
        Icon::ChevronDown
    };
    let tex = icons::texture_colored(ui.ctx(), chevron, metrics::ICON_COMPACT, t.text_dim);
    ui.painter().image(
        tex.id(),
        egui::Rect::from_center_size(arrow.center(), egui::Vec2::splat(metrics::ICON_COMPACT)),
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
    // The step's one mark: the square of its material colour, else the dot
    // of its step colour.
    let dot = egui::pos2(
        arrow.right() + metrics::SPACE_2 + metrics::ICON_COMPACT / 2.0,
        rect.center().y,
    );
    let mut on_square = false;
    if let Some(sheet) = step.material_colour {
        let square = Rect::from_center_size(dot, egui::Vec2::splat(metrics::MARKER_W));
        let r = ui.interact(square, row.id.with("sheet"), egui::Sense::hover());
        let s = Swatch::named(sheet);
        super::jobs::panel::paint_swatch(ui, t, &s, square, &r);
        on_square = super::jobs::panel::swatch_card(ui, &s, &r);
    } else {
        ui.painter()
            .circle_filled(dot, metrics::ICON_COMPACT / 3.0, colour);
    }
    let mut text = rect;
    text.set_left(dot.x + metrics::ICON_COMPACT / 2.0 + metrics::SPACE_2);
    text.set_right(rect.right() - TOGGLE - metrics::SPACE_8);
    let mut renamed = None;
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            if renaming {
                renamed = rename_field(ui, st);
                return;
            }
            let ink = if step.hidden { t.text_dim } else { t.text };
            // The name gives way to the tool and the count, so nothing
            // reaches the eye. In a very narrow panel the tool goes first,
            // then the count.
            let count = egui::WidgetText::from(
                RichText::new(format!("{}", step.objects)).color(t.text_dim),
            )
            .into_galley(
                ui,
                Some(egui::TextWrapMode::Extend),
                f32::INFINITY,
                egui::TextStyle::Body,
            );
            let gap = ui.spacing().item_spacing.x;
            let room = ui.available_width() - gap - count.size().x;
            let badge = metrics::ICON_COMPACT + gap;
            let with_badge = room >= badge;
            let name_w = if with_badge { room - badge } else { room };
            if name_w >= metrics::ICON_COMPACT {
                ui.scope(|ui| {
                    ui.set_max_width(name_w);
                    ui.add(
                        egui::Label::new(RichText::new(&step.name).color(ink).strong())
                            .truncate()
                            .selectable(false),
                    );
                });
            }
            let (icon, tool, tool_card) = match step.tool {
                flatcraft_core::document::Tool::Blade => {
                    (Icon::Cut, "Blade", "This step cuts with the blade.")
                }
                flatcraft_core::document::Tool::Pen => (
                    Icon::Pencil,
                    "Pen",
                    "This step draws with a pen in the tool holder.",
                ),
            };
            if with_badge {
                badge_with(ui, icon, tool, tool_card, t.text_dim);
            }
            if room >= 0.0 {
                ui.add(egui::Label::new(count).selectable(false));
            }
        },
    );
    if let Some(name) = renamed {
        st.step_rename = None;
        if let Some(name) = name.filter(|n| !n.trim().is_empty() && *n != step.name) {
            actions.push(Action::run(
                doc_id,
                "steps.set",
                json!({ "id": step.id, "name": name.trim() }),
            ));
        }
    }
    // The eye, after the row, so it wins its clicks.
    let eye = egui::Rect::from_center_size(
        egui::pos2(
            rect.right() - metrics::SPACE_2 - TOGGLE / 2.0,
            rect.center().y,
        ),
        egui::Vec2::splat(TOGGLE),
    );
    let (icon, eye_name) = if step.hidden {
        (Icon::EyeOff, format!("Show step {}", step.name))
    } else {
        (Icon::Eye, format!("Hide step {}", step.name))
    };
    let eye = toggle(
        ui,
        eye,
        u64::from(step.id),
        icon,
        &eye_name,
        "",
        step.hidden,
        true,
        step.active,
        t,
    );
    super::groups::card(&eye, &eye_name, STEP_EYE_CARD, None, false);
    if eye.clicked() {
        actions.push(Action::run(
            doc_id,
            "steps.show",
            json!({ "id": step.id, "hidden": !step.hidden }),
        ));
    }
    if !on_square {
        super::groups::card(&row, &step.name, STEP_HEADING_CARD, None, false);
    }
    if row.double_clicked() {
        // The first click of the double-click flipped All steps on the
        // active heading: a double-click only renames, so flip it back.
        if st.all_steps_flipped_by == Some((doc_id, step.id)) {
            st.all_steps_shown = !st.all_steps_shown;
        }
        st.all_steps_flipped_by = None;
        start_rename(st, doc_id, step);
    } else if row.clicked() && !fold.clicked() && !renaming {
        if step.active {
            // The active step clicked again: all steps at full strength,
            // and back.
            st.all_steps_shown = !st.all_steps_shown;
            st.all_steps_flipped_by = Some((doc_id, step.id));
        } else {
            actions.push(activate_step(doc_id, step.id));
            st.all_steps_flipped_by = None;
        }
        // The right panel shows the job, whatever is selected: with
        // several steps it starts with the active step's own settings.
        st.inspector = super::inspector::InspectorView::Job;
    }
    row.context_menu(|ui| step_menu(ui, st, snap, i, step, t, actions));
}

/// The 9 step colours as swatches, named "<name> 1" to "<name> 9", the
/// step's own colour `current` marked. Returns the colour clicked.
pub fn colour_swatches(
    ui: &mut Ui,
    snap: &Snapshot,
    t: &Tokens,
    name: &str,
    current: u8,
) -> Option<u8> {
    let mut picked = None;
    for c in 0..flatcraft_core::document::STEP_COLOURS as u8 {
        let name = format!("{name} {}", c + 1);
        let b = metrics::ICON_BUTTON;
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(b, b), egui::Sense::click());
        let on = c == current;
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::accesskit::Role::Button, true, on, name.clone())
        });
        if ui.is_rect_visible(rect) {
            if on || resp.hovered() {
                ui.painter().rect_stroke(
                    rect,
                    t.radius,
                    egui::Stroke::new(1.5, t.text),
                    egui::StrokeKind::Inside,
                );
            }
            ui.painter().circle_filled(
                rect.center(),
                metrics::ICON_COMPACT / 2.0 - 1.0,
                step_colour(snap, t, c),
            );
        }
        super::groups::card(&resp, &name, STEP_COLOUR_CARD, None, false);
        if resp.clicked() {
            picked = Some(c);
        }
    }
    picked
}

/// The key of the material colour row of step `step` in document
/// `doc_id`: the row's picker and the colour it keeps aside belong to
/// that step alone.
pub fn material_colour_key(doc_id: u64, step: u32) -> egui::Id {
    egui::Id::unique(("flatcraft-material-colour", doc_id, step))
}

/// Where the row `key` keeps the colour of its open picker, in egui's
/// temp data: `([u8; 3], u64)`, the colour and the pass
/// (`Context::cumulative_pass_nr`) it was last seen with its picker open.
pub fn material_colour_pending_id(key: egui::Id) -> egui::Id {
    key.with("pending")
}

/// The material colours as swatches: "None" first, the colours of
/// `Tokens::material_colours` named by `theme::MATERIAL_COLOUR_NAMES`,
/// then [`MATERIAL_COLOUR_OTHER`], which opens a colour picker. `current`
/// is marked (a colour not in the list marks "Other colour..."), `key` is
/// the row's ([`material_colour_key`]). Returns the pick, `Some(None)` for
/// None. A colour from the picker is returned once, when the picker
/// closes, so a drag in it is one change; a click on a swatch wins over
/// it.
pub fn material_colour_swatches(
    ui: &mut Ui,
    t: &Tokens,
    current: Option<[u8; 3]>,
    key: egui::Id,
) -> Option<Option<[u8; 3]>> {
    let mut picked = None;
    // A swatch was clicked, also the marked one.
    let mut swatch_clicked = false;
    let b = metrics::ICON_BUTTON;
    let radius = metrics::ICON_COMPACT / 2.0 - 1.0;
    let choices = std::iter::once(("None", None)).chain(
        super::theme::MATERIAL_COLOUR_NAMES
            .iter()
            .zip(t.material_colours)
            .map(|(n, c)| (*n, Some(c))),
    );
    for (short, colour) in choices {
        let name = material_colour_name(short);
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(b, b), egui::Sense::click());
        let on = colour == current;
        resp.widget_info(|| {
            egui::WidgetInfo::selected(egui::accesskit::Role::Button, true, on, name.clone())
        });
        if ui.is_rect_visible(rect) {
            let p = ui.painter();
            if on || resp.hovered() {
                p.rect_stroke(
                    rect,
                    t.radius,
                    egui::Stroke::new(1.5, t.text),
                    egui::StrokeKind::Inside,
                );
            }
            let c = rect.center();
            match colour {
                Some([r, g, bl]) => {
                    p.circle_filled(c, radius, egui::Color32::from_rgb(r, g, bl));
                }
                None => {
                    // An empty ring with a slash: no colour.
                    let d = radius * std::f32::consts::FRAC_1_SQRT_2;
                    p.line_segment(
                        [c + egui::vec2(-d, d), c + egui::vec2(d, -d)],
                        egui::Stroke::new(1.0, t.text_dim),
                    );
                }
            }
            // A ring on every swatch, so White shows on a light panel.
            p.circle_stroke(c, radius, egui::Stroke::new(1.0, t.field_border));
        }
        let card = if colour.is_none() {
            MATERIAL_COLOUR_NONE_CARD
        } else {
            MATERIAL_COLOUR_CARD
        };
        super::groups::card(&resp, &name, card, None, false);
        if resp.clicked() {
            swatch_clicked = true;
            if !on {
                picked = Some(colour);
            }
        }
    }
    // Any colour: the picker's colour is kept aside while it is open and
    // handed out once it closes. Both belong to `key`, so to one step.
    // A click on a swatch closes the picker too, and is the newer choice:
    // the picker's colour is dropped then.
    let other = current.filter(|c| !t.material_colours.contains(c));
    ui.push_id(key, |ui| {
        ui.spacing_mut().interact_size = egui::vec2(b, b);
        let popup_id = ui.auto_id_with("popup");
        let pending_id = material_colour_pending_id(key);
        let pass = ui.ctx().cumulative_pass_nr();
        let stored: Option<([u8; 3], u64)> = ui.data(|d| d.get_temp(pending_id));
        // Only a colour seen with its picker open in the pass before (or
        // in this one) counts: a picker that went away unseen (the step
        // changed, the row was hidden) never writes later.
        let pending = stored
            .filter(|(_, seen)| seen + 1 >= pass && !swatch_clicked)
            .map(|(c, _)| c);
        let mut rgb = pending.or(current).unwrap_or(t.material_colours[0]);
        let resp = ui.color_edit_button_srgb(&mut rgb);
        super::settings::set_name(ui, &resp, MATERIAL_COLOUR_OTHER);
        ui.ctx().accesskit_node_builder(resp.id, |node| {
            node.set_toggled(if other.is_some() {
                egui::accesskit::Toggled::True
            } else {
                egui::accesskit::Toggled::False
            });
        });
        super::groups::card(
            &resp,
            MATERIAL_COLOUR_OTHER,
            MATERIAL_COLOUR_OTHER_CARD,
            None,
            false,
        );
        let pending = if resp.changed() { Some(rgb) } else { pending };
        if egui::Popup::is_id_open(ui.ctx(), popup_id) {
            ui.data_mut(|d| match pending {
                Some(p) => {
                    d.insert_temp(pending_id, (p, pass));
                }
                None => {
                    d.remove::<([u8; 3], u64)>(pending_id);
                }
            });
        } else {
            ui.data_mut(|d| d.remove::<([u8; 3], u64)>(pending_id));
            if let Some(p) = pending.filter(|p| Some(*p) != current) {
                picked = Some(Some(p));
            }
        }
    });
    picked
}

/// Starts renaming `step` in its heading.
fn start_rename(st: &mut PrepareState, doc_id: u64, step: &super::prepare::StepRow) {
    st.step_rename = Some(StepRename {
        doc_id,
        id: step.id,
        name: step.name.clone(),
        fresh: true,
    });
}

/// The name field in a heading being renamed. `Some(Some(name))` when
/// the name is kept (Enter, or a click elsewhere), `Some(None)` when Esc
/// cancels it, `None` while it is typed.
fn rename_field(ui: &mut Ui, st: &mut PrepareState) -> Option<Option<String>> {
    let r = st.step_rename.as_mut()?;
    // Esc leaves the field in this frame; a handler may have taken the
    // key before the panel draws (see `calc::note_keys`).
    let (_, escape) = super::calc::keys(ui.ctx());
    let edit = egui::TextEdit::singleline(&mut r.name)
        .desired_width(f32::INFINITY)
        .min_size(egui::vec2(0.0, metrics::CONTROL));
    let out = edit.show(ui);
    let field = out.response;
    super::settings::set_name(ui, &field, STEP_NAME_FIELD);
    super::groups::card(&field, "Step name", STEP_RENAME_CARD, None, false);
    if r.fresh {
        // The whole name is selected, so typing replaces it.
        field.request_focus();
        let mut state = out.state;
        let all = egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(r.name.chars().count()),
        );
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), field.id);
        r.fresh = false;
        return None;
    }
    if escape {
        return Some(None);
    }
    if field.lost_focus() || !field.has_focus() {
        return Some(Some(r.name.clone()));
    }
    None
}

/// The right-click menu of a step heading: Rename, Colour (the swatches),
/// Add step after and Remove step.
#[allow(clippy::too_many_arguments)]
fn step_menu(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    i: usize,
    step: &super::prepare::StepRow,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    let r = ui.button("Rename");
    super::groups::card(&r, "Rename", STEP_RENAME_CARD, None, false);
    if r.clicked() {
        start_rename(st, doc_id, step);
        ui.close();
    }
    super::settings::painted_label(ui, "Colour");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = metrics::SPACE_2;
        if let Some(c) = colour_swatches(ui, snap, t, "Colour", step.colour) {
            actions.push(Action::run(
                doc_id,
                "steps.set",
                json!({ "id": step.id, "colour": c }),
            ));
            ui.close();
        }
    });
    ui.separator();
    let why = add_step_why(snap);
    let r = ui.add_enabled(why.is_none(), egui::Button::new("Add step after"));
    super::groups::card(&r, "Add step after", ADD_STEP_AFTER_CARD, why, false);
    if r.clicked() {
        actions.push(Action::AddStep {
            doc_id,
            after: step.id,
        });
        ui.close();
    }
    let last = (snap.steps.len() < 2).then_some(REMOVE_LAST_WHY);
    let r = ui.add_enabled(last.is_none(), egui::Button::new("Remove step"));
    super::groups::card(&r, "Remove step", REMOVE_STEP_CARD, last, false);
    if r.clicked() {
        if step.objects == 0 {
            actions.push(Action::run(
                doc_id,
                "steps.remove",
                json!({ "id": step.id }),
            ));
        } else {
            let into = if i == 0 { 1 } else { i - 1 };
            st.remove_step = Some(RemoveStepAsk {
                doc_id,
                id: step.id,
                name: step.name.clone(),
                objects: step.objects,
                into: snap
                    .steps
                    .get(into)
                    .map(|s| s.name.clone())
                    .unwrap_or_default(),
            });
        }
        ui.close();
    }
}

/// Makes the heading of `step` (number `i`) a drop target: rows dropped
/// on it move into its step (the whole selection when the row is part of
/// it), and it becomes the active step so the selection follows; a
/// heading dropped on its upper or lower half goes before or after it in
/// the cut order. Returns where a held row or heading would land.
fn heading_drop(
    row: &egui::Response,
    snap: &Snapshot,
    i: usize,
    step: &super::prepare::StepRow,
    actions: &mut Vec<Action>,
) -> Option<DropAt> {
    let doc_id = snap.doc_id;
    // The rows that move: the selection when the dragged row is in it.
    let moving = |p: &RowDrag| -> Vec<u64> {
        let leaves: Vec<u64> = p.ids.iter().flat_map(|d| snap.leaves_of(*d)).collect();
        if !leaves.is_empty() && leaves.iter().all(|l| snap.selection.contains(l)) {
            snap.selection.iter().copied().collect()
        } else {
            p.ids.clone()
        }
    };
    let rows_in = |p: &RowDrag| {
        moving(p)
            .iter()
            .any(|id| row_step(snap, *id).is_some_and(|s| s != step.id))
    };
    // A release takes the payload whatever its type: ask for the one
    // that is held.
    let rows = egui::DragAndDrop::has_payload_of_type::<RowDrag>(&row.ctx);
    if rows && let Some(p) = row.dnd_release_payload::<RowDrag>() {
        if rows_in(&p) {
            actions.push(Action::run(
                doc_id,
                "object.set_step",
                json!({ "ids": moving(&p), "step": step.id }),
            ));
            actions.push(activate_step(doc_id, step.id));
        }
        return None;
    }
    if row
        .dnd_hover_payload::<RowDrag>()
        .is_some_and(|p| rows_in(&p))
    {
        return Some(DropAt::Into);
    }
    // A heading: before or after this one.
    let at = |p: &StepDrag| -> Option<(DropAt, usize)> {
        let from = snap.steps.iter().position(|s| s.id == p.id)?;
        if p.id == step.id {
            return None;
        }
        let y = row.ctx.pointer_latest_pos()?.y;
        let before = y < row.rect.center().y;
        // `steps.move` takes the step out first, then puts it at index.
        let index = match (before, from < i) {
            (true, true) => i - 1,
            (true, false) => i,
            (false, true) => i,
            (false, false) => i + 1,
        };
        let drop = if before {
            DropAt::Behind
        } else {
            DropAt::InFront
        };
        (index != from).then_some((drop, index))
    };
    if rows {
        return None;
    }
    if let Some(p) = row.dnd_release_payload::<StepDrag>() {
        if let Some((_, index)) = at(&p) {
            actions.push(Action::run(
                doc_id,
                "steps.move",
                json!({ "id": p.id, "index": index }),
            ));
        }
        return None;
    }
    row.dnd_hover_payload::<StepDrag>()
        .and_then(|p| at(&p))
        .map(|(d, _)| d)
}

/// The card of Move them to in the Remove step question.
pub const REMOVE_MOVE_HINT: &str = "Removes the step and keeps its objects: they go into the step named on the button, with its settings.";
/// The card of Delete them too.
pub const REMOVE_DELETE_HINT: &str =
    "Removes the step and deletes its objects with it. Undo brings both back.";

/// The question before a step with objects is removed: move them into
/// the step before (the primary action), delete them too, or cancel. It
/// closes when its document is no longer shown or the step is gone.
pub fn remove_step_window(
    ctx: &egui::Context,
    slot: &mut Option<RemoveStepAsk>,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let Some(ask) = slot else {
        return;
    };
    if ask.doc_id != snap.doc_id || !snap.steps.iter().any(|s| s.id == ask.id) {
        *slot = None;
        return;
    }
    let dialog = super::dialog::Dialog::new(
        "remove-step",
        super::dialog::Kind::Warning,
        remove_step_title(&ask.name, ask.objects),
    )
    .about(snap.doc_id)
    .body("Its objects can move into another step, or go with it. Undo brings everything back.")
    .primary(format!("Move them to {}", ask.into))
    .primary_hint(REMOVE_MOVE_HINT)
    .secondary("Delete them too", false)
    .secondary_hint(REMOVE_DELETE_HINT);
    let objects = match dialog.show(ctx, t, |_| {}) {
        Some(super::dialog::Answer::Primary) => "move",
        Some(super::dialog::Answer::Secondary) => "delete",
        Some(super::dialog::Answer::Cancel) => {
            *slot = None;
            return;
        }
        None => return,
    };
    actions.push(Action::run(
        ask.doc_id,
        "steps.remove",
        json!({ "id": ask.id, "objects": objects }),
    ));
    *slot = None;
}

// ---------------------------------------------------------------- filter

/// The accessible name of the filter field.
pub const FILTER_NAME: &str = "Filter objects by name";
/// What the empty filter field says.
pub const FILTER_PLACEHOLDER: &str = "Find the droids you seek...";
/// The card of the filter field.
pub const FILTER_CARD: &str = "Shows only the rows that have your text in their name. It only hides rows in this list.\nUpper and lower case do not matter. A group whose name matches shows all its members. What is selected stays selected, and the mat shows everything. Press Esc in the field to clear it.";
/// The card of the filter field while there is nothing to filter.
pub const FILTER_EMPTY_WHY: &str =
    "There are no objects yet. Import a design, then type here to find one by its name.";
/// What the list says when the filter matches no row.
pub const NO_MATCH: &str = "Nothing matches. These are not the droids you are looking for.";
/// The header's note while a filter is on: "3 of 4 shown", the objects
/// the list shows of all of them.
pub fn filter_note(shown: usize, total: usize) -> String {
    format!("{shown} of {total} shown")
}

/// The card of the header's note: what it counts, and the selected
/// objects the filter leaves out, when there are any.
pub fn filter_note_card(shown: usize, total: usize, selected_out: usize) -> String {
    let what = if total == 1 { "object" } else { "objects" };
    let mut text = format!("{shown} of {total} {what} shown.");
    match selected_out {
        0 => text.push_str(" The filter only hides rows in this list. Clear it to see every row."),
        1 => text.push_str(
            " 1 selected object is not shown because of the filter. Clear the filter to see it.",
        ),
        n => text.push_str(&format!(
            " {n} selected objects are not shown because of the filter. Clear the filter to see them."
        )),
    }
    text
}

/// The filter typed for this document ("" when none).
pub fn filter_text<'a>(st: &'a PrepareState, snap: &Snapshot) -> &'a str {
    match &st.objects_filter {
        Some((doc, text)) if *doc == snap.doc_id => text,
        _ => "",
    }
}

/// The rows the filter `query` lets through (objects and groups), or
/// `None` while it is empty (every row shows). A row shows when its name
/// has the query in it (any case), when a group above it matches (the
/// members of a matching group stay under it), or, for a group, when
/// something inside it matches. While a filter is on, every group that
/// shows is drawn open; the groups the person folded open stay as they
/// were for when the filter is cleared.
pub fn shown_rows(snap: &Snapshot, query: &str) -> Option<BTreeSet<u64>> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    fn walk(
        snap: &Snapshot,
        parent: Option<u64>,
        q: &str,
        inherited: bool,
        out: &mut BTreeSet<u64>,
    ) -> bool {
        let mut any = false;
        for node in snap
            .tree
            .children(parent.map(flatcraft_core::document::ObjectId))
        {
            let id = node.0;
            let me = inherited
                || snap
                    .name_of(id)
                    .is_some_and(|n| n.to_lowercase().contains(q));
            if snap.is_group(id) {
                let inner = walk(snap, Some(id), q, me, out);
                if me || inner {
                    out.insert(id);
                    any = true;
                }
            } else if me && snap.object(id).is_some() {
                out.insert(id);
                any = true;
            }
        }
        any
    }
    let mut out = BTreeSet::new();
    walk(snap, None, &q, false, &mut out);
    Some(out)
}

/// The filter field: a panel row under the header. Escape in it clears
/// the filter and leaves the field (see `prepare_keys`); the next Escape
/// goes on as before (it clears the selection).
fn filter_field(ui: &mut Ui, st: &mut PrepareState, snap: &Snapshot) {
    let mut text = filter_text(st, snap).to_string();
    let w = ui.available_width();
    let (row, _) = ui.allocate_exact_size(egui::vec2(w, metrics::ROW), egui::Sense::hover());
    let field = Rect::from_center_size(row.center(), egui::vec2(w, metrics::CONTROL));
    let enabled = !snap.objects.is_empty();
    let resp = ui
        .scope_builder(egui::UiBuilder::new().max_rect(field), |ui| {
            ui.add_enabled(
                enabled,
                egui::TextEdit::singleline(&mut text)
                    .hint_text(FILTER_PLACEHOLDER)
                    .desired_width(f32::INFINITY)
                    .min_size(egui::vec2(w, metrics::CONTROL)),
            )
        })
        .inner;
    super::settings::set_name(ui, &resp, FILTER_NAME);
    let why = (!enabled).then_some(FILTER_EMPTY_WHY);
    super::groups::card(&resp, "Filter", FILTER_CARD, why, false);
    // Escape in the field clears it: egui drops the focus before the
    // keys of Layout run, so they clear it (`prepare_keys`) when the
    // field had the keys last frame.
    st.objects_filter_keys = resp.has_focus();
    st.objects_filter = (!text.is_empty()).then_some((snap.doc_id, text));
}

// ---------------------------------------------------------------- notes

/// The id of the Notes section (its open state is kept in the
/// preferences, `panel_sections`).
pub const NOTES_SECTION: &str = "left.notes";
/// At most this share of the panel's height goes to the open Notes; the
/// rest scrolls inside them, so the list keeps its room.
const NOTES_MAX_SHARE: f32 = 0.45;
/// The most words and letters of the notes in the folded Notes header and
/// on its card: more is in the section itself.
const NOTES_SUMMARY_WORDS: usize = 19;
const NOTES_SUMMARY_MAX: usize = 400;

/// What the folded Notes header shows: the notes on one line (the header
/// cuts it shorter still), else the description, else nothing.
pub fn notes_summary(notes: &str, description: &str) -> String {
    let text = if notes.trim().is_empty() {
        description
    } else {
        notes
    };
    let words: Vec<&str> = text.split_whitespace().collect();
    let some = &words[..words.len().min(NOTES_SUMMARY_WORDS)];
    let one = some.join(" ");
    if some.len() < words.len() || one.chars().count() > NOTES_SUMMARY_MAX {
        let cut: String = one.chars().take(NOTES_SUMMARY_MAX).collect();
        format!("{cut}...")
    } else {
        one
    }
}

/// The card of the Notes heading in the Objects panel.
pub const NOTES_HINT: &str = "Shows or hides the notes of this project: a one-line description and what to remember the next time you cut it.\nFolded, the header shows their first words.";
/// The card of the description field.
pub const DESCRIPTION_HINT: &str = "One line that says what this project is. It is saved in the project file.\nThe Start page shows it under the name, and so does the tab's card.";
/// The card of the notes field.
pub const NOTES_FIELD_HINT: &str = "Things to remember the next time you cut this: the mat, which side goes up, a force that worked.\nThey are saved in the project file and show again in the Prepare workspace, right above the send button. Undo takes back what you typed.";

/// A heading that opens and closes a section: a chevron and the title. Its
/// accessible name is `title`. Returns true when clicked.
pub fn section_toggle(ui: &mut Ui, title: &str, open: bool, hint: &str) -> bool {
    let icon = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let tex = icons::texture(ui.ctx(), icon, ICON_SIZE * 0.8);
    let image = egui::Image::from_texture(egui::load::SizedTexture::new(
        tex.id(),
        egui::Vec2::splat(ICON_SIZE * 0.8),
    ));
    let resp = ui.add(
        egui::Button::image_and_text(image, RichText::new(title).font(metrics::heading()))
            .frame(false),
    );
    super::settings::set_name(ui, &resp, title);
    let state = if open {
        "A click folds it away."
    } else {
        "A click opens it."
    };
    let hint = super::groups::with_more(hint, state);
    super::groups::card(&resp, title, &hint, None, false);
    resp.clicked()
}

/// The Notes section, folded at first: the project's one-line description
/// and its notes, at most `max_h` high (the rest scrolls). Each visit to a
/// field is one undo step: the typing goes in as it happens
/// (`document.set_notes` with a coalesce key per visit), so the document
/// is unsaved at once and Undo takes the whole visit back.
fn notes(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    actions: &mut Vec<Action>,
    max_h: f32,
) {
    let summary = notes_summary(&snap.notes, &snap.description);
    super::inspector::blocks::section(
        ui,
        NOTES_SECTION,
        "Notes",
        NOTES_HINT,
        &summary,
        false,
        |ui| {
            egui::ScrollArea::vertical()
                .id_salt("flatcraft-objects-notes-body")
                .max_height(max_h)
                // The panel holding the Notes is as tall as they were
                // last frame: without this the body would fit that old
                // height and the panel would never grow to show it.
                .min_scrolled_height(max_h)
                .auto_shrink([false, true])
                .show(ui, |ui| notes_fields(ui, st, snap, actions));
        },
        None,
    );
}

/// The description and notes fields of the Notes section.
fn notes_fields(ui: &mut Ui, st: &mut PrepareState, snap: &Snapshot, actions: &mut Vec<Action>) {
    ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
    let doc_id = snap.doc_id;
    super::settings::painted_label(ui, "Description");
    let mut description = snap.description.clone();
    let r = ui.add(
        egui::TextEdit::singleline(&mut description)
            .hint_text("What is this project?")
            .desired_width(f32::INFINITY),
    );
    super::settings::set_name(ui, &r, "Project description");
    super::groups::card(&r, "Description", DESCRIPTION_HINT, None, false);
    if r.gained_focus() {
        st.notes_burst += 1;
    }
    if r.changed() {
        actions.push(Action::run(
            doc_id,
            "document.set_notes",
            json!({
                "description": description,
                "coalesce_key": format!("description-{}", st.notes_burst),
            }),
        ));
    }
    ui.add_space(metrics::SPACE_4);
    super::settings::painted_label(ui, "Notes");
    let mut notes = snap.notes.clone();
    let r = ui.add(
        egui::TextEdit::multiline(&mut notes)
            .hint_text("Which mat, which side up, a force that worked...")
            .desired_rows(4)
            .desired_width(f32::INFINITY),
    );
    super::settings::set_name(ui, &r, "Project notes");
    super::groups::card(&r, "Notes", NOTES_FIELD_HINT, None, false);
    if r.gained_focus() {
        st.notes_burst += 1;
    }
    if r.changed() {
        actions.push(Action::run(
            doc_id,
            "document.set_notes",
            json!({
                "notes": notes,
                "coalesce_key": format!("notes-{}", st.notes_burst),
            }),
        ));
    }
}

/// How far a member's row is indented per group level.
const INDENT: f32 = metrics::INDENT;

/// A row dragged in the list: the objects or groups it moves into or out
/// of a group.
#[derive(Debug, Clone)]
struct RowDrag {
    ids: Vec<u64>,
}

/// The card of a group's fold arrow while a filter is on.
pub const FOLD_WHILE_FILTERING: &str = "While you filter the list, every group that shows is open, so you see what matches.\nClear the filter (Esc in the field) to fold or open groups again.";

/// The card of a group row.
pub const GROUP_ROW_HINT: &str = "A group: its objects act as one. A click selects them all, the arrow shows its members.\nDrag a row onto it or out below the list; its place decides what lies in front. Double-click renames.";

/// How clicks pick rows, with the keys of `os` (see [`row_click`]).
pub fn list_keys_hint(os: super::help::Os) -> String {
    let cmd = super::help::modifier_names(egui::Modifiers::COMMAND, os);
    format!(
        "{cmd}+click adds or removes a row, Shift+click selects all rows up to it, {cmd}+Shift+click adds those."
    )
}

static LIST_KEYS: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| list_keys_hint(super::help::Os::CURRENT));

/// The group row's sentence on changing one member.
pub const GROUP_MEMBER_HINT: &str = "A double-click on the mat picks one member.";

/// The card of the mark on a row whose file changed.
pub const SOURCE_CHANGED_CARD: &str = "The file has changed since the import. Use Reload source in the context menu or in Source in the inspector to bring the change in.";

/// The card of an object row.
pub const OBJECT_ROW_HINT: &str = "An object on the mat. A click selects it, a double-click renames it.\nDrag it up or down to change which lies in front: lower rows do. The eye hides it, the scissors set it to Skip, so the job leaves it out.";

/// The card of a group row with the keys of the list.
pub fn group_row_card() -> String {
    let card = super::groups::with_more(GROUP_ROW_HINT, GROUP_MEMBER_HINT);
    super::groups::with_more(&card, &LIST_KEYS)
}

/// The card of an object row with the keys of the list.
pub fn object_row_card() -> String {
    super::groups::with_more(OBJECT_ROW_HINT, &LIST_KEYS)
}

/// The rows of the children of `parent` (the top level for `None`), in
/// order, with the members of open groups under their group. With `step`,
/// only the rows of that step.
#[allow(clippy::too_many_arguments)]
fn tree_rows(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
    shown: Option<&BTreeSet<u64>>,
    step: Option<u32>,
    parent: Option<u64>,
    depth: usize,
) {
    let parent_id = parent.map(flatcraft_core::document::ObjectId);
    let bridges = bridges_in(snap, shown, step, parent);
    for node in snap.tree.children(parent_id) {
        let id = node.0;
        if !passes(shown, id) || !in_step(snap, step, id) {
            continue;
        }
        // Two or more bridges share one Bridges row, where the first is.
        if bridges.contains(&id) {
            if bridges.first() == Some(&id) {
                bridges_row(
                    ui,
                    st,
                    snap,
                    parent,
                    &bridges,
                    depth,
                    shown.is_some(),
                    t,
                    actions,
                );
                if shows_bridges(st, snap, shown, parent) {
                    for b in &bridges {
                        if let Some(o) = snap.object(*b) {
                            object_row(ui, st, snap, o, depth + 1, t, actions);
                        }
                    }
                }
            }
            continue;
        }
        if snap.is_group(id) {
            group_row(ui, st, snap, id, depth, shown.is_some(), t, actions);
            if shows_members(st, snap, shown, id) {
                tree_rows(ui, st, snap, t, actions, shown, step, Some(id), depth + 1);
            }
        } else if let Some(o) = snap.object(id) {
            object_row(ui, st, snap, o, depth, t, actions);
        }
    }
}

/// The bridges among the children of `parent` that the list shows, in
/// order, when there are two or more: they share one Bridges row. One
/// bridge keeps a row of its own.
fn bridges_in(
    snap: &Snapshot,
    shown: Option<&BTreeSet<u64>>,
    step: Option<u32>,
    parent: Option<u64>,
) -> Vec<u64> {
    let ids: Vec<u64> = snap
        .tree
        .children(parent.map(flatcraft_core::document::ObjectId))
        .into_iter()
        .map(|n| n.0)
        .filter(|id| passes(shown, *id) && in_step(snap, step, *id))
        .filter(|id| snap.object(*id).is_some_and(|o| o.is_bridge()))
        .collect();
    if ids.len() >= 2 { ids } else { Vec::new() }
}

/// Whether the Bridges row in `parent` shows its bridges: when the person
/// folded it open, and always while a filter is on (as groups do).
fn shows_bridges(
    st: &PrepareState,
    snap: &Snapshot,
    shown: Option<&BTreeSet<u64>>,
    parent: Option<u64>,
) -> bool {
    shown.is_some() || st.open_bridges.contains(&(snap.doc_id, parent))
}

/// The name of a Bridges row, as screen readers read it.
pub fn bridges_name(n: usize) -> String {
    format!("Bridges, {n} bridges")
}

/// The card of a Bridges row.
pub const BRIDGES_ROW_HINT: &str = "The bridges here, in one row so the list stays short. A click selects them all, the arrow shows each one.\nA bridge holds a part that would fall out, such as the middle of an O.";

/// One row for the bridges of `parent`: the fold arrow, the bridge icon,
/// "Bridges" and their count. A click selects them all (Cmd or Ctrl+click
/// adds them or takes them out); the arrow shows each bridge under it.
#[allow(clippy::too_many_arguments)]
fn bridges_row(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    parent: Option<u64>,
    bridges: &[u64],
    depth: usize,
    filtering: bool,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    use flatcraft_core::document::ObjectId;
    let doc_id = snap.doc_id;
    let open = filtering || st.open_bridges.contains(&(doc_id, parent));
    let selected = bridges.iter().all(|b| snap.selection.contains(b));
    let (rect, row) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        egui::Sense::click(),
    );
    let label = bridges_name(bridges.len());
    row.widget_info(|| {
        egui::WidgetInfo::selected(egui::accesskit::Role::Button, true, selected, label.clone())
    });
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            t.accent_layout.gamma_multiply(0.22)
        } else if row.contains_pointer() {
            t.surface
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, t.radius, fill);
    }
    let left = rect.left() + depth as f32 * INDENT;
    let arrow = egui::Rect::from_center_size(
        egui::pos2(
            left + ROW_INSET + metrics::ICON_COMPACT / 2.0,
            rect.center().y,
        ),
        egui::Vec2::splat(metrics::ICON_BUTTON),
    );
    let fold = ui.interact(
        arrow,
        ui.make_persistent_id(("bridges-fold", doc_id, parent)),
        egui::Sense::click(),
    );
    let fold_name = if open {
        "Fold the bridges"
    } else {
        "Show the bridges"
    };
    fold.widget_info(|| {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Button, !filtering, fold_name)
    });
    super::groups::card(
        &fold,
        fold_name,
        if filtering {
            FOLD_WHILE_FILTERING
        } else if open {
            "Folds the bridges back into one row. They stay as they are."
        } else {
            "Shows each bridge under this row, so you can pick, hide or rename one alone."
        },
        None,
        false,
    );
    if fold.clicked() && !filtering {
        if open {
            st.open_bridges.remove(&(doc_id, parent));
        } else {
            st.open_bridges.insert((doc_id, parent));
        }
    }
    let chevron = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let tex = icons::texture_colored(ui.ctx(), chevron, metrics::ICON_COMPACT, t.text_dim);
    let tint = if filtering {
        egui::Color32::WHITE.gamma_multiply(0.4)
    } else {
        egui::Color32::WHITE
    };
    ui.painter().image(
        tex.id(),
        egui::Rect::from_center_size(arrow.center(), egui::Vec2::splat(metrics::ICON_COMPACT)),
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
    let mut text = rect;
    text.set_left(rect.left() + icon_start(depth));
    text.set_right(rect.right() - 2.0 * TOGGLE - metrics::SPACE_8);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(text)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            badge(ui, Icon::Bridge, "Bridge", t.text_dim);
            ui.add(egui::Label::new(RichText::new("Bridges").color(t.text)).selectable(false));
            ui.add(
                egui::Label::new(RichText::new(format!("{}", bridges.len())).color(t.text_dim))
                    .selectable(false),
            );
        },
    );
    super::groups::card(&row, "Bridges", BRIDGES_ROW_HINT, None, false);
    if row.clicked() {
        let mods = ui.input(|i| i.modifiers);
        st.list_anchor = None;
        st.entered = parent.map(|g| (doc_id, g));
        let ids: Vec<u64> = if mods.command {
            let current: Vec<ObjectId> = snap.selection.iter().map(|i| ObjectId(*i)).collect();
            let unit: Vec<ObjectId> = bridges.iter().map(|b| ObjectId(*b)).collect();
            flatcraft_engine::lasso::combine(
                &current,
                &[unit],
                flatcraft_engine::lasso::Mode::Toggle,
            )
            .into_iter()
            .map(|i| i.0)
            .collect()
        } else {
            bridges.to_vec()
        };
        actions.push(Action::run(doc_id, "object.select", json!({ "ids": ids })));
    }
}

/// Whether the row `id` passes the filter (`shown`, `None` when off).
fn passes(shown: Option<&BTreeSet<u64>>, id: u64) -> bool {
    shown.is_none_or(|s| s.contains(&id))
}

/// The step of the row `id`: an object's own, a group's members' (a group
/// lies in one step as a whole).
pub fn row_step(snap: &Snapshot, id: u64) -> Option<u32> {
    snap.leaves_of(id)
        .first()
        .and_then(|l| snap.object(*l))
        .map(|o| o.step)
}

/// Whether the row `id` belongs under the heading of `step` (every row
/// does for `None`, with one step).
fn in_step(snap: &Snapshot, step: Option<u32>, id: u64) -> bool {
    step.is_none_or(|s| row_step(snap, id) == Some(s))
}

/// Whether the group `id` shows its members: when the person folded it
/// open, and every group that shows while a filter is on.
fn shows_members(
    st: &PrepareState,
    snap: &Snapshot,
    shown: Option<&BTreeSet<u64>>,
    id: u64,
) -> bool {
    shown.is_some() || st.open_groups.contains(&(snap.doc_id, id))
}

/// The rows of the list in order (objects and groups), the members of
/// open groups under their group, as [`tree_rows`] draws them: only the
/// rows the filter shows, so a Shift+click range never takes a row the
/// person cannot see.
pub fn list_rows(snap: &Snapshot, st: &PrepareState) -> Vec<u64> {
    fn walk(
        snap: &Snapshot,
        st: &PrepareState,
        shown: Option<&BTreeSet<u64>>,
        step: Option<u32>,
        parent: Option<u64>,
        out: &mut Vec<u64>,
    ) {
        let bridges = bridges_in(snap, shown, step, parent);
        for node in snap
            .tree
            .children(parent.map(flatcraft_core::document::ObjectId))
        {
            let id = node.0;
            if !passes(shown, id) || !in_step(snap, step, id) {
                continue;
            }
            // The Bridges row is no object: its bridges are rows only
            // while it is open.
            if bridges.contains(&id) {
                if bridges.first() == Some(&id) && shows_bridges(st, snap, shown, parent) {
                    out.extend(&bridges);
                }
                continue;
            }
            if snap.is_group(id) {
                out.push(id);
                if shows_members(st, snap, shown, id) {
                    walk(snap, st, shown, step, Some(id), out);
                }
            } else if snap.object(id).is_some() {
                out.push(id);
            }
        }
    }
    let shown = shown_rows(snap, filter_text(st, snap));
    let mut out = Vec::new();
    if snap.several_steps() {
        // Step by step in cut order, as the headings show them; a folded
        // step shows no rows.
        for step in &snap.steps {
            if !step_folded(st, snap, step.id) {
                walk(snap, st, shown.as_ref(), Some(step.id), None, &mut out);
            }
        }
    } else {
        walk(snap, st, shown.as_ref(), None, None, &mut out);
    }
    out
}

/// A click on the row of `node` (an object or a group), as lists do in
/// Finder, Explorer and Illustrator's layers: a plain click selects the
/// row, Cmd+click (Ctrl+click) flips it in or out of the selection, and
/// Shift+click selects every row from the last plain or Cmd click to this
/// one (Cmd+Shift adds the range). A group row stands for all its objects;
/// a row inside a group is picked inside it. Hidden objects in the range
/// are selected too: their rows are in the list.
fn row_click(
    st: &mut PrepareState,
    snap: &Snapshot,
    node: u64,
    mods: egui::Modifiers,
    actions: &mut Vec<Action>,
) {
    use flatcraft_core::document::ObjectId;
    let doc_id = snap.doc_id;
    let parent = |id: u64| snap.tree.parent(ObjectId(id)).map(|g| g.0);
    // The selection never spans steps: a row of another step than the
    // selection's starts a new selection there, whatever the keys, and
    // makes its step the active one (as a click on the mat does).
    let step = row_step(snap, node);
    let foreign = snap.several_steps()
        && snap
            .selection
            .iter()
            .filter_map(|i| snap.object(*i))
            .any(|o| Some(o.step) != step);
    let mods = if foreign { egui::Modifiers::NONE } else { mods };
    if let Some(step) = step
        && step != snap.active_step.0
        && snap.several_steps()
    {
        actions.push(activate_step(doc_id, step));
    }
    // The rows of the clicked row's step only: a range never crosses a
    // heading.
    let rows: Vec<u64> = list_rows(snap, st)
        .into_iter()
        .filter(|r| row_step(snap, *r) == step)
        .collect();
    let anchor = st
        .list_anchor
        .filter(|(d, a)| *d == doc_id && rows.contains(a))
        .map(|(_, a)| a);
    let ids: Vec<u64> = if mods.shift
        && let Some(anchor) = anchor
    {
        let (i, j) = (
            rows.iter().position(|r| *r == anchor).unwrap_or(0),
            rows.iter().position(|r| *r == node).unwrap_or(0),
        );
        let range = &rows[i.min(j)..=i.max(j)];
        // Inside a group when every row of the range is in it.
        let inside = parent(node).filter(|g| range.iter().all(|r| parent(*r) == Some(*g)));
        st.entered = inside.map(|g| (doc_id, g));
        // Cmd+Shift (Ctrl+Shift) adds the range to the selection, as in
        // Finder; Shift alone replaces it.
        let mut ids: Vec<u64> = if mods.command {
            snap.selection.iter().copied().collect()
        } else {
            Vec::new()
        };
        for r in range {
            for l in snap.leaves_of(*r) {
                if !ids.contains(&l) {
                    ids.push(l);
                }
            }
        }
        ids
    } else {
        st.list_anchor = Some((doc_id, node));
        st.entered = parent(node).map(|g| (doc_id, g));
        let leaves = snap.leaves_of(node);
        if mods.command {
            let current: Vec<ObjectId> = snap.selection.iter().map(|i| ObjectId(*i)).collect();
            let unit: Vec<ObjectId> = leaves.into_iter().map(ObjectId).collect();
            flatcraft_engine::lasso::combine(
                &current,
                &[unit],
                flatcraft_engine::lasso::Mode::Toggle,
            )
            .into_iter()
            .map(|i| i.0)
            .collect()
        } else {
            leaves
        }
    };
    actions.push(Action::run(doc_id, "object.select", json!({ "ids": ids })));
}

/// What the drop zone under the list says.
const DROP_OUT: &str = "Drop here to take it out of its group";

/// The room under the list: a row dropped there leaves its groups for
/// the top level.
fn top_level_drop(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    if !egui::DragAndDrop::has_payload_of_type::<RowDrag>(ui.ctx()) {
        return;
    }
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        egui::Sense::hover(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, DROP_OUT));
    if resp.dnd_hover_payload::<RowDrag>().is_some() {
        ui.painter().rect_stroke(
            rect,
            t.radius,
            egui::Stroke::new(1.5, t.accent_layout),
            egui::StrokeKind::Inside,
        );
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        DROP_OUT,
        egui::TextStyle::Small.resolve(ui.style()),
        t.text_dim,
    );
    super::groups::card(
        &resp,
        DROP_OUT,
        "Takes the row out of its group when you let go here, to the top of the list.\nIt stays where it is on the mat and acts on its own again.",
        None,
        false,
    );
    if let Some(p) = resp.dnd_release_payload::<RowDrag>() {
        actions.push(Action::run(
            snap.doc_id,
            "object.move_to_group",
            json!({ "ids": p.ids }),
        ));
    }
}

/// Where a row held over another row lands: into the row's group, or
/// right behind (above) or in front of (below) it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DropAt {
    Into,
    Behind,
    InFront,
}

/// Makes the row of `me` (in the group `parent`, `None` at the top level)
/// a drag source and a drop target. A row dropped on the upper or lower
/// part of a sibling's row goes right above or below it in the list (one
/// `object.reorder` step); dropped on the middle of a group's row it goes
/// into that group, and a row from another group dropped on an object's
/// row goes into that object's group (`object.move_to_group`). Nothing
/// goes into an Auto-copy group, and an auto group, or a row that holds
/// one, never goes into an Auto-arrange group: the row stays and a toast
/// says why (`auto_group::into_refusal`). Returns where a row held over
/// it would land.
fn drag_and_drop(
    row: &egui::Response,
    snap: &Snapshot,
    me: u64,
    parent: Option<u64>,
    group: bool,
    actions: &mut Vec<Action>,
) -> Option<DropAt> {
    use flatcraft_core::document::ObjectId;
    row.dnd_set_drag_payload(RowDrag { ids: vec![me] });
    // A row never drops onto itself or onto a row inside it (a group onto
    // one of its own members): the panel does not offer what the engine
    // would refuse.
    // Nor onto a row of another step: the order there is another step's
    // (a heading takes rows into its step).
    let fits = |p: &RowDrag| {
        !p.ids
            .iter()
            .any(|d| snap.tree.within(ObjectId(me), ObjectId(*d)))
            && p.ids
                .iter()
                .all(|d| row_step(snap, *d) == row_step(snap, me))
    };
    let siblings = |p: &RowDrag| {
        p.ids
            .iter()
            .all(|d| *d != me && snap.tree.parent(ObjectId(*d)).map(|g| g.0) == parent)
    };
    let at = |p: &RowDrag| -> Option<DropAt> {
        if !fits(p) {
            return None;
        }
        // Without groups there is nothing to go into.
        let into = (group || !snap.tree.is_flat()).then_some(DropAt::Into);
        if !siblings(p) {
            return into;
        }
        let y = row.ctx.pointer_latest_pos()?.y;
        let f = (y - row.rect.top()) / row.rect.height().max(1.0);
        let edge = if group { 0.25 } else { 0.5 };
        Some(if f < edge {
            DropAt::Behind
        } else if f >= 1.0 - edge {
            DropAt::InFront
        } else {
            into.unwrap_or(DropAt::InFront)
        })
    };
    // Nothing goes into an Auto-copy group, and an auto group (or a group
    // that holds one) never goes into an Auto-arrange group: the row
    // stays, and the drop says why.
    let target = if group { Some(me) } else { parent };
    let nests = |p: &RowDrag| target.and_then(|g| super::auto_group::into_refusal(snap, &p.ids, g));
    let allowed = |p: &RowDrag| at(p).filter(|d| *d != DropAt::Into || nests(p).is_none());
    let hover = row.dnd_hover_payload::<RowDrag>().and_then(|p| allowed(&p));
    if let Some(p) = row.dnd_release_payload::<RowDrag>() {
        let Some(drop) = allowed(&p) else {
            if at(&p) == Some(DropAt::Into)
                && let Some(why) = nests(&p)
            {
                actions.push(Action::Error(why.into()));
            }
            return hover;
        };
        let (cmd, params) = match drop {
            DropAt::Into => (
                "object.move_to_group",
                json!({ "ids": p.ids, "group_id": target }),
            ),
            DropAt::Behind => ("object.reorder", json!({ "ids": p.ids, "behind": me })),
            DropAt::InFront => ("object.reorder", json!({ "ids": p.ids, "in_front_of": me })),
        };
        actions.push(Action::run(snap.doc_id, cmd, params));
    }
    hover
}

/// Marks where a held row would land on `rect`: a frame for into, a line
/// on the top or bottom edge for above or below.
fn paint_drop(ui: &Ui, rect: egui::Rect, at: Option<DropAt>, t: &Tokens) {
    let stroke = egui::Stroke::new(1.5, t.accent_layout);
    let p = ui.painter();
    match at {
        Some(DropAt::Into) => {
            p.rect_stroke(rect, t.radius, stroke, egui::StrokeKind::Inside);
        }
        Some(DropAt::Behind) => {
            p.hline(rect.x_range(), rect.top() + 1.0, stroke);
        }
        Some(DropAt::InFront) => {
            p.hline(rect.x_range(), rect.bottom() - 1.0, stroke);
        }
        None => {}
    }
}

/// A group's row: the fold arrow, the group icon, its name and size, and
/// the eye and scissors for all its objects.
#[allow(clippy::too_many_arguments)]
fn group_row(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    id: u64,
    depth: usize,
    filtering: bool,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    let leaves = snap.leaves_of(id);
    let name = snap.name_of(id).unwrap_or_default();
    let selected = !leaves.is_empty() && leaves.iter().all(|l| snap.selection.contains(l));
    // While a filter is on, every group that shows is open; the fold
    // arrow waits (dimmed) until the filter is cleared.
    let open = filtering || st.open_groups.contains(&(doc_id, id));
    let (rect, row) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        egui::Sense::click_and_drag(),
    );
    let label = format!("{name}, group of {} objects", leaves.len());
    row.widget_info(|| {
        egui::WidgetInfo::selected(egui::accesskit::Role::Button, true, selected, label.clone())
    });
    let over = row.contains_pointer();
    let objs: Vec<&ObjView> = leaves.iter().filter_map(|l| snap.object(*l)).collect();
    let visible = objs.iter().any(|o| o.visible);
    // The group's switches show the person's settings; it looks quiet
    // when nothing of it is cut.
    let cut = objs.iter().any(|o| o.cut_enabled);
    // Inside an object, the group rows wait, dimmed.
    let waits = snap.inside.as_ref();
    let quiet = !objs.iter().any(|o| o.is_cut()) || waits.is_some();
    let parent = snap
        .tree
        .parent(flatcraft_core::document::ObjectId(id))
        .map(|g| g.0);
    let hover = drag_and_drop(&row, snap, id, parent, true, actions);
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            t.accent_layout.gamma_multiply(0.22)
        } else if over {
            t.surface
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, t.radius, fill);
        paint_drop(ui, rect, hover, t);
    }
    let mut left = rect;
    left.set_left(rect.left() + depth as f32 * INDENT);
    // The name runs to the row's end; the toggles cover its end only while
    // they show ([`cover_for_toggles`]), so it never moves.
    left.set_right(rect.right() - ROW_INSET);
    // The fold arrow, a button of its own.
    let arrow = egui::Rect::from_center_size(
        egui::pos2(
            left.left() + ROW_INSET + metrics::ICON_COMPACT / 2.0,
            rect.center().y,
        ),
        egui::Vec2::splat(metrics::ICON_BUTTON),
    );
    // It keeps its click while dimmed, so a click on it never picks the
    // row under it.
    let fold = ui.interact(
        arrow,
        ui.make_persistent_id(("group-fold", id)),
        egui::Sense::click(),
    );
    let fold_name = if open {
        format!("Fold {name}")
    } else {
        format!("Open {name}")
    };
    fold.widget_info(|| {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Button, !filtering, fold_name.clone())
    });
    super::groups::card(
        &fold,
        &fold_name,
        if filtering {
            FOLD_WHILE_FILTERING
        } else if open {
            "Folds the group away, so the list shows it as one row. Its members stay as they are."
        } else {
            "Shows the members of this group under it, so you can pick, hide or rename one alone."
        },
        None,
        false,
    );
    if fold.clicked() && !filtering {
        if open {
            st.open_groups.remove(&(doc_id, id));
        } else {
            st.open_groups.insert((doc_id, id));
        }
    }
    let chevron = if open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let tex = icons::texture_colored(ui.ctx(), chevron, metrics::ICON_COMPACT, t.text_dim);
    let tint = if filtering {
        egui::Color32::WHITE.gamma_multiply(0.4)
    } else {
        egui::Color32::WHITE
    };
    ui.painter().image(
        tex.id(),
        egui::Rect::from_center_size(arrow.center(), egui::Vec2::splat(metrics::ICON_COMPACT)),
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        tint,
    );
    let mut text = left;
    text.set_left(rect.left() + icon_start(depth));
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(text.shrink2(egui::vec2(0.0, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            if let Some(kind) = super::auto_group::kind_of(snap, id) {
                let (title, card, _) = super::auto_group::group_texts(snap, id);
                let icon = match kind {
                    flatcraft_engine::auto_group::Kind::Copy => Icon::AutoCopyGroup,
                    flatcraft_engine::auto_group::Kind::Arrange => Icon::AutoArrangeGroup,
                };
                badge_with(ui, icon, title, card, t.text_dim);
            } else {
                badge(ui, Icon::Group, "Group", t.text_dim);
            }
            let colour = if quiet { t.text_dim } else { t.text };
            ui.add(
                egui::Label::new(RichText::new(&name).color(colour))
                    .truncate()
                    .selectable(false),
            );
            ui.add(
                egui::Label::new(RichText::new(format!("{}", leaves.len())).color(t.text_dim))
                    .selectable(false),
            );
        },
    );
    if over || selected || !cut || !visible {
        cover_for_toggles(ui, rect, selected, over, t);
    }
    let toggle_rect = |i: f32| {
        egui::Rect::from_center_size(
            egui::pos2(
                rect.right() - metrics::SPACE_2 - TOGGLE * (1.5 - i),
                rect.center().y,
            ),
            egui::Vec2::splat(TOGGLE),
        )
    };
    let (hint, toggle_name) = if cut {
        ("Skip", format!("Skip {name}"))
    } else {
        ("Include again", format!("Include again {name}"))
    };
    if toggle(
        ui,
        toggle_rect(0.0),
        id,
        Icon::Cut,
        &toggle_name,
        hint,
        !cut,
        over,
        selected,
        t,
    )
    .clicked()
    {
        actions.push(Action::run(
            doc_id,
            "object.set_cut",
            json!({ "ids": [id], "cut": !cut }),
        ));
    }
    let (icon, hint, toggle_name) = if visible {
        (Icon::Eye, "Hide", format!("Hide {name}"))
    } else {
        (Icon::EyeOff, "Show", format!("Show {name}"))
    };
    if toggle(
        ui,
        toggle_rect(1.0),
        id,
        icon,
        &toggle_name,
        hint,
        !visible,
        over,
        selected,
        t,
    )
    .clicked()
    {
        actions.push(set_visible_action(doc_id, &[id], !visible));
    }
    let why = waits.map(|v| waits_why(&v.name));
    super::groups::card(&row, &name, &group_row_card(), why.as_deref(), false);
    if row.clicked() && !fold.clicked() {
        let mods = ui.input(|i| i.modifiers);
        row_click(st, snap, id, mods, actions);
    }
    if row.double_clicked() {
        st.rename = Some(super::prepare::RenameDialog { doc_id, id, name });
    }
    if row.secondary_clicked() {
        st.context = Some(context_menu::target(snap, Some(leaves.clone()), actions));
        st.context_at_mm = None;
    }
    row.context_menu(|ui| context_menu::show(ui, snap, st, actions));
}

/// The note on the row of the object one is inside.
pub const EDITING_NOTE: &str = "editing shapes";
/// Its card.
pub const EDITING_NOTE_CARD: &str = "You are inside this object, working on its shapes one by one. Done or Esc brings you back out.";
/// The card of the "<n> hidden" note on a row.
pub const HIDDEN_NOTE_CARD: &str = "Some shapes of this object are hidden, so they are not cut. Edit shapes shows them faintly, and you can bring them back there.";

/// Why a row is dimmed while one is inside the object `name`.
pub fn waits_why(name: &str) -> String {
    format!("You are inside '{name}'. A click here leaves it.")
}

/// A short dim note after a row's name, with its card.
fn note(ui: &mut Ui, text: &str, card: &str, t: &Tokens) {
    let r = ui.add(
        egui::Label::new(RichText::new(text).color(t.text_dim))
            .selectable(false)
            .sense(egui::Sense::hover()),
    );
    super::groups::card(&r, text, card, None, false);
}

/// The height of a row: a panel row, as in the inspector.
const ROW_HEIGHT: f32 = metrics::ROW;
/// The side of a toggle button: a compact icon button.
const TOGGLE: f32 = metrics::ICON_BUTTON;
/// Room between a row's edge (its highlight) and its content.
const ROW_INSET: f32 = metrics::SPACE_4;

/// Covers the end of a row where its two toggles show, in the row's own
/// colour, so a long name runs under them instead of being cut short for
/// buttons that are not there. Painted after the name, before the toggles.
fn cover_for_toggles(ui: &Ui, rect: Rect, selected: bool, over: bool, t: &Tokens) {
    let cover = Rect::from_min_max(
        egui::pos2(rect.right() - 2.0 * TOGGLE - metrics::SPACE_8, rect.top()),
        rect.max,
    );
    let corners = egui::CornerRadius {
        nw: 0,
        sw: 0,
        ne: t.radius,
        se: t.radius,
    };
    let p = ui.painter();
    p.rect_filled(cover, corners, t.panel);
    let fill = if selected {
        t.accent_layout.gamma_multiply(0.22)
    } else if over {
        t.surface
    } else {
        egui::Color32::TRANSPARENT
    };
    p.rect_filled(cover, corners, fill);
}

/// Where a row's kind icon starts, from the row's left edge, at `depth`:
/// past the slot of a group's fold arrow, also on rows without one, so
/// every icon and name of a level stands in one column.
fn icon_start(depth: usize) -> f32 {
    depth as f32 * INDENT
        + ROW_INSET
        + metrics::ICON_COMPACT / 2.0
        + metrics::ICON_BUTTON / 2.0
        + metrics::SPACE_2
}

/// One row: a highlight when selected, the kind icon and the name, marks,
/// and the two toggles on the right.
fn object_row(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    o: &ObjView,
    depth: usize,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    let selected = snap.selection.contains(&o.id);
    // Every row drags: above or below another row, or into a group.
    let (rect, row) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_HEIGHT),
        egui::Sense::click_and_drag(),
    );
    let name_text = o.name.clone();
    row.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::accesskit::Role::Button,
            true,
            selected,
            name_text.clone(),
        )
    });
    let over = row.contains_pointer();
    // Inside an object, the other rows wait, dimmed.
    let inside = snap.inside.as_ref();
    let editing = inside.is_some_and(|v| v.id == o.id);
    let waits = inside.is_some() && !editing;
    let quiet = !o.is_cut() || waits;
    let hover = drag_and_drop(&row, snap, o.id, o.parent, false, actions);
    if ui.is_rect_visible(rect) {
        let fill = if selected {
            t.accent_layout.gamma_multiply(0.22)
        } else if over {
            t.surface
        } else {
            egui::Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, t.radius, fill);
        paint_drop(ui, rect, hover, t);
    }
    // The kind, the name and the marks; members sit under their group,
    // past its fold arrow.
    // Its icon stands in the column of its level's group icons.
    let mut left = rect;
    left.set_left(rect.left() + icon_start(depth) - ROW_INSET);
    // The name runs to the row's end; the toggles cover its end only while
    // they show ([`cover_for_toggles`]), so it never moves.
    left.set_right(rect.right() - ROW_INSET);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(left.shrink2(egui::vec2(ROW_INSET, 0.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| {
            let (icon, kind) = kind_of(o);
            badge(ui, icon, kind, t.text_dim);
            let colour = if quiet { t.text_dim } else { t.text };
            ui.add(
                egui::Label::new(RichText::new(&o.name).color(colour))
                    .truncate()
                    .selectable(false),
            );
            if o.link_group.is_some() {
                badge(ui, Icon::Linked, "Linked copy", t.text_dim);
            }
            if let Some(source) = o.projection {
                let from = snap.step_of(source).map(|r| r.name.as_str());
                badge_with(
                    ui,
                    Icon::Linked,
                    &projection_mark(from),
                    PROJECTION_CARD,
                    t.text_dim,
                );
            }
            if editing {
                note(ui, EDITING_NOTE, EDITING_NOTE_CARD, t);
            } else if let Some(n) = o.shapes.map(|c| c.hidden).filter(|n| *n > 0 && !waits) {
                note(ui, &format!("{n} hidden"), HIDDEN_NOTE_CARD, t);
            }
            let src = &st.sources;
            if src.changed.contains(&o.id) {
                badge_with(
                    ui,
                    Icon::Reload,
                    "Source file changed",
                    SOURCE_CHANGED_CARD,
                    t.accent_layout,
                );
            } else if src.missing.contains(&o.id) {
                badge(ui, Icon::BrokenLink, "Source file not found", t.danger);
            } else if src.unreadable.contains(&o.id) {
                badge(ui, Icon::BrokenLink, "Source file can't be read", t.danger);
            }
        },
    );
    if over || selected || !o.cut_enabled || !o.visible {
        cover_for_toggles(ui, rect, selected, over, t);
    }
    // The toggles come after the row, so they win their clicks.
    let toggle_rect = |i: f32| {
        egui::Rect::from_center_size(
            egui::pos2(
                rect.right() - metrics::SPACE_2 - TOGGLE * (1.5 - i),
                rect.center().y,
            ),
            egui::Vec2::splat(TOGGLE),
        )
    };
    let (hint, name) = if o.cut_enabled {
        ("Skip", format!("Skip {}", o.name))
    } else {
        ("Include again", format!("Include again {}", o.name))
    };
    if toggle(
        ui,
        toggle_rect(0.0),
        o.id,
        Icon::Cut,
        &name,
        hint,
        !o.cut_enabled,
        over,
        selected,
        t,
    )
    .clicked()
    {
        actions.push(toggle_cut(snap, o));
    }
    let (icon, hint, name) = if o.visible {
        (Icon::Eye, "Hide", format!("Hide {}", o.name))
    } else {
        (Icon::EyeOff, "Show", format!("Show {}", o.name))
    };
    if toggle(
        ui,
        toggle_rect(1.0),
        o.id,
        icon,
        &name,
        hint,
        !o.visible,
        over,
        selected,
        t,
    )
    .clicked()
    {
        actions.push(set_visible_action(doc_id, &[o.id], !o.visible));
    }

    // An object of which nothing is cut says why first: on the canvas it
    // is only a faint dashed line, hard to point at.
    let nothing_cut = snap
        .nothing_cut
        .get(&o.id)
        .map(|why| format!("{}. {why}", super::cutview::FAINT_TITLE));
    let why = if waits {
        inside.map(|v| waits_why(&v.name))
    } else {
        nothing_cut
    };
    super::groups::card(&row, &o.name, &object_row_card(), why.as_deref(), false);
    if row.clicked() {
        let mods = ui.input(|i| i.modifiers);
        row_click(st, snap, o.id, mods, actions);
    }
    if row.double_clicked() {
        st.rename = Some(super::prepare::RenameDialog {
            doc_id,
            id: o.id,
            name: o.name.clone(),
        });
    }
    if row.secondary_clicked() {
        st.context = Some(context_menu::target(snap, Some(vec![o.id]), actions));
        st.context_at_mm = None;
    }
    row.context_menu(|ui| context_menu::show(ui, snap, st, actions));
}

/// A small icon toggle. Quiet (faint) until the row is hovered, clear when
/// `on` (the object is skipped or hidden), with a hover fill of its own.
/// An empty `hint` leaves the hover text to the caller.
#[allow(clippy::too_many_arguments)]
fn toggle(
    ui: &mut Ui,
    rect: egui::Rect,
    object: u64,
    icon: Icon,
    name: &str,
    hint: &str,
    on: bool,
    row_hovered: bool,
    row_selected: bool,
    t: &Tokens,
) -> egui::Response {
    let id = ui.make_persistent_id(("object-toggle", object, name));
    let resp = ui.interact(rect, id, egui::Sense::click());
    let name = name.to_owned();
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Button, true, name.clone())
    });
    let resp = match hint {
        "" => resp,
        hint => resp.on_hover_text(hint),
    };
    if ui.is_rect_visible(rect) {
        let loud = on || resp.hovered();
        let alpha = if loud {
            1.0
        } else if row_hovered || row_selected || resp.has_focus() {
            0.55
        } else {
            0.0
        };
        let painter = ui.painter();
        if resp.hovered() {
            painter.rect_filled(rect, t.radius, t.border);
        } else if on {
            painter.rect_filled(rect, t.radius, t.warn.gamma_multiply(0.18));
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(
                rect,
                t.radius,
                egui::Stroke::new(1.5, t.accent_layout),
                egui::StrokeKind::Inside,
            );
        }
        if alpha > 0.0 {
            let colour = if on { t.warn } else { t.text };
            let tex = icons::texture_colored(ui.ctx(), icon, metrics::ICON_COMPACT, colour);
            let tint = egui::Color32::WHITE.gamma_multiply(alpha);
            let img =
                Rect::from_center_size(rect.center(), egui::Vec2::splat(metrics::ICON_COMPACT));
            ui.painter().image(
                tex.id(),
                img,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                tint,
            );
            if icon == Icon::Cut && on {
                // Struck through: skipped, at a glance.
                let r = img.shrink(1.0);
                ui.painter().line_segment(
                    [r.left_bottom(), r.right_top()],
                    egui::Stroke::new(1.5, t.warn),
                );
            }
        }
    }
    resp
}

/// The `object.set_visible` of the eye button and the Hide and Show items.
pub fn set_visible_action(doc_id: u64, ids: &[u64], visible: bool) -> Action {
    Action::run(
        doc_id,
        "object.set_visible",
        json!({ "ids": ids, "visible": visible }),
    )
}

/// The action that flips whether `o` is cut: skip it if it is cut, cut it
/// again if it is skipped. When `o` is part of the selection the whole
/// selection gets the new state, else only `o`. The Objects panel and the
/// context menu both use it.
pub fn toggle_cut(snap: &Snapshot, o: &ObjView) -> Action {
    let ids: Vec<u64> = if snap.selection.contains(&o.id) {
        snap.selection.iter().copied().collect()
    } else {
        vec![o.id]
    };
    Action::run(
        snap.doc_id,
        "object.set_cut",
        json!({ "ids": ids, "cut": !o.cut_enabled }),
    )
}
