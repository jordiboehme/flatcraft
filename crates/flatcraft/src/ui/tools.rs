//! The one table of the ribbon: every action with its id, title, icon,
//! group, description and what it runs, and every group with its title,
//! icon and description. The ribbon, the group lists, the pins, search
//! and the context menu all read their titles from here, so the words a
//! person sees for one action are the same everywhere.
//!
//! The descriptions are the text of the hover cards. They follow the
//! hints-for-beginners rule: what the thing does and when to use it, in
//! plain words, with any technical term explained. A dimmed action says
//! why it cannot run and what to do ([`Tool::blocked`]).

use std::sync::LazyLock;

use serde_json::json;

use super::arrange::{self, PanelKind};
use super::canvas::{CanvasView, PX_PER_MM_100};
use super::collapse::Fold;
use super::help::PrepareKey;
use super::icons::Icon;
use super::prepare::{ObjView, PrepareState, RibbonTab, Snapshot};
use super::rails::SidePanel;
use super::{Action, ribbon};
use flatcraft_core::auto_arrange::Fit;
use flatcraft_core::basic_shape::BasicKind;
use flatcraft_engine::commands::group::ReorderTo;

/// A group of the ribbon.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GroupId {
    Files,
    Create,
    Edit,
    Size,
    Transform,
    Arrange,
    Zoom,
    Show,
    Panels,
}

/// What the table says about a group.
#[derive(Debug, Clone, Copy)]
pub struct GroupDef {
    pub id: GroupId,
    pub tab: RibbonTab,
    pub title: &'static str,
    pub icon: Icon,
    pub description: &'static str,
    /// Its places in its tab's fold order: the step at which it goes
    /// icon-only and the one at which it becomes its tile (see
    /// [`super::collapse`]). The least used group folds first.
    pub fold: Fold,
}

const fn fold(icons: u8, tile: Option<u8>) -> Fold {
    Fold { icons, tile }
}

/// Every group, left to right on its tab.
pub const GROUPS: [GroupDef; 9] = [
    GroupDef {
        id: GroupId::Files,
        tab: RibbonTab::Layout,
        title: "Files",
        icon: Icon::FolderOpen,
        description: "Bring designs onto the mat: SVG files (the drawing format most design apps save), PDF and Illustrator files, DXF files (the drawing format CAD programs save), pictures to trace. An imported object stays linked to its file: change the file in another app, then Reload reads it again. Export saves your design as a file.",
        fold: fold(6, Some(11)),
    },
    GroupDef {
        id: GroupId::Create,
        tab: RibbonTab::Layout,
        title: "Create",
        icon: Icon::Create,
        description: super::text_edit::CREATE_CARD,
        fold: fold(9, Some(10)),
    },
    GroupDef {
        id: GroupId::Edit,
        tab: RibbonTab::Layout,
        title: "Edit",
        icon: Icon::Pencil,
        description: "Pick what to work on, then copy, outline or remove it: one copy, many copies, copies in rows or around a centre, or an offset outline. Edit shapes goes inside a design to work on one shape. Break apart splits designs into separate objects, one per shape. Cut, Copy and Paste carry objects through the clipboard, also to another project tab. The Select and Lasso switches decide what a drag on the empty mat draws: a box or a free shape. Undo takes back any step.",
        fold: fold(5, Some(7)),
    },
    GroupDef {
        id: GroupId::Size,
        tab: RibbonTab::Layout,
        title: "Position and size",
        icon: Icon::Scale,
        description: "Where the selection sits on the mat and how big it is, in millimetres, or its scale in percent. Type a number, then press Tab or Enter or click elsewhere. Esc puts the old value back.",
        fold: fold(4, None),
    },
    GroupDef {
        id: GroupId::Transform,
        tab: RibbonTab::Layout,
        title: "Transform",
        icon: Icon::Transform,
        description: "Move, turn and flip the selection by exact amounts; scale it in the Position and size fields. The Each object switch decides how scale, rotate and mirror work on several objects: each on its own (scale from its own top-left corner, rotate and mirror about its own centre), or the selection as one piece. Moving always moves the selection as one piece. Pin the ones you use most to the ribbon.",
        fold: fold(3, Some(8)),
    },
    GroupDef {
        id: GroupId::Arrange,
        tab: RibbonTab::Layout,
        title: "Arrange",
        icon: Icon::Arrange,
        description: "Line objects up, space them evenly, pack them onto the cutting area, or group them so they act as one. Pin the ones you use most to the ribbon.",
        fold: fold(1, Some(2)),
    },
    GroupDef {
        id: GroupId::Zoom,
        tab: RibbonTab::View,
        title: "Zoom",
        icon: Icon::ZoomIn,
        description: "How close you look at the mat. It never changes what is cut.",
        fold: fold(4, Some(6)),
    },
    GroupDef {
        id: GroupId::Show,
        tab: RibbonTab::View,
        title: "Show",
        icon: Icon::Eye,
        description: "Helpers drawn on the canvas to place things by eye. They are never cut.",
        fold: fold(3, Some(5)),
    },
    GroupDef {
        id: GroupId::Panels,
        tab: RibbonTab::View,
        title: "Panels",
        icon: Icon::Panels,
        description: "Show or hide the side panels to make room for the mat. The Debug panel lives in Prepare now, at the right end of its bar.",
        fold: fold(1, Some(2)),
    },
];

impl GroupId {
    pub fn def(self) -> &'static GroupDef {
        GROUPS
            .iter()
            .find(|g| g.id == self)
            .expect("every group is in GROUPS")
    }

    /// The actions of the group, in table order.
    pub fn tools(self) -> impl Iterator<Item = &'static Tool> {
        TOOLS.iter().filter(move |t| t.group == self)
    }
}

/// The groups of a tab, left to right.
pub fn groups_of(tab: RibbonTab) -> impl Iterator<Item = &'static GroupDef> {
    GROUPS.iter().filter(move |g| g.tab == tab)
}

/// The fold table of a tab: which of its groups (by place, left to right)
/// goes icon-only or to its tile at each step, from [`GroupDef::fold`].
pub fn fold_table(tab: RibbonTab) -> Vec<(usize, super::collapse::Mode)> {
    let folds: Vec<Option<Fold>> = groups_of(tab).map(|g| Some(g.fold)).collect();
    super::collapse::ordered_steps(&folds).expect("every group has its fold places")
}

/// An edge or centre line Align lines up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlignMode {
    Left,
    Centre,
    Right,
    Top,
    Middle,
    Bottom,
}

impl AlignMode {
    /// The `mode` of `arrange.align`.
    pub fn param(self) -> &'static str {
        match self {
            AlignMode::Left => "left",
            AlignMode::Centre => "hcenter",
            AlignMode::Right => "right",
            AlignMode::Top => "top",
            AlignMode::Middle => "vcenter",
            AlignMode::Bottom => "bottom",
        }
    }
}

/// What Align lines up with: the option of the Align rows. A pin keeps
/// the option it was pinned with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum AlignTo {
    Selection,
    Area,
}

impl AlignTo {
    pub fn of(to_area: bool) -> Self {
        if to_area {
            AlignTo::Area
        } else {
            AlignTo::Selection
        }
    }

    /// Its label in the list ("To the selection").
    pub fn label(self) -> &'static str {
        match self {
            AlignTo::Selection => "To the selection",
            AlignTo::Area => "To the cutting area",
        }
    }

    /// Its short name in a pinned title ("Align left · cutting area").
    pub fn short(self) -> &'static str {
        match self {
            AlignTo::Selection => "selection",
            AlignTo::Area => "cutting area",
        }
    }
}

/// What an action does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Act {
    Import,
    Trace,
    /// Opens the Export dialog, as File > Export... does.
    Export,
    /// Starts the Text tool: a click on the mat places a text.
    Text,
    /// Starts the Handwriting tool: a click sets where the first line starts.
    Handwriting,
    /// The main part of the Shapes split button: starts the shape tool
    /// used last.
    Shapes,
    /// The chevron of the Shapes split button: on the ribbon it lists the
    /// six shapes; from search it opens the Create list, which has them.
    ShapesMenu,
    /// Starts the tool of one shape: a drag on the mat draws it.
    Shape(BasicKind),
    /// Adds the quick-check test pattern at the first free spot.
    TestPattern,
    /// Starts the Bridge tool: a drag or clicks on the mat draw a bridge.
    Bridge,
    /// Opens the Auto bridges card. On the ribbon it is the chevron part
    /// of the Bridge split button.
    AutoBridges,
    Duplicate,
    Copies,
    Delete,
    Reload,
    MoveCopy,
    Rotate,
    RotateLeft,
    RotateRight,
    MirrorHorizontal,
    MirrorVertical,
    Align(AlignMode, AlignTo),
    DistributeHorizontal,
    DistributeVertical,
    Group,
    Ungroup,
    /// Makes an Auto-arrange group of the selection: asks for its frame
    /// on the mat first (`super::auto_group::FrameTool`).
    AutoArrangeGroup,
    /// Makes an Auto-copy group of the one selected object or group: asks
    /// for its frame on the mat first (`super::auto_group::FrameTool`).
    AutoCopyGroup,
    /// Turns the selected Auto-arrange or Auto-copy group into a normal
    /// group.
    MakePlainGroup,
    /// Bring to front, Bring forward, Send backward, Send to back.
    Order(ReorderTo),
    RectangularPattern,
    CircularPattern,
    /// Opens the Offset card: a linked outline around the selection.
    Offset,
    /// Goes inside the selected object to work on its shapes.
    EditShapes,
    /// Splits the selected objects into one object per shape.
    BreakApart,
    /// Makes the selected texts plain shapes (`object.text_to_paths`).
    ConvertToPaths,
    /// Makes one step per colour of the selected designs
    /// (`object.split_by_colour`).
    SplitByColour,
    /// Puts the selection on the object clipboard and removes it.
    CutToClipboard,
    /// Puts a copy of the selection on the object clipboard.
    CopyToClipboard,
    /// Pastes the object clipboard where it was, or a step aside.
    Paste,
    /// Pastes the object clipboard exactly where it was.
    PasteInPlace,
    /// Pastes the object clipboard at the point of a right-click on the
    /// mat (the canvas menu); its row is always dimmed.
    PasteHere,
    ArrangeOncePanel,
    ArrangeOnce,
    ZoomFit,
    Zoom100,
    Grid,
    Rulers,
    KeptWaste,
    MaterialColours,
    ObjectsPanel,
    SettingsPanel,
}

/// How a pinned action looks on the ribbon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// A 24 pt icon above a small label.
    Big,
    /// A small icon button, in one or two rows.
    Small,
}

/// A heading in a group's list, before the rows that belong to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Mirror,
    Align,
    Distribute,
    Group,
    Order,
}

impl Section {
    pub fn title(self) -> &'static str {
        match self {
            Section::Mirror => "Mirror",
            Section::Align => "Align",
            Section::Distribute => "Distribute",
            Section::Group => "Groups",
            Section::Order => "Order",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Section::Mirror => Icon::Mirror,
            Section::Align => Icon::Align,
            Section::Distribute => Icon::DistributeHorizontal,
            Section::Group => Icon::Group,
            Section::Order => Icon::BringToFront,
        }
    }
}

/// One action of the ribbon.
#[derive(Debug, Clone, Copy)]
pub struct Tool {
    /// Its pin id in the preferences (`ribbon_pins`).
    pub id: &'static str,
    pub act: Act,
    pub title: &'static str,
    pub icon: Icon,
    pub group: GroupId,
    /// What it does and when to use it, for its hover card.
    pub description: &'static str,
    pub style: Style,
    pub section: Option<Section>,
    /// The label of its big button when the title is too long for the
    /// ribbon ("Pattern" for "Rectangular pattern..."); see
    /// [`Tool::ribbon_label`].
    pub label: Option<&'static str>,
}

const fn tool(
    id: &'static str,
    act: Act,
    title: &'static str,
    icon: Icon,
    group: GroupId,
    style: Style,
    description: &'static str,
) -> Tool {
    Tool {
        id,
        act,
        title,
        icon,
        group,
        description,
        style,
        section: None,
        label: None,
    }
}

const fn in_section(mut t: Tool, section: Section) -> Tool {
    t.section = Some(section);
    t
}

/// A big button whose title is too long for the ribbon: it shows `label`
/// there, and its full title everywhere else.
const fn labelled(mut t: Tool, label: &'static str) -> Tool {
    t.label = Some(label);
    t
}

const fn align(
    id: &'static str,
    mode: AlignMode,
    to: AlignTo,
    title: &'static str,
    icon: Icon,
    description: &'static str,
) -> Tool {
    in_section(
        tool(
            id,
            Act::Align(mode, to),
            title,
            icon,
            GroupId::Arrange,
            Style::Small,
            description,
        ),
        Section::Align,
    )
}

/// The row of one shape tool, drawn as its kind and titled with its name
/// (`BasicKind::name`, which a test holds it to).
const fn shape(
    id: &'static str,
    kind: BasicKind,
    title: &'static str,
    description: &'static str,
) -> Tool {
    tool(
        id,
        Act::Shape(kind),
        title,
        super::shape_tool::icon(kind),
        GroupId::Create,
        Style::Big,
        description,
    )
}

use AlignMode as M;
use AlignTo::{Area, Selection};
use GroupId as G;
use Style::{Big, Small};

