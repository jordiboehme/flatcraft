//! The object inspector: what the selected objects are cut with, where
//! they sit, how they are arranged, where they come from and what to
//! know about them. The right panel shows it while objects are selected
//! (the job line above it opens the Job panel over them).
//!
//! - A heading that names what is edited ("2 objects", "Group 'Badge'",
//!   "Star · in group Badge").
//! - Shape, inside an object with shapes picked: Hidden and Reset shape
//!   ([`shape`]). Inside, the heading reads "Object: <name>" and Position
//!   and size is titled "Shape position and size".
//! - The shape's settings, while only basic shapes of one kind are
//!   selected: its size, corners, sides or points, and Convert to paths
//!   ([`basic_shape`]).
//! - Outline, for one linked outline on its own: its settings, Select
//!   original and Detach ([`offset`]).
//! - Lines: for one object with shapes, the Shapes line first (how many,
//!   what changed, Edit shapes and Reset all); cut mode, keep (with the
//!   picker on the mat), strokes and overcut (the material's, or the
//!   object's own). Bridges alone dim them all; with bridges selected the
//!   Bridges rows follow: Width and Status ([`bridge`](super::bridge)).
//! - Position and size: the ribbon's X, Y, W, H (with the lock), % and
//!   Angle fields, the same fields with the same rules.
//! - Arrange: align, distribute, order and groups, as small buttons.
//! - Source: the linked file, reload, reconnect and trace.
//! - Hints: the report's issues for these objects, with their fixes and
//!   Ignore, as hint cards.
//!
//! Every change runs the registry command the ribbon, the context menu or
//! the import report runs, so it is one step to undo.

use crate::ui::groups::{with_more, with_note};
use egui::{Response, RichText, Ui, vec2};
use flatcraft_core::document::{CutMode, KeepMode, StrokeMode};
use flatcraft_engine::job::JobInput;
use flatcraft_engine::report::Issue;
use serde_json::json;

use super::super::context_menu::{self, Item};
use super::super::handwriting::{picked, several};
use super::super::icons::Icon;
use super::super::line_style::{self, Choice};
use super::super::prepare::{FieldPlace, ObjView, PrepareState, SizeField, Snapshot};
use super::super::settings::{
    CUT_MODES, keep_hint, keep_name, mode_hint, mode_name, set_name, strokes_name,
};
use super::super::settings_handwriting::Env;
use super::super::theme::Tokens;
use super::super::tools::{self, Act, AlignMode, AlignTo, Setting};
use super::super::{Action, canvas, groups, keep_pick, metrics, report, ribbon};
use super::auto_group;
use super::basic_shape;
use super::blocks::{self, HintButton, SourceValue};
use super::handwriting;
use super::hide;
use super::job;
use super::offset;
use super::pattern;
use super::shape;
use super::text;
use flatcraft_core::basic_shape::BasicKind;
use flatcraft_engine::basic_shape::LINE_CUT_FIXED;
use flatcraft_engine::commands::group::ReorderTo;
use flatcraft_engine::commands::object::PATTERN_CUT_FIXED;
use flatcraft_engine::handwriting::CUT_FIXED;
use flatcraft_engine::text::CENTRE_CUT_FIXED;

/// The accessible name of the Arrange section's header: the ribbon has
/// an Arrange group too.
pub const ARRANGE_NAME: &str = "Arrange objects";

/// The ids of the object inspector's sections.
pub const CUT: &str = "object.cut";
pub const POSITION: &str = "object.position";
pub const ARRANGE: &str = "object.arrange";
pub const SOURCE: &str = "object.source";
pub const HINTS: &str = "object.hints";

/// The section of the picked shapes, first while inside an object with
/// shapes picked (see [`shape`]).
pub const SHAPE: &str = shape::SHAPE;

/// The accessible names of the sections' headers (their titles, but
/// Arrange), in the panel's order, with their ids. Inside an object the
/// Shape section comes first ([`INSIDE_SECTIONS`]) and Position and size
/// is titled [`POSITION_INSIDE`].
pub const SECTIONS: [(&str, &str); 5] = [
    (CUT, "Lines"),
    (POSITION, "Position and size"),
    (ARRANGE, ARRANGE_NAME),
    (SOURCE, "Source"),
    (HINTS, "Hints"),
];

/// The sections only shown inside an object with shapes picked.
pub const INSIDE_SECTIONS: [(&str, &str); 1] = [(SHAPE, shape::TITLE)];

/// The section only shown while the selection is only texts, with the
/// accessible name of its header.
pub const TEXT_SECTIONS: [(&str, &str); 1] = [(text::SECTION, text::NAME)];

/// The rows of the Text section, for the reachability test.
pub const TEXT_SETTINGS: [(&str, &str); 11] = [
    (text::SECTION, text::ROWS[0]),
    (text::SECTION, text::ROWS[1]),
    (text::SECTION, text::ROWS[2]),
    (text::SECTION, text::ROWS[3]),
    (text::SECTION, text::ROWS[4]),
    (text::SECTION, text::ROWS[5]),
    (text::SECTION, text::ROWS[6]),
    (text::SECTION, text::ROWS[7]),
    (text::SECTION, text::ROWS[8]),
    (text::SECTION, text::ROWS[9]),
    (text::SECTION, text::ROWS[10]),
];

/// The section of handwriting, shown while one is selected alone: (id,
/// accessible name of its header).
pub const HANDWRITING_SECTIONS: [(&str, &str); 1] = [(handwriting::SECTION, handwriting::NAME)];

/// The rows and buttons of the Handwriting section, for the reachability
/// test.
pub const HANDWRITING_SETTINGS: [(&str, &str); 9] = [
    (handwriting::SECTION, handwriting::WORDS),
    (handwriting::SECTION, handwriting::ROWS[1]),
    (handwriting::SECTION, handwriting::ROWS[2]),
    (handwriting::SECTION, handwriting::ROWS[3]),
    (handwriting::SECTION, handwriting::ROWS[4]),
    (handwriting::SECTION, handwriting::ROWS[5]),
    (handwriting::SECTION, handwriting::APPLY),
    (handwriting::SECTION, handwriting::AGAIN),
    (handwriting::SECTION, handwriting::CONVERT),
];

/// The section of a basic shape, shown while the selection is only
/// basic shapes of one kind: (kind, section id, accessible name of its
/// header, which names the kind).
pub const BASIC_SECTIONS: [(BasicKind, &str, &str); 6] = [
    (
        BasicKind::Line,
        basic_shape::SECTION,
        basic_shape::name(BasicKind::Line),
    ),
    (
        BasicKind::Rectangle,
        basic_shape::SECTION,
        basic_shape::name(BasicKind::Rectangle),
    ),
    (
        BasicKind::Ellipse,
        basic_shape::SECTION,
        basic_shape::name(BasicKind::Ellipse),
    ),
    (
        BasicKind::Polygon,
        basic_shape::SECTION,
        basic_shape::name(BasicKind::Polygon),
    ),
    (
        BasicKind::Star,
        basic_shape::SECTION,
        basic_shape::name(BasicKind::Star),
    ),
    (
        BasicKind::Heart,
        basic_shape::SECTION,
        basic_shape::name(BasicKind::Heart),
    ),
];

/// The rows of the section of a basic shape, by kind, for the
/// reachability test.
pub const BASIC_SETTINGS: [(BasicKind, &[(&str, &str)]); 6] = {
    use basic_shape::{
        CONVERT, CORNER_RADIUS, DEPTH_LABEL, HEIGHT, KEEP_REGULAR, LENGTH, POINTS_LABEL,
        SECTION as S, SIDES_LABEL, WIDTH,
    };
    [
        (BasicKind::Line, &[(S, LENGTH), (S, CONVERT)]),
        (
            BasicKind::Rectangle,
            &[(S, WIDTH), (S, HEIGHT), (S, CORNER_RADIUS), (S, CONVERT)],
        ),
        (BasicKind::Ellipse, &[(S, WIDTH), (S, HEIGHT), (S, CONVERT)]),
        (
            BasicKind::Polygon,
            &[
                (S, WIDTH),
                (S, HEIGHT),
                (S, KEEP_REGULAR),
                (S, SIDES_LABEL),
                (S, CORNER_RADIUS),
                (S, CONVERT),
            ],
        ),
        (
            BasicKind::Star,
            &[
                (S, WIDTH),
                (S, HEIGHT),
                (S, KEEP_REGULAR),
                (S, POINTS_LABEL),
                (S, DEPTH_LABEL),
                (S, CONVERT),
            ],
        ),
        (BasicKind::Heart, &[(S, WIDTH), (S, HEIGHT), (S, CONVERT)]),
    ]
};

/// The title of Position and size inside an object: it shows the picked
/// shapes.
pub const POSITION_INSIDE: &str = "Shape position and size";

/// The rows of the Shape section, inside an object with shapes picked,
/// for the reachability test.
pub const SHAPE_SETTINGS: [(&str, &str); 2] = [(SHAPE, shape::HIDDEN), (SHAPE, shape::RESET)];

/// The buttons of the Shapes line at the top of Lines, for the reachability
/// test: shown for one object with more than one shape, Reset all only
/// when its shapes were changed or hidden.
pub const SHAPES_ROW: [(&str, &str); 2] = [
    (CUT, super::super::inside::EDIT_SHAPES),
    (CUT, shape::RESET_ALL),
];

/// The labels of the Position and size rows, by field.
pub const FIELDS: [(SizeField, &str); 6] = [
    (SizeField::X, "X"),
    (SizeField::Y, "Y"),
    (SizeField::Width, "Width"),
    (SizeField::Height, "Height"),
    (SizeField::Percent, "Scale"),
    (SizeField::Angle, "Angle"),
];

