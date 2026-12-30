//! The context menu of the canvas and of the rows of the Objects panel.
//!
//! Right-clicking an object that is not selected selects it first (as in
//! Finder); right-clicking inside the selection keeps it. The menu then
//! works on the objects in `PrepareState::context`, which [`target`] sets
//! on the click, so its items are right in the frame of the click, before
//! the selection command has run.
//!
//! The menu holds no logic of its own: every item pushes the same
//! [`Action`] as the ribbon or the Objects panel (see the helpers in
//! `ribbon` and `objects`), and an item that is a ribbon action takes its
//! title, description and reason from the table in [`tools`]. An item
//! that does not apply right now is shown dimmed, and its hover card says
//! why; an item that can never apply to what was clicked (Trace again on
//! vectors only, Reload without a file, Unlink on objects that are not
//! linked, Link copies on different designs) is left out. Only such properties of the objects hide an item.
//! Convert to paths stays listed (dimmed) without a text, like Edit
//! shapes and Break apart for objects they do not fit. Key hints come from
//! [`help::SHORTCUTS`].

use egui::Ui;
use serde_json::json;

use super::groups;
use super::help::{self, PrepareKey};
use super::line_style;
use super::prepare::{PrepareState, RenameDialog, Snapshot};
use super::tools::{self, Act, AlignTo, Tool};
use super::{Action, arrange, objects, ribbon};
use flatcraft_engine::commands::group::ReorderTo;
use flatcraft_engine::paste::offer::Kind;

/// One item of the menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Duplicate,
    Copies,
    /// "Offset...": the Offset card on the objects.
    Offset,
    /// Goes inside the object to work on its shapes, nothing picked.
    EditShapes,
    /// Splits the objects into one object per shape.
    BreakApart,
    SplitByColour,
    /// Makes the texts plain shapes.
    ConvertToPaths,
    LinkCopies,
    UnlinkCopies,
    RotateLeft,
    RotateRight,
    MirrorHorizontal,
    MirrorVertical,
    /// A submenu.
    Align,
    /// A submenu.
    Distribute,
    Group,
    Ungroup,
    /// Asks for a frame, then makes an Auto-arrange group of the objects.
    AutoArrangeGroup,
    /// Asks for a frame, then fills it with copies of the one object or
    /// group.
    AutoCopyGroup,
    /// Turns the auto group into a normal group.
    MakePlainGroup,
    /// A submenu of the rotate and mirror rows.
    Transform,
    /// A submenu of the stacking order rows.
    Order,
    /// A submenu of the rows about the linked file (`source_rows`).
    SourceFile,
    BringToFront,
    BringForward,
    SendBackward,
    SendToBack,
    Hide,
    Show,
    SkipCutting,
    CutAgain,
    /// "Pick what stays...": the keep picker on the canvas.
    PickKeep,
    Rename,
    TraceAgain,
    Reload,
    Reconnect,
    /// Show the linked file in the file manager.
    RevealSource,
    /// Copy the linked file's path.
    CopySourcePath,
    /// Forget the linked file; the objects stay as they are.
    UnlinkFile,
    /// Export the objects' cut shapes (the Export dialog on the selection).
    ExportSelected,
    /// A copy of the objects goes on the cut list in Jobs, as one design.
    PutOnCutList,
    /// Cut to the clipboard; the menu says plain "Cut" next to Copy and
    /// Paste, as the Edit menu does.
    CutToClipboard,
    CopyToClipboard,
    Paste,
    PasteInPlace,
    /// Pastes with the top-left at the point of the right-click.
    PasteHere,
    /// "Paste as...": a submenu of the kinds on the clipboard.
    PasteAs,
    /// "Paste special": Paste in place and the kinds of "Paste as...",
    /// in one submenu (the object menu).
    PasteSpecial,
    /// A row of "Paste as...": pastes that kind only.
    PasteKind(Kind),
    /// "Step": a submenu with [`Item::MoveToStep`] and
    /// [`Item::ProjectIntoStep`].
    Step,
    /// "Move to step": a submenu of the other steps and New step.
    MoveToStep,
    /// "Project into step": a submenu of the other steps and New step.
    ProjectIntoStep,
    /// A row of Move to step: moves the objects into the step with this
    /// id (`object.set_step`).
    MoveTo(u32),
    /// A row of Project into step: puts a live copy of the objects into
    /// the step with this id (`object.project`).
    ProjectInto(u32),
    /// "New step" under Move to step: a new step after the active one,
    /// made active, with the objects moved into it.
    MoveToNewStep,
    /// "New step" under Project into step: the same with projections.
    ProjectIntoNewStep,
    /// "Detach from original" under Step: the selected projections
    /// become plain objects (`object.detach`).
    DetachProjection,
    /// "Line style": a submenu of the styles, for the objects or, inside
    /// an object, for the picked lines.
    LineStyle,
    /// A row of Line style: sets that style (`object.set_line_style`, or
    /// `shape.set_line_style` on the picked lines).
    SetLineStyle(line_style::Choice),
    /// "Move lines to step", inside an object with lines picked: a
    /// submenu of the other steps and New step.
    MoveLines,
    /// A row of Move lines to step: sends the picked lines to the step
    /// with this id (`shape.move_to_step`).
    MoveLinesTo(u32),
    /// "New step..." under Move lines to step: a new step after the
    /// object's, made active, with the picked lines in it.
    MoveLinesToNewStep,
    Delete,
    // The empty mat.
    Import,
    SelectAll,
    ArrangeOnce,
    ZoomToFit,
}