/// Every action, in the order of the ribbon and of the lists. The ids are
/// `flatcraft_engine::prefs::RIBBON_PIN_IDS`, in the same order.
pub const TOOLS: [Tool; 71] = [
    tool(
        "import",
        Act::Import,
        "Import...",
        Icon::Import,
        G::Files,
        Big,
        "Bring a design or a picture onto the mat. A design is an SVG file (the drawing format most design apps save), a PDF, an Illustrator file or a DXF file (the drawing format CAD programs save). A picture gets traced into cut lines. You can pick several files at once. When a PDF or an Illustrator file has several pages, a window asks which ones you want. When a DXF file does not say if it is in millimetres or inches, a window asks how big the drawing is.",
    ),
    tool(
        "trace",
        Act::Trace,
        "Trace...",
        Icon::Trace,
        G::Files,
        Big,
        "Turn the selected picture into cut lines with your own settings. Tracing follows the edges between dark and light.",
    ),
    tool(
        "reload",
        Act::Reload,
        "Reload",
        Icon::Reload,
        G::Files,
        Big,
        "Read the linked files again after you changed them in another app. Works on the selection, or on every linked object when nothing is selected.",
    ),
    tool(
        "export",
        Act::Export,
        super::menu_model::EXPORT_TITLE,
        Icon::Export,
        G::Files,
        Big,
        super::export_dialog::MENU_HINT,
    ),
    tool(
        "text",
        Act::Text,
        "Text",
        Icon::Text,
        G::Create,
        Big,
        super::text_edit::TEXT_CARD,
    ),
    tool(
        "handwriting",
        Act::Handwriting,
        super::handwriting::tool::TITLE,
        Icon::Handwriting,
        G::Create,
        Big,
        super::handwriting::tool::CARD,
    ),
    tool(
        "shapes",
        Act::Shapes,
        "Shapes",
        Icon::Shapes,
        G::Create,
        Big,
        super::shape_tool::SHAPES_CARD,
    ),
    labelled(
        tool(
            "shapes.menu",
            Act::ShapesMenu,
            "All shapes",
            Icon::Shapes,
            G::Create,
            Big,
            super::shape_tool::SHAPES_MENU_CARD,
        ),
        // No button of its own: it is the chevron part of the Shapes
        // split button (`groups::split_menu_button`), named "Shapes".
        "",
    ),
    shape(
        "shape.line",
        BasicKind::Line,
        "Line",
        super::shape_tool::LINE_CARD,
    ),
    shape(
        "shape.rectangle",
        BasicKind::Rectangle,
        "Rectangle",
        super::shape_tool::RECTANGLE_CARD,
    ),
    shape(
        "shape.ellipse",
        BasicKind::Ellipse,
        "Ellipse",
        super::shape_tool::ELLIPSE_CARD,
    ),
    shape(
        "shape.polygon",
        BasicKind::Polygon,
        "Polygon",
        super::shape_tool::POLYGON_CARD,
    ),
    shape(
        "shape.star",
        BasicKind::Star,
        "Star",
        super::shape_tool::STAR_CARD,
    ),
    shape(
        "shape.heart",
        BasicKind::Heart,
        "Heart",
        super::shape_tool::HEART_CARD,
    ),
    tool(
        "test_pattern",
        Act::TestPattern,
        "Test pattern",
        Icon::TestPatterns,
        G::Create,
        Big,
        super::text_edit::TEST_PATTERN_CARD,
    ),
    tool(
        "bridge",
        Act::Bridge,
        "Bridge",
        Icon::Bridge,
        G::Create,
        Big,
        super::bridge_tool::BRIDGE_CARD,
    ),
    labelled(
        tool(
            "bridge.auto",
            Act::AutoBridges,
            "Auto bridges...",
            Icon::AutoBridges,
            G::Create,
            Big,
            super::bridge_tool::AUTO_BRIDGES_CARD,
        ),
        // No button of its own: it is the chevron part of the Bridge
        // split button (`groups::split_button`), named by its card.
        "",
    ),
    tool(
        "duplicate",
        Act::Duplicate,
        "Duplicate",
        Icon::Duplicate,
        G::Edit,
        Big,
        "Make one copy of the selection, a little to the side.",
    ),
    tool(
        "copies",
        Act::Copies,
        "Copies...",
        Icon::Copies,
        G::Edit,
        Big,
        "Many copies of one object in columns and rows. It opens the Rectangular pattern panel.",
    ),
    labelled(
        tool(
            "pattern.rectangular",
            Act::RectangularPattern,
            "Rectangular pattern...",
            Icon::RectangularPattern,
            G::Edit,
            Big,
            "Copies of one object in columns and rows, with the gap you choose. Sticker sheet, engage!",
        ),
        "Pattern",
    ),
    labelled(
        tool(
            "pattern.circular",
            Act::CircularPattern,
            "Circular pattern...",
            Icon::CircularPattern,
            G::Edit,
            Big,
            "Copies around a centre point, like the numbers on a clock.",
        ),
        "Circular",
    ),
    labelled(
        tool(
            "offset",
            Act::Offset,
            "Offset...",
            Icon::Offset,
            G::Edit,
            Big,
            "Draw a new outline at a set distance around the selection: outside for a sticker border, inside to slim it down, or both sides for a band. A line gets a thickness instead: handwriting or a centre line text becomes a shape you can cut. The outline follows its original until you detach it. (Not the blade offset: that one lives in your plotter's settings.) Make it so!",
        ),
        "Offset",
    ),
    tool(
        "edit_shapes",
        Act::EditShapes,
        super::inside::EDIT_SHAPES,
        Icon::EditShapes,
        G::Edit,
        Big,
        super::inside::EDIT_SHAPES_CARD,
    ),
    tool(
        "break_apart",
        Act::BreakApart,
        super::inside::BREAK_APART,
        Icon::BreakApart,
        G::Edit,
        Big,
        super::inside::BREAK_APART_CARD,
    ),
    tool(
        "convert_to_paths",
        Act::ConvertToPaths,
        super::inspector::text::CONVERT,
        Icon::ConvertToPaths,
        G::Edit,
        Small,
        CONVERT_CARD,
    ),
    tool(
        "split_by_colour",
        Act::SplitByColour,
        super::inside::SPLIT_BY_COLOUR,
        Icon::SplitByColour,
        G::Edit,
        Small,
        super::inside::SPLIT_BY_COLOUR_CARD,
    ),
    tool(
        "cut",
        Act::CutToClipboard,
        "Cut to clipboard",
        Icon::CutToClipboard,
        G::Edit,
        Small,
        "Take the selection off the mat and keep it on the clipboard, ready to paste here or in another project tab. Other apps get its cut lines too, as SVG, PDF and a picture, and the words of a text or handwriting. Nothing is sent to the plotter. Undo brings it back.",
    ),
    tool(
        "copy",
        Act::CopyToClipboard,
        "Copy",
        Icon::CopyToClipboard,
        G::Edit,
        Small,
        "Keep a copy of the selection on the clipboard. Paste it here or in another project tab. Other apps get its cut lines too, as SVG, PDF and a picture, and the words of a text or handwriting. The original stays put.",
    ),
    tool(
        "paste",
        Act::Paste,
        "Paste",
        Icon::Paste,
        G::Edit,
        Small,
        "Bring in what you copied or cut, where it was or a step aside. From another app: shapes (SVG or PDF) at true size in their place on the page, a picture turned into cut lines, words as text in the middle of the view. Inside a group you opened it joins that group (an Auto-arrange group places it). A file copied in Finder lands like a drop on the mat, not in the group.",
    ),
    tool(
        "paste_in_place",
        Act::PasteInPlace,
        "Paste in place",
        Icon::Paste,
        G::Edit,
        Small,
        "Paste exactly where the objects were, even on top of the originals. Handy to move a piece to the same spot in another project tab. Shapes from another app keep their place on the page too. A picture or words copied in another app have no place here yet, so they land in the middle of the view, like Paste. Inside a group you opened, they join that group; an Auto-arrange group then places them itself.",
    ),
    tool(
        "paste_here",
        Act::PasteHere,
        "Paste here",
        Icon::Paste,
        G::Edit,
        Small,
        "Paste with the top-left corner of the objects at the spot you right-clicked. Shapes, pictures and words from other apps land there too. Inside a group you opened, they join that group; an Auto-arrange group then places them itself.",
    ),
    tool(
        "delete",
        Act::Delete,
        "Delete",
        Icon::Delete,
        G::Edit,
        Big,
        "Remove the selection from the mat. Undo brings it back.",
    ),
    tool(
        "move_copy",
        Act::MoveCopy,
        "Move / Copy...",
        Icon::Move,
        G::Transform,
        Big,
        "Move the selection by an exact distance in mm, or leave copies behind at every step.",
    ),
    tool(
        "rotate",
        Act::Rotate,
        "Rotate...",
        Icon::Rotate,
        G::Transform,
        Big,
        "Turn the selection by an exact angle in degrees. A positive angle turns clockwise.",
    ),
    tool(
        "rotate.left",
        Act::RotateLeft,
        "Rotate -90",
        Icon::RotateLeft,
        G::Transform,
        Small,
        "A quarter turn anticlockwise. With Each object on, every object turns about its own centre.",
    ),
    tool(
        "rotate.right",
        Act::RotateRight,
        "Rotate +90",
        Icon::Rotate,
        G::Transform,
        Small,
        "A quarter turn clockwise. With Each object on, every object turns about its own centre.",
    ),
    in_section(
        tool(
            "mirror.horizontal",
            Act::MirrorHorizontal,
            "Mirror horizontally",
            Icon::Mirror,
            G::Transform,
            Small,
            "Flip left and right. Use it for iron-on vinyl, which is cut from the back.",
        ),
        Section::Mirror,
    ),
    in_section(
        tool(
            "mirror.vertical",
            Act::MirrorVertical,
            "Mirror vertically",
            Icon::MirrorVertical,
            G::Transform,
            Small,
            "Flip top and bottom, like a reflection in a lake.",
        ),
        Section::Mirror,
    ),
    align(
        "align.left.selection",
        M::Left,
        Selection,
        "Align left",
        Icon::AlignLeft,
        "Moves the selected objects so their left edges line up with the leftmost one.",
    ),
    align(
        "align.centre.selection",
        M::Centre,
        Selection,
        "Align centre",
        Icon::AlignCentre,
        "Moves the selected objects so their centres sit on one vertical line, the middle of the selection.",
    ),
    align(
        "align.right.selection",
        M::Right,
        Selection,
        "Align right",
        Icon::AlignRight,
        "Moves the selected objects so their right edges line up with the rightmost one.",
    ),
    align(
        "align.top.selection",
        M::Top,
        Selection,
        "Align top",
        Icon::AlignTop,
        "Moves the selected objects so their top edges line up with the highest one.",
    ),
    align(
        "align.middle.selection",
        M::Middle,
        Selection,
        "Align middle",
        Icon::Align,
        "Moves the selected objects so their centres sit on one horizontal line, the middle of the selection.",
    ),
    align(
        "align.bottom.selection",
        M::Bottom,
        Selection,
        "Align bottom",
        Icon::AlignBottom,
        "Moves the selected objects so their bottom edges line up with the lowest one.",
    ),
    align(
        "align.left.area",
        M::Left,
        Area,
        "Align left",
        Icon::AlignLeftArea,
        "Moves the selection to the left edge of the cutting area, the part of the mat the blade can reach.",
    ),
    align(
        "align.centre.area",
        M::Centre,
        Area,
        "Align centre",
        Icon::AlignCentreArea,
        "Moves the selection to the middle of the cutting area, from left to right. The cutting area is the part of the mat the blade can reach.",
    ),
    align(
        "align.right.area",
        M::Right,
        Area,
        "Align right",
        Icon::AlignRightArea,
        "Moves the selection to the right edge of the cutting area, the part of the mat the blade can reach.",
    ),
    align(
        "align.top.area",
        M::Top,
        Area,
        "Align top",
        Icon::AlignTopArea,
        "Moves the selection to the top edge of the cutting area, the part of the mat the blade can reach.",
    ),
    align(
        "align.middle.area",
        M::Middle,
        Area,
        "Align middle",
        Icon::AlignMiddleArea,
        "Moves the selection to the middle of the cutting area, from top to bottom. The cutting area is the part of the mat the blade can reach.",
    ),
    align(
        "align.bottom.area",
        M::Bottom,
        Area,
        "Align bottom",
        Icon::AlignBottomArea,
        "Moves the selection to the bottom edge of the cutting area, the part of the mat the blade can reach.",
    ),
    in_section(
        tool(
            "distribute.horizontal",
            Act::DistributeHorizontal,
            "Distribute horizontally",
            Icon::DistributeHorizontal,
            G::Arrange,
            Small,
            "Equal gaps between 3 or more objects, from left to right. The two outer objects stay where they are.",
        ),
        Section::Distribute,
    ),
    in_section(
        tool(
            "distribute.vertical",
            Act::DistributeVertical,
            "Distribute vertically",
            Icon::DistributeVertical,
            G::Arrange,
            Small,
            "Equal gaps between 3 or more objects, from top to bottom. The two outer objects stay where they are.",
        ),
        Section::Distribute,
    ),
    tool(
        "auto_arrange",
        Act::ArrangeOnce,
        "Arrange once",
        Icon::Arrange,
        G::Arrange,
        Big,
        "Packs the selected objects onto the cutting area, Tetris style, in one click. Everything else stays where you put it, and the packed objects fit around it. Nothing selected: it packs every visible object. It uses the gap and the Fit you last chose in its card: the small arrow on its right opens it. Want them to stay arranged? Make an Auto-arrange group.",
    ),
    labelled(
        tool(
            "auto_arrange.panel",
            Act::ArrangeOncePanel,
            "Arrange once...",
            Icon::ArrangeOncePanel,
            G::Arrange,
            Big,
            "Packs the selected objects onto the cutting area, Tetris style, with the gap you choose. Everything else stays where you put it, and the packed objects fit around it. Nothing selected: it packs every visible object. A preview shows where they land. On the ribbon it is the small arrow on the right of Arrange once.",
        ),
        // No button of its own: it is the chevron part of the Auto
        // arrange split button (`groups::split_button`), named by its card.
        "",
    ),
    in_section(
        tool(
            "group",
            Act::Group,
            "Group",
            Icon::Group,
            G::Arrange,
            Small,
            "Put the selected objects together so they act as one: one click selects them all, and they move, turn, line up and get packed as one piece. Each keeps its own cut settings. Double-click a member to change it alone. Like the Fellowship: many members, one quest.",
        ),
        Section::Group,
    ),
    in_section(
        tool(
            "ungroup",
            Act::Ungroup,
            "Ungroup",
            Icon::Ungroup,
            G::Arrange,
            Small,
            "Take the selected group apart: its members stay where they are and act on their own again. A group inside it stays a group. With members picked inside a group (double-click), only those leave it.",
        ),
        Section::Group,
    ),
    in_section(
        tool(
            "auto_arrange_group",
            Act::AutoArrangeGroup,
            "Auto-arrange group",
            Icon::AutoArrangeGroup,
            G::Arrange,
            Small,
            super::auto_group::CARD,
        ),
        Section::Group,
    ),
    in_section(
        tool(
            "auto_copy_group",
            Act::AutoCopyGroup,
            "Auto-copy group",
            Icon::AutoCopyGroup,
            G::Arrange,
            Small,
            super::auto_group::COPY_CARD,
        ),
        Section::Group,
    ),
    in_section(
        tool(
            "make_plain_group",
            Act::MakePlainGroup,
            super::auto_group::MAKE_PLAIN_LABEL,
            Icon::MakePlain,
            G::Arrange,
            Small,
            super::auto_group::MAKE_PLAIN_CARD,
        ),
        Section::Group,
    ),
    in_section(
        tool(
            "order.front",
            Act::Order(ReorderTo::Front),
            "Bring to front",
            Icon::BringToFront,
            G::Arrange,
            Small,
            "Put the selection in front of every other object. Front and back matter where objects overlap: the canvas draws the front one on top, and an object behind in Visible outline is not cut where the front one covers it. A group moves as one.",
        ),
        Section::Order,
    ),
    in_section(
        tool(
            "order.forward",
            Act::Order(ReorderTo::Forward),
            "Bring forward",
            Icon::BringForward,
            G::Arrange,
            Small,
            "Move the selection one step toward the front: in front of the next object, or of the next whole group. Inside a group it steps among the group's members only. Use it to sort a few overlapping layers, one step at a time.",
        ),
        Section::Order,
    ),
    in_section(
        tool(
            "order.backward",
            Act::Order(ReorderTo::Backward),
            "Send backward",
            Icon::SendBackward,
            G::Arrange,
            Small,
            "Move the selection one step toward the back: behind the object, or the whole group, right behind it. Inside a group it steps among the group's members only.",
        ),
        Section::Order,
    ),
    in_section(
        tool(
            "order.back",
            Act::Order(ReorderTo::Back),
            "Send to back",
            Icon::SendToBack,
            G::Arrange,
            Small,
            "Put the selection behind every other object, like the bottom layer of a layered sticker.",
        ),
        Section::Order,
    ),
    tool(
        "zoom.fit",
        Act::ZoomFit,
        "Zoom to fit",
        Icon::ZoomFit,
        G::Zoom,
        Big,
        "Show the whole mat in the window.",
    ),
    tool(
        "zoom.100",
        Act::Zoom100,
        "Zoom 100%",
        Icon::ZoomActual,
        G::Zoom,
        Big,
        "About real size on a typical screen, to judge how big a design really is.",
    ),
    tool(
        "view.grid",
        Act::Grid,
        "Grid",
        Icon::Grid,
        G::Show,
        Big,
        "Show the grid printed on the mat, to place things by eye.",
    ),
    tool(
        "view.rulers",
        Act::Rulers,
        "Rulers",
        Icon::Ruler,
        G::Show,
        Big,
        "Show rulers in millimetres along the edges of the canvas.",
    ),
    labelled(
        tool(
            "view.kept",
            Act::KeptWaste,
            "Show kept and waste",
            Icon::Layers,
            G::Show,
            Big,
            "Shows what you keep after cutting as plain paper and the waste, the part you throw away, with a light hatch. Each object's Keep setting decides it: a sticker keeps its shape, a stencil keeps the sheet. The Prepare workspace shows it too, with its own switch on the Prepare bar. It needs a job that can be planned.",
        ),
        "Kept & waste",
    ),
    labelled(
        tool(
            "view.material_colours",
            Act::MaterialColours,
            "Material colours",
            Icon::Palette,
            G::Show,
            Big,
            MATERIAL_COLOURS_CARD,
        ),
        "Colours",
    ),
    labelled(
        tool(
            "panel.objects",
            Act::ObjectsPanel,
            "Objects panel",
            Icon::PanelLeft,
            G::Panels,
            Big,
            "The list of everything on the mat. Hide, skip, rename or pick objects there.",
        ),
        "Objects",
    ),
    labelled(
        tool(
            "panel.settings",
            Act::SettingsPanel,
            "Settings panel",
            Icon::PanelRight,
            G::Panels,
            Big,
            "The settings of the selected object and the job: line mode, plotter, mat, material, speed and force.",
        ),
        "Settings",
    ),
];