/// Every setting and action of the object inspector, as (section id,
/// accessible name), for the reachability test: each one is in its
/// section, at most one fold away. The Source actions depend on the
/// object (a file, a picture): they are [`SOURCE_ITEMS`], always shown.
pub const SETTINGS: [(&str, &str); 28] = [
    (CUT, "Line mode"),
    (CUT, "Keep"),
    (CUT, keep_pick::BUTTON),
    (CUT, "Strokes"),
    (CUT, line_style::ROW),
    (CUT, "Overcut"),
    (POSITION, "X"),
    (POSITION, "Y"),
    (POSITION, "Width"),
    (POSITION, "Height"),
    (POSITION, "Keep aspect"),
    (POSITION, "Scale"),
    (POSITION, "Angle"),
    (ARRANGE, "Align left"),
    (ARRANGE, "Align centre"),
    (ARRANGE, "Align right"),
    (ARRANGE, "Align top"),
    (ARRANGE, "Align middle"),
    (ARRANGE, "Align bottom"),
    (ARRANGE, ALIGN_TO_AREA),
    (ARRANGE, "Distribute horizontally"),
    (ARRANGE, "Distribute vertically"),
    (ARRANGE, "Bring to front"),
    (ARRANGE, "Bring forward"),
    (ARRANGE, "Send backward"),
    (ARRANGE, "Send to back"),
    (ARRANGE, "Group"),
    (SOURCE, "File"),
];

/// The rows of the Lines section's Advanced part, for the reachability test:
/// the lengths of the line style, always shown (dimmed when the style has
/// no such length).
pub const LINE_STYLE_ROWS: [&str; 3] = [
    line_style::CUT_LENGTH,
    line_style::GAP_LENGTH,
    line_style::DASH_PATTERN,
];

/// The rows of the Bridges part of Lines, for the reachability test: shown
/// while a bridge is selected.
pub const BRIDGE_ROWS: [&str; 2] = ["Width", "Status"];

/// The hover card of a bridge's Width row.
pub const WIDTH_CARD: &str = "How wide the bridge is, in mm. Wider holds better; narrower shows less.\nKeep it at least as wide as the smallest detail your blade cuts cleanly.";

/// The hover card of a bridge's Status row.
pub const STATUS_CARD: &str =
    "What this bridge does now: how many places it holds, or why it does nothing.";

/// The name of the switch that aligns to the cutting area.
pub const ALIGN_TO_AREA: &str = "Align to the cutting area";

/// The cards of the sections.
pub const CUT_CARD: &str = "Which lines are cut or drawn, and which side of a cut you keep.\nEach change is one step to undo.";
pub const POSITION_CARD: &str = "Where the selection sits on the mat and how big it is: the same fields as Position and size in the ribbon.\nType a number or a calculation, then press Tab or Enter or click elsewhere. Esc puts the old value back.";
pub const POSITION_INSIDE_CARD: &str = "Where the picked shapes sit on the mat and how big they are: the same fields as Position and size in the ribbon.\nType a number or a calculation, then press Tab or Enter or click elsewhere. Esc puts the old value back.";
pub const ARRANGE_CARD: &str = "Lines the objects up, spaces them evenly, puts them in front of or behind others, or groups them so they act as one.";
pub const SOURCE_CARD: &str = "The file the objects were imported from.\nFlatCraft keeps its own copy in the project, so a change in the file only shows after you read it again.";
pub const HINTS_CARD: &str = "What FlatCraft noticed about these objects before you cut: things that will not cut well, and objects very close to or over each other.\nA button fixes it, Ignore keeps it the way it is.";

/// The card of the Overcut row.
pub const OVERCUT_CARD: &str = "How far the blade runs past the start of a closed shape, so the cut closes.\nRaise it when a shape still hangs on; lower it, or set 0, when a small tail shows. Material takes the overcut your material has. From 0 to 5 mm.";

/// The Overcut card's note when the selected objects differ.
pub const OVERCUT_MIXED: &str =
    "The objects differ: the field shows the first one's, a new value sets all.";

/// Why Strokes is dimmed for a text.
pub const TEXT_STROKES: &str = "A text is cut once around its letters, or along their centre lines when it is drawn as Centre line, so there are no strokes to choose.";

/// Why Strokes is dimmed.
pub const STROKES_ALL_LINES: &str = "All lines cuts every line along its middle, so there is no stroke to outline. Pick another line mode first.";

/// The card of the Keep pick button.
const PICK_CARD: &str = keep_pick::HINT;

/// The value all selected objects share, or `None` when they differ.
fn common<T: PartialEq + Copy>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

/// What the heading says: the title and the line under it. The line
/// holds only what the panel shows nowhere else: the group the selection
/// is in and its linked copies. Size, file and kind are in the sections
/// below, so the line is often empty.
///
/// - One group: "Group 'Badge'", "2 objects · in group Sign" under it.
/// - One object: its name, "in group Badge · 1 of 3 linked copies" under
///   it.
/// - More: "2 objects" ("1 group and 2 objects" when groups are among
///   them), "in group Badge · applies to 3 linked copies" under it.
pub fn heading(snap: &Snapshot) -> (String, String) {
    let units = snap.units();
    let parent = |id: u64| {
        snap.tree
            .parent(flatcraft_core::document::ObjectId(id))
            .and_then(|g| snap.name_of(g.0))
    };
    let in_group = |ids: &[u64]| {
        let first = ids.first().map(|id| parent(*id))?;
        let all = ids.iter().all(|id| parent(*id) == first);
        all.then_some(first).flatten()
    };
    let mut sub = Vec::new();
    if let Some(p) = in_group(&units) {
        sub.push(format!("in group {p}"));
    }
    let title = match units.as_slice() {
        [] => return (String::new(), String::new()),
        [g] if snap.is_group(*g) => {
            let name = snap.name_of(*g).unwrap_or_default();
            let n = snap
                .tree
                .children(Some(flatcraft_core::document::ObjectId(*g)))
                .len();
            sub.insert(
                0,
                if n == 1 {
                    "1 object".into()
                } else {
                    format!("{n} objects")
                },
            );
            format!("Group '{name}'")
        }
        [one] => {
            if let Some(g) = snap.object(*one).and_then(|o| o.link_group) {
                sub.push(format!("1 of {} linked copies", snap.group_size(g)));
            }
            let name = snap.name_of(*one).unwrap_or_default();
            // Inside, the sections below work on the object and its
            // picked shapes: the heading says which object.
            if snap.inside.as_ref().is_some_and(|v| v.id == *one) {
                format!("Object: {name}")
            } else {
                name
            }
        }
        many => {
            if let Some(n) = snap.linked_reach() {
                sub.push(format!("applies to {n} linked copies"));
            }
            count_units(snap, many)
        }
    };
    (title, sub.join(" · "))
}

/// "3 objects", "2 groups", "1 group and 2 objects": what the selection
/// moves as, counted as the canvas counts it.
pub fn count_units(snap: &Snapshot, units: &[u64]) -> String {
    let groups = units.iter().filter(|u| snap.is_group(**u)).count();
    let objects = units.len() - groups;
    let word = |n: usize, one: &str, many: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {many}")
        }
    };
    match (groups, objects) {
        (0, n) => word(n, "object", "objects"),
        (g, 0) => word(g, "group", "groups"),
        (g, n) => format!(
            "{} and {}",
            word(g, "group", "groups"),
            word(n, "object", "objects")
        ),
    }
}

/// The card of the heading.
pub const HEADING_CARD: &str = "What the panel below changes: the selected objects. Click the job line above to see the job instead.";

/// The card of the heading inside an object.
pub const HEADING_INSIDE_CARD: &str = "You are inside this object: some sections change only the picked shapes, the others the whole object.\nShape and Shape position and size change the picked shapes. Lines, Source and Hints change the whole object. Click the job line above to see the job instead.";

/// What the heading's and the sections' cards say at once about linked
/// copies, when the selection has some: `what` of it they share.
pub fn linked_note(snap: &Snapshot, what: &str) -> Option<String> {
    (snap.linked_reach()).map(|n| format!("{what} applies to all {n} linked copies."))
}
/// More about them, in the rest.
pub const LINKED_MORE: &str =
    "Linked copies share this. Unlink a copy in Arrange to change it alone.";

/// `card` with both of them.
fn with_linked(card: &str, snap: &Snapshot, what: &str) -> String {
    match linked_note(snap, what) {
        Some(n) => with_note(&with_more(card, LINKED_MORE), &format!(" {n}")),
        None => card.to_string(),
    }
}