impl Item {
    /// The ribbon action the item is, if it is one.
    pub fn tool(self) -> Option<&'static Tool> {
        let act = match self {
            Item::Duplicate => Act::Duplicate,
            Item::Copies => Act::Copies,
            Item::Offset => Act::Offset,
            Item::EditShapes => Act::EditShapes,
            Item::BreakApart => Act::BreakApart,
            Item::SplitByColour => Act::SplitByColour,
            Item::ConvertToPaths => Act::ConvertToPaths,
            Item::RotateLeft => Act::RotateLeft,
            Item::RotateRight => Act::RotateRight,
            Item::MirrorHorizontal => Act::MirrorHorizontal,
            Item::MirrorVertical => Act::MirrorVertical,
            Item::Group => Act::Group,
            Item::Ungroup => Act::Ungroup,
            Item::AutoArrangeGroup => Act::AutoArrangeGroup,
            Item::AutoCopyGroup => Act::AutoCopyGroup,
            Item::MakePlainGroup => Act::MakePlainGroup,
            Item::BringToFront => Act::Order(ReorderTo::Front),
            Item::BringForward => Act::Order(ReorderTo::Forward),
            Item::SendBackward => Act::Order(ReorderTo::Backward),
            Item::SendToBack => Act::Order(ReorderTo::Back),
            Item::CutToClipboard => Act::CutToClipboard,
            Item::CopyToClipboard => Act::CopyToClipboard,
            Item::Paste => Act::Paste,
            Item::PasteInPlace => Act::PasteInPlace,
            Item::PasteHere => Act::PasteHere,
            Item::Delete => Act::Delete,
            Item::Import => Act::Import,
            Item::ArrangeOnce => Act::ArrangeOnce,
            Item::ZoomToFit => Act::ZoomFit,
            _ => return None,
        };
        Some(tools::by_act(act))
    }

    /// Its text: the table's title for a ribbon action, but plain "Cut"
    /// next to Copy and Paste.
    pub fn label(self) -> &'static str {
        if self == Item::CutToClipboard {
            return CUT;
        }
        if let Some(t) = self.tool() {
            return t.title;
        }
        match self {
            Item::LinkCopies => "Link copies",
            Item::UnlinkCopies => "Unlink",
            Item::Align => "Align",
            Item::Distribute => "Distribute",
            Item::Hide => "Hide",
            Item::Show => "Show",
            Item::SkipCutting => "Skip",
            Item::CutAgain => "Include again",
            Item::PickKeep => super::keep_pick::MENU_ITEM,
            Item::Rename => "Rename",
            Item::TraceAgain => "Trace again...",
            Item::Reload => "Reload source",
            Item::Reconnect => "Reconnect source...",
            Item::RevealSource => super::files::reveal_source_label(),
            Item::CopySourcePath => "Copy source path",
            Item::UnlinkFile => "Unlink file",
            Item::SelectAll => "Select all",
            Item::ExportSelected => "Export selected...",
            Item::PutOnCutList => super::put_on_list::ITEM,
            Item::PasteAs => super::sysclip::PASTE_AS,
            Item::PasteKind(k) => super::sysclip::kind_label(k),
            Item::PasteSpecial => PASTE_SPECIAL,
            Item::Order => ORDER,
            Item::Transform => TRANSFORM,
            Item::SourceFile => SOURCE_FILE,
            Item::Step => STEP,
            Item::MoveToStep => MOVE_TO_STEP,
            Item::ProjectIntoStep => PROJECT_INTO_STEP,
            Item::MoveToNewStep | Item::ProjectIntoNewStep => NEW_STEP,
            Item::DetachProjection => DETACH_PROJECTION,
            Item::LineStyle => line_style::ROW,
            Item::SetLineStyle(c) => c.name(),
            Item::MoveLines => line_style::MOVE_LINES,
            Item::MoveLinesToNewStep => line_style::NEW_STEP,
            // The step's name, see `Item::text`.
            Item::MoveTo(_) | Item::ProjectInto(_) | Item::MoveLinesTo(_) => STEP,
            _ => unreachable!("the other items are ribbon actions"),
        }
    }

    /// What it does, for its hover card: the table's description for a
    /// ribbon action.
    pub fn description(self) -> &'static str {
        if let Some(t) = self.tool() {
            return t.description;
        }
        match self {
            Item::LinkCopies => {
                "Makes these copies of one design linked: they share the source, the cut options, the keep mode and the scale. Each keeps its own place."
            }
            Item::UnlinkCopies => {
                "Makes these objects independent again, so you can change one without the others."
            }
            Item::Align => {
                "Lines up the objects with each other or with the cutting area, the part of the mat the blade can reach."
            }
            Item::Distribute => {
                "Equal gaps between 3 or more objects. The two outer objects stay where they are."
            }
            Item::Hide => "Hides the objects on the canvas. Hidden objects are not cut.",
            Item::Show => "Shows the hidden objects again, so they are cut.",
            Item::SkipCutting => {
                "Keeps the objects on the mat but leaves them out of the job, for example a print you only trace around."
            }
            Item::CutAgain => "Takes these objects back into the job with the rest.",
            Item::PickKeep => super::keep_pick::HINT,
            Item::Rename => "Gives the object a name you will recognise in the Objects panel.",
            Item::TraceAgain => "Traces the picture again with other settings.",
            Item::Reload => "Reads the linked file again after you changed it in another app.",
            Item::Reconnect => "The linked file moved or is gone. Show FlatCraft where it is now.",
            Item::RevealSource => {
                "Opens the folder of the design file this object was imported from, with the file selected."
            }
            Item::CopySourcePath => {
                "Copies the full path of the design file this object was imported from."
            }
            Item::UnlinkFile => {
                "Forgets the file these objects were imported from. FlatCraft no longer watches it or reads it again.\nThe objects stay as they are. One step to undo."
            }
            Item::SelectAll => "Selects every visible object on the mat.",
            Item::ExportSelected => super::export_dialog::SELECTED_HINT,
            Item::PutOnCutList => super::put_on_list::SELECTED_CARD,
            Item::PasteAs => super::sysclip::PASTE_AS_CARD,
            Item::PasteKind(k) => super::sysclip::kind_card(k),
            Item::PasteSpecial => PASTE_SPECIAL_CARD,
            Item::Order => ORDER_CARD,
            Item::Transform => TRANSFORM_CARD,
            Item::SourceFile => SOURCE_FILE_CARD,
            Item::Step => STEP_CARD,
            Item::MoveToStep => MOVE_TO_STEP_CARD,
            Item::ProjectIntoStep => PROJECT_INTO_STEP_CARD,
            Item::MoveTo(_) => MOVE_TO_CARD,
            Item::ProjectInto(_) => PROJECT_INTO_CARD,
            Item::MoveToNewStep => NEW_STEP_MOVE_CARD,
            Item::ProjectIntoNewStep => NEW_STEP_PROJECT_CARD,
            Item::DetachProjection => DETACH_PROJECTION_CARD,
            Item::LineStyle => line_style::MENU_CARD,
            Item::SetLineStyle(c) => c.card(),
            Item::MoveLines => line_style::MOVE_LINES_CARD,
            Item::MoveLinesTo(_) => line_style::MOVE_TO_CARD,
            Item::MoveLinesToNewStep => line_style::NEW_STEP_CARD,
            _ => unreachable!("the other items are ribbon actions"),
        }
    }

    /// Its text for the objects `ids`: Ungroup says what it will do
    /// ("Remove 2 objects from group").
    pub fn text(self, snap: &Snapshot, ids: &[u64]) -> String {
        if let Item::MoveTo(id) | Item::ProjectInto(id) | Item::MoveLinesTo(id) = self {
            return step_name(snap, id);
        }
        match self.tool() {
            Some(_) if self == Item::CutToClipboard => CUT.to_string(),
            Some(t) => t.live_title(snap, ids),
            None => self.label().to_string(),
        }
    }

    /// Its hover card text for the objects `ids`.
    pub fn card_text(self, snap: &Snapshot, ids: &[u64]) -> &'static str {
        match self.tool() {
            Some(t) => t.live_description(snap, ids),
            None if self == Item::SelectAll && snap.inside.is_some() => {
                super::inside::SELECT_ALL_INSIDE
            }
            None => self.description(),
        }
    }

    /// The key hint, from the shortcut table.
    pub fn hint(self) -> Option<String> {
        let key = match self {
            Item::SelectAll => PrepareKey::SelectAll,
            _ => self.tool()?.shortcut()?,
        };
        Some(help::hint(key))
    }

    /// Why the item cannot run on `ids` now, as a sentence that says what
    /// to do; `None` when it can. The ribbon actions give the table's
    /// reason, so the ribbon and the menu say the same.
    pub fn why(self, snap: &Snapshot, st: &PrepareState, ids: &[u64]) -> Option<&'static str> {
        let n = ids.len();
        match self {
            // A whole group is renamed as one.
            Item::Rename => (snap.units_of(ids).len() > 1)
                .then_some("Select only one object or group to rename it."),
            Item::TraceAgain => (n > 1).then_some("Select only one picture to trace it again."),
            // The copies of an Auto-copy group stay linked.
            Item::UnlinkCopies => super::auto_group::links_refusal(snap, ids),
            Item::LinkCopies => super::auto_group::link_refusal(snap, ids)
                .or_else(|| snap.pattern_why(ids))
                .or_else(|| snap.outline_why_no_link(ids))
                .or((n < 2).then_some("Select 2 or more copies of one design first.")),
            // Inside an object, see `inside::inside_blocked`.
            Item::Align => snap
                .inside
                .is_some()
                .then_some(super::inside::ALIGN_INSIDE)
                .or_else(|| {
                    super::auto_group::auto_refusal_for(
                        snap,
                        Act::Align(super::tools::AlignMode::Left, AlignTo::Selection),
                        ids,
                    )
                }),
            Item::Distribute => tools::by_act(Act::DistributeHorizontal).blocked_for(snap, ids),
            Item::SelectAll => snap
                .objects
                .is_empty()
                .then_some("Import something first. There is nothing to select yet."),
            Item::RevealSource | Item::CopySourcePath => source_file(snap, st, ids)?.err(),
            Item::UnlinkFile => linked_ids(snap, ids)
                .is_empty()
                .then_some(NO_FILE_TO_UNLINK),
            Item::ExportSelected => super::export_dialog::selected_why(snap, ids),
            Item::PutOnCutList => super::put_on_list::why(snap, Some(ids)),
            Item::PickKeep => super::keep_pick::why_not(snap, ids),
            // With the point of a canvas right-click it waits for what
            // Paste waits for.
            Item::PasteHere if st.context_at_mm.is_some() => {
                tools::by_act(Act::Paste).blocked_for(snap, ids)
            }
            Item::PasteAs => super::clipboard::paste_as_why(snap),
            Item::PasteKind(k) => super::clipboard::paste_kind_why(snap, k),
            // Dimmed when none of its rows can run, with the reason of
            // its first row. A format row runs whenever "Paste as..."
            // does (it lists two kinds or more, and only the objects
            // row has reasons of its own).
            Item::PasteSpecial => Item::PasteInPlace
                .why(snap, st, ids)
                .filter(|_| super::clipboard::paste_as_why(snap).is_some()),
            Item::MoveToNewStep => (snap.steps.len() >= flatcraft_core::document::MAX_STEPS)
                .then_some(super::objects::ADD_STEP_FULL),
            // The engine would refuse the projection after the step was
            // added: dimmed for the same reasons as a step row.
            Item::ProjectIntoNewStep => (snap.steps.len() >= flatcraft_core::document::MAX_STEPS)
                .then_some(super::objects::ADD_STEP_FULL)
                .or_else(|| project_why(snap, ids)),
            Item::ProjectInto(_) => project_why(snap, ids),
            Item::MoveTo(_) | Item::MoveLinesTo(_) => None,
            Item::LineStyle | Item::SetLineStyle(_) => {
                line_style::why(snap, &line_style::target(snap, ids))
            }
            Item::MoveLinesToNewStep => (snap.steps.len() >= flatcraft_core::document::MAX_STEPS)
                .then_some(super::objects::ADD_STEP_FULL),
            Item::DetachProjection => projection_ids(snap, ids)
                .is_empty()
                .then_some(NO_PROJECTION),
            Item::Transform
            | Item::Order
            | Item::SourceFile
            | Item::Step
            | Item::MoveToStep
            | Item::ProjectIntoStep
            | Item::MoveLines => {
                let whys: Vec<_> = sub_rows(self, snap, st, ids)
                    .into_iter()
                    .map(|i| i.why(snap, st, ids))
                    .collect();
                if whys.iter().all(Option::is_some) {
                    whys.first().copied().flatten()
                } else {
                    None
                }
            }
            _ => self.tool()?.blocked_for(snap, ids),
        }
    }
}