/// How an icon is coloured (Jordi's "Paper (crisp)" style): which of its
/// SVG children (in file order) are paper, the shapes that get cut, filled
/// with the paper colour and outlined with the cut colour, and which are
/// the one accent part that tells what happens, in the accent colour.
/// Every other child is ink. Every icon of an action, a group or a
/// switch has an entry; the framed Align icons use their base icon's.
pub const ICON_ROLES: [(Icon, &[usize], &[usize]); 86] = [
    (Icon::Import, &[2], &[0, 1]),
    // Like Import: the tray is paper, the arrow (out) the accent.
    (Icon::Export, &[2], &[0, 1]),
    // The scissors are the accent: the box is cut.
    (Icon::WeedBox, &[], &[1, 4, 5, 6, 7]),
    (Icon::Trace, &[], &[2]),
    (Icon::TestPatterns, &[0], &[1]),
    (Icon::Duplicate, &[0], &[1]),
    (Icon::Copies, &[2], &[0, 1]),
    (Icon::Delete, &[], &[0, 1]),
    (Icon::Reload, &[], &[0, 1, 2, 3]),
    (Icon::Move, &[], &[0, 1, 2, 3, 4, 5]),
    (Icon::Rotate, &[], &[1]),
    (Icon::RotateLeft, &[], &[1]),
    (Icon::Mirror, &[4, 5], &[0, 1, 2, 3]),
    (Icon::MirrorVertical, &[2, 3], &[0, 1, 4, 5]),
    (Icon::AlignLeft, &[0, 1], &[2]),
    (Icon::AlignCentre, &[1, 2, 3, 4], &[0]),
    (Icon::AlignRight, &[0, 1], &[2]),
    (Icon::AlignTop, &[0, 1], &[2]),
    (Icon::Align, &[1, 2, 3, 4], &[0]),
    (Icon::AlignBottom, &[0, 1], &[2]),
    (Icon::DistributeHorizontal, &[0, 1], &[2, 3, 4, 5]),
    (Icon::DistributeVertical, &[4, 5], &[0, 1, 2, 3]),
    (Icon::RectangularPattern, &[0], &[1, 2]),
    (Icon::CircularPattern, &[1], &[0]),
    // The dashed outline is all there is: the new outline.
    (Icon::Offset, &[], &[0, 1, 2, 3, 4, 5, 6, 7]),
    (Icon::Arrange, &[0, 2], &[1, 3]),
    (Icon::ZoomFit, &[], &[0, 1, 2, 3]),
    (Icon::ZoomActual, &[], &[0]),
    (Icon::Grid, &[0], &[1, 2, 3, 4]),
    (Icon::Ruler, &[0], &[1, 2, 3, 4]),
    // The top sheet is the paper you keep, the ones below the rest.
    (Icon::Layers, &[0], &[1, 2]),
    (Icon::Palette, &[0], &[1, 2, 3, 4]),
    (Icon::PanelLeft, &[0], &[1]),
    (Icon::PanelRight, &[0], &[1]),
    (Icon::Debug, &[], &[0]),
    (Icon::Plus, &[], &[0, 1]),
    (Icon::Pencil, &[], &[1]),
    (Icon::Linked, &[], &[0]),
    (Icon::Scale, &[], &[1, 2, 3]),
    (Icon::ZoomIn, &[], &[2, 3]),
    (Icon::Eye, &[], &[1]),
    (Icon::Panels, &[0], &[1, 2]),
    (Icon::EachObject, &[1, 2], &[0]),
    (Icon::AsGroup, &[], &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]),
    (Icon::Group, &[4, 5], &[0, 1, 2, 3]),
    (Icon::Ungroup, &[1], &[0]),
    // The square that moves is the accent, the other two are paper.
    (Icon::BringToFront, &[1, 2], &[0]),
    (Icon::SendToBack, &[0, 1], &[2, 3]),
    // The arrow head shows the way.
    (Icon::BringForward, &[], &[0]),
    (Icon::SendBackward, &[], &[0]),
    (Icon::ArrangeOncePanel, &[0, 2], &[1, 3]),
    // The four handles of the frame.
    (Icon::Transform, &[], &[4, 5, 6, 7]),
    // Home's New cards.
    (Icon::NewFile, &[0, 1], &[2, 3]),
    (Icon::FolderOpen, &[], &[0]),
    // The plotter and the planned path: the blade, and the two cuts around the travel.
    (Icon::Plotter, &[], &[2]),
    (Icon::RouteTravel, &[], &[0, 2]),
    // The keep picker: the glass tube is paper, the drop at its tip the
    // accent (the part you pick).
    (Icon::Pipette, &[0], &[2]),
    (Icon::Pointer, &[], &[0]),
    (Icon::Lasso, &[], &[0]),
    // The two pole tips are what pulls.
    (Icon::Magnet, &[], &[0, 2]),
    // The pointer goes inside the dashed frame.
    (Icon::EditShapes, &[], &[0]),
    // The two arrow heads go apart.
    (Icon::BreakApart, &[], &[0, 1]),
    // The swatch on top: the colour you load now.
    (Icon::SplitByColour, &[], &[0, 2]),
    // The three bars are the objects the frame keeps in order.
    (Icon::AutoArrangeGroup, &[], &[0, 1, 2]),
    // The whole square in front is the one the copies come from.
    (Icon::AutoCopyGroup, &[], &[2]),
    // The box on top: each box now stands on its own.
    (Icon::MakePlain, &[], &[8, 9, 10, 11]),
    // The scissors are the accent: the dashed line is cut.
    (Icon::CutToClipboard, &[], &[0, 1, 2, 3, 4]),
    // The arrow goes into the clipboard.
    (Icon::CopyToClipboard, &[], &[0, 2]),
    // The arrow comes out of the clipboard.
    (Icon::Paste, &[], &[0, 2]),
    // The letter itself: its stem and its top bar.
    (Icon::Text, &[], &[0, 1]),
    // The writing is the accent, its line is ink.
    (Icon::Handwriting, &[], &[0]),
    // The shape tools: the shape is what is drawn. Shapes: the triangle
    // in front of the square and the circle.
    (Icon::Shapes, &[1, 2], &[0]),
    (Icon::Line, &[], &[0]),
    (Icon::Rectangle, &[], &[0]),
    (Icon::Ellipse, &[], &[0]),
    (Icon::Polygon, &[], &[0]),
    (Icon::Star, &[], &[0]),
    (Icon::Heart, &[], &[0]),
    // The square is the new piece of paper, the plus makes it.
    (Icon::Create, &[0], &[1, 2]),
    // One closed outline: the letter as the shape it becomes.
    (Icon::ConvertToPaths, &[], &[0]),
    // The deck is the strip that holds both banks together.
    (Icon::Bridge, &[], &[4]),
    // The points are the parts, the lines the bridges that join them.
    (Icon::AutoBridges, &[3, 4, 5, 6], &[0, 1, 2]),
    // The Prepare bar's Mirror choices: the bar of the ban sign, the arrows
    // that go apart, and the line the two shapes flip across.
    (Icon::MirrorOff, &[], &[1]),
    // The point in the middle is where the cut starts.
    (Icon::StartAtOrigin, &[], &[5]),
    (Icon::MirrorLayout, &[], &[4, 5, 6, 7]),
    (Icon::MirrorEachGroup, &[4, 5], &[0, 1, 2, 3]),
];

/// The paper and accent children of `icon` (see [`ICON_ROLES`]); `None`
/// for icons drawn in one colour (the app bar's, the pin, the chevron).
pub fn icon_roles(icon: Icon) -> Option<(&'static [usize], &'static [usize])> {
    let icon = icon.framed_from().unwrap_or(icon);
    ICON_ROLES
        .iter()
        .find(|(i, _, _)| *i == icon)
        .map(|(_, paper, accent)| (*paper, *accent))
}

/// The action with this pin id.
pub fn by_id(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.id == id)
}

/// The action that does `act`.
pub fn by_act(act: Act) -> &'static Tool {
    TOOLS
        .iter()
        .find(|t| t.act == act)
        .expect("every act is in TOOLS")
}

/// The pinned actions of a group, in table order.
pub fn pinned(snap: &Snapshot, group: GroupId) -> Vec<&'static Tool> {
    group
        .tools()
        .filter(|t| snap.ribbon_pins.iter().any(|p| p == t.id))
        .collect()
}

impl Tool {
    /// The option the action carries (what Align lines up with).
    pub fn option(&self) -> Option<AlignTo> {
        match self.act {
            Act::Align(_, to) => Some(to),
            _ => None,
        }
    }

    /// The title with its option: "Align left · cutting area". It names a
    /// pinned button and a search hit, where the option is not shown.
    pub fn full_title(&self) -> String {
        match self.option() {
            Some(to) => format!("{} · {}", self.title, to.short()),
            None => self.title.to_string(),
        }
    }