/// The object inspector: the heading and its sections.
pub(in crate::ui) fn panel(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    hands: &mut Env<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let (title, sub) = heading(snap);
    let base = if snap.inside.is_some() {
        HEADING_INSIDE_CARD
    } else {
        HEADING_CARD
    };
    let card = with_linked(base, snap, "A new cut option, keep mode or scale");
    blocks::heading(ui, &title, &sub, &card);
    // Inside an object with shapes picked: the picked shapes come first.
    if let Some((v, _)) = super::super::inside::picks(snap) {
        shape::section(ui, snap, v, actions);
    }
    // A test pattern on its own: its tests and its size come first.
    if snap.selection.len() == 1
        && let Some(o) = snap.selected().find(|o| o.is_pattern())
    {
        pattern::section(ui, snap, o, actions);
    }
    // A linked outline on its own: its settings come first.
    if snap.selection.len() == 1
        && let Some(o) = snap.selected().find(|o| o.is_outline())
    {
        offset::section(ui, snap, o, actions);
    }
    // One auto group selected whole: its settings come first, in the
    // section of its kind.
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    if let Some(g) = super::super::auto_group::whole_alone(snap, &ids)
        && let Some(a) = snap
            .tree
            .group(flatcraft_core::document::ObjectId(g))
            .and_then(|n| n.auto_arrange.as_ref())
    {
        match flatcraft_engine::auto_group::Kind::of(a) {
            flatcraft_engine::auto_group::Kind::Copy => {
                auto_group::copy_section(ui, snap, g, a, actions);
            }
            flatcraft_engine::auto_group::Kind::Arrange => {
                auto_group::section(ui, snap, g, a, actions);
            }
        }
    }
    // Only texts: their words and settings come right before Lines.
    if text::shows(snap, &ids) {
        text::section(ui, &mut st.words_edit, snap, &ids, actions);
    }
    // One handwriting: what it says and how, right before Lines. Several:
    // only their hand.
    if picked(snap).is_some() {
        handwriting::section(ui, st, snap, hands, t, actions);
    } else if !several(snap).is_empty() {
        handwriting::several_section(ui, st, snap, hands, t, actions);
    }
    // Only basic shapes of one kind: their settings come right before Lines.
    if basic_shape::shows(snap, &ids) {
        basic_shape::section(ui, &mut st.keep_regular, snap, &ids, actions);
    }
    cut(ui, st, snap, actions);
    position(ui, st, snap, actions);
    arrange(ui, st, snap, actions);
    source(ui, st, snap, actions);
    hints(ui, st, snap, t, actions);
}

/// The summary of the Lines section: line mode and keep ("Mixed" when they
/// differ).
pub fn cut_summary(snap: &Snapshot) -> String {
    let mode = common(cut_objects(snap).map(|o| o.cut.mode)).map_or("Mixed", mode_name);
    let keep = common(cut_objects(snap).map(|o| o.keep)).map_or("Mixed", keep_name);
    if nothing_cut(snap).is_empty() {
        format!("{mode} · {keep}")
    } else {
        format!("{mode} · {keep} · {NOTHING_CUT_NOTE}")
    }
}

/// The selected objects whose cut options count: the ones that are not
/// bridges (a bridge has none of its own, the engine passes it by), or
/// all of them when they are all bridges.
fn cut_objects(snap: &Snapshot) -> impl Iterator<Item = &ObjView> {
    let only_bridges = snap.selected().all(ObjView::is_bridge);
    snap.selected()
        .filter(move |o| only_bridges || !o.is_bridge())
}

/// The Lines summary's note when nothing of a selected object is cut.
pub const NOTHING_CUT_NOTE: &str = "nothing cut";

/// The selected objects of which nothing is cut, each with its name and why
/// (see `Snapshot::nothing_cut`).
fn nothing_cut(snap: &Snapshot) -> Vec<(&str, &str)> {
    snap.selected()
        .filter_map(|o| Some((o.name.as_str(), snap.nothing_cut.get(&o.id)?.as_str())))
        .collect()
}

/// The card of the Lines section. When nothing of an object is cut it says
/// so first and why; what to do about it is the rest. With several objects
/// selected the reasons are on their own cards in the Objects list.
fn cut_card(snap: &Snapshot) -> String {
    use super::super::cutview::FAINT_TITLE;
    let nothing = nothing_cut(snap);
    let (says, how) = match nothing.as_slice() {
        [] => return with_linked(CUT_CARD, snap, "A change here"),
        [(_, why)] if snap.selection.len() == 1 => {
            // What to do is the last sentence of each reason.
            let (why, how) = why.rsplit_once(". ").unwrap_or((why, ""));
            (format!("{FAINT_TITLE}. {why}."), how.to_string())
        }
        [(name, _)] => (
            format!("Nothing of '{name}' is cut."),
            "Its card in the Objects list says why.".into(),
        ),
        all => (
            format!("Nothing of {} of these objects is cut.", all.len()),
            "Their cards in the Objects list say why.".into(),
        ),
    };
    let (short, rest) = crate::ui::groups::parts(CUT_CARD);
    let rest = format!("{how} {}", rest.unwrap_or_default());
    let mut card = format!("{short}\n{}", rest.trim());
    if let Some(linked) = linked_note(snap, "A change here") {
        card = with_more(&card, &linked);
    }
    with_note("", &format!("{says} ")) + &card
}

fn cut(ui: &mut Ui, st: &mut PrepareState, snap: &Snapshot, actions: &mut Vec<Action>) {
    // The lengths of the line style wait under Advanced.
    let mut more = Vec::new();
    blocks::section(
        ui,
        CUT,
        "Lines",
        &cut_card(snap),
        &cut_summary(snap),
        true,
        |ui| cut_body(ui, st, snap, actions),
        Some(&mut |ui: &mut Ui| line_style_lengths(ui, snap, &mut more)),
    );
    actions.extend(more);
}

/// Why Line mode and Strokes are dimmed for a linked outline.
pub const OUTLINE_CUT: &str = "An outline is cut along its line, so there is nothing to choose here. Its shape follows the line mode and strokes of the original, so change them there.";

fn cut_body(ui: &mut Ui, st: &mut PrepareState, snap: &Snapshot, actions: &mut Vec<Action>) {
    let doc_id = snap.doc_id;
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    let h = metrics::CONTROL;
    // One object with shapes: how many, and what changed inside it.
    shape::shapes_row(ui, st, snap, actions);
    blocks::labels(
        ui,
        &["Line mode", "Keep", "Strokes", line_style::ROW, "Overcut"],
    );
    // Bridges alone have no cut of their own: every row waits. With
    // other objects, the rows change those (the engine passes bridges by).
    let bridges_only = snap
        .all_bridges(&ids)
        .then_some(flatcraft_engine::commands::bridge::NO_CUT);

    // A test pattern is always cut with All lines, a line (it has no
    // inside) and a linked outline along their line, handwriting along its
    // strokes: their cut mode and strokes stay as they are.
    let fixed = bridges_only
        .or_else(|| {
            // With other objects the engine passes the lines by and the
            // others take the values.
            snap.selected()
                .all(|o| {
                    matches!(
                        o.basic_shape,
                        Some(flatcraft_core::basic_shape::BasicShape::Line { .. })
                    )
                })
                .then_some(LINE_CUT_FIXED)
        })
        .or_else(|| {
            snap.selected()
                .any(|o| o.test_pattern.is_some())
                .then_some(PATTERN_CUT_FIXED)
        })
        .or_else(|| {
            snap.selected()
                .any(ObjView::is_outline)
                .then_some(OUTLINE_CUT)
        })
        .or_else(|| {
            snap.selected()
                .any(|o| o.handwriting.is_some())
                .then_some(CUT_FIXED)
        });
    // A Centre line text is cut along its lines (All lines).
    let mode_why = fixed.or_else(|| {
        snap.selected()
            .any(|o| {
                o.text
                    .as_ref()
                    .is_some_and(|t| t.draw == flatcraft_core::text::Draw::CentreLine)
            })
            .then_some(CENTRE_CUT_FIXED)
    });
    let mode = common(cut_objects(snap).map(|o| o.cut.mode));
    let modes = CUT_MODES.map(|m| (m, mode_name(m).to_string()));
    let mut picked = None;
    blocks::row_dimmed(
        ui,
        "Line mode",
        Setting::CutMode.card(),
        mode_why,
        None,
        |ui| {
            let (r, p) = job::combo(
                ui,
                "object-cut-mode",
                mode.map_or("Mixed", mode_name),
                &modes,
                &CUT_MODES.map(mode_hint),
                mode.as_ref(),
                mode.as_ref(),
                mode_why.is_none(),
            );
            picked = p;
            r
        },
    );
    if let Some(m) = picked {
        actions.push(Action::run(
            doc_id,
            "object.set_cut_options",
            json!({ "mode": m.key() }),
        ));
    }

    let keep = common(cut_objects(snap).map(|o| o.keep));
    let kinds = [KeepMode::Pieces, KeepMode::Stencil, KeepMode::Both];
    let choices = kinds.map(|k| (k, keep_name(k).to_string()));
    let mut picked = None;
    let mut pick = false;
    blocks::row_dimmed(ui, "Keep", Setting::Keep.card(), bridges_only, None, |ui| {
        let w = (ui.available_width() - button_size().x - metrics::SPACE_4).max(24.0);
        let (r, p) = ui
            .allocate_ui(vec2(w, h), |ui| {
                job::combo(
                    ui,
                    "object-keep",
                    keep.map_or("Mixed", keep_name),
                    &choices,
                    &kinds.map(keep_hint),
                    keep.as_ref(),
                    keep.as_ref(),
                    bridges_only.is_none(),
                )
            })
            .inner;
        picked = p;
        let why = keep_pick::why_not(snap, &ids);
        pick = icon_button(
            ui,
            Icon::Pipette,
            keep_pick::BUTTON,
            keep_pick::BUTTON,
            PICK_CARD,
            why,
        )
        .clicked();
        r
    });
    if let Some(k) = picked {
        actions.push(Action::run(
            doc_id,
            "object.set_keep",
            json!({ "keep": k.key() }),
        ));
    }
    if pick {
        st.keep_pick = keep_pick::KeepPick::start(snap, &ids);
    }

    let strokes = common(cut_objects(snap).map(|o| o.cut.strokes));
    let kinds = [
        StrokeMode::Auto,
        StrokeMode::CentreLine,
        StrokeMode::Outline,
    ];
    let choices = kinds.map(|m| (m, strokes_name(m).to_string()));
    // A text is cut once along each path, and All lines cuts strokes
    // along their middle: nothing to choose.
    let why = fixed
        .or_else(|| {
            snap.selected()
                .any(|o| o.text.is_some())
                .then_some(TEXT_STROKES)
        })
        .or_else(|| {
            cut_objects(snap)
                .all(|o| o.cut.mode == CutMode::AllLines)
                .then_some(STROKES_ALL_LINES)
        });
    let mut picked = None;
    blocks::row_dimmed(ui, "Strokes", Setting::Strokes.card(), why, None, |ui| {
        let (r, p) = job::combo(
            ui,
            "object-strokes",
            strokes.map_or("Mixed", strokes_name),
            &choices,
            &[],
            strokes.as_ref(),
            strokes.as_ref(),
            why.is_none(),
        );
        picked = p;
        r
    });
    if let Some(m) = picked {
        let v = match m {
            StrokeMode::Auto => "auto",
            StrokeMode::CentreLine => "centre_line",
            StrokeMode::Outline => "outline",
        };
        actions.push(Action::run(
            doc_id,
            "object.set_cut_options",
            json!({ "strokes": v }),
        ));
    }

    line_style_row(ui, snap, actions);
    overcut_row(ui, snap, bridges_only, actions);
    super::bridge::rows(ui, snap, actions);
}