/// The text of Cut in the menu.
const CUT: &str = "Cut";

/// The submenu of the object menu with Paste in place and the kinds of
/// "Paste as...".
pub const PASTE_SPECIAL: &str = "Paste special";
pub const PASTE_SPECIAL_CARD: &str = "More ways to paste: exactly where the objects were, or as one kind of thing from the clipboard.\nLike the PDF instead of the SVG, or the words without their font.";

/// The submenu of the object menu with the rotate and mirror rows, as
/// Object > Transform in the menu bar.
pub const TRANSFORM: &str = "Transform";
pub const TRANSFORM_CARD: &str = "Turns the objects a quarter turn either way, or flips them like a pancake, left to right or top to bottom.";

/// The rows of [`Item::Transform`], in order.
pub const TRANSFORM_ROWS: [Item; 4] = [
    Item::RotateLeft,
    Item::RotateRight,
    Item::MirrorHorizontal,
    Item::MirrorVertical,
];

/// The submenu of the object menu with the stacking order rows.
pub const ORDER: &str = "Order";
pub const ORDER_CARD: &str =
    "Moves the objects in front of or behind the others, one step at a time or all the way.";

/// The submenu of the object menu with the rows about the linked file.
pub const SOURCE_FILE: &str = "Source file";
pub const SOURCE_FILE_CARD: &str = "The file these objects were imported from: read it again, find it when it moved, show it, copy its path or let it go.";