    /// The label of a big button: the title without "...", unless another
    /// action has that title ("Arrange once..." next to "Arrange once").
    pub fn short_title(&self) -> &'static str {
        let short = self.title.trim_end_matches("...");
        let taken = TOOLS
            .iter()
            .any(|t| t.id != self.id && t.title.trim_end_matches("...") == short);
        if taken { self.title } else { short }
    }

    /// What its big button shows on the ribbon: its short label, or else
    /// [`Tool::short_title`]. The card, the lists, the pins and search keep
    /// the full title, and the button keeps [`Tool::button_name`] as its
    /// accessible name. An empty label makes an icon-only big button.
    pub fn ribbon_label(&self) -> &'static str {
        self.label.unwrap_or_else(|| self.short_title())
    }

    /// The accessible name of its pinned button.
    pub fn button_name(&self) -> String {
        match self.style {
            Style::Big => self.short_title().to_string(),
            _ => self.full_title(),
        }
    }

    /// What its pin toggle names: like the pinned button, without "..."
    /// unless that would clash.
    pub fn pin_label(&self) -> String {
        match self.option() {
            Some(_) => self.full_title(),
            None => self.short_title().to_string(),
        }
    }

    /// The accessible name of its row in the group's list.
    pub fn row_name(&self) -> String {
        format!("{} ({})", self.title, self.group.def().title)
    }

    /// The title line of its hover card. Arrange once also names the gap
    /// it runs with ("Arrange once · 5 mm").
    pub fn card_title(&self, snap: &Snapshot) -> String {
        match self.act {
            Act::ArrangeOnce => {
                format!("{} · {} mm", self.title, trim_number(snap.auto_spacing_mm))
            }
            _ => self.full_title(),
        }
    }

    /// Its keyboard shortcut: the row of `help::SHORTCUTS` that names this
    /// action.
    pub fn shortcut(&self) -> Option<PrepareKey> {
        super::help::SHORTCUTS
            .iter()
            .find(|s| s.tool == Some(self.id))
            .and_then(|s| s.prepare)
    }

    /// The registry command the action runs, if any. Search lists the
    /// action instead of the command.
    pub fn command(&self) -> Option<&'static str> {
        Some(match self.act {
            Act::Import => "object.import",
            Act::Trace => "object.retrace",
            Act::Export => "document.export",
            Act::TestPattern => "tools.test_patterns",
            Act::Duplicate => "object.duplicate",
            Act::Copies | Act::RectangularPattern => "object.copies",
            Act::Delete => "object.delete",
            Act::Reload => "object.reload",
            Act::MoveCopy => "object.move",
            Act::Rotate | Act::RotateLeft | Act::RotateRight => "object.rotate",
            Act::MirrorHorizontal | Act::MirrorVertical => "object.mirror",
            Act::Align(..) => "arrange.align",
            Act::DistributeHorizontal | Act::DistributeVertical => "arrange.distribute",
            Act::Group => "object.group",
            Act::Ungroup => "object.ungroup",
            Act::AutoArrangeGroup => "group.auto_arrange",
            Act::AutoCopyGroup => "group.auto_copy",
            Act::MakePlainGroup => "group.make_plain",
            Act::Order(_) => "object.reorder",
            Act::CircularPattern => "object.circular_copies",
            Act::Offset => "object.offset",
            Act::BreakApart => "object.break_apart",
            Act::ConvertToPaths => "object.text_to_paths",
            Act::SplitByColour => "object.split_by_colour",
            Act::CutToClipboard => "object.cut",
            Act::CopyToClipboard => "object.copy",
            Act::Paste | Act::PasteInPlace | Act::PasteHere => "object.paste",
            Act::ArrangeOncePanel | Act::ArrangeOnce => "arrange.auto",
            Act::Bridge => "object.add_bridge",
            Act::AutoBridges => "object.auto_bridges",
            Act::Shape(_) => "object.add_basic_shape",
            _ => return None,
        })
    }

    /// Why the action cannot run now, as a full sentence that says what to
    /// do, or `None` when it can.
    pub fn blocked(&self, snap: &Snapshot) -> Option<&'static str> {
        let ids: Vec<u64> = snap.selection.iter().copied().collect();
        self.blocked_for(snap, &ids)
    }

    /// Why it cannot run on the objects `ids`, as its card says it:
    /// [`Self::blocked_for`], with the reasons of Break apart and Split by
    /// colour that name the object ([`super::inside::break_apart_why`],
    /// [`super::inside::split_by_colour_why`]).
    pub fn why_text(&self, snap: &Snapshot, ids: &[u64]) -> Option<String> {
        let why = self.blocked_for(snap, ids)?;
        Some(match self.act {
            Act::BreakApart => {
                super::inside::break_apart_why(snap, ids).unwrap_or_else(|| why.to_string())
            }
            Act::SplitByColour => {
                super::inside::split_by_colour_why(snap, ids).unwrap_or_else(|| why.to_string())
            }
            _ => why.to_string(),
        })
    }

    /// The title it shows for the objects `ids`: Ungroup says what it will
    /// do ("Remove 2 objects from group").
    pub fn live_title(&self, snap: &Snapshot, ids: &[u64]) -> String {
        match self.act {
            Act::Ungroup => ungroup_plan(snap, ids).title(),
            _ => self.title.to_string(),
        }
    }

    /// The text of its hover card for the objects `ids`.
    pub fn live_description(&self, snap: &Snapshot, ids: &[u64]) -> &'static str {
        match self.act {
            Act::Ungroup if !ungroup_plan(snap, ids).dissolve.is_empty() => self.description,
            Act::Ungroup if !ungroup_plan(snap, ids).release.is_empty() => RELEASE_CARD,
            // Inside an object they work on the picked shapes.
            Act::Delete if snap.inside.is_some() => super::inside::DELETE_INSIDE,
            Act::RotateLeft if snap.inside.is_some() => super::inside::ROTATE_LEFT_INSIDE,
            Act::RotateRight if snap.inside.is_some() => super::inside::ROTATE_RIGHT_INSIDE,
            // A basic shape opens for its line styles only.
            Act::EditShapes => super::inside::edit_shapes_card(snap, ids),
            _ => self.description,
        }
    }

    /// Like [`Self::blocked`], for the objects `ids` (the context menu
    /// works on the objects it was opened for).
    pub fn blocked_for(&self, snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
        // Inside an object the actions on whole objects wait.
        if snap.inside.is_some()
            && let Some(why) = super::inside::inside_blocked(self.act)
        {
            return Some(why);
        }
        // Inside a basic shape its lines are not moved, resized, turned
        // or hidden: Convert to paths first.
        if matches!(
            self.act,
            Act::Rotate | Act::RotateLeft | Act::RotateRight | Act::Delete
        ) && let Some(why) = super::inside::fixed_why(snap)
        {
            return Some(why);
        }
        // Counted as the engine counts: a whole group is one object.
        let n = if matches!(
            self.act,
            Act::Group
                | Act::Ungroup
                | Act::Align(_, AlignTo::Selection)
                | Act::DistributeHorizontal
                | Act::DistributeVertical
                | Act::Copies
                | Act::RectangularPattern
        ) {
            snap.units_of(ids).len()
        } else {
            ids.len()
        };
        // The engine refuses these without a cutting area.
        let needs_area = matches!(
            self.act,
            Act::Align(_, AlignTo::Area) | Act::ArrangeOnce | Act::ArrangeOncePanel
        );
        if needs_area && snap.area.is_none() {
            return Some(NO_AREA);
        }
        // One long command at a time (`super::long`).
        if snap.busy
            && matches!(
                self.act,
                Act::Import | Act::Trace | Act::Reload | Act::SplitByColour
            )
        {
            return Some(super::long::BUSY_CARD);
        }
        // What an auto group refuses. Move / Copy still copies a member of
        // an Auto-arrange group: only its Move mode waits
        // (`arrange::not_ready`).
        if self.act != Act::MoveCopy
            && let Some(why) = super::auto_group::auto_refusal_for(snap, self.act, ids)
        {
            return Some(why);
        }
        // A bridge has no cut and no file of its own: what works on
        // either waits while bridges are all the selection holds.
        if snap.all_bridges(ids) {
            use flatcraft_engine::commands::bridge::{NO_CUT, NO_FILE};
            match self.act {
                Act::EditShapes | Act::BreakApart | Act::Offset | Act::ConvertToPaths => {
                    return Some(NO_CUT);
                }
                Act::Trace | Act::Reload => return Some(NO_FILE),
                _ => {}
            }
        }
        match self.act {
            Act::Export => super::export_dialog::menu_why(Some(snap)),
            // Only one long command at a time; a missing free spot is the
            // engine's refusal, shown as a toast.
            Act::Handwriting if !snap.busy => super::handwriting::no_model(&snap.handwriter),
            Act::Text | Act::Handwriting | Act::TestPattern | Act::Bridge | Act::Shapes | Act::Shape(_) => {
                snap.busy.then_some(super::long::BUSY_CARD)
            }
            // It only shows the shapes; each says why it waits.
            Act::ShapesMenu => None,
            Act::AutoBridges if snap.busy => Some(super::long::BUSY_CARD),
            Act::AutoBridges => {
                (!super::bridge_tool::has_bridgeable(snap, ids)).then_some(NOTHING_TO_BRIDGE)
            }
            Act::Import
            | Act::ZoomFit
            | Act::Zoom100
            | Act::Grid
            | Act::Rulers
            | Act::ObjectsPanel
            | Act::SettingsPanel => None,
            Act::MaterialColours => snap.keep_picking.then_some(COLOURS_WHILE_PICKING),
            Act::KeptWaste => kept_waste_blocked(snap),
            Act::Trace => ribbon::single_raster(snap)
                .is_none()
                .then_some("Select one picture first. Only pictures can be traced."),
            // A selection of texts only: a text has no file.
            Act::Reload if ribbon::reload_ids(snap).is_none() && all_texts(snap, ids) => {
                Some(flatcraft_engine::text::TEXT_NO_FILE)
            }
            // Nor has handwriting.
            Act::Reload if ribbon::reload_ids(snap).is_none() && all_handwriting(snap, ids) => {
                Some(flatcraft_engine::handwriting::NO_FILE)
            }
            // Nor has a selection of basic shapes only.
            Act::Reload if ribbon::reload_ids(snap).is_none() && all_shapes(snap, ids) => {
                Some(flatcraft_engine::commands::basic_shape::SHAPES_HAVE_NO_FILE)
            }
            Act::Reload => ribbon::reload_ids(snap)
                .is_none()
                .then_some("Select an object imported from a file first. Only those have a file to read again."),
            // Drawings among the texts are passed by.
            Act::ConvertToPaths if !any_convertible(snap, ids) => Some(SELECT_A_TEXT),
            // A projection takes its original's text or shape back.
            Act::ConvertToPaths => handwriting_waits(snap, ids).or_else(|| {
                projected_convertible(snap, ids)
                    .then_some(flatcraft_engine::projection::TO_PATHS)
            }),
            // An original and its outline are copied as one.
            Act::Copies | Act::RectangularPattern => {
                if snap.copy_unit(ids).is_some() {
                    None
                } else if snap.one_outlined_piece(ids) {
                    Some(COPIES_GROUP_FIRST)
                } else {
                    Some("Select one object first. The pattern copies one object at a time.")
                }
            }
            Act::Offset => offset_blocked(snap, ids),
            Act::EditShapes => super::inside::can_enter(snap, ids).err(),
            // The cards show the reason with the object's name.
            Act::BreakApart if ids.is_empty() => Some(super::inside::BREAK_SELECT),
            Act::BreakApart => {
                let nothing = super::inside::break_apart_why(snap, ids);
                match nothing.map(|_| super::inside::BREAK_NOTHING) {
                    None => handwriting_waits(snap, ids),
                    why => why,
                }
            }
            Act::SplitByColour if ids.is_empty() => Some(super::inside::SPLIT_SELECT),
            Act::SplitByColour => {
                super::inside::split_by_colour_why(snap, ids).map(|_| super::inside::SPLIT_NOTHING)
            }
            Act::Align(_, AlignTo::Selection) => {
                (n < 2).then_some("Select 2 or more objects first. They line up with each other.")
            }
            Act::DistributeHorizontal | Act::DistributeVertical => {
                (n < 3).then_some("Select 3 or more objects first.")
            }
            Act::Group => flatcraft_engine::commands::group::group_refusal(n),
            // Their reasons come from `auto_refusal_for` above.
            Act::AutoArrangeGroup | Act::AutoCopyGroup | Act::MakePlainGroup => None,
            Act::CutToClipboard | Act::CopyToClipboard => {
                ids.is_empty().then_some(super::clipboard::SELECT_OBJECTS)
            }
            // It needs the point of a right-click on the mat.
            Act::PasteHere => Some(super::clipboard::PASTE_HERE_NEEDS_A_SPOT),
            // Another app copied last: the engine says what the entered
            // group takes. The object clipboard's reasons hold only when
            // its objects come first, or nothing is known.
            Act::Paste | Act::PasteInPlace
                if snap
                    .clip_offer
                    .as_ref()
                    .and_then(|k| k.first())
                    .is_some_and(|k| *k != flatcraft_engine::paste::offer::Kind::Objects) =>
            {
                None
            }
            // The paste goes into the entered group.
            Act::Paste | Act::PasteInPlace => super::clipboard::objects_why(snap),
            Act::Order(to) => {
                if n == 0 {
                    Some(SELECT_FIRST)
                } else {
                    order_refusal(snap, ids, to)
                }
            }
            Act::Ungroup => ungroup_plan(snap, ids).is_empty().then(|| {
                if super::inside::shapely(snap, ids) {
                    super::inside::UNGROUP_SHAPES
                } else {
                    flatcraft_engine::commands::group::UNGROUP_REFUSAL
                }
            }),
            Act::ArrangeOncePanel | Act::ArrangeOnce => {
                if snap.objects.is_empty() {
                    Some("Import something first. There is nothing to arrange yet.")
                } else if n > 0 && snap.selected().all(|o| !o.visible) {
                    // `n` 0 is the empty mat's menu: it clears the
                    // selection and packs every visible object, so the
                    // selection the snapshot still holds does not count.
                    Some(ONLY_HIDDEN_SELECTED)
                } else {
                    None
                }
            }
            // Inside an object Delete hides the picked shapes.
            Act::Delete
                if snap.inside.is_some() && super::inside::picks(snap).is_none() =>
            {
                Some(super::inside::DELETE_PICK_FIRST)
            }
            // Its card turns whole objects.
            Act::Rotate if snap.inside.is_some() => Some(super::inside::ROTATE_CARD_INSIDE),
            // Inside an object they turn the picked shapes.
            Act::RotateLeft | Act::RotateRight
                if snap.inside.is_some() && super::inside::picks(snap).is_none() =>
            {
                Some(super::inside::PICK_FIRST)
            }
            Act::Duplicate | Act::Delete | Act::MoveCopy | Act::Align(_, AlignTo::Area) => {
                (n == 0).then_some(SELECT_FIRST)
            }
            // A test pattern is never turned or mirrored, nor copied round a
            // circle (each copy turns), as the engine refuses.
            Act::Rotate
            | Act::RotateLeft
            | Act::RotateRight
            | Act::MirrorHorizontal
            | Act::MirrorVertical
            | Act::CircularPattern => {
                if n == 0 {
                    Some(SELECT_FIRST)
                } else {
                    snap.pattern_why(ids)
                }
            }
        }
    }

    /// On or off, for the actions that switch something.
    pub fn selected(&self, st: &PrepareState) -> Option<bool> {
        Some(match self.act {
            Act::Grid => st.show_grid,
            Act::Rulers => st.show_rulers,
            Act::KeptWaste => st.show_kept_waste,
            Act::MaterialColours => st.show_material_colours,
            Act::ObjectsPanel => !st.panels.collapsed(SidePanel::Objects),
            Act::SettingsPanel => !st.panels.collapsed(SidePanel::Settings),
            _ => return None,
        })
    }

    /// Runs the action on the selection: pushes its command, opens its
    /// panel or dialog, or switches what it switches. A blocked action
    /// does nothing.
    pub fn run(&self, snap: &Snapshot, st: &mut PrepareState, actions: &mut Vec<Action>) {
        if self.blocked(snap).is_some() {
            return;
        }
        let doc_id = snap.doc_id;
        let ids: Vec<u64> = snap.selection.iter().copied().collect();
        // A whole Auto-arrange group of one object is named by its id.
        let named = super::auto_group::named_ids(snap, &ids);
        let each = st.fields.each;
        let push = |actions: &mut Vec<Action>, a: Action| actions.push(a);
        match self.act {
            Act::Import => push(actions, Action::Import { doc_id }),
            Act::Trace => {
                if let Some(id) = ribbon::single_raster(snap) {
                    push(actions, Action::TraceDialog { doc_id, id });
                }
            }
            Act::Export => push(actions, Action::ExportDialog { doc_id }),
            Act::Text => super::text_edit::start_tool(st),
            Act::Handwriting => super::handwriting::tool::start(st),
            Act::Bridge => super::bridge_tool::start(st),
            Act::Shapes => super::shape_tool::start(st, snap, snap.shapes_last, actions),
            Act::Shape(kind) => super::shape_tool::start(st, snap, kind, actions),
            // On the ribbon the chevron opens its own menu
            // (`groups::split_menu_button`); search opens the list.
            Act::ShapesMenu => ribbon::reveal(st, GroupId::Create),
            Act::AutoBridges => arrange::open(st, snap, PanelKind::AutoBridges),
            Act::TestPattern => push(
                actions,
                Action::run(
                    doc_id,
                    "tools.test_patterns",
                    json!({ "place": "free_spot" }),
                ),
            ),
            Act::Duplicate => push(actions, ribbon::duplicate_action(doc_id, &named)),
            Act::Delete => {
                if let Some(a) = ribbon::delete_action(snap, &named) {
                    push(actions, a);
                }
            }
            Act::Reload => {
                if let Some(a) = ribbon::reload_ids(snap)
                    .and_then(|ids| ribbon::reload_or_ask(snap, st, doc_id, ids))
                {
                    push(actions, a);
                }
            }
            Act::Copies | Act::RectangularPattern => {
                arrange::open(st, snap, PanelKind::RectangularPattern)
            }
            Act::MoveCopy => arrange::open(st, snap, PanelKind::MoveCopy),
            Act::Rotate => arrange::open(st, snap, PanelKind::Rotate),
            Act::CircularPattern => arrange::open(st, snap, PanelKind::CircularPattern),
            Act::Offset => arrange::open(st, snap, PanelKind::Offset),
            Act::EditShapes => {
                if let Ok(id) = super::inside::can_enter(snap, &ids) {
                    super::inside::enter(st, doc_id, id, Vec::new());
                }
            }
            Act::BreakApart => push(actions, break_apart_action(doc_id, &named)),
            Act::ConvertToPaths => push(actions, convert_to_paths_action(doc_id, &named)),
            Act::SplitByColour => push(actions, split_by_colour_action(doc_id, &named)),
            // Other apps get the objects too (`FlatCraftApp::copy_out`).
            Act::CutToClipboard | Act::CopyToClipboard => push(
                actions,
                Action::CopyOut {
                    doc_id,
                    ids: named,
                    cut: self.act == Act::CutToClipboard,
                },
            ),
            Act::Paste => push(
                actions,
                super::clipboard::paste_action(snap, st, false, None),
            ),
            Act::PasteInPlace => push(
                actions,
                super::clipboard::paste_action(snap, st, true, None),
            ),
            // The canvas menu pastes at its point (`clipboard::paste_action`).
            Act::PasteHere => {}
            Act::ArrangeOncePanel => arrange::open(st, snap, PanelKind::ArrangeOnce),
            Act::RotateLeft | Act::RotateRight => {
                let deg = if self.act == Act::RotateLeft {
                    -90.0
                } else {
                    90.0
                };
                push(
                    actions,
                    super::inside::rotate_action(snap, deg, each)
                        .unwrap_or_else(|| ribbon::rotate_action(doc_id, &ids, deg, each)),
                );
            }
            Act::MirrorHorizontal => push(
                actions,
                ribbon::mirror_action(doc_id, &ids, "horizontal", each),
            ),
            Act::MirrorVertical => push(
                actions,
                ribbon::mirror_action(doc_id, &ids, "vertical", each),
            ),
            // A pinned combination runs with its own option, whatever the
            // list shows now.
            Act::Align(mode, to) => push(
                actions,
                ribbon::align_action(doc_id, &named, mode.param(), to == AlignTo::Area),
            ),
            Act::DistributeHorizontal => push(
                actions,
                ribbon::distribute_action(doc_id, &named, "horizontal"),
            ),
            Act::DistributeVertical => push(
                actions,
                ribbon::distribute_action(doc_id, &named, "vertical"),
            ),
            Act::Group => push(actions, group_action(doc_id, &named)),
            Act::Ungroup => push(actions, ungroup_action(doc_id, &named)),
            Act::AutoArrangeGroup => st.frame_tool = super::auto_group::start(snap, &ids),
            Act::AutoCopyGroup => st.frame_tool = super::auto_group::start_copies(snap, &ids),
            Act::MakePlainGroup => {
                if let Some(a) = super::auto_group::make_plain_action(snap, &ids) {
                    push(actions, a);
                }
            }
            Act::Order(to) => push(actions, reorder_action(doc_id, &named, to)),
            Act::ArrangeOnce => push(actions, arrange_once_action(snap)),
            Act::ZoomFit => st.fit_pending = true,
            Act::Zoom100 => {
                let at = st.canvas_rect.center();
                let f = PX_PER_MM_100 / st.view.px_per_mm;
                let mut v: CanvasView = st.view;
                v.zoom_about(at, f);
                st.view = v;
            }
            Act::Grid => st.show_grid = !st.show_grid,
            Act::Rulers => st.show_rulers = !st.show_rulers,
            Act::KeptWaste => st.show_kept_waste = !st.show_kept_waste,
            Act::MaterialColours => {
                st.show_material_colours = !st.show_material_colours;
                push(
                    actions,
                    Action::RememberMaterialColours(st.show_material_colours),
                );
            }
            Act::ObjectsPanel => st.panels.toggle(SidePanel::Objects),
            Act::SettingsPanel => {
                // An open tool card holds the panel open: hiding the
                // panel cancels the card.
                let shown = !st.panels.collapsed(SidePanel::Settings);
                if shown {
                    st.panel = None;
                    st.panels.card_open = false;
                }
                st.panels.set_collapsed(SidePanel::Settings, shown);
            }
        }
    }
}

