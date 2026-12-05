//! The Objects panel: a filter field, then one row per object with its
//! kind, name, a mark for linked copies, file status, an eye to show or
//! hide it and scissors to skip its cut. The two toggles are quiet until
//! the row is hovered, and clear when the object is hidden or skipped. The
//! filter only hides rows: the selection stays as it is, and the header
//! says how many selected objects it hides. At the bottom, the project's
//! notes, folded to their first words. What a selected object is (its
//! name, size, file and linked copies) is in the inspector on the right.

use std::collections::BTreeSet;

use egui::{Rect, RichText, Ui};
use serde_json::json;

use super::context_menu;
use super::icons::{self, Icon};
use super::prepare::{ObjView, PrepareState, Snapshot};
use super::rails::{Side, SidePanel};
use super::theme::Tokens;
use super::{Action, ICON_SIZE, metrics};

/// A small icon with an accessible name.
fn badge(ui: &mut Ui, icon: Icon, name: &str, colour: egui::Color32) {
    badge_with(ui, icon, name, name, colour);
}

/// [`badge`] whose hover text is `card`.
fn badge_with(ui: &mut Ui, icon: Icon, name: &str, card: &str, colour: egui::Color32) {
    let tex = icons::texture_colored(ui.ctx(), icon, metrics::ICON_COMPACT, colour);
    ui.add(
        egui::Image::from_texture(egui::load::SizedTexture::new(
            tex.id(),
            egui::Vec2::splat(metrics::ICON_COMPACT),
        ))
        .alt_text(name),
    )
    .on_hover_text(card);
}

/// The icon and kind name of `o`'s row.
pub fn kind_of(o: &ObjView) -> (Icon, &'static str) {
    if o.text.is_some() {
        (Icon::Text, "Text")
    } else if o.is_bridge() {
        (Icon::Bridge, "Bridge")
    } else if o.raster() {
        (Icon::ImageFile, "Traced image")
    } else if o.kind == flatcraft_engine::commands::sources::FileKind::Pdf {
        (Icon::SvgFile, "PDF")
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
    if super::rails::header_with_note(ui, SidePanel::Objects, Side::Left, "Objects", note) {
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
            tree_rows(ui, st, snap, t, actions, shown.as_ref(), None, 0);
            top_level_drop(ui, snap, t, actions);
        });
}

// ---------------------------------------------------------------- filter

/// The accessible name of the filter field.
pub const FILTER_NAME: &str = "Filter objects by name";
/// What the empty filter field says.
pub const FILTER_PLACEHOLDER: &str = "Find the droids you seek...";
/// The card of the filter field.
pub const FILTER_CARD: &str = "Type part of a name to show only the rows that have it. Upper and lower case do not matter. A group whose name matches shows all its members. The filter only hides rows in this list: what is selected stays selected, and the mat shows everything. Press Esc in the field to clear it.";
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
    // keys of Prepare run, so they clear it (`prepare_keys`) when the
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
/// The longest summary the folded Notes header (and its card) holds.
const NOTES_SUMMARY_MAX: usize = 400;

/// What the folded Notes header shows: the notes on one line (the header
/// cuts it short, the card holds it), else the description, else nothing.
pub fn notes_summary(notes: &str, description: &str) -> String {
    let text = if notes.trim().is_empty() {
        description
    } else {
        notes
    };
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > NOTES_SUMMARY_MAX {
        let cut: String = one.chars().take(NOTES_SUMMARY_MAX).collect();
        format!("{cut}...")
    } else {
        one
    }
}

/// The card of the Notes heading in the Objects panel.
pub const NOTES_HINT: &str = "Shows or hides the notes of this project: a one-line description and what to remember the next time you cut it. Folded, the header shows their first words.";
/// The card of the description field.
pub const DESCRIPTION_HINT: &str = "One line that says what this project is. The Start page shows it under the name, and so does the tab's card. It is saved in the project file.";
/// The card of the notes field.
pub const NOTES_FIELD_HINT: &str = "Things to remember the next time you cut this: the mat, which side goes up, a force that worked. They are saved in the project file and show again in the Cut workspace, right above the send button. Undo takes back what you typed.";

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
        "Click to fold it away."
    } else {
        "Click to open it."
    };
    super::groups::card(&resp, title, &format!("{hint} {state}"), None, false);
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
pub const FOLD_WHILE_FILTERING: &str = "While you filter the list, every group that shows is open, so you see what matches. Clear the filter (Esc in the field) to fold or open groups again.";

/// The card of a group row.
pub const GROUP_ROW_HINT: &str = "A group: its objects act as one. Click to select the whole group, click the arrow to see its members. Drag a row onto a group to put it in, or below the list to take it out; drag it above or below another row to change which lies in front. Double-click to rename.";