/// The Line style row: the style of the selected objects, or inside an
/// object of the picked lines ("Mixed" when they differ).
fn line_style_row(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    let target = line_style::target(snap, &ids);
    let shown = line_style::common(&line_style::styles(snap, &target));
    let choices = line_style::choices(snap, &target);
    let items: Vec<(Choice, String)> = choices.iter().map(|c| (*c, c.name().into())).collect();
    let cards: Vec<&str> = choices.iter().map(|c| c.card()).collect();
    let why = line_style::why(snap, &target);
    let mut picked = None;
    blocks::row_dimmed(ui, line_style::ROW, line_style::ROW_CARD, why, None, |ui| {
        let (r, p) = job::combo(
            ui,
            "object-line-style",
            shown.map_or(line_style::MIXED, Choice::name),
            &items,
            &cards,
            shown.as_ref(),
            shown.as_ref(),
            why.is_none(),
        );
        picked = p;
        r
    });
    if let Some(c) = picked {
        actions.push(line_style::pick_action(snap, &target, c));
    }
}

/// The lengths of the line style, in the Lines section's Advanced part: Cut
/// length and Gap length for Fold and Tear-off, the Dash pattern for
/// Dashed (in mm on the mat). A row the style does not have waits, and
/// says why. A typed value sends the style with all its lengths, so the
/// others stay as they are.
fn line_style_lengths(ui: &mut Ui, snap: &Snapshot, actions: &mut Vec<Action>) {
    use super::super::calc::{self, Number};
    use flatcraft_core::line_style::LineStyle;
    use flatcraft_core::numexpr::{Field, Kind};
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    let target = line_style::target(snap, &ids);
    let now = line_style::styles(snap, &target);
    let shown = line_style::common(&now);
    let first = now.first().cloned().unwrap_or_default();
    let row_why = line_style::why(snap, &target);
    let (length_why, pattern_why) = match shown {
        None => (
            Some(line_style::MIXED_LENGTHS),
            Some(line_style::MIXED_LENGTHS),
        ),
        Some(Choice::Fold | Choice::TearOff) => (None, Some(line_style::OTHER_LENGTHS)),
        Some(Choice::Dashed) => (Some(line_style::OTHER_LENGTHS), None),
        Some(Choice::Cut | Choice::None | Choice::Object) => {
            (Some(line_style::NO_LENGTHS), Some(line_style::NO_LENGTHS))
        }
    };
    let length_why = row_why.or(length_why);
    let pattern_why = row_why.or(pattern_why);
    blocks::labels(
        ui,
        &[
            line_style::CUT_LENGTH,
            line_style::GAP_LENGTH,
            line_style::DASH_PATTERN,
        ],
    );
    let (cut, gap) = match &first {
        LineStyle::Fold { cut_mm, gap_mm } | LineStyle::TearOff { cut_mm, gap_mm } => {
            (*cut_mm, *gap_mm)
        }
        _ => (0.0, 0.0),
    };
    // A style without a cut and a gap shows empty fields. Lines of one
    // style with different lengths say Mixed in that field, and a typed
    // value sets only that length on each of them.
    let has = matches!(shown, Some(Choice::Fold | Choice::TearOff));
    let fold_lengths = |s: &LineStyle| match s {
        LineStyle::Fold { cut_mm, gap_mm } | LineStyle::TearOff { cut_mm, gap_mm } => {
            Some((*cut_mm, *gap_mm))
        }
        _ => None,
    };
    let lengths: Vec<(f64, f64)> = now.iter().filter_map(fold_lengths).collect();
    let differs = [
        lengths.iter().any(|l| l.0 != cut),
        lengths.iter().any(|l| l.1 != gap),
    ];
    let mut typed = None;
    for (n, (label, card, value)) in [
        (line_style::CUT_LENGTH, line_style::CUT_LENGTH_CARD, cut),
        (line_style::GAP_LENGTH, line_style::GAP_LENGTH_CARD, gap),
    ]
    .into_iter()
    .enumerate()
    {
        let card = calc::with_hint(card, Kind::Length);
        let mut v = value;
        blocks::row_dimmed(ui, label, &card, length_why, None, |ui| {
            let font = egui::TextStyle::Body.resolve(ui.style());
            let unit = ui
                .painter()
                .layout_no_wrap("mm".into(), font, egui::Color32::PLACEHOLDER)
                .size()
                .x
                .ceil();
            let w = ui.available_width() - unit - ui.spacing().item_spacing.x;
            if !has {
                let mut empty = String::new();
                let r = ui.add_enabled(
                    false,
                    egui::TextEdit::singleline(&mut empty)
                        .margin(egui::Margin::symmetric(
                            metrics::FIELD_MARGIN.x as i8,
                            metrics::FIELD_MARGIN.y as i8,
                        ))
                        .desired_width(w)
                        .min_size(vec2(w, 0.0)),
                );
                ui.label(egui::RichText::new("mm").weak());
                return r;
            }
            let spec = Number::new(Field::new(Kind::Length).range(0.1, 100.0))
                .decimals(0, 2)
                .unit("mm")
                .mixed(differs[n])
                .width(w);
            let (r, t) = calc::number(
                ui,
                ("flatcraft-object", label),
                length_why.is_none(),
                &mut v,
                &spec,
            );
            if t && length_why.is_none() && (v != value || differs[n]) {
                typed = Some((n, v));
            }
            r
        });
    }
    if let (Some((n, v)), Some(choice)) = (typed, shown) {
        let key = if n == 0 { "cut_mm" } else { "gap_mm" };
        actions.push(line_style::action(
            snap,
            &target,
            choice,
            serde_json::json!({ key: v }),
        ));
    }
    // The pattern shows and takes mm on the mat; patterns that differ say
    // Mixed, and a typed one keeps each line's offset.
    let patterns: Vec<&[f64]> = now
        .iter()
        .filter_map(|s| match s {
            LineStyle::Dashed { pattern_mm, .. } => Some(pattern_mm.as_slice()),
            _ => None,
        })
        .collect();
    // Compared as the field shows them, so two scales whose floats differ
    // a little are not Mixed.
    let texts: Vec<String> = patterns
        .iter()
        .map(|p| line_style::pattern_text(p))
        .collect();
    let mixed = pattern_why.is_none() && texts.iter().any(|p| Some(p) != texts.first());
    let current = match patterns.first() {
        Some(p) if pattern_why.is_none() && !mixed => line_style::pattern_text(p),
        _ => String::new(),
    };
    let mut done = None;
    blocks::row_dimmed(
        ui,
        line_style::DASH_PATTERN,
        line_style::DASH_PATTERN_CARD,
        pattern_why,
        None,
        |ui| {
            let (r, d) = pattern_field(ui, snap.doc_id, pattern_why.is_none(), &current, mixed);
            done = d;
            r
        },
    );
    if let Some(text) = done.filter(|_| pattern_why.is_none()) {
        match line_style::read_pattern(&text) {
            Some(pattern_mm) => {
                actions.push(line_style::action(
                    snap,
                    &target,
                    Choice::Dashed,
                    serde_json::json!({ "pattern_mm": pattern_mm }),
                ));
            }
            None => actions.push(Action::Error(
                flatcraft_core::line_style::NOT_A_NUMBER.into(),
            )),
        }
    }
}

/// The Dash pattern field: it keeps what is typed while it has the
/// keyboard and hands it over on Enter or when it loses the keyboard, and
/// only when it changed. Esc keeps the old pattern. Otherwise it shows
/// `current`, so an undo or an agent's change shows at once; `mixed`
/// shows an empty field that says Mixed.
fn pattern_field(
    ui: &mut Ui,
    doc_id: u64,
    enabled: bool,
    current: &str,
    mixed: bool,
) -> (Response, Option<String>) {
    let id = egui::Id::unique(("flatcraft-object-dash-pattern", doc_id));
    let typed: Option<String> = ui.ctx().data(|d| d.get_temp(id));
    let mut text = typed.clone().unwrap_or_else(|| current.to_string());
    let r = ui.add_enabled(
        enabled,
        egui::TextEdit::singleline(&mut text)
            .id(id.with("field"))
            .margin(egui::Margin::symmetric(
                metrics::FIELD_MARGIN.x as i8,
                metrics::FIELD_MARGIN.y as i8,
            ))
            .hint_text(if mixed { line_style::MIXED } else { "3, 2" })
            .desired_width(ui.available_width()),
    );
    let mut done = None;
    if r.has_focus() {
        ui.ctx().data_mut(|d| d.insert_temp(id, text));
    } else if typed.is_some() {
        let escaped = ui.input(|i| i.key_pressed(egui::Key::Escape));
        if !escaped && text != current {
            done = Some(text);
        }
        ui.ctx().data_mut(|d| d.remove::<String>(id));
    }
    (r, done)
}