/// Why Offset is dimmed, as the engine refuses: nothing selected (or
/// only objects that are gone), a test pattern, or a unit that is a
/// linked outline (an outline is never the source of another; a group
/// that holds its own outline is offset by its other objects).
fn offset_blocked(snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
    let units = snap.units_of(ids);
    let leaf_is = |l: u64, f: fn(&ObjView) -> bool| snap.object(l).is_some_and(f);
    // A unit that is an outline: an outline on its own, or a group of
    // nothing but outlines.
    let outline = |u: &u64| {
        let leaves = snap.leaves_of(*u);
        !leaves.is_empty() && leaves.iter().all(|l| leaf_is(*l, ObjView::is_outline))
    };
    let pattern = |u: &u64| {
        snap.leaves_of(*u)
            .iter()
            .any(|l| leaf_is(*l, ObjView::is_pattern))
    };
    if units.is_empty() {
        Some(OFFSET_SELECT)
    } else if units.iter().any(pattern) {
        Some(OFFSET_PATTERN)
    } else if units.iter().all(outline) {
        Some(OFFSET_ONLY_OUTLINES)
    } else if units.iter().any(outline) {
        Some(OFFSET_OUTLINE_AMONG)
    } else {
        None
    }
}

/// The card of the "Material colours" switch, in the ribbon and in
/// Settings.
pub const MATERIAL_COLOURS_CARD: &str = "Shows each step's shapes in the colour of the sheet it is made from, so a design made of several coloured sheets looks like the finished piece. Handy for multicolour designs. Turn it off when a fill hides shapes under it, or when a light sheet is hard to see on a light mat. Set a step's colour in the Object and Job panel, or in the Material list in Prepare; a step without one stays as it is. It never changes the job.";

/// Why "Material colours" is dimmed while "Pick what stays" is on.
pub const COLOURS_WHILE_PICKING: &str = "You are picking what stays, and a fill would hide what is kept and what is waste. Click a part or press Esc to end picking, and the colours come back.";

/// Why an action on the selection is dimmed with nothing selected.
pub const SELECT_FIRST: &str = "Select something first.";

/// Why Auto bridges is dimmed: nothing chosen is a stencil or a piece.
pub const NOTHING_TO_BRIDGE: &str =
    "Nothing to bridge here. Auto bridges works on stencils and on cut-out pieces.";

/// Why Offset is dimmed with nothing selected.
pub const OFFSET_SELECT: &str = "Select the objects to outline first.";
/// Why Offset is dimmed with only outlines selected.
pub const OFFSET_ONLY_OUTLINES: &str =
    "These are outlines already. Select the original and offset it again with a bigger distance.";
/// Why Offset is dimmed with an outline among other objects.
pub const OFFSET_OUTLINE_AMONG: &str = "An outline is part of the selection. Detach it first, or offset its original with a bigger distance.";
/// Why Offset is dimmed with a test pattern selected (the engine's reason).
pub const OFFSET_PATTERN: &str = "A test pattern cannot get an outline: it is always cut as it is. Select only your own designs to outline them.";

/// Why Copies is dimmed for an original with several of its outlines:
/// they are more than one object, and one group copies them all.
pub const COPIES_GROUP_FIRST: &str = "An original with several outlines is more than one object to copy. Group them first, then make copies of the group.";

/// Why Show kept and waste has nothing to show: no object, none that is cut,
/// or a step that draws with a pen. `None` when a job may be planned (a plan
/// that still fails says why on the canvas).
pub fn kept_waste_blocked(snap: &Snapshot) -> Option<&'static str> {
    if snap.objects.is_empty() {
        Some(
            "Nothing can be planned yet: import something first. Then this shows what you keep and what is waste.",
        )
    } else if !snap.objects.iter().any(|o| o.is_cut()) {
        if snap.objects.iter().any(|o| o.overflow) {
            Some(
                "Nothing can be planned yet: every object is hidden, skipped or does not fit its group's frame. Show an object, include it again, or make the frame bigger first.",
            )
        } else {
            Some(
                "Nothing can be planned yet: every object is hidden or skipped. Show an object or include it again first.",
            )
        }
    } else {
        super::cut::kept_why(snap)
    }
}

/// What Ungroup does with the objects `ids` (see `UngroupPlan`).
pub fn ungroup_plan(
    snap: &Snapshot,
    ids: &[u64],
) -> flatcraft_engine::commands::group::UngroupPlan {
    let units: Vec<flatcraft_core::document::ObjectId> = snap
        .units_of(ids)
        .into_iter()
        .map(flatcraft_core::document::ObjectId)
        .collect();
    flatcraft_engine::commands::group::UngroupPlan::of(&snap.tree, &units)
}

/// The card of Ungroup when it takes members out of their group.
pub const RELEASE_CARD: &str = "Take the picked members out of their group: they stay where they are and act on their own again. The rest of the group stays together. A group left with one member is no group.";

/// The `object.text_to_paths` of Convert to paths on `ids` (the
/// ribbon, the context menu, the Object menu, the Text section and the
/// section of a basic shape).
pub fn convert_to_paths_action(doc_id: u64, ids: &[u64]) -> Action {
    Action::run(doc_id, "object.text_to_paths", json!({ "ids": ids }))
}

/// The card of Convert to paths in the ribbon and the menus.
pub const CONVERT_CARD: &str = "Turns a text, handwriting or a shape into plain shapes. You can then edit them one by one, but no longer change the words or the shape's settings. Undo brings them back.";

/// Why Convert to paths is dimmed without a text, handwriting or a basic
/// shape.
pub const SELECT_A_TEXT: &str = "Select a text, handwriting or a shape first.";

/// Whether one of the objects `ids` (a group for all the objects in it)
/// is a text, handwriting or a basic shape, which Convert to paths makes
/// plain.
pub fn any_convertible(snap: &Snapshot, ids: &[u64]) -> bool {
    ids.iter()
        .flat_map(|id| snap.leaves_of(*id))
        .any(|l| snap.object(l).is_some_and(convertible))
}

fn convertible(o: &ObjView) -> bool {
    o.text.is_some() || o.handwriting.is_some() || o.basic_shape.is_some()
}

/// Why what makes plain shapes of the objects `ids` waits for their
/// handwriting: it is being written, or has words that are not written and
/// would go with it.
fn handwriting_waits(snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
    use super::inspector::handwriting::{APPLY_FIRST, CONVERT_WAITS};
    if written_now(snap, ids) {
        return Some(CONVERT_WAITS);
    }
    unwritten(snap, ids).then_some(APPLY_FIRST)
}

/// Whether one of `ids` (in groups too) is handwriting with changes that
/// are not written.
fn unwritten(snap: &Snapshot, ids: &[u64]) -> bool {
    let mut leaves = ids.iter().flat_map(|id| snap.leaves_of(*id));
    leaves.any(|l| snap.unwritten.contains(&l))
}

/// Whether one of `ids` (in groups too), or a linked copy of it, is written
/// by hand right now.
fn written_now(snap: &Snapshot, ids: &[u64]) -> bool {
    use super::handwriting::{Of, same};
    let mut leaves = ids.iter().flat_map(|id| snap.leaves_of(*id));
    leaves.any(|l| {
        let mut now = snap.written_now.iter();
        now.any(|now| same(snap, Of::Object(*now), Of::Object(l)))
    })
}

/// Whether a text, handwriting or basic shape among `ids` (in groups too) is a
/// projection, which `object.text_to_paths` refuses.
fn projected_convertible(snap: &Snapshot, ids: &[u64]) -> bool {
    ids.iter().flat_map(|id| snap.leaves_of(*id)).any(|l| {
        snap.object(l)
            .is_some_and(|o| o.projection.is_some() && convertible(o))
    })
}

/// Whether `ids` holds objects and every one of them (in groups too) is
/// a basic shape.
pub fn all_shapes(snap: &Snapshot, ids: &[u64]) -> bool {
    let mut leaves = ids.iter().flat_map(|id| snap.leaves_of(*id)).peekable();
    leaves.peek().is_some()
        && leaves.all(|l| snap.object(l).is_some_and(|o| o.basic_shape.is_some()))
}

/// Whether `ids` holds objects and every one of them (in groups too) is
/// a text.
pub fn all_texts(snap: &Snapshot, ids: &[u64]) -> bool {
    let mut leaves = ids.iter().flat_map(|id| snap.leaves_of(*id)).peekable();
    leaves.peek().is_some() && leaves.all(|l| snap.object(l).is_some_and(|o| o.text.is_some()))
}

/// Whether `ids` holds objects and every one of them (in groups too) is
/// handwriting.
pub fn all_handwriting(snap: &Snapshot, ids: &[u64]) -> bool {
    let mut leaves = ids.iter().flat_map(|id| snap.leaves_of(*id)).peekable();
    leaves.peek().is_some()
        && leaves.all(|l| snap.object(l).is_some_and(|o| o.handwriting.is_some()))
}

/// The `object.break_apart` of Break apart on `ids`.
pub fn break_apart_action(doc_id: u64, ids: &[u64]) -> Action {
    Action::run(doc_id, "object.break_apart", json!({ "ids": ids }))
}

/// The `object.split_by_colour` of Split by colour on `ids`.
pub fn split_by_colour_action(doc_id: u64, ids: &[u64]) -> Action {
    Action::run(doc_id, "object.split_by_colour", json!({ "ids": ids }))
}

/// The `object.group` of Group (the ribbon, the context menu, Cmd+G).
pub fn group_action(doc_id: u64, ids: &[u64]) -> Action {
    Action::run(doc_id, "object.group", json!({ "ids": ids }))
}

/// The `object.ungroup` of Ungroup (the ribbon, the context menu,
/// Shift+Cmd+G).
pub fn ungroup_action(doc_id: u64, ids: &[u64]) -> Action {
    Action::run(doc_id, "object.ungroup", json!({ "ids": ids }))
}

/// Why the order action `to` changes nothing for the objects `ids` (they
/// are already in front, or at the back), or `None` when it moves them.
/// The same rule as `object.reorder`.
pub fn order_refusal(snap: &Snapshot, ids: &[u64], to: ReorderTo) -> Option<&'static str> {
    use flatcraft_core::document::ObjectId;
    let order: Vec<ObjectId> = snap.objects.iter().map(|o| ObjectId(o.id)).collect();
    let leaves: Vec<ObjectId> = ids
        .iter()
        .flat_map(|id| snap.leaves_of(*id))
        .map(ObjectId)
        .collect();
    let moved = flatcraft_engine::commands::group::reordered(&order, &snap.tree, &leaves, to);
    (moved == order).then_some(to.refusal())
}

/// The `object.reorder` of the order actions (the ribbon, the context
/// menu, Cmd+] and Cmd+[).
pub fn reorder_action(doc_id: u64, ids: &[u64], to: ReorderTo) -> Action {
    Action::run(
        doc_id,
        "object.reorder",
        json!({ "ids": ids, "to": to.key() }),
    )
}

/// Why Arrange once cannot run when every selected object is hidden.
pub const ONLY_HIDDEN_SELECTED: &str = "The selected objects are hidden, so there is nothing to pack. Show them, or select nothing to pack every visible object.";