/// The submenu of the object menu with Move to step and Project into
/// step.
pub const STEP: &str = "Step";
pub const STEP_CARD: &str = "Moves the objects into another step, or puts a live copy of them there.\nSteps are cut one after the other, each with its own tool, material and settings, like layers.";
/// The submenu of the other steps that moves the objects.
pub const MOVE_TO_STEP: &str = "Move to step";
pub const MOVE_TO_STEP_CARD: &str = "Moves the objects into another step, so they are cut with that step's tool, material and settings.\nUse it when a part needs the pen, or a deeper cut after a pause.";
/// The submenu of the other steps that projects the objects.
pub const PROJECT_INTO_STEP: &str = "Project into step";
pub const PROJECT_INTO_STEP_CARD: &str = "Puts a live copy of the objects into another step. The copy follows its original when it moves, turns or changes shape.\nUse it when one shape is needed twice, like a sticker: kiss cut the art first, then cut around it deeper.";
/// The row of both submenus that makes a new step.
pub const NEW_STEP: &str = "New step";
pub const NEW_STEP_MOVE_CARD: &str = "Adds a step after the active one, makes it active and moves the objects into it.\nThe new step starts with the active step's material and settings.";
pub const NEW_STEP_PROJECT_CARD: &str = "Adds a step after the active one, makes it active and puts a live copy of the objects into it.\nThe originals stay where they are.";
/// The card of a step row of Move to step.
pub const MOVE_TO_CARD: &str = "Moves the objects into this step. They are cut with its tool, material and settings, in its turn.";
/// The card of a step row of Project into step.
pub const PROJECT_INTO_CARD: &str = "Puts a live copy of the objects into this step. The copy follows its original; its cut settings are its own.";
/// The row of the Step submenu that makes projections plain objects.
pub const DETACH_PROJECTION: &str = "Detach from original";
pub const DETACH_PROJECTION_CARD: &str = "Makes the selected projections plain objects. They keep their shape, place and settings, but no longer follow their original.\nUse it when the copy in this step should go its own way. One step to undo.";
/// Why Detach from original is dimmed.
pub const NO_PROJECTION: &str = "None of the selected objects is a projection. Select a projection (the one with the link mark in the Objects list) first.";

/// The projections among the objects `ids` (and the objects in the
/// groups among them), in document order of their units.
pub fn projection_ids(snap: &Snapshot, ids: &[u64]) -> Vec<u64> {
    snap.units_of(ids)
        .into_iter()
        .flat_map(|u| snap.leaves_of(u))
        .filter(|id| snap.object(*id).is_some_and(|o| o.projection.is_some()))
        .collect()
}

/// Why the objects `ids` cannot be projected, as the engine refuses it:
/// a unit that is or holds an Auto-arrange group, or one with a bridge.
fn project_why(snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
    use flatcraft_engine::projection::{ARRANGED, BRIDGE};
    let units = snap.units_of(ids);
    if units
        .iter()
        .any(|u| snap.tree.holds_auto(flatcraft_core::document::ObjectId(*u)))
    {
        return Some(ARRANGED);
    }
    units
        .iter()
        .flat_map(|u| snap.leaves_of(*u))
        .filter_map(|id| snap.object(id))
        .any(|o| o.bridge.is_some())
        .then_some(BRIDGE)
}

/// The name of step `id`, as the Objects list shows it.
fn step_name(snap: &Snapshot, id: u32) -> String {
    snap.steps
        .iter()
        .find(|r| r.id == id)
        .map_or_else(|| format!("Step {id}"), |r| r.name.clone())
}

/// The steps the objects `ids` can go to: every step but the one they
/// are all in, in cut order.
pub fn other_steps(snap: &Snapshot, ids: &[u64]) -> Vec<u32> {
    let objs: Vec<_> = ids.iter().filter_map(|id| snap.object(*id)).collect();
    snap.steps
        .iter()
        .map(|r| r.id)
        .filter(|id| objs.is_empty() || objs.iter().any(|o| o.step != *id))
        .collect()
}

/// The rows of [`Item::Order`], in order.
pub const ORDER_ROWS: [Item; 4] = [
    Item::BringToFront,
    Item::BringForward,
    Item::SendBackward,
    Item::SendToBack,
];

/// The objects of `ids` that are linked to a file.
pub fn linked_ids(snap: &Snapshot, ids: &[u64]) -> Vec<u64> {
    ids.iter()
        .copied()
        .filter(|id| snap.object(*id).is_some_and(|o| o.link.is_some()))
        .collect()
}

/// Why Unlink file is dimmed: no file to forget.
pub const NO_FILE_TO_UNLINK: &str =
    "No file to unlink: these objects were not imported from a file.";

/// Why Reveal source and Copy source path are dimmed: the file is gone.
pub const SOURCE_MISSING: &str = "The file was moved or deleted. Use Reconnect source.";
/// Why they are dimmed: the objects come from several files.
pub const SOURCE_MIXED: &str =
    "The selected objects come from different files. Select objects from one file.";