/// The Overcut row: the material's overcut, or the objects' own. A typed
/// value is their own; the reset arrow follows the material again.
fn overcut_row(ui: &mut Ui, snap: &Snapshot, why: Option<&str>, actions: &mut Vec<Action>) {
    use super::super::calc::{self, Number};
    use flatcraft_core::limits::MAX_OVERCUT_MM;
    use flatcraft_core::numexpr::{Field, Kind};
    let base = snap
        .material
        .as_ref()
        .map_or(flatcraft_path::plan::DEFAULT_OVERCUT_MM, |m| m.overcut_mm);
    let first = cut_objects(snap).next().and_then(|o| o.cut.overcut_mm);
    let mixed = common(cut_objects(snap).map(|o| o.cut.overcut_mm)).is_none();
    let value = first.unwrap_or(base);
    let source = SourceValue {
        label: snap.material.as_ref().map_or_else(
            || "the material".into(),
            |m| format!("the material {}", m.name),
        ),
        value: format!("{} mm", tools::trim_number(base)),
        changed: why.is_none() && cut_objects(snap).any(|o| o.cut.overcut_mm.is_some()),
        reset: Action::run(
            snap.doc_id,
            "object.set_cut_options",
            json!({ "overcut_mm": "material" }),
        ),
    };
    let card = if mixed {
        calc::with_hint(
            &crate::ui::groups::with_note(OVERCUT_CARD, &format!(" {OVERCUT_MIXED}")),
            Kind::Length,
        )
    } else {
        calc::with_hint(OVERCUT_CARD, Kind::Length)
    };
    let mut v = value;
    let mut typed = false;
    let row = blocks::row_dimmed(ui, "Overcut", &card, why, Some(source), |ui| {
        // The field fills the value column, less the unit after it (as
        // the Job panel's mm rows).
        let font = egui::TextStyle::Body.resolve(ui.style());
        let unit = ui
            .painter()
            .layout_no_wrap("mm".into(), font, egui::Color32::PLACEHOLDER)
            .size()
            .x
            .ceil();
        let w = ui.available_width() - unit - ui.spacing().item_spacing.x;
        let spec = Number::new(Field::new(Kind::Length).range(0.0, MAX_OVERCUT_MM))
            .decimals(0, 2)
            .unit("mm")
            .width(w);
        let (r, t) = calc::number(
            ui,
            ("flatcraft-object", "overcut"),
            why.is_none(),
            &mut v,
            &spec,
        );
        typed = t;
        r
    });
    if typed && (v != value || mixed) {
        actions.push(Action::run(
            snap.doc_id,
            "object.set_cut_options",
            json!({ "overcut_mm": v }),
        ));
    }
    actions.extend(row.reset);
}

/// "20", "20.5": a millimetre value for a summary.
fn short(v: f64) -> String {
    tools::trim_number((v * 10.0).round() / 10.0)
}

/// The summary of Position and size: "X 20 · Y 20 · 225 x 85".
pub fn position_summary(snap: &Snapshot, st: &PrepareState) -> String {
    match canvas::live_box(snap, st) {
        Some(b) => format!(
            "X {} · Y {} · {} x {}",
            short(b.x0),
            short(b.y0),
            short(b.width()),
            short(b.height())
        ),
        None => String::new(),
    }
}

fn position(ui: &mut Ui, st: &mut PrepareState, snap: &Snapshot, actions: &mut Vec<Action>) {
    let summary = position_summary(snap, st);
    let (title, card) = if snap.inside.is_some() {
        (POSITION_INSIDE, POSITION_INSIDE_CARD)
    } else {
        ("Position and size", POSITION_CARD)
    };
    blocks::section(
        ui,
        POSITION,
        title,
        &with_linked(card, snap, "A new size"),
        &summary,
        false,
        |ui| {
            // Its fields are on screen: an edit in them stays open.
            st.inspector_fields = true;
            blocks::labels(ui, &FIELDS.map(|(_, l)| l));
            let mut wh = [egui::Rect::NOTHING; 2];
            let b = canvas::live_box(snap, st);
            for (field, label) in FIELDS {
                let card = ribbon::inspector_card(field, snap);
                let why = ribbon::field_why(field, snap);
                let r = blocks::row_dimmed(ui, label, &card, why, None, |ui| {
                    ribbon::inspector_field(ui, field, b, st, snap, actions)
                });
                match field {
                    SizeField::Width => wh[0] = r.widget.rect,
                    SizeField::Height => wh[1] = r.widget.rect,
                    _ => {}
                }
            }
            // Keep aspect joins W and H on the right, in the rows' reset
            // slot (these values have no source to reset to).
            // This column is wider than the ribbon's (`LOCK_COLUMN`) on
            // purpose: it is the rows' reset slot, one button wide, so the
            // lock lines up with the reset arrows of the rows above it.
            let h = metrics::CONTROL;
            let left = wh[0].right() + metrics::SPACE_4;
            let column = egui::Rect::from_x_y_ranges(left..=left + h, wh[0].top()..=wh[1].bottom());
            ribbon::keep_aspect(ui, FieldPlace::Inspector, st, snap, column, wh, true);
        },
        None,
    );
}

/// The size of a small icon button.
fn button_size() -> egui::Vec2 {
    vec2(metrics::ICON_BUTTON, metrics::ICON_BUTTON)
}

/// The icon of a small button, fitting [`button_size`].
/// A dimmed one is drawn faint, so it reads as not available.
fn icon_image(ui: &Ui, icon: Icon, name: &str, dimmed: bool) -> egui::Image<'static> {
    let size = metrics::ICON_COMPACT;
    let image = groups::image(ui, icon, size).alt_text(name.to_string());
    if dimmed {
        image.tint(egui::Color32::WHITE.gamma_multiply(0.35))
    } else {
        image
    }
}

/// A small icon button named `name`, with its card (and why it is
/// dimmed). Returns its response.
fn icon_button(
    ui: &mut Ui,
    icon: Icon,
    name: &str,
    title: &str,
    card: &str,
    why: Option<&str>,
) -> Response {
    let r = ui
        .add_enabled_ui(why.is_none(), |ui| {
            ui.spacing_mut().button_padding = vec2(metrics::SPACE_2, metrics::SPACE_2);
            ui.add_sized(
                button_size(),
                egui::Button::image(icon_image(ui, icon, name, why.is_some())),
            )
        })
        .inner;
    set_name(ui, &r, name);
    groups::card(&r, title, card, why, false);
    r
}

/// The ribbon action `act` as a small icon button named by its title.
/// A click runs it as the ribbon runs it.
fn tool_button(
    ui: &mut Ui,
    act: Act,
    st: &mut PrepareState,
    snap: &Snapshot,
    actions: &mut Vec<Action>,
) {
    let tool = tools::by_act(act);
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    let why = tool.blocked(snap);
    let r = ui
        .add_enabled_ui(why.is_none(), |ui| {
            ui.spacing_mut().button_padding = vec2(metrics::SPACE_2, metrics::SPACE_2);
            ui.add_sized(
                button_size(),
                egui::Button::image(icon_image(ui, tool.icon, tool.title, why.is_some())),
            )
        })
        .inner;
    set_name(ui, &r, tool.title);
    // Titled as it is named: the Align option is the switch below.
    groups::card(
        &r,
        tool.title,
        tool.live_description(snap, &ids),
        why,
        false,
    );
    if r.clicked() {
        tool.run(snap, st, actions);
    }
}

/// The summary of Arrange.
/// Arrange has no state to sum up, so its folded header shows no summary:
/// what it holds is in its hover card.
pub const ARRANGE_SUMMARY: &str = "";

fn arrange(ui: &mut Ui, st: &mut PrepareState, snap: &Snapshot, actions: &mut Vec<Action>) {
    blocks::section_named(
        ui,
        ARRANGE,
        "Arrange",
        ARRANGE_NAME,
        ARRANGE_CARD,
        ARRANGE_SUMMARY,
        false,
        |ui| arrange_body(ui, st, snap, actions),
        None,
    );
}