/// Why an action that needs the cutting area cannot run.
pub const NO_AREA: &str = "There is no cutting area yet. Pick a machine and a mat first.";

/// The one-click Arrange once, with the spacing, Fit and Allow turning of the
/// preferences.
pub fn arrange_once_action(snap: &Snapshot) -> Action {
    Action::run(
        snap.doc_id,
        "arrange.auto",
        json!({
            "spacing_mm": snap.auto_spacing_mm,
            "fit": match arrange::fit_why(snap) {
                Some(_) => Fit::Boxes.key(),
                None => snap.auto_fit.key(),
            },
            "allow_turning": snap.auto_turning,
        }),
    )
}

/// "5", "2.5" or "0.25": a number without trailing zeros.
pub fn trim_number(v: f64) -> String {
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

// ---------------------------------------------------------------- settings

/// The cards that name drag modifiers, from this system's table (see
/// [`super::help::drag_modifiers`]).
static HANDLE_CARD: LazyLock<String> =
    LazyLock::new(|| super::help::handle_card(super::help::Os::CURRENT));
static ROTATE_CARD: LazyLock<String> =
    LazyLock::new(|| super::help::rotate_card(super::help::Os::CURRENT));
static SELECT_CARD: LazyLock<String> =
    LazyLock::new(|| super::help::select_card(super::help::Os::CURRENT));
static LASSO_CARD: LazyLock<String> =
    LazyLock::new(|| super::help::lasso_card(super::help::Os::CURRENT));
static ANGLE_CARD: LazyLock<String> =
    LazyLock::new(|| super::help::angle_card(super::help::Os::CURRENT));
static SNAP_CARD: LazyLock<String> =
    LazyLock::new(|| super::help::snap_card(super::help::Os::CURRENT));

/// A setting or field that is not an action. Each has a hover card in
/// plain words, like the actions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    PositionX,
    PositionY,
    Width,
    Height,
    ScalePercent,
    Angle,
    KeepAspect,
    KeepAspectLinked,
    ScaleHandle,
    RotateZone,
    EachObject,
    SelectTool,
    LassoTool,
    Search,
    CutMode,
    Strokes,
    Speed,
    Force,
    Passes,
    ReverseAlternatePasses,
    Overcut,
    BladeOffset,
    CornerSpeed,
    Keep,
    Threshold,
    AutoThreshold,
    Invert,
    Despeckle,
    CornerThreshold,
    Smoothing,
    MinFeature,
    AutoMinFeature,
    KnifeCompensation,
    MirrorX,
    MirrorY,
    TrackEnhancingSupport,
    RegistrationMarks,
    AutoBlade,
    Calibrated,
    HiddenMat,
    TrackEnhancing,
    Backing,
    CutFromBack,
    OverrideSet,
    PresetName,
    Vendor,
    Model,
    Protocol,
    Dialect,
    Transport,
    UsbVendorId,
    UsbProductId,
    FileExtension,
    UnitsPerMm,
    ScaleX,
    ScaleY,
    SpeedRange,
    ForceRange,
    PassesRange,
    FlattenTolerance,
    FcValue,
    HostOffset,
    PivotThreshold,
    RingDirection,
    CornerMode,
    CornerOvershoot,
    MatName,
    MatKind,
    MatWidth,
    MatHeight,
    GridOriginX,
    GridOriginY,
    GridWidth,
    GridHeight,
    MatColour,
    MatColourHex,
    BladeDepthHint,
    MaterialGroup,
    MatTack,
    PresetTips,
    AddOverride,
    PresetNotes,
    WeedBox,
    WeedMargin,
    WeedPerObject,
    WeedLines,
    WeedSpacing,
    Snap,
    SnapTo,
    SnapGrid,
    SnapObjectCentres,
    SnapObjectEdges,
    SnapMatEdges,
    SnapEqualSpacing,
    SnapMatchingSizes,
    SnapDistance,
    ShapeHidden,
    ShapeReset,
    ShapesEdited,
    HpglForm,
    HpglSpeed,
}

impl Setting {
    pub const ALL: [Setting; 101] = [
        Setting::PositionX,
        Setting::PositionY,
        Setting::Width,
        Setting::Height,
        Setting::ScalePercent,
        Setting::Angle,
        Setting::KeepAspect,
        Setting::KeepAspectLinked,
        Setting::ScaleHandle,
        Setting::RotateZone,
        Setting::EachObject,
        Setting::SelectTool,
        Setting::LassoTool,
        Setting::Search,
        Setting::CutMode,
        Setting::Strokes,
        Setting::Speed,
        Setting::Force,
        Setting::Passes,
        Setting::ReverseAlternatePasses,
        Setting::Overcut,
        Setting::BladeOffset,
        Setting::CornerSpeed,
        Setting::Keep,
        Setting::Threshold,
        Setting::AutoThreshold,
        Setting::Invert,
        Setting::Despeckle,
        Setting::CornerThreshold,
        Setting::Smoothing,
        Setting::MinFeature,
        Setting::AutoMinFeature,
        Setting::KnifeCompensation,
        Setting::MirrorX,
        Setting::MirrorY,
        Setting::TrackEnhancingSupport,
        Setting::RegistrationMarks,
        Setting::AutoBlade,
        Setting::Calibrated,
        Setting::HiddenMat,
        Setting::TrackEnhancing,
        Setting::Backing,
        Setting::CutFromBack,
        Setting::OverrideSet,
        Setting::PresetName,
        Setting::Vendor,
        Setting::Model,
        Setting::Protocol,
        Setting::Dialect,
        Setting::Transport,
        Setting::UsbVendorId,
        Setting::UsbProductId,
        Setting::FileExtension,
        Setting::UnitsPerMm,
        Setting::ScaleX,
        Setting::ScaleY,
        Setting::SpeedRange,
        Setting::ForceRange,
        Setting::PassesRange,
        Setting::FlattenTolerance,
        Setting::FcValue,
        Setting::HostOffset,
        Setting::PivotThreshold,
        Setting::RingDirection,
        Setting::CornerMode,
        Setting::CornerOvershoot,
        Setting::MatName,
        Setting::MatKind,
        Setting::MatWidth,
        Setting::MatHeight,
        Setting::GridOriginX,
        Setting::GridOriginY,
        Setting::GridWidth,
        Setting::GridHeight,
        Setting::MatColour,
        Setting::MatColourHex,
        Setting::BladeDepthHint,
        Setting::MaterialGroup,
        Setting::MatTack,
        Setting::PresetTips,
        Setting::AddOverride,
        Setting::PresetNotes,
        Setting::WeedBox,
        Setting::WeedMargin,
        Setting::WeedPerObject,
        Setting::WeedLines,
        Setting::WeedSpacing,
        Setting::Snap,
        Setting::SnapTo,
        Setting::SnapGrid,
        Setting::SnapObjectCentres,
        Setting::SnapObjectEdges,
        Setting::SnapMatEdges,
        Setting::SnapEqualSpacing,
        Setting::SnapMatchingSizes,
        Setting::SnapDistance,
        Setting::ShapeHidden,
        Setting::ShapeReset,
        Setting::ShapesEdited,
        Setting::HpglForm,
        Setting::HpglSpeed,
    ];

    /// The kind of number a field of this setting holds, for the
    /// calculation hint on its card; `None` when it is no number field.
    pub fn number_kind(self) -> Option<flatcraft_core::numexpr::Kind> {
        use Setting::*;
        use flatcraft_core::numexpr::Kind;
        Some(match self {
            PositionX | PositionY | Width | Height | BladeOffset | Overcut | MinFeature
            | FlattenTolerance | HostOffset | MatWidth | MatHeight | GridOriginX | GridOriginY
            | GridWidth | GridHeight | WeedMargin | WeedSpacing | CornerOvershoot => Kind::Length,
            Angle | CornerThreshold | PivotThreshold => Kind::Angle,
            ScalePercent => Kind::Percent,
            Speed | Force | Passes | Threshold | Despeckle | Smoothing | UnitsPerMm | ScaleX
            | ScaleY | SpeedRange | ForceRange | PassesRange | FcValue => Kind::Plain,
            _ => return None,
        })
    }