/// The linked file of the objects `ids`, for Reveal source and Copy
/// source path: `None` when none of them is linked to a file (the items
/// are left out); the reason when the file is gone (the source check,
/// which runs off the UI thread, found it missing) or the linked objects
/// come from different files; else the id of a linked object, whose file
/// [`source_path`] finds on a click. Objects that are not linked do not
/// count. Touches no file, so the menu bar can ask every frame.
pub fn source_file(
    snap: &Snapshot,
    st: &PrepareState,
    ids: &[u64],
) -> Option<Result<u64, &'static str>> {
    let linked: Vec<(u64, &std::path::PathBuf)> = ids
        .iter()
        .filter_map(|id| Some((*id, &snap.object(*id)?.source_link.as_ref()?.path)))
        .collect();
    let (first, path) = *linked.first()?;
    if linked.iter().any(|(_, p)| *p != path) {
        return Some(Err(SOURCE_MIXED));
    }
    if linked.iter().any(|(id, _)| st.sources.broken(*id)) {
        return Some(Err(SOURCE_MISSING));
    }
    Some(Ok(first))
}

/// Where the linked file of object `id` is now, as Reload finds it (also
/// after the project folder moved as a whole); `None` when it is in
/// neither place. Looks at the disk: only for a click.
pub fn source_path(snap: &Snapshot, id: u64) -> Option<std::path::PathBuf> {
    let o = snap.object(id)?;
    let link = o.source_link.as_ref()?;
    flatcraft_engine::commands::sources::find_linked_file(link, o.kind, snap.project.as_deref())
}

/// The objects a right-click works on. `clicked` are the objects the
/// click picks (an object, or all of its group, see `canvas::pick`). A
/// click on objects outside the selection selects them; a click inside the
/// selection keeps it; a click on the empty mat clears the selection.
/// Pushes the select command when the selection changes.
pub fn target(snap: &Snapshot, clicked: Option<Vec<u64>>, actions: &mut Vec<Action>) -> Vec<u64> {
    let selection: Vec<u64> = snap.selection.iter().copied().collect();
    match clicked {
        Some(ids) if ids.iter().any(|id| snap.selection.contains(id)) => selection,
        Some(ids) => {
            actions.push(Action::run(
                snap.doc_id,
                "object.select",
                json!({ "ids": ids }),
            ));
            ids
        }
        None => {
            if !selection.is_empty() {
                actions.push(Action::run(
                    snap.doc_id,
                    "object.select",
                    json!({ "ids": [] }),
                ));
            }
            Vec::new()
        }
    }
}

/// The items for `ids`, in groups (a separator goes between groups). No ids
/// is the empty mat. Objects that are gone are ignored. Items that do not
/// apply right now are listed too ([`Item::why`] dims them); items that
/// can never apply to these objects are not.
pub fn items(snap: &Snapshot, st: &PrepareState, ids: &[u64]) -> Vec<Vec<Item>> {
    let objs: Vec<_> = ids.iter().filter_map(|id| snap.object(*id)).collect();
    let n = objs.len();
    let mut groups: Vec<Vec<Item>> = Vec::new();
    if n == 0 {
        return vec![
            vec![
                Item::Paste,
                Item::PasteHere,
                Item::PasteAs,
                Item::PasteInPlace,
            ],
            vec![
                Item::Import,
                Item::SelectAll,
                Item::ArrangeOnce,
                Item::ZoomToFit,
            ],
        ];
    }

    let mut g = vec![
        Item::Duplicate,
        Item::Copies,
        Item::Offset,
        Item::EditShapes,
        Item::BreakApart,
        // Listed for drawings too, dimmed: a text may be picked next.
        Item::ConvertToPaths,
    ];
    // A picture never has colours to split and is no text or basic shape:
    // both left out, so its menu, the longest one, still fits a small window.
    if objs.iter().all(|o| o.raster()) {
        g.retain(|i| *i != Item::ConvertToPaths);
    } else {
        g.insert(5, Item::SplitByColour);
    }
    let all_one_group =
        objs[0].link_group.is_some() && objs.iter().all(|o| o.link_group == objs[0].link_group);
    // Linked already: Unlink instead. Objects of different designs can
    // never be linked: left out. One object: listed, dimmed.
    if !all_one_group && objs.iter().all(|o| o.same_source(objs[0])) {
        g.push(Item::LinkCopies);
    }
    if objs.iter().any(|o| o.link_group.is_some()) {
        g.push(Item::UnlinkCopies);
    }
    groups.push(g);

    // In a submenu, with Align and Distribute and no line of its own, so
    // the menu fits a small window.
    groups.push(vec![Item::Transform, Item::Align, Item::Distribute]);
    groups.push(vec![
        Item::Group,
        Item::Ungroup,
        Item::AutoArrangeGroup,
        Item::AutoCopyGroup,
        Item::MakePlainGroup,
        // In a submenu, with the groups and no line of its own, so the
        // menu fits a small window.
        Item::Order,
    ]);

    // Move to step and Project into step wait in a submenu, so the menu
    // fits a small window.
    let mut g = vec![
        Item::Step,
        if objs.iter().any(|o| o.visible) {
            Item::Hide
        } else {
            Item::Show
        },
    ];
    g.push(if objs[0].cut_enabled {
        Item::SkipCutting
    } else {
        Item::CutAgain
    });
    g.push(Item::PickKeep);
    g.push(Item::LineStyle);
    // Inside an object with lines picked: they can go to another step.
    if super::inside::picks(snap).is_some() {
        g.insert(1, Item::MoveLines);
    }
    g.push(Item::Rename);
    // Only pictures can be traced; with several objects it is dimmed.
    if objs.iter().any(|o| o.raster()) {
        g.push(Item::TraceAgain);
    }
    // In a submenu, so the menu fits a small window.
    if !source_rows(snap, st, ids).is_empty() {
        g.push(Item::SourceFile);
    }
    groups.push(g);

    groups.push(vec![Item::PutOnCutList, Item::ExportSelected]);
    groups.push(vec![
        Item::CutToClipboard,
        Item::CopyToClipboard,
        Item::Paste,
        Item::PasteSpecial,
    ]);
    groups.push(vec![Item::Delete]);
    groups.retain(|g| !g.is_empty());
    groups
}

/// The rows of the Source file submenu for `ids`: Reload (or Reconnect
/// for a file that is gone), Reveal source, Copy source path and Unlink
/// file. None when no object is linked to a file.
pub fn source_rows(snap: &Snapshot, st: &PrepareState, ids: &[u64]) -> Vec<Item> {
    let objs: Vec<_> = ids.iter().filter_map(|id| snap.object(*id)).collect();
    let src = &st.sources;
    let mut rows = Vec::new();
    if objs.iter().any(|o| o.link.is_some() && !src.broken(o.id)) {
        rows.push(Item::Reload);
    }
    if objs.iter().any(|o| o.link.is_some() && src.broken(o.id)) {
        rows.push(Item::Reconnect);
    }
    if objs.iter().any(|o| o.link.is_some()) {
        rows.extend([Item::RevealSource, Item::CopySourcePath, Item::UnlinkFile]);
    }
    rows
}