fn arrange_body(ui: &mut Ui, st: &mut PrepareState, snap: &Snapshot, actions: &mut Vec<Action>) {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    blocks::labels(ui, &["Align", "Distribute", "Order", "Groups"]);
    let to = AlignTo::of(st.fields.align_to_area);
    blocks::actions_row(ui, "Align", Item::Align.description(), |ui| {
        for mode in [
            AlignMode::Left,
            AlignMode::Centre,
            AlignMode::Right,
            AlignMode::Top,
            AlignMode::Middle,
            AlignMode::Bottom,
        ] {
            tool_button(ui, Act::Align(mode, to), st, snap, actions);
        }
    });
    blocks::actions_row(ui, "", "What Align lines the objects up with.", |ui| {
        let mut on = st.fields.align_to_area;
        let r = ui.checkbox(&mut on, AlignTo::Area.label());
        set_name(ui, &r, ALIGN_TO_AREA);
        groups::card(
            &r,
            ALIGN_TO_AREA,
            "On: Align lines the objects up with the cutting area, the part of the mat the blade reaches. Off: with each other.\nThe ribbon's Align list has the same choice.",
            None,
            false,
        );
        st.fields.align_to_area = on;
    });
    blocks::actions_row(ui, "Distribute", Item::Distribute.description(), |ui| {
        for act in [Act::DistributeHorizontal, Act::DistributeVertical] {
            tool_button(ui, act, st, snap, actions);
        }
    });
    blocks::actions_row(
        ui,
        "Order",
        "What lies in front of what. Objects lower in the Objects list lie in front; Visible outline cuts only what can be seen.",
        |ui| {
            for to in [
                ReorderTo::Front,
                ReorderTo::Forward,
                ReorderTo::Backward,
                ReorderTo::Back,
            ] {
                tool_button(ui, Act::Order(to), st, snap, actions);
            }
        },
    );
    // Groups and linked copies: always the same four buttons, dimmed
    // with their reason when they do not apply, so the section keeps its
    // height whatever is selected.
    blocks::actions_row(
        ui,
        "Groups",
        "Groups objects so they move, scale and turn as one. Linked copies share their source, cut options and scale.",
        |ui| {
            for (item, icon) in GROUP_ITEMS {
                item_button(ui, item, icon, st, snap, &ids, actions);
            }
        },
    );
}

/// The buttons of Arrange's Groups row, with their icons.
pub const GROUP_ITEMS: [(Item, Icon); 4] = [
    (Item::Group, Icon::Group),
    (Item::Ungroup, Icon::Ungroup),
    (Item::LinkCopies, Icon::Linked),
    (Item::UnlinkCopies, Icon::BrokenLink),
];

/// The buttons of the Source section, with their icons.
pub const SOURCE_ITEMS: [(Item, Icon); 6] = [
    (Item::RevealSource, Icon::SvgFile),
    (Item::CopySourcePath, Icon::Duplicate),
    (Item::Reload, Icon::Reload),
    (Item::Reconnect, Icon::Plug),
    (Item::TraceAgain, Icon::Trace),
    (Item::UnlinkFile, Icon::FileX),
];

/// Why Link copies is dimmed for these objects.
pub const LINKED_ALREADY: &str = "These are linked copies already.";
pub const OTHER_DESIGNS: &str =
    "Only copies of one design can be linked. These come from different designs.";
/// Why Unlink is dimmed.
pub const NOT_A_LINKED_COPY: &str = "None of these is a linked copy.";
/// Why the file actions are dimmed for objects without a file.
pub const NOT_LINKED: &str = "Not linked to a file: these objects were not imported from one, so there is no file to show or read again.";
/// Why Reload is dimmed while the file is gone.
pub const FILE_GONE: &str = "The file is not where it was. Use Reconnect source first.";
/// Why Reconnect is dimmed while the file is where it was.
pub const FILE_THERE: &str = "The file is where it was, so there is nothing to reconnect.";
/// Why Trace again is dimmed for drawings.
pub const NOT_A_PICTURE: &str = "Only pictures can be traced again. These are drawings.";

/// Why a Groups or Source button cannot run on `ids` now: the context
/// menu's reason, or why the menu would not list it.
pub fn item_why(
    item: Item,
    snap: &Snapshot,
    st: &PrepareState,
    ids: &[u64],
) -> Option<&'static str> {
    let objs: Vec<_> = ids.iter().filter_map(|id| snap.object(*id)).collect();
    let linked = objs.iter().any(|o| o.link.is_some());
    let broken = objs
        .iter()
        .any(|o| o.link.is_some() && st.sources.broken(o.id));
    let whole = objs
        .iter()
        .any(|o| o.link.is_some() && !st.sources.broken(o.id));
    let menu = || item.why(snap, st, ids);
    // A text or handwriting has no file to read again, reconnect or trace.
    let written = !objs.is_empty() && objs.iter().all(|o| o.handwriting.is_some());
    let texts = !objs.is_empty() && objs.iter().all(|o| o.text.is_some());
    let shapes = !objs.is_empty() && objs.iter().all(|o| o.basic_shape.is_some());
    match item {
        Item::Reload | Item::Reconnect | Item::TraceAgain if texts => {
            Some(flatcraft_engine::text::TEXT_NO_FILE)
        }
        Item::Reload | Item::Reconnect | Item::TraceAgain if written => {
            Some(flatcraft_engine::handwriting::NO_FILE)
        }
        // Nor has a basic shape.
        Item::Reload | Item::Reconnect | Item::TraceAgain if shapes => {
            Some(flatcraft_engine::commands::basic_shape::SHAPES_HAVE_NO_FILE)
        }
        // Nor has a bridge.
        Item::Reload | Item::Reconnect | Item::TraceAgain if snap.all_bridges(ids) => {
            Some(flatcraft_engine::commands::bridge::NO_FILE)
        }
        Item::LinkCopies => {
            let one = objs.first().and_then(|o| o.link_group).is_some()
                && objs.iter().all(|o| o.link_group == objs[0].link_group);
            if one {
                Some(LINKED_ALREADY)
            } else if objs.len() > 1 && !objs.iter().all(|o| o.same_source(objs[0])) {
                Some(OTHER_DESIGNS)
            } else {
                menu()
            }
        }
        Item::UnlinkCopies => (!objs.iter().any(|o| o.link_group.is_some()))
            .then_some(NOT_A_LINKED_COPY)
            .or_else(menu),
        Item::RevealSource | Item::CopySourcePath => {
            if !objs.iter().any(|o| o.source_link.is_some()) {
                Some(NOT_LINKED)
            } else {
                menu()
            }
        }
        Item::Reload if !linked => Some(NOT_LINKED),
        Item::Reload if !whole => Some(FILE_GONE),
        Item::Reconnect if !linked => Some(NOT_LINKED),
        Item::Reconnect if !broken => Some(FILE_THERE),
        Item::TraceAgain if !objs.iter().any(|o| o.raster()) => Some(NOT_A_PICTURE),
        Item::UnlinkFile if !linked => Some(context_menu::NO_FILE_TO_UNLINK),
        _ => menu(),
    }
}

/// A context menu item as a small icon button, named by its text, with
/// its card and why it is dimmed. A click runs it as the menu runs it.
fn item_button(
    ui: &mut Ui,
    item: Item,
    icon: Icon,
    st: &mut PrepareState,
    snap: &Snapshot,
    ids: &[u64],
    actions: &mut Vec<Action>,
) {
    let text = item.text(snap, ids);
    let why = item_why(item, snap, st, ids);
    let r = icon_button(ui, icon, &text, &text, item.card_text(snap, ids), why);
    if r.clicked() && why.is_none() {
        context_menu::run_item(item, snap, st, ids, actions);
    }
}

/// What the File row says: the file's name, "2 files", or that there is
/// none; and its card (the whole path).
pub fn source_file(snap: &Snapshot) -> (String, String) {
    let mut paths: Vec<&std::path::Path> = snap
        .selected()
        .filter_map(|o| Some(o.source_link.as_ref()?.path.as_path()))
        .collect();
    paths.sort();
    paths.dedup();
    match paths.as_slice() {
        [] => ("Not linked to a file".into(), NOT_LINKED.into()),
        [one] => (
            one.file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_default(),
            format!(
                "The file these objects were imported from: {}. FlatCraft keeps its own copy in the project; Reload reads the file again after you changed it.",
                crate::ui::groups::kept(&one.display().to_string())
            ),
        ),
        many => (
            format!("{} files", many.len()),
            "The selected objects come from different files. Select objects from one file to reveal it.".into(),
        ),
    }
}

fn source(ui: &mut Ui, st: &mut PrepareState, snap: &Snapshot, actions: &mut Vec<Action>) {
    let (file, card) = source_file(snap);
    let mut summary = file.clone();
    if snap.selected().any(|o| st.sources.broken(o.id)) {
        summary = format!("{summary} · not found");
    }
    blocks::section(
        ui,
        SOURCE,
        "Source",
        SOURCE_CARD,
        &summary,
        false,
        |ui| {
            blocks::labels(ui, &["File"]);
            blocks::value_row(ui, "File", &card, &file);
            let ids: Vec<u64> = snap.selection.iter().copied().collect();
            // The same buttons in every case, dimmed with their reason.
            blocks::actions_row(ui, "", SOURCE_CARD, |ui| {
                for (item, icon) in SOURCE_ITEMS {
                    item_button(ui, item, icon, st, snap, &ids, actions);
                }
            });
        },
        None,
    );
}

// ---------------------------------------------------------------- hints

/// What the hints are checked for: the document, its revision, the
/// profiles' revision, the selection, where the job goes, the materials'
/// revision (it covers the offset of the blade) and what lies on an earlier
/// cut.
type HintKey = (
    u64,
    u64,
    u64,
    Vec<u64>,
    flatcraft_engine::destination::Goes,
    u64,
    Option<std::sync::Arc<flatcraft_engine::earlier::around::Found>>,
);

/// Checks objects of a job input: `report::check_selection_until`, which
/// gives up (`None`) when its third argument says stop; tests replace it
/// (a slow one, one that notes its thread).
pub type HintChecker = std::sync::Arc<
    dyn Fn(
            &JobInput,
            &[flatcraft_core::document::ObjectId],
            &dyn Fn() -> bool,
        ) -> Option<(flatcraft_engine::report::Report, bool)>
        + Send
        + Sync,
>;