    /// The text of its hover card: what it does, when to change it, and
    /// any term explained.
    pub fn card(self) -> &'static str {
        match self {
            Setting::PositionX => {
                "How far the left edge of the selection is from the 0 of the grid printed on the mat, in millimetres. Type a number to move the selection there. It counts when you leave the field (Tab, Enter or a click elsewhere); Esc puts the old value back."
            }
            Setting::PositionY => {
                "How far the top edge of the selection is from the 0 of the grid printed on the mat, in millimetres (down is more). Type a number to move the selection there. It counts when you leave the field (Tab, Enter or a click elsewhere); Esc puts the old value back."
            }
            Setting::Width => {
                "The width of the selection in millimetres. The top-left corner stays where it is. Type a number, then press Tab or Enter or click elsewhere. Esc puts the old value back."
            }
            Setting::Height => {
                "The height of the selection in millimetres. The top-left corner stays where it is. Type a number, then press Tab or Enter or click elsewhere. Esc puts the old value back."
            }
            Setting::ScalePercent => {
                "Scale the selection: 200 makes it twice as big, 50 half as big. The top-left corner stays where it is. Type a number, then press Tab or Enter or click elsewhere. With Each object on, every object grows or shrinks from its own top-left corner."
            }
            Setting::KeepAspect => {
                "The lock on the bracket beside W and H. Click the lock or the bracket. Closed: width and height change together, so the shape does not get squashed, in the fields and with the handles on the mat. Open: change one without the other. Hold Shift while you drag a handle to get the opposite for that drag."
            }
            Setting::KeepAspectLinked => {
                "The lock on the bracket beside W and H. Click the lock or the bracket. Closed: width and height change together, so the shape does not get squashed, in the fields and with the handles on the mat. Open: change one without the other. Hold Shift while you drag a handle to get the opposite for that drag. Linked copies share one shape: stretching one stretches every copy along its own sides, so a copy turned by 90 degrees stretches the other way on the mat. Unlink copies first if they should not follow."
            }
            Setting::ScaleHandle => HANDLE_CARD.as_str(),
            Setting::RotateZone => ROTATE_CARD.as_str(),
            Setting::SelectTool => SELECT_CARD.as_str(),
            Setting::LassoTool => LASSO_CARD.as_str(),
            Setting::Angle => ANGLE_CARD.as_str(),
            Setting::EachObject => {
                "Separate shapes (on): the Rotate and Mirror buttons and the % field work on each selected object, the % field from its own top-left corner and the others about its own centre. One dashed frame (off): the selection moves as one piece, like Voltron. A group always counts as one object and turns about its own centre. The Angle field sets the angle of each object on its own, and a group turns as one piece to its own angle. Turning by hand on the mat always turns the selection as one piece."
            }
            Setting::Search => {
                "Type a few letters of what you want to do, then pick it from the list or press Enter."
            }
            Setting::CutMode => {
                "Which lines the knife or the pen follows. Object outlines goes around every shape you see, holes included. All lines follows every line as drawn. Merged outline welds overlapping objects into one piece (they need the same Keep choice, and the weld belongs to the object furthest back). Visible outline leaves out what objects in front cover, so a shared edge is done once. Hover a choice in the list to read more."
            }
            Setting::Strokes => {
                "How a drawn line (a stroke) is cut. Centre line cuts along its middle. Outline cuts around its thickness. Auto picks one for each line."
            }
            Setting::Speed => {
                "How fast the blade moves. Slower cuts are cleaner in thick or delicate material."
            }
            Setting::Force => {
                "How hard the blade presses. Too little and the cut does not go through; too much and it cuts into the backing sheet."
            }
            Setting::Passes => {
                "How often the plotter cuts each line. Thick material may need 2 or 3 passes."
            }
            Setting::ReverseAlternatePasses => {
                "Cuts every second pass the other way round, which can help with thick or fibrous material. With it on, closed shapes lift the blade between passes, because the blade cannot turn around while it is down. With it off, closed shapes are cut in one go, round and round without lifting."
            }
            Setting::Overcut => {
                "Overcut: the blade cuts a little past the start, so the shape closes cleanly and the piece comes off the mat."
            }
            Setting::BladeOffset => {
                "Blade offset: the tip of a drag blade trails behind the centre of the holder by this much. With Host compensation FlatCraft steers around corners to make up for it."
            }
            Setting::CornerSpeed => {
                "FlatCraft slows down before sharp corners and tight curves and speeds up again after them, so the trailing tip of a drag blade has more time to turn. It is meant for small text, stars and other shapes with many corners. Careful cutting takes longer. It never goes faster than the speed you set, and at the plotter's lowest speed there is nothing left to slow down. A pen always draws at one speed."
            }
            Setting::Keep => {
                "What you keep after cutting, so the blade starts and turns only in the waste, the part you throw away. Pieces keeps the cut shapes, like stickers you peel off the sheet. Stencil keeps the sheet with the holes, like a stencil you paint through: the shapes fall out. Both keeps both sides: the shapes and the sheet around them, like a puzzle you cut but take apart later. The blade never starts or overshoots there, it only turns on the spot. The sheet is shared, so other objects on it keep both sides too. A stencil with a cut frame around it uses Pieces: Stencil is for shapes cut out of a sheet that stays. Where objects meet, kept wins. Turn on Show kept and waste in View to see it on the mat. Not sure? The pipette button next to it lets you click the part that stays, right on the mat."
            }
            Setting::Threshold => {
                "Tracing turns the picture into black and white first. Pixels darker than this become cut shapes."
            }
            Setting::AutoThreshold => {
                "Let FlatCraft pick the threshold: it counts the dark and the light pixels and splits them where they separate best (this is called Otsu's method). A good start for most pictures."
            }
            Setting::Invert => "Cut the light parts instead of the dark ones.",
            Setting::Despeckle => {
                "Specks smaller than this area are dropped, so dust and noise in the picture are not cut."
            }
            Setting::CornerThreshold => {
                "How sharp a turn must be to stay a corner, in degrees. A smaller value keeps more corners; a bigger value gives rounder shapes."
            }
            Setting::Smoothing => {
                "How much the traced lines are smoothed. 0 follows the pixels, 10 gives the smoothest curves."
            }
            Setting::MinFeature => {
                "Shapes thinner than this are dropped, because the blade cannot cut such thin parts cleanly. They would tear or stay stuck."
            }
            Setting::AutoMinFeature => {
                "Let FlatCraft pick it: the smallest shape the blade of your plotter cuts cleanly."
            }
            Setting::KnifeCompensation => {
                "Who steers the blade around corners. Firmware lets the plotter do it, Host lets FlatCraft do it, None cuts the plain lines."
            }
            Setting::MirrorX => {
                "Flips the x axis: x runs from the far edge of the mat instead of the near one, and on a roll from the far edge of the roll width on the Job card. Turn it on only when this plotter counts x the other way round (without it, its cuts come out mirrored left to right). The Cameo 2 leaves it off. Not sure? Cut a small F and look at it from the front of the cutter. Upside down, but readable when you turn it: change where the roll comes from, in Machines. Backwards: change Mirror x."
            }
            Setting::MirrorY => {
                "Flips the y axis: y runs from the far end of the mat instead of the start, and on a roll from the end of the part your design uses of the roll you set on the Job card. Turn it on only when this plotter counts y the other way round (without it, its cuts come out upside down). The Cameo 2 leaves it off. Not sure? Cut a small F and look at it from the front of the cutter. Upside down, but readable when you turn it: change where the roll comes from, in Machines. Backwards: change Mirror x."
            }
            Setting::TrackEnhancingSupport => {
                "Steady feed: says whether this plotter has track enhancing, a mode for the feed rollers (the rubber wheels that move the mat or sheet) that is meant to help long or heavy material run straight. A material can only use it when this is on."
            }
            Setting::RegistrationMarks => {
                "Says whether this plotter can find registration marks: small printed marks near the corners of a sheet that the plotter's light sensor looks for, so it can cut around a picture you printed. FlatCraft does not use registration marks yet, so this changes nothing today."
            }
            Setting::AutoBlade => {
                "Says whether this plotter sets the blade depth by itself (an auto blade). Without one, like on the Cameo 2, you turn the blade cap by hand to set the depth. FlatCraft does not use this yet, so this changes nothing today."
            }
            Setting::Calibrated => {
                "Turn this on once you know the grid values above match this mat exactly. While it is off, FlatCraft keeps every cut 5 mm inside the printed grid, to be safe."
            }
            Setting::HiddenMat => {
                "Hides this built-in mat from the mat lists, so you only see the mats you own. Untick it to bring the mat back. A mat in use cannot be hidden: that is a mat an open document cuts on, or the mat new documents start on."
            }
            Setting::TrackEnhancing => {
                "Steady feed turns on track enhancing for this material: a mode for the feed rollers (the rubber wheels that move the mat or sheet) that is meant to help long or heavy material run straight. It only works when the plotter's own Steady feed box is on too."
            }
            Setting::Backing => {
                "The material sits on a backing sheet, like vinyl. Small loose parts stay on it until you lift them with transfer tape. Vinyl, sticker paper and masking film sit on a backing sheet; copy paper and cardstock do not, so there the middle of a stencil's O falls out."
            }
            Setting::CutFromBack => {
                "The material is cut from the back: it lies face down on the mat, like iron-on vinyl with its shiny carrier side down. Its cut must be mirrored (flipped left to right) so the design reads right once it is ironed on. With this on, the Prepare workspace asks how to mirror the cut. It mirrors nothing by itself, and the Layout canvas stays the right way round."
            }
            Setting::PresetName => {
                "The name this preset shows in the lists, so you can find it again. It does not change the cut."
            }
            Setting::Vendor => {
                "Who makes this plotter, for your own reference. It does not change the cut."
            }
            Setting::Model => {
                "The model name of this plotter, for your own reference. It does not change the cut."
            }
            Setting::Protocol => {
                "The command language the plotter understands. GPGL is the language of Silhouette plotters, and the only one FlatCraft speaks to a plotter. An HPGL preset writes HPGL into a file. An export preset speaks none: it writes an SVG or DXF file that Cricut Design Space, Silhouette Studio or ScanNCut can open, and it cuts there."
            }
            Setting::HpglForm => {
                "How the HPGL file is laid out. Plain is what most cutters read. With pen select adds SP1 at the start and SP0 at the end, for cutters that wait for a tool. One command per line puts every command on its own line, for cheap cutters that mix up long lines."
            }
            Setting::HpglSpeed => {
                "Send speed (VS) puts a speed into the file. The number is in your cutter's own unit (cm/s or mm/s, see its manual), 1 to 1000. Off, the cutter uses the speed on its panel."
            }
            Setting::Dialect => {
                "Which family of GPGL this plotter speaks. Cameo 1 and 2 share one; the Cameo 3 has its own, with a mat code and a tool number in its commands; the Cameo 4 line (also the Cameo 5, the Pro MK-II and the Portrait 3 and 4) has another one with its own values. Pick the one of your machine: the wrong one sends commands it does not understand."
            }
            Setting::Transport => {
                "How jobs reach the plotter. USB sends them down the cable: the plotter must be plugged in and switched on, and FlatCraft finds it by the USB ids below. File writes each job into a folder as files, so you can look at it or send it yourself."
            }
            Setting::UsbVendorId => {
                "The number a USB device uses to say who made it (the vendor id), in hex. The Cameo 2 uses 0x0B4D. Change it only for another plotter model."
            }
            Setting::UsbProductId => {
                "The number a USB device uses to say which model it is (the product id), in hex. The Cameo 2 uses 0x112B. Change it only for another plotter model."
            }
            Setting::FileExtension => {
                "The ending of the job file names File Output writes, for example gpgl. The readable listing gets .txt added after it."
            }
            Setting::UnitsPerMm => {
                "How many plotter steps make one millimetre. The Cameo 2 uses 20. Change it only for another plotter model. For small size errors, use Scale x and Scale y."
            }
            Setting::ScaleX => {
                "Stretches every cut along x (across the carriage) by this factor: 1 is true size, 1.01 is 1 % longer. Change it when a measured test cut is a little too long or too short that way."
            }
            Setting::ScaleY => {
                "Stretches every cut along y (the direction the mat feeds) by this factor: 1 is true size, 1.01 is 1 % longer. Change it when a measured test cut is a little too long or too short that way."
            }
            Setting::SpeedRange => {
                "The lowest or highest speed this plotter accepts. A material or job asking for a speed outside it is refused. The Cameo 2 takes 1 to 10."
            }
            Setting::ForceRange => {
                "The lowest or highest force this plotter accepts. A material or job asking for a force outside it is refused. The Cameo 2 takes 1 to 33."
            }
            Setting::PassesRange => {
                "The fewest or most passes this plotter allows. A material or job asking for a number outside it is refused. The Cameo 2 allows 1 to 20."
            }
            Setting::FlattenTolerance => {
                "Curves are cut as many short straight lines. This is how far those lines may stray from the true curve, in millimetres. Smaller is smoother but sends more points. Filled shapes thinner than this are not cut."
            }
            Setting::FcValue => {
                "The number FlatCraft sends to the plotter (the FC command) so its firmware steers the blade around corners. 18 is the usual value for the standard blade; 0 turns it off. FlatCraft accepts 0 to 99, and a stored 100 stays."
            }
            Setting::HostOffset => {
                "How far the blade tip trails behind the centre of the holder, in millimetres, for Host compensation (FlatCraft steers the blade itself). FlatCraft steers with this value. The simulator uses the blade offset, your real blade; when the two differ, the job says so."
            }
            Setting::PivotThreshold => {
                "For Host compensation: at a corner that turns more than this many degrees, the blade swivels before the next line. 0 swivels at every corner. The Fast cut strategy uses at least 0.5 degrees."
            }
            Setting::RingDirection => {
                "Which way round the blade cuts closed shapes (rings, like a circle or the outline of a letter), as you see them on the canvas: counter-clockwise (against the hands of a clock) or clockwise. A drag blade trails behind its holder, so cutting every ring the same way gives the same kind of corner everywhere. Counter-clockwise is the usual choice. Change it only when test cuts come out cleaner the other way. It only changes the order of the points, never the shape."
            }
            Setting::CornerMode => {
                "What the blade does at a sharp corner when FlatCraft steers it (Host knife compensation). Turn in place (an arc, also called swivel): the blade stays down and turns on the spot around the corner point. Fine for vinyl and thin paper. Lift and overshoot: the blade cuts a little past the corner, lifts, and starts the next line fresh. Thick or dense material like heavy card holds a buried blade so tight that it turns badly, and this gives cleaner corners there. FlatCraft only overshoots where the extra cut lands in the waste, and curves are never lifted. With Firmware compensation the plotter handles corners itself, so this changes nothing there."
            }
            Setting::CornerOvershoot => {
                "For Lift and overshoot: how far the blade cuts past a sharp corner before it lifts, in millimetres. The overshoot is the small extra cut beyond the corner; it makes sure the corner is cut through. 0.1 mm is the usual value. It always lands in the waste."
            }
            Setting::MatName => "The name this mat shows in the mat lists.",
            Setting::MatKind => {
                "Mat is a sticky cutting mat with a printed grid. No mat is material fed in on its own; FlatCraft then cuts it in bands from front to back, so the rollers never pull it back by more than a band."
            }
            Setting::MatWidth => {
                "The real width of the whole mat or sheet, edge to edge, in millimetres. Measure it with a ruler."
            }
            Setting::MatHeight => {
                "The real length of the whole mat or sheet, edge to edge, in millimetres. Measure it with a ruler."
            }
            Setting::GridOriginX => {
                "Where the printed grid starts on the mat, from its left edge, in millimetres. FlatCraft's 0,0 is the grid's 0,0, so a wrong value moves every cut."
            }
            Setting::GridOriginY => {
                "Where the printed grid starts on the mat, from its top edge, in millimetres. FlatCraft's 0,0 is the grid's 0,0, so a wrong value moves every cut."
            }
            Setting::GridWidth => {
                "The width of the printed grid, in millimetres. Cuts stay inside the grid, 5 mm inside while the mat is not calibrated."
            }
            Setting::GridHeight => {
                "The height of the printed grid, in millimetres. Cuts stay inside the grid, 5 mm inside while the mat is not calibrated."
            }
            Setting::MatColour => {
                "The colour FlatCraft paints this mat in on screen, so it looks like yours. Use default follows the mat colour from Settings > Appearance, which differs for the light and the dark theme. Pick Custom when this mat has its own look, for example a green cutting mat. It does not change the cut."
            }
            Setting::MatColourHex => {
                "The mat colour as a hex code, like #336699: two digits each for red, green and blue. Type one to change the colour. Dimmed while the mat uses the default colour."
            }
            Setting::BladeDepthHint => {
                "A note on how far to set a manual blade for this material, for example 3. The job settings show it as a reminder; FlatCraft does not send it to the plotter."
            }
            Setting::WeedBox => {
                "Weeding means peeling away the vinyl you do not need, so only your design stays on the backing. The weed box is a rectangle cut around the whole design: the waste outside it stays on the sheet for the next job, and the waste inside comes off in one go. Turn it on for stickers, decals and iron-on vinyl."
            }
            Setting::WeedMargin => {
                "How far the weed box stays from the design, in millimetres. A few millimetres give you an edge to grab when you start peeling. It is at least 1 mm, so the box never touches the design. It also sets how far the weed lines reach past the design, even with the box off."
            }
            Setting::WeedPerObject => {
                "One weed box around each object instead of one around everything. Handy when the objects lie far apart: each one is weeded on its own and less waste is lifted. Boxes that would overlap, touch another object or come closer than 5 mm to each other become one box, so no thin strip is left between two cuts. A group counts as one object and gets one box."
            }
            Setting::WeedLines => {
                "Weed lines are straight cuts through the waste, so a big area of waste comes off in strips instead of one sheet that tears and sticks to itself. Lines run across the waste around your design, up to the weed box margin; with one box per object, only inside the boxes. They stop more than 1 mm before every cut of the design and never cut inside a shape: letters keep their insides, weed those by hand. Horizontal lines run across the mat, vertical lines along it, and Both makes a grid."
            }
            Setting::WeedSpacing => {
                "The distance between weed lines, in millimetres. Smaller gives smaller strips that are easier to peel, but more cutting. 20 mm suits most vinyl."
            }
            Setting::Snap => SNAP_CARD.as_str(),
            Setting::SnapTo => {
                "Pick what Snap lines things up with: the grid, the centres or edges of other objects, equal gaps, equal sizes and the edges of the cutting area."
            }
            Setting::SnapGrid => {
                "Lines the edges and the middle of what you drag up with the grid printed on the mat, every 10 mm. Good for placing things by the numbers on your real mat. Zoomed far out, the grid lines sit too close to pull, so zoom in to snap to them."
            }
            Setting::SnapObjectCentres => {
                "Lines what you drag up with the middle of other objects, across or down. Good for centring a tag under a title."
            }
            Setting::SnapObjectEdges => {
                "Lines what you drag up with the edges of other objects: left, right, top and bottom. Good for rows of stickers that start on one line."
            }
            Setting::SnapMatEdges => {
                "Lines what you drag up with the edges of the cutting area, the part of the mat the blade can reach."
            }
            Setting::SnapEqualSpacing => {
                "When you move something into a row or a column, it stops where the gap to its neighbour is as wide as a gap that is already there, or right in the middle between two neighbours. Small marks show the equal gaps and their width in mm. Good for a row of tags with the same space between them."
            }
            Setting::SnapMatchingSizes => {
                "When you resize, the side you drag stops where the width or the height is the same as another object's. Small marks show both sizes. Good for making a set of labels the same size by hand."
            }
            Setting::SnapDistance => {
                "How close, in screen pixels, a dragged edge or centre has to come to a line before it snaps onto it. Pixels on the screen, not millimetres, so it feels the same at every zoom. Bigger catches sooner, smaller lets you place closer to a line without snapping. 8 is the default."
            }
            Setting::ShapeHidden => super::inspector::shape::HIDDEN_CARD,
            Setting::ShapeReset => super::inspector::shape::RESET_CARD,
            Setting::ShapesEdited => super::inspector::shape::SHAPES_EDITED_CARD,
            Setting::MaterialGroup => {
                "Where this material shows in the material picker: Vinyl, Iron-on, Paper and card, or Film and other. Whether the cut is mirrored comes from Cut from the back, not from the group."
            }
            Setting::MatTack => {
                "The mat this material likes. Tack is how sticky the cutting mat is: light for thin paper and vellum, so it comes off without tearing; standard for vinyl and most card; strong for heavy card and stiff sheets that would shift. Only a recommendation: FlatCraft shows it and never sends it."
            }
            Setting::PresetTips => {
                "Tips that come with this built-in material: which side goes up, and how to weed. A preset made from it keeps them. Write your own experience in the notes below."
            }
            Setting::PresetNotes => {
                "Your own notes on this preset: what worked, what to watch out for. The job settings show them whenever this preset is picked. On a built-in preset they are kept in your own settings folder, so the preset itself stays as it ships. Agents can read them but never change them."
            }
            Setting::AddOverride => {
                "Pick a plotter to give this material its own speed, force, passes, overcut or corner mode on that plotter only. Everything you leave alone keeps the material's value."
            }
            Setting::OverrideSet => {
                "Tick this to use a different value with this one plotter. While it is ticked, the value next to it counts for that plotter; untick it and the material's own value applies again."
            }
        }
    }
}

// ---------------------------------------------------------------- tool cards