/// How clicks pick rows, with the keys of `os` (see [`row_click`]).
pub fn list_keys_hint(os: super::help::Os) -> String {
    let cmd = super::help::modifier_names(egui::Modifiers::COMMAND, os);
    format!(
        "{cmd}+click adds a row to the selection or takes it out; Shift+click selects every row from the last one you clicked, and {cmd}+Shift+click adds those rows."
    )
}

static LIST_KEYS: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| list_keys_hint(super::help::Os::CURRENT));

/// The group row's sentence on changing one member.
pub const GROUP_MEMBER_HINT: &str = "Double-click a member on the mat to change it alone.";

/// The card of the mark on a row whose file changed.
pub const SOURCE_CHANGED_CARD: &str = "Source file changed: the file has changed since the import. Use Reload source in the context menu or in Source in the inspector to bring the change in.";

/// The card of an object row.
pub const OBJECT_ROW_HINT: &str = "An object on the mat. Click to select it. Double-click to rename. Drag it above or below another row to change which lies in front: lower rows lie in front. The eye hides it, the scissors skip it when cutting.";

/// The rows of the children of `parent` (the top level for `None`), in
/// order, with the members of open groups under their group.
#[allow(clippy::too_many_arguments)]
fn tree_rows(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
    shown: Option<&BTreeSet<u64>>,
    parent: Option<u64>,
    depth: usize,
) {
    let parent_id = parent.map(flatcraft_core::document::ObjectId);
    for node in snap.tree.children(parent_id) {
        let id = node.0;
        if !passes(shown, id) {
            continue;
        }
        if snap.is_group(id) {
            group_row(ui, st, snap, id, depth, shown.is_some(), t, actions);
            if shows_members(st, snap, shown, id) {
                tree_rows(ui, st, snap, t, actions, shown, Some(id), depth + 1);
            }
        } else if let Some(o) = snap.object(id) {
            object_row(ui, st, snap, o, depth, t, actions);
        }
    }
}

/// Whether the row `id` passes the filter (`shown`, `None` when off).
fn passes(shown: Option<&BTreeSet<u64>>, id: u64) -> bool {
    shown.is_none_or(|s| s.contains(&id))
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
        parent: Option<u64>,
        out: &mut Vec<u64>,
    ) {
        for node in snap
            .tree
            .children(parent.map(flatcraft_core::document::ObjectId))
        {
            let id = node.0;
            if !passes(shown, id) {
                continue;
            }
            if snap.is_group(id) {
                out.push(id);
                if shows_members(st, snap, shown, id) {
                    walk(snap, st, shown, Some(id), out);
                }
            } else if snap.object(id).is_some() {
                out.push(id);
            }
        }
    }
    let shown = shown_rows(snap, filter_text(st, snap));
    let mut out = Vec::new();
    walk(snap, st, shown.as_ref(), None, &mut out);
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
    let rows = list_rows(snap, st);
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
            egui::Stroke::new(1.5, t.accent_prepare),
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
        "Let go here to take the row out of its group, to the top of the list. It stays where it is on the mat and acts on its own again.",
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
    let fits = |p: &RowDrag| {
        !p.ids
            .iter()
            .any(|d| snap.tree.within(ObjectId(me), ObjectId(*d)))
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
    let stroke = egui::Stroke::new(1.5, t.accent_prepare);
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
            t.accent_prepare.gamma_multiply(0.22)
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
    left.set_right(rect.right() - 2.0 * TOGGLE - metrics::SPACE_8);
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
    text.set_left(arrow.right() + metrics::SPACE_2);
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
        ("Skip cutting", format!("Skip cutting {name}"))
    } else {
        ("Cut again", format!("Cut again {name}"))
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
    super::groups::card(
        &row,
        &name,
        &format!(
            "{GROUP_ROW_HINT} {GROUP_MEMBER_HINT} {}",
            LIST_KEYS.as_str()
        ),
        why.as_deref(),
        false,
    );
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
            t.accent_prepare.gamma_multiply(0.22)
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
    let mut left = rect;
    if depth > 0 {
        left.set_left(rect.left() + depth as f32 * INDENT + metrics::ICON_COMPACT);
    }
    left.set_right(rect.right() - 2.0 * TOGGLE - metrics::SPACE_8);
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
                    t.accent_prepare,
                );
            } else if src.missing.contains(&o.id) {
                badge(ui, Icon::BrokenLink, "Source file not found", t.danger);
            } else if src.unreadable.contains(&o.id) {
                badge(ui, Icon::BrokenLink, "Source file can't be read", t.danger);
            }
        },
    );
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
        ("Skip cutting", format!("Skip cutting {}", o.name))
    } else {
        ("Cut again", format!("Cut again {}", o.name))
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
    super::groups::card(
        &row,
        &o.name,
        &format!("{OBJECT_ROW_HINT} {}", LIST_KEYS.as_str()),
        why.as_deref(),
        false,
    );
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
    let resp = resp.on_hover_text(hint);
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
                egui::Stroke::new(1.5, t.accent_prepare),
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
