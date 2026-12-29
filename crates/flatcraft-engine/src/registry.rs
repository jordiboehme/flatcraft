//! Command registry. The GUI, the MCP server and tests call the same commands.

use crate::commands::{
    arrange, auto_group, basic_shape, bridge, check, clipboard, colours, cut_list, debug, earlier,
    edit, export, group, handwriting, import, job, jobs, journal, line_styles, machines, materials,
    notes, object, offset, paste, profiles, project, selection, shapes, sources, steps, text,
    tools,
};
use crate::session::{CommandError, Origin, Session};

/// One registry command.
pub trait Command: Send + Sync {
    /// Dotted id, like `object.move`.
    fn id(&self) -> &'static str;
    /// Short title for menus.
    fn title(&self) -> &'static str;
    /// What the command does and returns, written for agents.
    fn description(&self) -> &'static str;
    /// JSON schema of the params object.
    fn params_schema(&self) -> schemars::Schema;
    /// True if the command changes the active document (one undo step).
    fn mutates_document(&self) -> bool;
    /// True if a command that does not mutate the document still changes
    /// session state: open documents, the active one, their selection,
    /// undo history, path or dirty flag. After a panic such a command is
    /// rolled back (see `Session::execute`).
    fn changes_session(&self) -> bool {
        false
    }
    fn run(
        &self,
        s: &mut Session,
        params: serde_json::Value,
        origin: Origin,
    ) -> Result<serde_json::Value, CommandError>;
}

static ALL: &[&dyn Command] = &[
    &project::DocumentState,
    &project::DocumentNew,
    &project::DocumentSwitch,
    &project::DocumentClose,
    &project::ProjectSave,
    &project::ProjectOpen,
    &notes::DocumentNotes,
    &notes::DocumentAppendNotes,
    &notes::DocumentSetNotes,
    &sources::DocumentCheckSources,
    &check::DocumentCheck,
    &check::DocumentIgnoreIssue,
    &check::DocumentIgnoreGroupHint,
    &check::DocumentShowHiddenIssues,
    &import::ObjectImport,
    &import::ObjectImportSvg,
    &object::ObjectRetrace,
    &sources::ObjectReload,
    &sources::ObjectRelink,
    &sources::ObjectUnlink,
    &object::ObjectSelect,
    &selection::SelectionSetInPolygon,
    &object::ObjectSetVisible,
    &object::ObjectSetCut,
    &object::ObjectRename,
    &object::ObjectDelete,
    &object::ObjectDetach,
    &object::ObjectDuplicate,
    &clipboard::ObjectCopy,
    &clipboard::ObjectCut,
    &clipboard::ObjectPaste,
    &paste::ObjectPasteData,
    &object::ObjectCopies,
    &object::ObjectCircularCopies,
    &object::ObjectLink,
    &object::ObjectUnlinkCopies,
    &object::ObjectMove,
    &object::ObjectScale,
    &object::ObjectRotate,
    &object::ObjectMirror,
    &object::ObjectSetCutOptions,
    &object::ObjectSetTestPattern,
    &object::ObjectSetKeep,
    &object::ObjectKeepAt,
    &offset::ObjectOffset,
    &offset::ObjectSetOffset,
    &offset::ObjectDetachOffset,
    &shapes::ObjectShapes,
    &shapes::ShapeMove,
    &shapes::ShapeScale,
    &shapes::ShapeRotate,
    &shapes::ShapeHide,
    &shapes::ShapeShow,
    &shapes::ShapeReset,
    &line_styles::ShapeSetLineStyle,
    &line_styles::ShapeMoveToStep,
    &shapes::ObjectBreakApart,
    &colours::ObjectSplitByColour,
    &steps::StepsList,
    &steps::StepsAdd,
    &steps::StepsSet,
    &steps::StepsApply,
    &steps::StepsMove,
    &steps::StepsRemove,
    &steps::StepsShow,
    &steps::ObjectSetStep,
    &steps::ObjectProject,
    &group::ObjectGroup,
    &group::ObjectUngroup,
    &group::ObjectMoveToGroup,
    &group::ObjectReorder,
    &auto_group::GroupAutoArrange,
    &auto_group::GroupAutoCopy,
    &auto_group::GroupSetAutoArrange,
    &auto_group::GroupSetAutoCopy,
    &auto_group::GroupMakePlain,
    &arrange::ArrangeAlign,
    &arrange::ArrangeDistribute,
    &arrange::ArrangeAuto,
    &arrange::ObjectPlaceBeside,
    &arrange::ArrangeSideBySide,
    &arrange::ArrangeNextToEarlierCuts,
    &earlier::EarlierGet,
    &edit::EditUndo,
    &edit::EditRedo,
    &profiles::ProfilesList,
    &profiles::ProfilesGet,
    &materials::MaterialsList,
    &materials::MaterialsGet,
    &materials::MaterialsStatus,
    &materials::MaterialsForceLadder,
    &profiles::JobSetPlotter,
    &profiles::JobSetMaterial,
    &profiles::JobSetMedia,
    &profiles::JobSetRollWidth,
    &profiles::JobSetStartAtOrigin,
    &profiles::JobSetOverrides,
    &profiles::JobSetStrategy,
    &profiles::JobSetWeeding,
    &job::JobPreview,
    &job::JobSimulate,
    &job::JobCompareStrategies,
    &job::JobSend,
    &job::JobSaveFile,
    &job::JobSetMirror,
    &job::JobPutBack,
    &job::JobHistory,
    &journal::JournalList,
    &journal::JournalNote,
    &job::JobTroubleshoot,
    &machines::MachinesList,
    &machines::MachinesSetFolder,
    &jobs::JobsList,
    &jobs::JobsGet,
    &jobs::JobsStart,
    &jobs::JobsPause,
    &jobs::JobsStop,
    &jobs::JobsCancel,
    &cut_list::CutListGet,
    &cut_list::CutListAdd,
    &cut_list::CutListSet,
    &cut_list::CutListRemove,
    &cut_list::CutListCutTogether,
    &tools::ToolsTestPatterns,
    &text::ObjectText,
    &text::ObjectSetText,
    &text::ObjectTextToPaths,
    &text::FontsList,
    &handwriting::ObjectHandwriting,
    &handwriting::ObjectSetHandwriting,
    &bridge::ObjectAddBridge,
    &bridge::ObjectSetBridge,
    &basic_shape::ObjectAddBasicShape,
    &basic_shape::ObjectSetBasicShape,
    &line_styles::ObjectSetLineStyle,
    &bridge::ObjectAutoBridges,
    &tools::ToolsOffsetSeries,
    &tools::DocumentPreview,
    &export::DocumentExport,
    &debug::DebugReport,
    &debug::DebugReportInline,
];

/// Every command, in a stable order.
pub fn all() -> &'static [&'static dyn Command] {
    ALL
}

/// The command with this id.
pub fn get(id: &str) -> Option<&'static dyn Command> {
    ALL.iter().copied().find(|c| c.id() == id)
}