/// The hover cards of the fields of the tool cards (see
/// `inspector::tool_card`), in plain words for beginners. A command's
/// parameter is keyed by the command id and the parameter's path; a
/// window-only field by its card and its own id. The label, the unit and
/// the range come from the engine (`commands::meta` and the schema).
pub const FIELD_CARDS: &[(&str, &str, &str)] = &[
    (
        "object.move",
        "dx_mm",
        "How far the selection moves to the right. A minus number moves it to the left. With Copy on, each copy sits this far from the one before.",
    ),
    (
        "object.move",
        "dy_mm",
        "How far the selection moves down. A minus number moves it up. With Copy on, each copy sits this far from the one before.",
    ),
    (
        "object.duplicate",
        "offset_mm[0]",
        "How far each copy sits to the right of the one before. A minus number puts it to the left.",
    ),
    (
        "object.duplicate",
        "offset_mm[1]",
        "How far each copy sits below the one before. A minus number puts it above.",
    ),
    (
        "object.duplicate",
        "count",
        "How many copies to add of each object. Copy 2 sits two offsets away, copy 3 three, like footprints in the sand.",
    ),
    (
        "move_copy",
        "copy",
        "On: the originals stay where they are and copies are added, each one offset further. Off: the selection itself moves.",
    ),
    (
        "object.rotate",
        "degrees",
        "How far to turn. A positive angle turns clockwise, like the hands of a clock; a minus angle turns the other way.",
    ),
    (
        "object.rotate",
        "about",
        "As one group: the selection turns about its common centre, like Voltron, so the layout turns with it. Each about its own centre: every object spins where it is. OK also sets the Each object switch on the ribbon.",
    ),
    (
        "object.copies",
        "count",
        "How many copies to add next to the original.",
    ),
    (
        "object.copies",
        "layout.grid.columns",
        "How many cells sit side by side in each row. The original is the top-left cell.",
    ),
    (
        "pattern.rectangular",
        "rows",
        "How many rows of cells. Columns times rows is the whole pattern, the original included.",
    ),
    (
        "object.copies",
        "gap_x_mm",
        "The gap between two neighbours side by side, from edge to edge. 0 makes them touch. It starts with \"Distance between objects\" in Settings.",
    ),
    (
        "object.copies",
        "gap_y_mm",
        "The gap between two rows, from edge to edge. 0 makes them touch. It starts with \"Distance between objects\" in Settings.",
    ),
    (
        "object.copies",
        "linked",
        "One design, many bodies, like the Clone Army: the copies share the source, the cut options, the keep mode and the scale. Each keeps its own place, rotation and mirror.",
    ),
    (
        "object.circular_copies",
        "count",
        "How many objects sit around the circle, the original included. 12 makes the numbers on a clock.",
    ),
    (
        "object.circular_copies",
        "total_deg",
        "How far around the circle the copies spread. Only a full turn (360 deg) shares them out evenly. A smaller angle puts the last copy at the end of the arc.",
    ),
    (
        "pattern.circular",
        "own_centre",
        "What the circle turns about: the centre of the selection, or a point you type in Centre X and Centre Y.",
    ),
    (
        "object.circular_copies",
        "center_mm[0]",
        "Where the centre of the circle is, measured from the left edge of the mat's printed grid.",
    ),
    (
        "object.circular_copies",
        "center_mm[1]",
        "Where the centre of the circle is, measured down from the top edge of the mat's printed grid.",
    ),
    (
        "object.circular_copies",
        "rotate_copies",
        "On: each copy turns with the circle, like the spokes of a wheel. Off: they all keep the original's angle.",
    ),
    (
        "object.circular_copies",
        "linked",
        "The copies share the source, the cut options, the keep mode and the scale with their original. Each keeps its own place, rotation and mirror.",
    ),
    (
        "object.offset",
        "distance_mm",
        "How far the outline sits from the edge of the original. 2 to 3 mm makes a good sticker border.",
    ),
    (
        super::offset_card::LINES,
        super::offset_card::THICKNESS,
        "How wide the line gets, from edge to edge. 1.5 mm suits handwriting. The preview shows when loops close.",
    ),
    (
        "object.offset",
        "side",
        "Where the new outline goes. Outside: around the outside, a bit bigger: a sticker border or a backing piece. Inside: inside the edge, a bit smaller: thinner letters or an inset. Thin parts can disappear. Both sides: two cuts, one outside and one inside: a band that follows the edge, like a frame.",
    ),
    (
        "object.offset",
        "corners",
        "Round turns corners into smooth arcs, kind to the blade and easy to peel. Sharp keeps them pointed like the original; a very sharp tip is cut off flat so it does not shoot out. Round is the safe bet for stickers.",
    ),
    (
        "object.offset",
        "ends",
        "How the thick line looks where the line ends. Round ends like a felt pen, Square goes past the end with corners, Flat stops exactly where the line stops.",
    ),
    (
        "object.offset",
        "fill_holes",
        "Ignores the holes of the original, like the middle of an O, so the outline goes only around the outside. Keep it on for stickers that peel off in one piece.",
    ),
    (
        "object.offset",
        "one_outline",
        "One outline around everything selected instead of one per object. Pieces closer than twice the distance merge into one shape. Use it for a design made of several pieces that should become one sticker. Together we stand.",
    ),
    (
        "object.offset",
        "cut_original",
        "Off: only the outline is cut, and the original shows greyed out as a guide. On: the original is cut too, inside its outline. Later a pen can draw the original while the blade cuts the outline; for now the blade cuts both.",
    ),
    (
        "arrange.auto",
        "spacing_mm",
        "The gap left between packed objects, and between them and the objects that stay. 0 lets them touch. A pinned Arrange once uses it too. It starts with \"Distance between objects\" in Settings.",
    ),
    (
        "arrange.auto",
        "fit",
        "What counts when the objects are packed: the boxes around them, or their real outlines. A pinned Arrange once uses it too.",
    ),
    (
        "arrange.auto",
        "allow_turning",
        "Lets Arrange once turn objects by 90 degrees when that saves material. Leave it off for material with a direction: wood grain, glitter, brushed metal, or patterned or printed vinyl, where a turned piece would look different from its neighbours.",
    ),
    (
        "object.auto_bridges",
        "width_mm",
        "How wide each new bridge is. Wider holds better, narrower hides better. 2 mm suits paper and card.",
    ),
    (
        "object.auto_bridges",
        "direction",
        "Which way the bridges run. Shortest takes the shortest way across the cut. Horizontal and Vertical run straight across or down, through the middle of each part, for a tidy stencil look.",
    ),
    (
        "object.auto_bridges",
        "per_island",
        "How many bridges hold each part that would fall out. 1 is enough to keep it. 2 (on opposite sides) keeps it flat and steady when you paint over the stencil.",
    ),
    (
        "object.auto_bridges",
        "join_pieces",
        "Treats separate pieces as parts to hold too: every piece but the largest gets bridged to the rest, so cut-out letters come off the mat as one word. Starts on when every selected object is kept as Pieces.",
    ),
    (
        "object.auto_bridges",
        "replace",
        "Deletes the bridges Auto bridges made before on these objects and puts the new ones in their place. Bridges you drew or changed by hand always stay. Turn it off to add the new ones next to the old.",
    ),
    (
        "group.auto_arrange",
        "layout",
        "Pack tight fits the objects like Tetris and saves the most material. Grid puts them in rows, like text, for a tidy look.",
    ),
    (
        "group.auto_arrange",
        "across",
        "Where each row sits in the frame: at the left, in the middle, at the right, or spread from edge to edge. With Spread the last of several rows starts at the left, like the last line of a paragraph. A single row of two or more objects is spread too.",
    ),
    (
        "group.auto_arrange",
        "down",
        "Where the rows sit in the frame: at the top, in the middle, at the bottom, or spread from top to bottom (a single row stays at the top). Inside a row the objects line up the same way: at the top, in the middle or at the bottom. With Spread they line up at the top.",
    ),
    (
        "group.auto_arrange",
        "spacing_mm",
        "The gap between the objects, and from other objects on the mat when Arrange around others is on. 0 lets them touch. A new group starts with \"Distance between objects\" in Settings, a group you already have keeps its own.",
    ),
    (
        "group.auto_arrange",
        "fit",
        "What counts when the objects are packed: the boxes around them, or their real outlines.",
    ),
    (
        "group.auto_arrange",
        "allow_turning",
        "Lets the group turn objects by 90 degrees when that fits more of them. Switch it off for material with a direction, like wood grain, a pattern or holographic vinyl.",
    ),
    (
        "group.auto_arrange",
        "around_others",
        "On: the objects keep clear of everything else on the mat. Off: they ignore it, for example to sit on top of a base shape.",
    ),
];

/// The hover card of the tool card field `key` of `owner` (a command id,
/// or a card's own id for a window-only field).
pub fn field_card(owner: &str, key: &str) -> Option<&'static str> {
    FIELD_CARDS
        .iter()
        .find(|(o, k, _)| *o == owner && *k == key)
        .map(|(_, _, c)| *c)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_ids_are_the_preference_ids() {
        let ids: Vec<&str> = TOOLS.iter().map(|t| t.id).collect();
        assert_eq!(ids, flatcraft_engine::prefs::RIBBON_PIN_IDS);
        for id in flatcraft_engine::prefs::default_ribbon_pins() {
            assert!(by_id(&id).is_some(), "{id}");
        }
    }

    #[test]
    fn the_mirror_cards_name_the_jobs_roll() {
        // On a roll the far edge is the job's roll, not the preset's
        // medium (hpgl.md section 2).
        for s in [Setting::MirrorX, Setting::MirrorY] {
            let card = s.card();
            assert!(card.contains("roll"), "{card}");
            assert!(card.contains("Job card"), "{card}");
        }
    }

    #[test]
    fn convert_to_paths_has_its_own_icon() {
        // A folded ribbon shows icons only: Convert to paths must not look
        // like the Text tool.
        let icon = |id: &str| by_id(id).unwrap().icon;
        assert_ne!(icon("convert_to_paths"), icon("text"));
    }

    #[test]
    fn every_action_group_and_setting_has_an_icon_and_a_plain_card() {
        let plain = |s: &str, what: &str| {
            assert!(!s.trim().is_empty(), "{what} has no card text");
            assert!(!s.contains('\u{2014}'), "{what} has an em-dash");
            assert!(s.ends_with(['.', '!']), "{what}: full sentences");
            // The size limits do not always count from the blade offset a
            // person sees.
            assert!(!s.contains("times the blade offset"), "{what}");
            assert!(!s.contains("half the blade offset"), "{what}");
        };
        for g in GROUPS {
            plain(g.description, g.title);
            assert!(!g.icon.svg().is_empty());
            assert!(
                g.id.tools().count() > 0 || g.id == GroupId::Size,
                "{}",
                g.title
            );
        }
        // Every group has an icon of its own: no other group and no
        // action uses it (Arrange shares its icon with the one-click Auto
        // arrange, its namesake).
        for g in GROUPS {
            let others = GROUPS.iter().filter(|o| o.icon == g.icon).count();
            assert_eq!(others, 1, "{}", g.title);
            let actions: Vec<&str> = TOOLS
                .iter()
                .filter(|t| t.icon == g.icon && t.act != Act::ArrangeOnce)
                .map(|t| t.id)
                .collect();
            assert!(actions.is_empty(), "{}: {actions:?}", g.title);
        }
        for t in TOOLS {
            plain(t.description, t.id);
            assert!(!t.icon.svg().is_empty());
            assert!(!t.title.contains('\u{2014}'));
        }
        for s in Setting::ALL {
            plain(s.card(), &format!("{s:?}"));
        }
        plain(
            super::super::line_style::CUT_LENGTH_CARD,
            "the cut length card",
        );
        let thin = super::super::cutview::too_thin(0.125);
        plain(&thin, "a faint object");
        assert!(thin.contains("thinner than 0.12 mm, too"), "{thin}");
    }

    #[test]
    fn align_pins_carry_their_option_in_icon_and_title() {
        for mode in [M::Left, M::Centre, M::Right, M::Top, M::Middle, M::Bottom] {
            let sel = by_act(Act::Align(mode, Selection));
            let area = by_act(Act::Align(mode, Area));
            assert_eq!(sel.title, area.title);
            assert_ne!(sel.icon, area.icon, "{mode:?}");
            assert_eq!(area.icon.framed_from(), Some(sel.icon));
            assert_ne!(sel.full_title(), area.full_title());
            assert!(area.full_title().ends_with("· cutting area"));
            assert!(area.id.ends_with(".area") && sel.id.ends_with(".selection"));
        }
    }

    #[test]
    fn every_action_icon_has_a_colour_role() {
        let icons = TOOLS
            .iter()
            .map(|t| t.icon)
            .chain(GROUPS.iter().map(|g| g.icon))
            .chain([
                Icon::EachObject,
                Icon::AsGroup,
                Icon::Pointer,
                Icon::Lasso,
                Icon::Magnet,
            ]);
        for icon in icons {
            let (paper, accent) = icon_roles(icon).unwrap_or_else(|| panic!("{icon:?}"));
            assert!(!accent.is_empty(), "{icon:?} has no accent part");
            let n = super::super::icons::children(icon.framed_from().unwrap_or(icon)).len();
            for i in paper.iter().chain(accent) {
                assert!(*i < n, "{icon:?} has no child {i}");
            }
            assert!(
                paper.iter().all(|p| !accent.contains(p)),
                "{icon:?}: a child is paper and accent"
            );
        }
    }

    #[test]
    fn shortcuts_name_actions_of_the_table() {
        for s in super::super::help::SHORTCUTS.iter() {
            if let Some(id) = s.tool {
                let t = by_id(id).unwrap_or_else(|| panic!("{id}"));
                assert_eq!(t.shortcut(), s.prepare, "{id}");
            }
        }
        assert_eq!(by_act(Act::Import).shortcut(), Some(PrepareKey::Import));
        assert_eq!(
            by_act(Act::Duplicate).shortcut(),
            Some(PrepareKey::Duplicate)
        );
        assert_eq!(by_act(Act::Delete).shortcut(), Some(PrepareKey::Delete));
        assert_eq!(by_act(Act::Trace).shortcut(), None);
    }

    #[test]
    fn every_name_is_unique() {
        let mut names: Vec<String> = Vec::new();
        for t in TOOLS {
            names.push(t.button_name());
            // The rows of the two Align options never show at once.
            if t.option() != Some(AlignTo::Area) {
                names.push(t.row_name());
            }
            names.push(format!("Pin {}", t.pin_label()));
        }
        let mut sorted = names.clone();
        sorted.sort();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len(), "{names:?}");
        assert_eq!(
            by_act(Act::ArrangeOncePanel).button_name(),
            "Arrange once..."
        );
        assert_eq!(by_act(Act::ArrangeOnce).button_name(), "Arrange once");
    }

    #[test]
    fn the_shape_rows_are_titled_and_drawn_as_their_kinds() {
        for k in BasicKind::ALL {
            let t = by_act(Act::Shape(k));
            assert_eq!(t.title, k.name());
            assert_eq!(t.id, format!("shape.{}", k.key()));
            assert_eq!(t.icon, super::super::shape_tool::icon(k));
            assert_eq!(t.command(), Some("object.add_basic_shape"));
        }
    }

    #[test]
    fn numbers_lose_their_trailing_zeros() {
        assert_eq!(trim_number(5.0), "5");
        assert_eq!(trim_number(2.5), "2.5");
        assert_eq!(trim_number(0.25), "0.25");
    }
}