/// What a check found.
#[derive(Debug, Clone)]
enum Outcome {
    Issues(Vec<Issue>),
    /// There was no plotter or material to check with.
    NoProfiles,
    /// The worker could not be started.
    Failed,
}

/// A finished check.
type Checked = (HintKey, Outcome);

/// What the worker sends back: the check, and the input when its cut
/// geometry is the whole document's (it goes back into the cache).
type Landed = (Checked, Option<JobInput>);

/// A check on the worker: its key, where its result comes, the flag that
/// tells it to stop, and the flag it sets when it ended.
type Running = (
    HintKey,
    std::sync::mpsc::Receiver<Landed>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
);

/// How many stopped checks may still be winding down (a cut geometry
/// build in progress ends before it can stop) before a new one waits.
const MAX_STOPPING: usize = 2;

/// The report's issues for the selected objects, for the object
/// inspector's Hints. The check runs on a worker thread, keyed by
/// document, revision, profiles and selection; a frame never waits for
/// it. A newer ask stops a running check of something else (it gives up
/// between objects and pairs) and starts at once. Meanwhile the last
/// result for the same document and selection shows, faded.
pub struct Hints {
    done: Option<Checked>,
    running: Option<Running>,
    /// The newest check asked for while one runs.
    queued: Option<(HintKey, Option<JobInput>)>,
    /// The ended-flags of stopped checks that may still run.
    stopping: Vec<std::sync::Arc<std::sync::atomic::AtomicBool>>,
    checker: HintChecker,
    /// Starting a worker failed once: it was said once, not every frame.
    told_failure: bool,
    /// Tests: every start of a worker fails.
    fail_spawns: bool,
    /// How many checks were started (tests).
    pub started: u64,
    /// How many starts were tried, failed ones included (tests).
    pub tried: u64,
}

impl std::fmt::Debug for Hints {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hints")
            .field("done", &self.done.as_ref().map(|(k, _)| k))
            .field("running", &self.running.as_ref().map(|r| &r.0))
            .field("queued", &self.queued.as_ref().map(|(k, _)| k))
            .field("stopping", &self.stopping.len())
            .finish()
    }
}

/// A copy keeps the finished check but not the worker's.
impl Clone for Hints {
    fn clone(&self) -> Self {
        Self {
            done: self.done.clone(),
            running: None,
            queued: None,
            stopping: Vec::new(),
            checker: self.checker.clone(),
            told_failure: self.told_failure,
            fail_spawns: self.fail_spawns,
            started: self.started,
            tried: self.tried,
        }
    }
}

impl Default for Hints {
    fn default() -> Self {
        Self {
            done: None,
            running: None,
            queued: None,
            stopping: Vec::new(),
            checker: std::sync::Arc::new(|input, ids, stop| {
                flatcraft_engine::report::check_selection_until(input, ids, stop)
            }),
            told_failure: false,
            fail_spawns: false,
            started: 0,
            tried: 0,
        }
    }
}

/// What the Hints section shows for the snapshot's document and
/// selection.
#[derive(Debug, Clone, Copy)]
pub struct HintsView<'a> {
    /// The last finished check of these objects; `None` before the first.
    pub issues: Option<&'a [Issue]>,
    /// The document or the profiles changed since: it is shown faded.
    pub stale: bool,
    /// A check of the current state runs or waits.
    pub checking: bool,
    /// There is no plotter or material to check with.
    pub no_profiles: bool,
    /// The check could not be started.
    pub failed: bool,
}

impl Hints {
    fn key_of(snap: &Snapshot) -> HintKey {
        (
            snap.doc_id,
            snap.doc_rev,
            snap.profiles_rev,
            snap.selection.iter().copied().collect(),
            snap.goes.clone(),
            snap.materials_rev,
            snap.earlier.found(),
        )
    }

    /// Checks with `f` instead of the engine (tests).
    pub fn set_checker(&mut self, f: HintChecker) {
        self.checker = f;
    }

    /// Makes every start of a worker fail (tests).
    pub fn fail_spawns(&mut self, yes: bool) {
        self.fail_spawns = yes;
    }

    /// Forgets a check that could not be started, so the next frame
    /// tries again (the person selected the objects again).
    pub fn forget_failure(&mut self) {
        if matches!(self.done, Some((_, Outcome::Failed))) {
            self.done = None;
        }
    }

    /// How many stopped checks may still run (tests).
    pub fn stopping(&mut self) -> usize {
        use std::sync::atomic::Ordering;
        self.stopping.retain(|ended| !ended.load(Ordering::SeqCst));
        self.stopping.len()
    }

    /// Marks the hints of the last check of `doc_id` as hidden or shown,
    /// so the panel follows a click before the next check lands. `of`:
    /// the code and objects of one hint; `None`: every one.
    pub fn mark(
        &mut self,
        doc_id: u64,
        of: Option<(flatcraft_engine::report::Code, &[u64])>,
        hidden: bool,
    ) {
        let Some((key, Outcome::Issues(issues))) = &mut self.done else {
            return;
        };
        if key.0 != doc_id {
            return;
        }
        for i in issues {
            let meant = of.is_none_or(|(code, ids)| {
                i.code == code
                    && i.object_ids.len() == ids.len()
                    && i.object_ids.iter().all(|id| ids.contains(id))
            });
            if meant {
                i.hidden = hidden;
            }
        }
    }

    /// A check runs or waits.
    pub fn busy(&self) -> bool {
        self.running.is_some() || self.queued.is_some()
    }

    /// The current state was checked, or its check runs or waits.
    pub fn asked(&self, snap: &Snapshot) -> bool {
        let key = Self::key_of(snap);
        self.done.as_ref().is_some_and(|(k, _)| *k == key)
            || self.running.as_ref().is_some_and(|r| r.0 == key)
            || self.queued.as_ref().is_some_and(|(k, _)| *k == key)
    }

    /// Asks for a check of `snap`'s state with `input` (`None`: no
    /// plotter or material). A running check of something else is
    /// stopped, and this one starts at once.
    pub fn ask(&mut self, ctx: &egui::Context, snap: &Snapshot, input: Option<JobInput>) {
        self.queued = Some((Self::key_of(snap), input));
        self.pump(ctx);
    }

    /// Takes a finished check (and starts the waiting one). Returns the
    /// input of a check whose cut geometry is the whole document's, with
    /// its document and revision, for the document's cache. Never waits.
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<(u64, u64, JobInput)> {
        let mut offer = None;
        if let Some(r) = &self.running {
            match r.1.try_recv() {
                Ok((checked, input)) => {
                    let (doc, rev) = (checked.0.0, checked.0.1);
                    offer = input.map(|i| (doc, rev, i));
                    self.done = Some(checked);
                    self.running = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                // The worker died (a panic): the objects cannot be checked
                // now; no frame tries again until they or the document
                // change, or they are selected again.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    if let Some(r) = self.running.take() {
                        self.done = Some((r.0, Outcome::Failed));
                    }
                }
            }
        }
        self.pump(ctx);
        offer
    }

    /// Starts the waiting check: at once when nothing runs, else after
    /// stopping the running check (of an older state), unless too many
    /// stopped ones still wind down.
    fn pump(&mut self, ctx: &egui::Context) {
        use std::sync::atomic::Ordering;
        self.stopping.retain(|ended| !ended.load(Ordering::SeqCst));
        if self.queued.is_none() {
            return;
        }
        if let Some(r) = &self.running {
            if self.stopping.len() >= MAX_STOPPING {
                return;
            }
            r.2.store(true, Ordering::SeqCst);
            if let Some(r) = self.running.take() {
                self.stopping.push(r.3);
            }
        }
        let Some((key, input)) = self.queued.take() else {
            return;
        };
        let Some(input) = input else {
            self.done = Some((key, Outcome::NoProfiles));
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let checker = self.checker.clone();
        let repaint = ctx.clone();
        let k = key.clone();
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let ended = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (stop2, ended2) = (stop.clone(), ended.clone());
        self.tried += 1;
        let spawned = if self.fail_spawns {
            Err(std::io::Error::other("no threads in this test"))
        } else {
            std::thread::Builder::new()
                .name("flatcraft-hints".into())
                .spawn(move || {
                    // Says it ended, then asks for a frame, also when the
                    // check panics: its slot among the stopping checks
                    // frees and an idle window starts a waiting check.
                    struct Ended(std::sync::Arc<std::sync::atomic::AtomicBool>, egui::Context);
                    impl Drop for Ended {
                        fn drop(&mut self) {
                            self.0.store(true, Ordering::SeqCst);
                            self.1.request_repaint();
                        }
                    }
                    let _ended = Ended(ended2, repaint);
                    let ids: Vec<flatcraft_core::document::ObjectId> =
                        k.3.iter()
                            .map(|i| flatcraft_core::document::ObjectId(*i))
                            .collect();
                    let stopped = || stop2.load(Ordering::SeqCst);
                    if let Some((report, whole)) = checker(&input, &ids, &stopped) {
                        let input =
                            (whole && input.built_cut_geometry().is_some()).then_some(input);
                        let _ = tx.send(((k, Outcome::Issues(report.issues)), input));
                    }
                })
                .map(|_| ())
        };
        if let Err(e) = spawned {
            // Said once; the state is marked as checked, so no frame
            // tries again until the objects or the document change.
            if !self.told_failure {
                eprintln!("flatcraft: cannot start the hints worker: {e}");
                self.told_failure = true;
            }
            self.done = Some((key, Outcome::Failed));
            return;
        }
        self.started += 1;
        self.running = Some((key, rx, stop, ended));
    }

    /// What to show for `snap`'s document and selection. A check of
    /// another document or selection is never shown (a tab switch never
    /// shows the other document's hints).
    pub fn view(&self, snap: &Snapshot) -> HintsView<'_> {
        let key = Self::key_of(snap);
        let same = |k: &HintKey| k.0 == key.0 && k.3 == key.3;
        let done = self.done.as_ref().filter(|(k, _)| same(k));
        let checking = self.running.as_ref().is_some_and(|r| r.0 == key)
            || self.queued.as_ref().is_some_and(|(k, _)| *k == key);
        let now = |o: fn(&Outcome) -> bool| done.is_some_and(|(k, d)| *k == key && o(d));
        HintsView {
            issues: done.and_then(|(_, d)| match d {
                Outcome::Issues(i) => Some(i.as_slice()),
                _ => None,
            }),
            stale: done.is_some_and(|(k, _)| *k != key),
            checking,
            no_profiles: now(|d| matches!(d, Outcome::NoProfiles)),
            failed: now(|d| matches!(d, Outcome::Failed)),
        }
    }
}