/// The rows of the submenu `item` for `ids`, in order; none for an item
/// that is no submenu of rows (Align and Distribute list table rows).
pub fn sub_rows(item: Item, snap: &Snapshot, st: &PrepareState, ids: &[u64]) -> Vec<Item> {
    match item {
        Item::Transform => TRANSFORM_ROWS.to_vec(),
        Item::Order => ORDER_ROWS.to_vec(),
        Item::SourceFile => source_rows(snap, st, ids),
        Item::Step => vec![
            Item::MoveToStep,
            Item::ProjectIntoStep,
            Item::DetachProjection,
        ],
        Item::MoveToStep => other_steps(snap, ids)
            .into_iter()
            .map(Item::MoveTo)
            .chain([Item::MoveToNewStep])
            .collect(),
        Item::ProjectIntoStep => other_steps(snap, ids)
            .into_iter()
            .map(Item::ProjectInto)
            .chain([Item::ProjectIntoNewStep])
            .collect(),
        Item::LineStyle => line_style::choices(snap, &line_style::target(snap, ids))
            .into_iter()
            .map(Item::SetLineStyle)
            .collect(),
        Item::MoveLines => match super::inside::picks(snap) {
            Some((v, _)) => other_steps(snap, &[v.id])
                .into_iter()
                .map(Item::MoveLinesTo)
                .chain([Item::MoveLinesToNewStep])
                .collect(),
            None => Vec::new(),
        },
        Item::PasteSpecial => std::iter::once(Item::PasteInPlace)
            .chain(
                snap.clip_offer
                    .iter()
                    .flatten()
                    .map(|k| Item::PasteKind(*k)),
            )
            .collect(),
        Item::PasteAs => snap
            .clip_offer
            .iter()
            .flatten()
            .map(|k| Item::PasteKind(*k))
            .collect(),
        _ => Vec::new(),
    }
}

/// Every item of the menu for `ids`, the rows of its submenus too.
pub fn all_items(snap: &Snapshot, st: &PrepareState, ids: &[u64]) -> Vec<Item> {
    fn walk(i: Item, snap: &Snapshot, st: &PrepareState, ids: &[u64], out: &mut Vec<Item>) {
        out.push(i);
        for row in sub_rows(i, snap, st, ids) {
            walk(row, snap, st, ids, out);
        }
    }
    let mut out = Vec::new();
    for i in items(snap, st, ids).into_iter().flatten() {
        walk(i, snap, st, ids, &mut out);
    }
    out
}

/// Draws the menu for the objects in `st.context` into the popup `ui`.
pub fn show(ui: &mut Ui, snap: &Snapshot, st: &mut PrepareState, actions: &mut Vec<Action>) {
    // Objects that are gone (an undo, an agent) drop out.
    let ids: Vec<u64> = st
        .context
        .iter()
        .flatten()
        .copied()
        .filter(|id| snap.object(*id).is_some())
        .collect();
    ui.set_min_width(190.0);
    let groups = items(snap, st, &ids);
    for (i, group) in groups.iter().enumerate() {
        if i > 0 {
            ui.separator();
        }
        for item in group {
            if draw(ui, *item, snap, st, &ids, actions) {
                ui.close();
            }
        }
    }
}

/// Draws one item; true when it was used (the menu closes). An item
/// that cannot run now is dimmed and its card gives the reason.
fn draw(
    ui: &mut Ui,
    item: Item,
    snap: &Snapshot,
    st: &mut PrepareState,
    ids: &[u64],
    actions: &mut Vec<Action>,
) -> bool {
    let doc_id = snap.doc_id;
    let why = item.why(snap, st, ids);
    match item {
        Item::Align | Item::Distribute if why.is_none() => {
            let r = ui.menu_button(item.label(), |ui| {
                if item == Item::Align {
                    let to_area = &mut st.fields.align_to_area;
                    ui.radio_value(to_area, false, AlignTo::Selection.label());
                    ui.radio_value(to_area, true, AlignTo::Area.label());
                    ui.separator();
                }
                let to = AlignTo::of(st.fields.align_to_area);
                let rows = tools::TOOLS.iter().filter(|t| match t.act {
                    Act::Align(_, o) => item == Item::Align && o == to,
                    Act::DistributeHorizontal | Act::DistributeVertical => item == Item::Distribute,
                    _ => false,
                });
                for t in rows {
                    let blocked = t.blocked_for(snap, ids);
                    let r = ui.add_enabled(blocked.is_none(), egui::Button::new(t.title));
                    groups::card(&r, &t.full_title(), t.description, blocked, true);
                    if r.clicked() {
                        actions.push(sub_action(
                            t,
                            doc_id,
                            &super::auto_group::named_ids(snap, ids),
                        ));
                        ui.close();
                    }
                }
            });
            groups::card(&r.response, item.label(), item.description(), None, true);
            return false;
        }
        // The kinds on the clipboard now, in Paste's order; Paste in
        // place, then those kinds; the stacking order rows; the rows of
        // the linked file. Each row keeps its card and its reason.
        Item::PasteAs
        | Item::PasteSpecial
        | Item::Transform
        | Item::Order
        | Item::SourceFile
        | Item::Step
        | Item::MoveToStep
        | Item::ProjectIntoStep
        | Item::LineStyle
        | Item::MoveLines
            if why.is_none() =>
        {
            let rows = sub_rows(item, snap, st, ids);
            let n = rows.len();
            let r = ui.menu_button(item.label(), |ui| {
                for (i, row) in rows.into_iter().enumerate() {
                    // A line before Paste special's kinds, and before New
                    // step under the other steps.
                    let new_step = matches!(
                        row,
                        Item::MoveToNewStep | Item::ProjectIntoNewStep | Item::MoveLinesToNewStep
                    );
                    let detach = row == Item::DetachProjection;
                    if (item == Item::PasteSpecial && i == 1) || (new_step && n > 1) || detach {
                        ui.separator();
                    }
                    if draw(ui, row, snap, st, ids, actions) {
                        ui.close();
                    }
                }
            });
            groups::card(&r.response, item.label(), item.description(), None, true);
            return false;
        }
        // A step row: the step's colour dot before its name.
        Item::MoveTo(step) | Item::ProjectInto(step) | Item::MoveLinesTo(step) => {
            let t = super::theme::Tokens::of(ui.visuals());
            let colour = snap
                .steps
                .iter()
                .find(|r| r.id == step)
                .map_or(t.text_dim, |r| {
                    super::objects::step_colour(snap, &t, r.colour)
                });
            let dot = egui::IdSalt::new(("step-dot", step));
            let text = item.text(snap, ids);
            let button = egui::Button::new((
                egui::Atom::custom(dot, egui::Vec2::splat(super::metrics::MARKER_W)),
                text.as_str(),
            ));
            let r = ui
                .add_enabled_ui(why.is_none(), |ui| button.atom_ui(ui))
                .inner;
            if let Some(at) = r.rect(dot) {
                // A dimmed row dims its dot as egui dims the text.
                let colour = if why.is_some() {
                    colour.gamma_multiply(ui.visuals().disabled_alpha())
                } else {
                    colour
                };
                ui.painter()
                    .circle_filled(at.center(), super::metrics::MARKER_W / 2.0, colour);
            }
            groups::card(&r.response, &text, item.card_text(snap, ids), why, true);
            return r.response.clicked() && run_item(item, snap, st, ids, actions);
        }
        _ => {}
    }
    let text = item.text(snap, ids);
    let mut button = egui::Button::new(&text);
    if let Some(hint) = item.hint() {
        button = button.shortcut_text(hint);
    }
    let r = ui.add_enabled(why.is_none(), button);
    let title = match (item, item.tool()) {
        (Item::Ungroup | Item::CutToClipboard, _) => text,
        (_, Some(t)) => t.card_title(snap),
        (_, None) => item.label().to_string(),
    };
    // The reasons of Break apart and Split by colour name the object.
    let why = match (item, why) {
        (Item::BreakApart, Some(w)) => {
            Some(super::inside::break_apart_why(snap, ids).unwrap_or_else(|| w.to_string()))
        }
        (Item::SplitByColour, Some(w)) => {
            Some(super::inside::split_by_colour_why(snap, ids).unwrap_or_else(|| w.to_string()))
        }
        (_, w) => w.map(str::to_string),
    };
    groups::card(&r, &title, item.card_text(snap, ids), why.as_deref(), true);
    if !r.clicked() {
        return false;
    }
    run_item(item, snap, st, ids, actions)
}