/// The hints of `view` to show, the most severe first, and how many of
/// them the import report on the canvas shows now (those are left out
/// here, so no hint shows twice).
pub fn hint_issues<'a>(
    off: &[flatcraft_engine::report::Code],
    st: &PrepareState,
    snap: &Snapshot,
    view: &HintsView<'a>,
) -> (Vec<&'a Issue>, usize) {
    let checked = view.issues.unwrap_or_default();
    let card: Vec<&Issue> = st
        .report
        .as_ref()
        .filter(|c| c.doc_id == snap.doc_id)
        .map(|c| c.all())
        .unwrap_or_default();
    let on_card = |i: &Issue| {
        card.iter()
            .any(|c| c.code == i.code && c.object_ids == i.object_ids)
    };
    let (shown, there): (Vec<&Issue>, Vec<&Issue>) = checked
        .iter()
        .filter(|i| !i.hidden && !hide::is_off(off, i))
        .partition(|i| !on_card(i));
    (report::by_severity(shown.into_iter()), there.len())
}

/// "1 hint", "3 hints", "none".
pub fn hints_summary(n: usize) -> String {
    match n {
        0 => NO_HINTS.into(),
        1 => "1 hint".into(),
        n => format!("{n} hints"),
    }
}

/// What the Hints section says about the hints the import report on the
/// canvas shows.
pub fn on_the_card(n: usize) -> String {
    match n {
        1 => "1 hint is in the report on the canvas.".into(),
        n => format!("{n} hints are in the report on the canvas."),
    }
}

/// What the Hints section's header says when there is nothing to tell. It
/// sits in the header's one line, so an empty Hints section is one row.
pub const NO_HINTS: &str = "all good";
/// What the header says when there are hints and none of them shows.
pub const NOTHING_SHOWN: &str = "nothing to show";
/// While the objects are checked.
pub const CHECKING: &str = "checking...";
/// When there is nothing to check with.
pub const NO_PROFILES: &str = "Pick a plotter and a material to check these objects.";
/// When the check could not be started.
pub const CANNOT_CHECK: &str =
    "These objects cannot be checked right now. Select them again to try once more.";
/// Why the buttons of an older check are dimmed.
pub const STALE_FIX: &str = "Wait a moment: these objects changed and are checked again.";

/// At most this many hint cards; the rest is counted.
pub const MAX_CARDS: usize = 8;

/// "and 3 more hints. Select fewer objects to see them."
pub fn more_hints(n: usize) -> String {
    if n == 1 {
        "And 1 more hint. Select fewer objects to see it.".into()
    } else {
        format!("And {n} more hints. Select fewer objects to see them.")
    }
}

/// The info lines of the selected objects whose shape edits the last
/// retrace, reload or relink reset (`PrepareState::resets`), each text
/// once: linked copies share one reset.
pub fn reset_lines(st: &PrepareState, snap: &Snapshot) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for n in &st.resets {
        if n.doc_id != snap.doc_id || !snap.selection.contains(&n.id) {
            continue;
        }
        let line = super::super::inside::reset_hint(n.n, n.from_file);
        if !lines.contains(&line) {
            lines.push(line);
        }
    }
    lines
}

/// "2 hidden hints" with "Show again", under the hints.
fn hidden_row(ui: &mut Ui, n: usize, doc_id: u64, t: &Tokens, actions: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        let text = hide::hidden_line(n);
        let r = ui.label(
            RichText::new(&text)
                .size(metrics::TEXT_SECONDARY)
                .color(t.text_dim),
        );
        groups::card(&r, &text, hide::HIDDEN_LINE_CARD, None, false);
        let b = ui.button(hide::SHOW_AGAIN);
        groups::card(&b, hide::SHOW_AGAIN, hide::SHOW_AGAIN_CARD, None, false);
        if b.clicked() {
            actions.push(Action::ShowHiddenHints { doc_id });
        }
    });
}

fn hints(ui: &mut Ui, st: &PrepareState, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let view = st.object_hints.view(snap);
    let off = hide::off_kinds(ui.ctx());
    let (issues, on_card) = hint_issues(&off, st, snap, &view);
    // A kind switched off is not counted: the line is about this project.
    let checked = view.issues.unwrap_or_default();
    let hidden = checked
        .iter()
        .filter(|i| i.hidden && !hide::is_off(&off, i))
        .count();
    let kept_quiet = hidden > 0 || checked.iter().any(|i| hide::is_off(&off, i));
    let resets = reset_lines(st, snap);
    // A running check says so in the header's one line, so the cards
    // below (the last check, faded) never move while it runs. Open, the
    // header says nothing else: the body shows the hints.
    let nothing_shows = kept_quiet && issues.is_empty() && on_card == 0 && resets.is_empty();
    let summary = if view.checking {
        CHECKING.to_string()
    } else if nothing_shows {
        NOTHING_SHOWN.to_string()
    } else {
        hints_summary(issues.len() + on_card + resets.len())
    };
    // Nothing to tell says so in the header's line too, so the section
    // is one row and adds nothing to read.
    let all_good = !view.no_profiles
        && !view.failed
        && on_card == 0
        && view.issues.is_some_and(|_| issues.is_empty())
        && resets.is_empty()
        && !kept_quiet;
    let live = if view.checking {
        CHECKING
    } else if all_good {
        NO_HINTS
    } else if nothing_shows {
        NOTHING_SHOWN
    } else {
        ""
    };
    blocks::section_live(ui, HINTS, "Hints", HINTS_CARD, &summary, live, true, |ui| {
        // What the last check found when there is no card to show.
        let status = if view.no_profiles {
            NO_PROFILES
        } else if view.failed {
            CANNOT_CHECK
        } else {
            ""
        };
        // Everything the last check found fades while it is checked again.
        ui.scope(|ui| {
            if view.stale {
                ui.multiply_opacity(0.5);
            }
            if !status.is_empty() {
                blocks::status_line(ui, status, t.text_dim);
            }
            if on_card > 0 {
                blocks::note(ui, &on_the_card(on_card), t.text_dim);
            }
            for line in &resets {
                blocks::note(ui, line, t.text);
            }
            for (n, issue) in issues.iter().take(MAX_CARDS).enumerate() {
                if n > 0 {
                    ui.add_space(metrics::SPACE_4);
                }
                let offered: Vec<_> = issue
                    .fixes
                    .iter()
                    .filter_map(|f| Some((f, report::fix_action(snap.doc_id, f)?)))
                    .collect();
                // Without a fix the hint says what to do.
                let detail = offered.is_empty().then_some(issue.hint.as_str());
                let x = hide::project_x(issue);
                // The X does what a button that hides the hint does, so
                // one of the two is enough.
                let group = hide::group_of(issue);
                let fixes: Vec<_> = offered
                    .into_iter()
                    .filter(|(f, _)| x.is_none() || !hide::hides(f))
                    .collect();
                let why = view.stale.then_some(STALE_FIX);
                let cards: Vec<String> = fixes
                    .iter()
                    .map(|(f, _)| groups::by_sentence(&f.description))
                    .collect();
                let buttons: Vec<HintButton> = fixes
                    .iter()
                    .zip(&cards)
                    .map(|((f, _), card)| HintButton {
                        label: &f.label,
                        card,
                        why,
                    })
                    .collect();
                let mut x_clicked = false;
                let dismiss = x.map(|x| blocks::Dismiss::Here {
                    card: x.card,
                    why,
                    clicked: &mut x_clicked,
                });
                let clicked = blocks::tone_card(
                    ui,
                    t,
                    dismiss,
                    Some((issue.code.title(), &groups::by_sentence(&issue.hint))),
                    &issue.message,
                    &[],
                    detail,
                    // Red, amber or quiet, like the Plan panel's cards.
                    blocks::Tone::of(issue),
                    &buttons,
                );
                if let Some(i) = clicked {
                    actions.push(fixes[i].1.clone());
                }
                if let Some(x) = x.filter(|_| x_clicked) {
                    actions.push(Action::HideHint {
                        doc_id: snap.doc_id,
                        hint: hide::HintRef {
                            code: issue.code,
                            ids: issue.object_ids.clone(),
                            group,
                        },
                        note: x.note,
                    });
                }
            }
            if issues.len() > MAX_CARDS {
                blocks::note(ui, &more_hints(issues.len() - MAX_CARDS), t.text_dim);
            }
            if hidden > 0 {
                hidden_row(ui, hidden, snap.doc_id, t, actions);
            }
        });
    });
}