/// Runs one item on `ids`: pushes its action or opens its panel or dialog.
/// The context menu and the macOS menu bar both use it. True when it ran
/// (a submenu never does).
pub fn run_item(
    item: Item,
    snap: &Snapshot,
    st: &mut PrepareState,
    ids: &[u64],
    actions: &mut Vec<Action>,
) -> bool {
    let doc_id = snap.doc_id;
    let each = st.fields.each;
    let first = ids.first().and_then(|id| snap.object(*id));
    // A whole Auto-arrange group of one object is named by its id.
    let named = super::auto_group::named_ids(snap, ids);
    match item {
        Item::Duplicate => actions.push(ribbon::duplicate_action(doc_id, &named)),
        Item::Copies => {
            // The panel works on the selection, which is `ids` by now
            // (see `target`).
            arrange::open(st, snap, arrange::PanelKind::RectangularPattern);
        }
        // The card works on the selection, which is `ids` by now.
        Item::Offset => arrange::open(st, snap, arrange::PanelKind::Offset),
        Item::EditShapes => {
            let Ok(id) = super::inside::can_enter(snap, ids) else {
                return false;
            };
            super::inside::enter(st, doc_id, id, Vec::new());
        }
        Item::BreakApart => actions.push(tools::break_apart_action(doc_id, &named)),
        Item::SplitByColour => actions.push(tools::split_by_colour_action(doc_id, &named)),
        Item::ConvertToPaths => actions.push(tools::convert_to_paths_action(doc_id, &named)),
        Item::LinkCopies => {
            let ids = super::auto_group::link_ids(snap, &named);
            actions.push(Action::run(doc_id, "object.link", json!({ "ids": ids })))
        }
        Item::UnlinkCopies => actions.push(Action::run(
            doc_id,
            "object.unlink_copies",
            json!({ "ids": named }),
        )),
        Item::RotateLeft | Item::RotateRight => {
            let deg = if item == Item::RotateLeft {
                -90.0
            } else {
                90.0
            };
            actions.push(
                super::inside::rotate_action(snap, deg, each)
                    .unwrap_or_else(|| ribbon::rotate_action(doc_id, ids, deg, each)),
            );
        }
        Item::MirrorHorizontal => {
            actions.push(ribbon::mirror_action(doc_id, ids, "horizontal", each));
        }
        Item::MirrorVertical => actions.push(ribbon::mirror_action(doc_id, ids, "vertical", each)),
        Item::Hide => actions.push(objects::set_visible_action(doc_id, ids, false)),
        Item::Show => actions.push(objects::set_visible_action(doc_id, ids, true)),
        Item::SkipCutting | Item::CutAgain => {
            if let Some(o) = first {
                actions.push(objects::toggle_cut(snap, o));
            }
        }
        Item::PickKeep => {
            // The selection is `ids` by now (see `target`).
            st.keep_pick = super::keep_pick::KeepPick::start(snap, ids);
        }
        Item::Rename => {
            // A whole group is renamed as one, else the one object.
            let target = match snap.units_of(ids).as_slice() {
                [one] => Some(*one),
                _ => first.map(|o| o.id),
            };
            if let Some((id, name)) = target.and_then(|id| Some((id, snap.name_of(id)?))) {
                st.rename = Some(RenameDialog { doc_id, id, name });
            }
        }
        Item::Group => actions.push(tools::group_action(doc_id, &named)),
        Item::Ungroup => actions.push(tools::ungroup_action(doc_id, &named)),
        // The selection is `ids` by now (see `target`).
        Item::AutoArrangeGroup => st.frame_tool = super::auto_group::start(snap, ids),
        Item::AutoCopyGroup => st.frame_tool = super::auto_group::start_copies(snap, ids),
        Item::MakePlainGroup => {
            if let Some(a) = super::auto_group::make_plain_action(snap, ids) {
                actions.push(a);
            }
        }
        Item::BringToFront | Item::BringForward | Item::SendBackward | Item::SendToBack => {
            if let Some(Act::Order(to)) = item.tool().map(|t| t.act) {
                actions.push(tools::reorder_action(doc_id, &named, to));
            }
        }
        Item::TraceAgain => {
            if let Some(id) = ribbon::single_raster_of(snap, ids) {
                actions.push(Action::TraceDialog { doc_id, id });
            }
        }
        Item::Reload => {
            if let Some(a) = ribbon::reload_ids_of(snap, &st.sources, ids)
                .and_then(|ids| ribbon::reload_or_ask(snap, st, doc_id, ids))
            {
                actions.push(a);
            }
        }
        Item::Reconnect => {
            if let Some(o) = ids.iter().find(|id| st.sources.broken(**id)) {
                actions.push(Action::Reconnect { doc_id, id: *o });
            }
        }
        Item::RevealSource | Item::CopySourcePath => {
            let Some(Ok(id)) = source_file(snap, st, ids) else {
                return false;
            };
            // The source check may not have seen the file go yet: never
            // reveal or copy a dead path.
            let Some(path) = source_path(snap, id) else {
                actions.push(Action::Error(SOURCE_MISSING.to_string()));
                return true;
            };
            actions.push(if item == Item::RevealSource {
                Action::Reveal(path)
            } else {
                Action::CopyPath(path)
            });
        }
        Item::UnlinkFile => {
            let linked = linked_ids(snap, ids);
            if linked.is_empty() {
                return false;
            }
            actions.push(Action::run(
                doc_id,
                "object.unlink",
                json!({ "ids": linked }),
            ));
        }
        Item::ExportSelected => actions.push(Action::ExportDialog { doc_id }),
        Item::PutOnCutList => actions.push(Action::PutOnCutList {
            doc_id,
            only: Some(ids.to_vec()),
        }),
        // As the keys: other apps get the objects too.
        Item::CutToClipboard | Item::CopyToClipboard => actions.push(Action::CopyOut {
            doc_id,
            ids: named,
            cut: item == Item::CutToClipboard,
        }),
        Item::Paste => actions.push(super::clipboard::paste_action(snap, st, false, None)),
        Item::PasteInPlace => actions.push(super::clipboard::paste_action(snap, st, true, None)),
        Item::PasteHere => {
            let Some(at) = st.context_at_mm else {
                return false;
            };
            actions.push(super::clipboard::paste_action(snap, st, false, Some(at)));
        }
        // Where Paste puts it, also on the empty mat: only Paste here
        // uses the pointer. A late click on a row that cannot run does
        // nothing.
        Item::PasteKind(k) => {
            if super::clipboard::paste_kind_why(snap, k).is_some() {
                return false;
            }
            actions.push(super::clipboard::paste_as_action(snap, st, k));
        }
        // A whole group goes as one: projected, it becomes a projected
        // group.
        Item::MoveTo(step) => actions.push(Action::run(
            doc_id,
            "object.set_step",
            json!({ "ids": snap.units_of(ids), "step": step }),
        )),
        Item::ProjectInto(step) => actions.push(Action::run(
            doc_id,
            "object.project",
            json!({ "ids": snap.units_of(ids), "step": step }),
        )),
        Item::DetachProjection => {
            let ids = projection_ids(snap, ids);
            if ids.is_empty() {
                return false;
            }
            actions.push(Action::run(doc_id, "object.detach", json!({ "ids": ids })));
        }
        Item::MoveToNewStep | Item::ProjectIntoNewStep => {
            if item.why(snap, st, ids).is_some() {
                return false;
            }
            actions.push(Action::NewStepWith {
                doc_id,
                after: snap.active_step.0,
                ids: snap.units_of(ids),
                project: item == Item::ProjectIntoNewStep,
            });
        }
        Item::SetLineStyle(c) => {
            let target = line_style::target(snap, ids);
            if line_style::why(snap, &target).is_some() {
                return false;
            }
            actions.push(line_style::pick_action(snap, &target, c));
        }
        Item::MoveLinesTo(step) => {
            let Some((v, refs)) = super::inside::picks(snap) else {
                return false;
            };
            actions.push(Action::run(
                doc_id,
                "shape.move_to_step",
                super::inside::shape_params(v.id, refs, json!({ "step": step })),
            ));
        }
        Item::MoveLinesToNewStep => {
            let Some((v, refs)) = super::inside::picks(snap) else {
                return false;
            };
            if item.why(snap, st, ids).is_some() {
                return false;
            }
            actions.push(Action::MoveLinesToNewStep {
                doc_id,
                id: v.id,
                shapes: refs.to_vec(),
            });
        }
        Item::Delete => actions.extend(ribbon::delete_action(snap, &named)),
        Item::Import => actions.push(Action::Import { doc_id }),
        Item::SelectAll => {
            if !super::inside::select_all(st, snap) {
                actions.push(select_all_action(snap));
            }
        }
        Item::ArrangeOnce => actions.push(tools::arrange_once_action(snap)),
        Item::ZoomToFit => st.fit_pending = true,
        // Dimmed submenus: a click does nothing.
        Item::Align
        | Item::Distribute
        | Item::PasteAs
        | Item::PasteSpecial
        | Item::Transform
        | Item::Order
        | Item::SourceFile
        | Item::Step
        | Item::MoveToStep
        | Item::ProjectIntoStep
        | Item::LineStyle
        | Item::MoveLines => {
            return false;
        }
    }
    true
}

/// The command of an Align or Distribute row of a submenu, on `ids`.
fn sub_action(t: &Tool, doc_id: u64, ids: &[u64]) -> Action {
    match t.act {
        Act::Align(mode, to) => {
            ribbon::align_action(doc_id, ids, mode.param(), to == AlignTo::Area)
        }
        Act::DistributeVertical => ribbon::distribute_action(doc_id, ids, "vertical"),
        _ => ribbon::distribute_action(doc_id, ids, "horizontal"),
    }
}

/// The `object.select` of Select all: every object the canvas shows in
/// the active step (with one step, every visible object). Cmd+A and the
/// menu both use it.
pub fn select_all_action(snap: &Snapshot) -> Action {
    let ids: Vec<u64> = snap
        .objects
        .iter()
        .filter(|o| o.shown() && snap.in_active_step(o))
        .map(|o| o.id)
        .collect();
    Action::run(snap.doc_id, "object.select", json!({ "ids": ids }))
}
