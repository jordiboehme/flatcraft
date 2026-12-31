//! The import report and the reasons a job has nothing to cut.
//!
//! Each [`Issue`] has a stable [`Code`], a [`Severity`], the objects it is
//! about, a plain message (the text the window shows) and its fixes: ready
//! to run registry commands with their arguments. The window's buttons run
//! exactly these commands, and agents get the same issues in the results of
//! `object.import`, `object.import_svg`, `document.check` and
//! `job.preview`. Every fix is idempotent (absolute sizes, positions and
//! settings), so running it again after the document changed does no harm.
//!
//! The thresholds live here only ([`min_feature_mm`], [`gap_limit_mm`]), so
//! a later tuning of the minimum feature size changes every check at once.

use flatcraft_core::document::{
    CutMode, CutOptions, HiddenIssue, KeepMode, ObjectId, StepId, Tool,
};
use flatcraft_import::ImportWarning;
use flatcraft_import::dxf::LeftOut;
use kurbo::{BezPath, PathEl, Point, Rect, Shape};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use std::sync::Arc;

use crate::cutgeom::{self, CLOSE_TOLERANCE_MM, CutPiece, PieceFacts};
use crate::job::{JobInput, JobObject};
use crate::start::{Largest, Oversize};

/// What an issue is about. The names are stable: agents match on them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Code {
    /// Shapes that are not closed, so they are cut as lines and nothing
    /// comes out: filled paths cut as lines, and outlines with a small gap.
    OpenPaths,
    /// Strokes cut around both edges that are thinner than the minimum
    /// feature size: the strip between the two cuts tears.
    Hairline,
    /// Closed shapes smaller than the minimum feature size.
    BelowMinFeature,
    /// Filled paths without area (or thinner than the cut tolerance) that
    /// the cut mode "object outlines" cuts nothing of.
    FillIgnored,
    /// Filled shapes thinner than the knife's narrowest feature (half the
    /// blade offset): the cut drops them.
    ThinSlivers,
    /// The object fits the cutting area but does not lie inside it.
    OutsideArea,
    /// The object is larger than the cutting area.
    LargerThanArea,
    /// All that is cut is together larger than the roll, where only the size
    /// counts and not the place ([`crate::start::only_size_counts`]).
    JobTooLarge,
    /// Text whose font is not installed: it was not drawn, so not cut.
    MissingFont,
    /// Clip paths or masks were ignored; the full shapes are cut.
    ClipIgnored,
    /// Embedded images were skipped; only vector paths are cut.
    ImagesSkipped,
    /// Dashed strokes whose pattern cannot be cut, so they are cut as
    /// whole lines.
    DashesUnusable,
    /// Parts of a DXF drawing that are not cut: texts, dimensions, points,
    /// what the drawing hides and more. One issue for each kind.
    PartsLeftOut,
    /// The object has no visible paths.
    NoPaths,
    /// Tracing found no shape.
    NothingTraced,
    /// The image was traced at a lower resolution.
    TraceDownscaled,
    /// The dpi in the image file was not plausible and was ignored.
    DpiIgnored,
    /// The trace dropped shapes below the minimum feature size.
    ShapesDropped,
    /// Nothing to send: the document has no objects.
    EmptyDocument,
    /// Nothing to send: these objects are hidden.
    Hidden,
    /// Nothing to send: these objects are skipped.
    Skipped,
    /// Nothing to send: these test patterns were cut on their own already
    /// (Send selected only), so the job leaves them out until they are put
    /// back.
    CutAlone,
    /// Nothing to send: every cut path is shorter than half a plotter step.
    TooSmall,
    /// Parts of an object that fall out on a material without a backing
    /// sheet (paper, cardstock): the middle of an O in a Stencil object, a
    /// dot inside a ring in a Pieces object. A warning that never blocks
    /// the cut.
    FloatingIslands,
    /// Strokes the stroke mode Auto cuts once, along their middle, though
    /// they are wide enough to show as a band. A hint (info).
    StrokesCutOnce,
    /// Two objects closer than the minimum feature size, not overlapping:
    /// the strip between them is too thin to cut cleanly or to weed. A
    /// warning that never blocks: close objects can be the design.
    ObjectsClose,
    /// Two objects that overlap: the knife cuts through both. A hint only
    /// (info): overlapping objects can be the design.
    ObjectsOverlap,
    /// Pairs of objects in one top-level group that are close or overlap
    /// (letters as separate objects, tight kerning): one hint (info) for
    /// the whole group instead of one per pair.
    GroupObjectsClose,
    /// Parts of a merged outline that meet only along a strip thinner than
    /// the knife's narrowest feature: the strip is not cut, so they come
    /// out as separate pieces. Information only.
    WeldSplit,
    /// A linked outline that nothing is left of (its original became too
    /// thin for the distance), so the original is not cut either.
    OffsetVanished,
    /// Parts of the originals that have no outline, because they are
    /// thinner than twice the distance. Information only.
    OffsetPartsLost,
    /// The band of a two-sided outline is narrower than the blade cuts
    /// cleanly. Information only.
    OffsetBandThin,
    /// Shapes inside an object whose edits make their lines cross, or move
    /// a hole out of its shape, where the file did not: the cut gives
    /// extra pieces.
    ShapesCross,
    /// Shapes inside an object that are hidden, so not cut. Information
    /// only.
    ShapesHidden,
    /// Members of an Auto-arrange group that do not fit its frame: they
    /// wait under it and are not cut. One issue per group.
    AutoArrangeOverflow,
    /// Copies of an Auto-copy group that do not fit its frame (with a set
    /// count): they wait under it and are not cut. One issue per group.
    AutoCopyOverflow,
    /// A bridge narrower than the blade cuts cleanly. Information only.
    BridgeThin,
    /// A bridge that crosses no waste, so it holds nothing. Information
    /// only.
    BridgeUnused,
    /// A line style whose cuts are shorter than the blade cuts cleanly:
    /// they are cut at the minimum dash length.
    DashTooShort,
    /// A line with a style that has so many dashes that it is cut whole.
    TooManyDashes,
    /// Per-line styles of an object in Merged or Visible outline, which
    /// cut only the object's own style. Information only.
    LineStylesUnused,
    /// Lines that are None in every step, so they are never cut.
    LinesCutNowhere,
    /// Handwriting that is cut itself in a step with a blade: it is made
    /// for a pen. One for all of them in a step. Information only.
    HandwritingBlade,
    /// What is cut lies on an earlier cut the person ticked, or too near to
    /// one. Also when a ticked job has no outline: then nobody knows.
    OnEarlierCut,
    /// Points of a shape that are no number or farther away than any design
    /// reaches: they have no place, so it cannot be cut as drawn.
    PointsLeftOut,
}

impl Code {
    /// Every code, in the order the tool description lists them.
    pub const ALL: [Code; 45] = [
        Code::OpenPaths,
        Code::Hairline,
        Code::BelowMinFeature,
        Code::FillIgnored,
        Code::ThinSlivers,
        Code::OutsideArea,
        Code::LargerThanArea,
        Code::JobTooLarge,
        Code::MissingFont,
        Code::ClipIgnored,
        Code::ImagesSkipped,
        Code::DashesUnusable,
        Code::PartsLeftOut,
        Code::NoPaths,
        Code::NothingTraced,
        Code::TraceDownscaled,
        Code::DpiIgnored,
        Code::ShapesDropped,
        Code::EmptyDocument,
        Code::Hidden,
        Code::Skipped,
        Code::CutAlone,
        Code::TooSmall,
        Code::FloatingIslands,
        Code::StrokesCutOnce,
        Code::ObjectsClose,
        Code::ObjectsOverlap,
        Code::GroupObjectsClose,
        Code::WeldSplit,
        Code::OffsetVanished,
        Code::OffsetPartsLost,
        Code::OffsetBandThin,
        Code::ShapesCross,
        Code::ShapesHidden,
        Code::AutoArrangeOverflow,
        Code::AutoCopyOverflow,
        Code::BridgeThin,
        Code::BridgeUnused,
        Code::DashTooShort,
        Code::TooManyDashes,
        Code::LineStylesUnused,
        Code::LinesCutNowhere,
        Code::HandwritingBlade,
        Code::OnEarlierCut,
        Code::PointsLeftOut,
    ];

    /// The code as agents see it, like `open_paths`.
    pub fn as_str(self) -> &'static str {
        match self {
            Code::OpenPaths => "open_paths",
            Code::Hairline => "hairline",
            Code::BelowMinFeature => "below_min_feature",
            Code::FillIgnored => "fill_ignored",
            Code::ThinSlivers => "thin_slivers",
            Code::OutsideArea => "outside_area",
            Code::LargerThanArea => "larger_than_area",
            Code::JobTooLarge => "job_too_large",
            Code::MissingFont => "missing_font",
            Code::ClipIgnored => "clip_ignored",
            Code::ImagesSkipped => "images_skipped",
            Code::DashesUnusable => "dashes_unusable",
            Code::PartsLeftOut => "parts_left_out",
            Code::NoPaths => "no_paths",
            Code::NothingTraced => "nothing_traced",
            Code::TraceDownscaled => "trace_downscaled",
            Code::DpiIgnored => "dpi_ignored",
            Code::ShapesDropped => "shapes_dropped",
            Code::EmptyDocument => "empty_document",
            Code::Hidden => "hidden",
            Code::Skipped => "skipped",
            Code::CutAlone => "cut_alone",
            Code::TooSmall => "too_small",
            Code::FloatingIslands => "floating_islands",
            Code::StrokesCutOnce => "strokes_cut_once",
            Code::ObjectsClose => "objects_close",
            Code::ObjectsOverlap => "objects_overlap",
            Code::GroupObjectsClose => "group_objects_close",
            Code::WeldSplit => "weld_split",
            Code::OffsetVanished => "offset_vanished",
            Code::OffsetPartsLost => "offset_parts_lost",
            Code::OffsetBandThin => "offset_band_thin",
            Code::ShapesCross => "shapes_cross",
            Code::ShapesHidden => "shapes_hidden",
            Code::AutoArrangeOverflow => "auto_arrange_overflow",
            Code::AutoCopyOverflow => "auto_copy_overflow",
            Code::BridgeThin => "bridge_thin",
            Code::BridgeUnused => "bridge_unused",
            Code::DashTooShort => "dash_too_short",
            Code::TooManyDashes => "too_many_dashes",
            Code::LineStylesUnused => "line_styles_unused",
            Code::LinesCutNowhere => "lines_cut_nowhere",
            Code::HandwritingBlade => "handwriting_blade",
            Code::OnEarlierCut => "on_earlier_cut",
            Code::PointsLeftOut => "points_left_out",
        }
    }

    /// A short name for people, for the title of a hover card.
    pub fn title(self) -> &'static str {
        match self {
            Code::OpenPaths => "Open shapes",
            Code::Hairline => "Thin double cuts",
            Code::BelowMinFeature => "Tiny shapes",
            Code::FillIgnored => "Fills that are not cut",
            Code::ThinSlivers => "Slivers too thin to cut",
            Code::OutsideArea => "Off the mat",
            Code::LargerThanArea => "Bigger than the mat",
            Code::JobTooLarge => "Too large for the roll",
            Code::MissingFont => "Missing font",
            Code::ClipIgnored => "Clip or mask ignored",
            Code::ImagesSkipped => "Pictures skipped",
            Code::DashesUnusable => "Dashes FlatCraft cannot cut",
            Code::PartsLeftOut => "Parts left out",
            Code::NoPaths => "No paths",
            Code::NothingTraced => "Nothing traced",
            Code::TraceDownscaled => "Traced at a lower resolution",
            Code::DpiIgnored => "Odd dpi ignored",
            Code::ShapesDropped => "Specks dropped",
            Code::EmptyDocument => "Empty document",
            Code::Hidden => "Hidden objects",
            Code::Skipped => "Skipped objects",
            Code::CutAlone => "Test cut done",
            Code::TooSmall => "Too tiny to cut",
            Code::FloatingIslands => "Parts that fall out",
            Code::StrokesCutOnce => "Strokes cut once",
            Code::ObjectsClose => "Objects nearly touching",
            Code::ObjectsOverlap => "Objects overlap",
            Code::GroupObjectsClose => "Close objects in a group",
            Code::WeldSplit => "Merged outline in pieces",
            Code::OffsetVanished => "Outline is empty",
            Code::OffsetPartsLost => "Parts without an outline",
            Code::OffsetBandThin => "Thin band",
            Code::ShapesCross => "Shapes cross",
            Code::ShapesHidden => "Hidden shapes",
            Code::AutoArrangeOverflow => "Objects don't fit",
            Code::AutoCopyOverflow => "Copies don't fit",
            Code::BridgeThin => "Thin bridge",
            Code::BridgeUnused => "Bridge does nothing",
            Code::DashTooShort => "Dashes too short",
            Code::TooManyDashes => "Too many dashes",
            Code::LineStylesUnused => "Line styles not used",
            Code::LinesCutNowhere => "Lines cut in no step",
            Code::HandwritingBlade => "Handwriting under a blade",
            Code::OnEarlierCut => "On an earlier cut",
            Code::PointsLeftOut => "Broken points",
        }
    }

    /// True if the import commands find it in the file itself, so
    /// `document.check` cannot see it again later.
    pub fn import_only(self) -> bool {
        matches!(
            self,
            Code::MissingFont
                | Code::ClipIgnored
                | Code::ImagesSkipped
                | Code::DashesUnusable
                | Code::PartsLeftOut
                | Code::NoPaths
                | Code::NothingTraced
                | Code::TraceDownscaled
                | Code::DpiIgnored
                | Code::ShapesDropped
        )
    }

    /// How far a person may hide the hint. What stops a cut, and what is
    /// left out of it, never. Every code is listed, so a new one picks.
    pub fn hiding(self) -> Hiding {
        match self {
            Code::StrokesCutOnce
            | Code::ObjectsOverlap
            | Code::GroupObjectsClose
            | Code::WeldSplit
            | Code::OffsetBandThin => Hiding::Everywhere,
            // `ObjectsClose` is a warning: the blade may tear the strip.
            Code::OpenPaths
            | Code::Hairline
            | Code::BelowMinFeature
            | Code::FloatingIslands
            | Code::ObjectsClose
            | Code::ShapesCross
            | Code::BridgeThin
            | Code::BridgeUnused
            | Code::DashTooShort
            | Code::LineStylesUnused
            | Code::HandwritingBlade => Hiding::InProject,
            // It stops the cut.
            Code::OutsideArea
            | Code::LargerThanArea
            | Code::JobTooLarge
            | Code::EmptyDocument
            | Code::TooSmall
            // Something is left out of the cut. Thin slivers also counts
            // strips that are cut, under the same code.
            | Code::FillIgnored
            | Code::ThinSlivers
            | Code::Hidden
            | Code::Skipped
            | Code::CutAlone
            | Code::OffsetVanished
            | Code::OffsetPartsLost
            | Code::ShapesHidden
            | Code::TooManyDashes
            | Code::AutoArrangeOverflow
            | Code::AutoCopyOverflow
            | Code::LinesCutNowhere
            | Code::PointsLeftOut
            // It ruins the cut, and it is about what is ticked now, not
            // about the project.
            | Code::OnEarlierCut
            // Only an import says it, and its card has a Dismiss.
            | Code::MissingFont
            | Code::ClipIgnored
            | Code::ImagesSkipped
            | Code::DashesUnusable
            | Code::PartsLeftOut
            | Code::NoPaths
            | Code::NothingTraced
            | Code::TraceDownscaled
            | Code::DpiIgnored
            | Code::ShapesDropped => Hiding::Never,
        }
    }

    /// True for a hint about two objects, hidden as a pair
    /// (`Document::ignored_pairs`).
    pub fn about_a_pair(self) -> bool {
        matches!(self, Code::ObjectsClose | Code::ObjectsOverlap)
    }

    /// True for a hint about how its objects lie to each other: hidden for
    /// a and b, and for b and c, it still shows for a and c. Every other
    /// hint is true for each of its objects alone.
    fn between_objects(self) -> bool {
        self.about_a_pair() || self == Code::GroupObjectsClose
    }

    /// True for a kind of hint the person may switch off everywhere.
    pub fn good_to_know(self) -> bool {
        self.hiding() == Hiding::Everywhere
    }
}

/// How far a person may hide a hint about the design.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hiding {
    /// Never.
    Never,
    /// In one project, for the objects it is about.
    InProject,
    /// In one project, and its whole kind everywhere in the settings.
    Everywhere,
}

/// How bad an issue is. `error`: the job cannot be cut like this.
/// `warning`: it cuts, but probably not as the person wants. `info`: worth
/// knowing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// One fix: a registry command with its arguments. The window's button
/// runs exactly this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fix {
    /// The button text, like "Move onto the mat".
    pub label: String,
    /// What the fix does, for the button's hover card.
    pub description: String,
    /// The registry command, like `object.move`.
    pub command: String,
    /// Its arguments, ready to pass as `params`.
    pub args: Value,
}

/// One line of a report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub code: Code,
    pub severity: Severity,
    /// The person hid it in this project. It is still true: the window
    /// leaves it out, agents see it marked. Written only when true.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// The objects it is about (empty for the document as a whole).
    pub object_ids: Vec<u64>,
    /// How many paths or shapes it is about (0 when it does not count).
    pub paths: usize,
    /// What is wrong, in plain words: the text the window shows.
    pub message: String,
    /// What to do about it, in plain words; with no fix, how to fix it by
    /// hand.
    pub hint: String,
    /// Ready-to-run fixes; empty when there is no automatic fix.
    pub fixes: Vec<Fix>,
}

impl Issue {
    /// True if the person may hide this issue in the project (the window's
    /// X): not an error, and nothing that is left out of the cut.
    pub fn can_hide(&self) -> bool {
        self.severity != Severity::Error
            && !self.object_ids.is_empty()
            && self.code.hiding() != Hiding::Never
            && !self.is_only_in_the_cut()
    }

    /// True for a pair that is far enough apart in the design and not in the
    /// cut ([`crossing_in_the_cut`]).
    fn is_only_in_the_cut(&self) -> bool {
        self.fixes.iter().any(|f| f.command == SET_MIRROR)
    }

    /// True if the hints `input` hides cover this issue.
    fn is_hidden_in(&self, input: &JobInput) -> bool {
        let code = self.code.as_str();
        if let ([a, b], true) = (self.object_ids.as_slice(), self.code.about_a_pair()) {
            let pair = flatcraft_core::document::IgnoredPair::new(code, *a, *b);
            return input.ignored_pairs.contains(&pair);
        }
        let mut same = input.hidden_issues.iter().filter(|h| h.code == code);
        let names = |h: &HiddenIssue, id: &u64| h.ids.contains(&ObjectId(*id));
        if self.code.between_objects() {
            return same.any(|h| self.object_ids.iter().all(|id| names(h, id)));
        }
        let same: Vec<&HiddenIssue> = same.collect();
        self.object_ids
            .iter()
            .all(|id| same.iter().any(|h| names(h, id)))
    }
}

/// Marks the issues the person hid. They stay in the report, without the
/// fix that hides them.
fn mark_hidden(input: &JobInput, issues: &mut [Issue]) {
    for i in issues {
        i.hidden = i.can_hide() && (i.hidden || i.is_hidden_in(input));
        if i.hidden {
            i.fixes
                .retain(|f| ![IGNORE_ISSUE, IGNORE_GROUP_HINT].contains(&f.command.as_str()));
        }
    }
}

/// Hides `hint` of the kind `code` in `list`, or shows it again. A list
/// that covers it already does not change.
pub(crate) fn hide_issue(list: &mut Vec<HiddenIssue>, code: Code, hint: HiddenIssue, hide: bool) {
    let all_of =
        |h: &HiddenIssue| h.code == hint.code && hint.ids.iter().all(|i| h.ids.contains(i));
    if !hide {
        // An entry for exactly these objects is the hint: it alone goes,
        // and what was hidden earlier about some of them stays hidden.
        if let Some(i) = list.iter().position(|h| *h == hint) {
            list.remove(i);
        } else if code.between_objects() {
            list.retain(|h| !all_of(h));
        } else {
            for h in list.iter_mut().filter(|h| h.code == hint.code) {
                h.ids.retain(|id| !hint.ids.contains(id));
            }
            list.retain(|h| !h.ids.is_empty());
        }
    } else if !list.iter().any(all_of) {
        list.push(hint);
        list.sort();
    }
}

/// The command that sets how the cut is mirrored.
const SET_MIRROR: &str = "job.set_mirror";

/// The commands that hide a hint.
const IGNORE_ISSUE: &str = "document.ignore_issue";
const IGNORE_GROUP_HINT: &str = "document.ignore_group_hint";

/// The report of an import or a check: how many shapes the objects cut
/// and what is worth knowing about them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    /// Cut shapes (closed or open lines) of the objects, as the job cuts them.
    pub shapes: usize,
    pub issues: Vec<Issue>,
}

impl Report {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// Adds another report's shapes and issues.
    pub fn extend(&mut self, other: Report) {
        self.shapes += other.shapes;
        self.issues.extend(other.issues);
    }
}

/// Issues as JSON, for command results.
pub fn issues_json(issues: &[Issue]) -> Value {
    serde_json::to_value(issues).unwrap_or(Value::Null)
}

// ---------------------------------------------------------------- thresholds

// "Blade offset" below is the one the size limits count from
// (`PlotterProfile::limit_offset_mm`), not always the one the blade really
// trails by.

/// The smallest shape the knife cuts cleanly, mm: the tracer's default
/// minimum feature size for this blade offset. Every size check of the
/// report uses it.
pub fn min_feature_mm(limit_offset_mm: f64) -> f64 {
    flatcraft_import::trace::MIN_FEATURE_BLADE_OFFSETS * good_offset(limit_offset_mm)
}

/// The narrowest filled shape the knife cuts, mm: half the blade offset.
/// Both edges of a thinner strip lie inside the blade's own swing, so the
/// cut cannot follow them; the cut geometry drops such slivers. Every
/// width limit follows from the blade offset like this one and
/// [`min_feature_mm`].
pub fn min_width_mm(limit_offset_mm: f64) -> f64 {
    if limit_offset_mm == 0.0 {
        // No blade (a pen): nothing swings, so only shapes thinner than
        // the flatten tolerance are left out.
        return PEN_MIN_WIDTH_MM;
    }
    MIN_WIDTH_BLADE_OFFSETS * good_offset(limit_offset_mm)
}

/// The shortest dash the knife cuts cleanly, mm: 4 times the blade
/// offset (0.2 mm for a pen). A shorter cut of a line style is made this
/// long when it is cut, so this is the length `dash_too_short` checks
/// against and its fix sets.
pub fn min_dash_mm(limit_offset_mm: f64) -> f64 {
    cutgeom::dashes::min_dash_mm(min_width_mm(limit_offset_mm))
}

/// [`min_width_mm`] for a blade offset of exactly 0 (a pen): the default
/// flatten tolerance.
pub const PEN_MIN_WIDTH_MM: f64 = 0.01;

/// [`min_width_mm`] in blade offsets.
pub const MIN_WIDTH_BLADE_OFFSETS: f64 = 0.5;

/// The blade offset, or the default 0.25 mm for a broken value (negative or
/// not finite; 0, a pen, is handled where it matters, see
/// [`min_width_mm`]).
fn good_offset(limit_offset_mm: f64) -> f64 {
    if limit_offset_mm.is_finite() && limit_offset_mm > 0.0 {
        limit_offset_mm
    } else {
        0.25
    }
}

/// An open outline whose ends are closer than this (and farther apart than
/// the join tolerance) has a gap: the piece hangs on a thin bridge.
pub fn gap_limit_mm(min_feature: f64) -> f64 {
    min_feature
}

/// A stroke at least this wide shows as a band of colour, mm: the stroke
/// mode Auto outlined strokes from here until its default threshold rose
/// to the minimum feature size. One cut once along its middle loses its
/// width, so the report says so (`strokes_cut_once`).
pub const WIDE_STROKE_MM: f64 = 0.5;

/// Margin a "Scale to fit" leaves inside the cutting area, mm, so the
/// stroke outlines (measured to 0.01 mm) never touch over its edge.
const FIT_MARGIN_MM: f64 = 0.05;

/// A shape scaled up to the minimum feature size gets this much more, so
/// rounding never leaves it just below.
const SCALE_UP_SLACK: f64 = 1.02;

// ---------------------------------------------------------------- text

/// A length for a message: "254 mm", "1.5 mm", "0.25 mm".
pub fn mm(v: f64) -> String {
    let text = if v.abs() >= 10.0 {
        format!("{v:.0}")
    } else if v.abs() >= 1.0 {
        format!("{v:.1}")
    } else {
        format!("{v:.2}")
    };
    let text = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        text
    };
    format!("{text} mm")
}

/// "1 shape" or "3 shapes".
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

pub(crate) fn quoted(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    format!("'{name}'")
}

/// "'a'", "'a' and 'b'", "'a', 'b' and 'c'", "'a', 'b' and 3 more". Equal
/// names are listed once with their count: "'Ellipse 1' (330) and 'Star'".
pub(crate) fn names(list: &[&str]) -> String {
    let mut counted: Vec<(String, usize)> = Vec::new();
    for name in list {
        let name = quoted(name);
        match counted.iter_mut().find(|(n, _)| *n == name) {
            Some((_, count)) => *count += 1,
            None => counted.push((name, 1)),
        }
    }
    let q: Vec<String> = counted
        .iter()
        .map(|(name, count)| {
            if *count > 1 {
                format!("{name} ({count})")
            } else {
                name.clone()
            }
        })
        .collect();
    match q.len() {
        0 => String::new(),
        1 => q[0].clone(),
        2 | 3 => format!("{} and {}", q[..q.len() - 1].join(", "), q[q.len() - 1]),
        n => format!("{} and {} more", q[..2].join(", "), n - 2),
    }
}

/// "A sentence." from a lower-case phrase.
fn sentence(text: &str) -> String {
    let mut c = text.chars();
    let mut out: String = match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    };
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

fn ids_value(ids: &[u64]) -> Value {
    Value::Array(ids.iter().map(|i| (*i).into()).collect())
}

// ---------------------------------------------------------------- import-time issues

/// How much it matters that parts of a DXF drawing are not cut, and what to
/// do about it.
fn left_out_hint(what: LeftOut) -> (Severity, &'static str) {
    match what {
        LeftOut::Text => (
            Severity::Warning,
            "Turn the text into lines in your drawing app and import the file again, or write it here with Text.",
        ),
        LeftOut::Dimension => (
            Severity::Info,
            "Dimensions and their arrows only explain a drawing. If you want to cut them, turn them into lines in your drawing app and import the file again.",
        ),
        LeftOut::Hatch => (
            Severity::Info,
            "The lines that fill an area are not cut, only the lines around it. If those are missing, draw them in your drawing app and import the file again.",
        ),
        LeftOut::Picture => (
            Severity::Info,
            "Pictures inside a DXF are not traced. Import the picture file on its own to trace it into outlines.",
        ),
        LeftOut::Solid3d => (
            Severity::Warning,
            "FlatCraft cuts only flat lines. Save a flat view of the part as DXF in your CAD app and import that.",
        ),
        LeftOut::Point => (
            Severity::Info,
            "A point has no length, so there is nothing to cut. If you need the mark, draw a small circle or a cross there.",
        ),
        LeftOut::Hidden => (
            Severity::Info,
            "The drawing hides these parts, most often on a layer that is switched off or frozen. If you want to cut them, show them in your drawing app, save the file and reload it here.",
        ),
        LeftOut::Other => (
            Severity::Warning,
            "FlatCraft does not know these parts, or they have no lines of their own. Turn them into lines or polylines in your drawing app and import the file again.",
        ),
    }
}

/// The issues an SVG import found in the file itself. Their messages are
/// the import warnings (`warning_text`), as sentences.
pub fn svg_issues(id: ObjectId, name: &str, warnings: &[ImportWarning]) -> Vec<Issue> {
    warnings
        .iter()
        .map(|w| {
            let text = sentence(&crate::commands::object::warning_text(w));
            let message = match w {
                ImportWarning::DashesUnusable { .. } | ImportWarning::LeftOut { .. } => format!("{}: {text}", quoted(name)),
                _ => text,
            };
            let (code, severity, paths, hint) = match w {
                ImportWarning::TextSkipped => (
                    Code::MissingFont,
                    Severity::Warning,
                    0,
                    "Install the font, restart FlatCraft and reload the file, or turn the text into paths in your drawing app (in Inkscape: Path, Object to Path) and import it again.",
                ),
                ImportWarning::ClipOrMaskIgnored { count } => (
                    Code::ClipIgnored,
                    Severity::Info,
                    *count,
                    "A clip or mask only hides part of a shape on screen; the knife does not know about it. Apply the clip in your drawing app (in Inkscape: Path, Intersection) if only the visible part should be cut.",
                ),
                ImportWarning::ImagesSkipped { count } => (
                    Code::ImagesSkipped,
                    Severity::Info,
                    *count,
                    "Pictures inside an SVG are not traced. Import the picture file on its own to trace it into outlines.",
                ),
                ImportWarning::DashesUnusable { count } => (
                    Code::DashesUnusable,
                    Severity::Warning,
                    *count,
                    "Give each dash and gap 0.1 to 100 mm, with at most 16 lengths, in your drawing app, or pick a line style here.",
                ),
                ImportWarning::LeftOut { what, count } => {
                    let (severity, hint) = left_out_hint(*what);
                    (Code::PartsLeftOut, severity, *count, hint)
                }
                ImportWarning::NoPaths => (
                    Code::NoPaths,
                    Severity::Warning,
                    0,
                    "Check that the file has visible shapes (not only text without its font or pictures).",
                ),
            };
            Issue {
                code,
                severity,
                hidden: false,
                object_ids: vec![id.0],
                paths,
                message,
                hint: hint.into(),
                fixes: Vec::new(),
            }
        })
        .collect()
}

/// The issue of a pasted text whose font `family` is not installed: the
/// text is set in IBM Plex Sans instead.
pub(crate) fn missing_font_issue(id: ObjectId, family: &str) -> Issue {
    Issue {
        code: Code::MissingFont,
        severity: Severity::Warning,
        hidden: false,
        object_ids: vec![id.0],
        paths: 0,
        message: format!(
            "The copied text used {family}, which is not installed on this computer."
        ),
        hint: "FlatCraft set it in IBM Plex Sans at the same size. Install the font and pick it under Font, or keep Plex.".into(),
        fixes: Vec::new(),
    }
}

/// One finding of a trace (`code` is one of `nothing_traced`,
/// `trace_downscaled`, `dpi_ignored` and `shapes_dropped`) with the
/// trace warning `text` as its message.
pub fn trace_issue(id: ObjectId, code: Code, paths: usize, text: &str) -> Issue {
    let (severity, hint) = match code {
        Code::NothingTraced => (
            Severity::Warning,
            "Open Trace and try another threshold, or invert to cut the light parts.",
        ),
        Code::TraceDownscaled => (
            Severity::Info,
            "Fine details may be a little softer. Use a smaller image if they matter.",
        ),
        Code::DpiIgnored => (
            Severity::Info,
            "Check the size on the mat. Open Trace and set the dpi if it is wrong.",
        ),
        _ => (
            Severity::Info,
            "They would tear rather than cut. Open Trace and lower the minimum feature size to keep them.",
        ),
    };
    Issue {
        code,
        severity,
        hidden: false,
        object_ids: vec![id.0],
        paths,
        message: sentence(text),
        hint: hint.into(),
        fixes: Vec::new(),
    }
}

// ---------------------------------------------------------------- geometry checks

/// The measured shapes of one object.
#[derive(Debug, Clone, Default)]
struct Shapes {
    total: usize,
    /// Open shapes that should be closed (see `Code::OpenPaths`), and how
    /// many of them have a gap (object outlines do not close those).
    open: usize,
    gaps: usize,
    /// Closed shapes and the larger side of the smallest one.
    closed: usize,
    smallest: Option<f64>,
    small: usize,
    /// Strokes cut around both edges below the minimum feature size, with
    /// the thinnest and widest such stroke.
    hairline: usize,
    hairline_widths: (f64, f64),
    /// Filled paths that give nothing to cut.
    no_area: usize,
    /// What was dropped: `slivers` and `fell_apart` count.
    left: PieceFacts,
    /// Strokes at least [`WIDE_STROKE_MM`] wide that Auto cuts once.
    cut_once: usize,
}

/// One subpath of a cut path: whether it is closed, the distance of its
/// ends and its bounding box.
struct Sub {
    closed: bool,
    gap: f64,
    bounds: Rect,
}

fn subs(path: &BezPath) -> Vec<Sub> {
    let mut out = Vec::new();
    let mut cur: Option<(Point, Point, BezPath, bool)> = None;
    let finish = |cur: Option<(Point, Point, BezPath, bool)>, out: &mut Vec<Sub>| {
        if let Some((start, end, p, closed)) = cur
            && p.elements().len() > 1
        {
            let gap = end.distance(start);
            out.push(Sub {
                closed: closed || gap < CLOSE_TOLERANCE_MM,
                gap,
                bounds: p.bounding_box(),
            });
        }
    };
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(p) => {
                finish(cur.take(), &mut out);
                let mut b = BezPath::new();
                b.move_to(p);
                cur = Some((p, p, b, false));
            }
            PathEl::ClosePath => {
                if let Some(c) = cur.as_mut() {
                    c.3 = true;
                }
            }
            other => {
                if let Some(c) = cur.as_mut() {
                    c.2.push(other);
                    if let Some(end) = other.end_point() {
                        c.1 = end;
                    }
                }
            }
        }
    }
    finish(cur, &mut out);
    out
}

/// Counts the open shapes that should be closed: open cut lines of a
/// filled path with area (`filled`: all lines cuts it as drawn, object
/// outlines would cut the edge of its fill), and open lines with a small
/// gap between their ends. Returns (filled, gaps).
fn open_count<'a>(
    cut: impl IntoIterator<Item = &'a BezPath>,
    filled: bool,
    gap_limit: f64,
) -> (usize, usize) {
    let mut out = (0, 0);
    for s in cut.into_iter().flat_map(subs).filter(|s| !s.closed) {
        if filled {
            out.0 += 1;
        } else if s.gap < gap_limit && s.bounds.width().max(s.bounds.height()) > gap_limit {
            out.1 += 1;
        }
    }
    out
}

/// The cut pieces of `o` cut with `options`, and what that cut left out:
/// the input's shared cut geometry for the object's own options, a fresh
/// cut for any other (what a fix would change it to).
fn pieces_as(
    input: &JobInput,
    o: &JobObject,
    options: &CutOptions,
) -> (Arc<Vec<CutPiece>>, PieceFacts) {
    if *options == o.cut {
        let g = input.cut_geometry();
        if let Some(p) = g.per_object.get(&o.id) {
            return (p.clone(), g.facts(o.id));
        }
    }
    // A check fills in the Auto threshold, which changes nothing of the
    // cut: a design of thousands of points is not cut a second time.
    if let Some(own) = input.cut_geometry().alone(o, options) {
        return own;
    }
    let affine = o.transform.affine(o.local_bounds);
    // The lines that are not cut solid stay out, as in the shared cut,
    // unless the object's own mode cuts across objects.
    let (pieces, facts) = if o.cut.mode.is_cross_object() {
        let (pieces, facts, _) = cutgeom::object_pieces(
            &o.geometry,
            options,
            affine,
            input.tolerance_mm(),
            input.min_width_mm(),
        );
        (pieces, facts)
    } else {
        let (pieces, facts, ..) = cutgeom::styled_pieces(
            o,
            options,
            affine,
            input.tolerance_mm(),
            input.min_width_mm(),
        );
        (pieces, facts)
    };
    (Arc::new(pieces), facts)
}

/// True if source path `i` of `o` has a line that is cut solid. The
/// cross-object modes cut every line of the object as it is.
fn cuts_solid(o: &JobObject, i: usize) -> bool {
    let Some(styles) = o.line_styles.as_deref() else {
        return true;
    };
    if o.cut.mode.is_cross_object() {
        return true;
    }
    match styles.per_path.get(i) {
        Some(subs) if !subs.is_empty() => subs.iter().any(|(_, style)| style.is_cut()),
        _ => styles.object.is_cut(),
    }
}

fn measure(input: &JobInput, o: &JobObject, options: &CutOptions, min_feature: f64) -> Shapes {
    let affine = o.transform.affine(o.local_bounds);
    // Auto follows the blade unless the object has its own threshold.
    let options = &CutOptions {
        auto_threshold_mm: Some(options.threshold_or(min_feature)),
        ..*options
    };
    // A visible outline leaves its covered parts open on purpose: what is
    // open, closed or small is measured on its outlines as drawn, so the
    // open-paths check never undoes the person's choice.
    let drawn = CutOptions {
        mode: CutMode::ObjectOutlines,
        ..*options
    };
    let options = if options.mode == CutMode::VisibleOutline {
        &drawn
    } else {
        options
    };
    let (pieces, facts) = pieces_as(input, o, options);
    let mut m = Shapes {
        hairline_widths: (f64::INFINITY, 0.0),
        no_area: facts.no_area,
        left: facts,
        ..Shapes::default()
    };
    let gap_limit = gap_limit_mm(min_feature);
    // In all lines, the source paths whose fill object outlines would cut.
    let with_area: std::collections::BTreeSet<usize> = if options.mode == CutMode::AllLines {
        let outlines = CutOptions {
            mode: CutMode::ObjectOutlines,
            ..*options
        };
        pieces_as(input, o, &outlines)
            .0
            .iter()
            .filter(|p| !p.dash)
            .filter_map(|p| p.source)
            .collect()
    } else {
        Default::default()
    };
    // The pieces of each source path, sorted once. A dash is no shape: it
    // holds the material together.
    let mut by_source: Vec<Vec<&BezPath>> = vec![Vec::new(); o.geometry.len()];
    for c in pieces.iter().filter(|c| !c.dash) {
        if let Some(list) = c.source.and_then(|i| by_source.get_mut(i)) {
            list.push(&c.path);
        }
    }
    for (i, p) in o.geometry.iter().enumerate() {
        let cut = by_source[i].iter().copied();
        // A filled path cut as drawn should be closed only if its fill
        // has area: a filled straight line is a line.
        let filled = p.paint.fill.is_some() && with_area.contains(&i);
        let (open, gaps) = open_count(cut.clone(), filled, gap_limit);
        // A pen stroke that ends near its start is no open shape.
        if !o.handwriting {
            m.open += open + gaps;
            m.gaps += gaps;
        }
        for s in cut.flat_map(subs) {
            m.total += 1;
            if s.closed {
                let side = s.bounds.width().max(s.bounds.height());
                m.closed += 1;
                m.smallest = Some(m.smallest.map_or(side, |a: f64| a.min(side)));
                if side < min_feature {
                    m.small += 1;
                }
            }
        }
        // A path with no line cut solid has no stroke to cut once or
        // around: its lines are dashed along their middle, or not cut.
        if !cuts_solid(o, i) {
            continue;
        }
        if cutgeom::auto_centre_line_width(p.paint, options, affine, input.min_width_mm())
            .is_some_and(|w| w >= WIDE_STROKE_MM)
        {
            m.cut_once += 1;
        }
        if let Some(w) = cutgeom::outline_width(p.paint, options, affine, input.min_width_mm())
            && w < min_feature
        {
            m.hairline += 1;
            m.hairline_widths.0 = m.hairline_widths.0.min(w);
            m.hairline_widths.1 = m.hairline_widths.1.max(w);
        }
    }
    // Pieces of several source paths (welded outlines) count too.
    for s in pieces
        .iter()
        .filter(|c| c.source.is_none() && !c.dash)
        .flat_map(|c| subs(&c.path))
    {
        m.total += 1;
        if s.closed {
            let side = s.bounds.width().max(s.bounds.height());
            m.closed += 1;
            m.smallest = Some(m.smallest.map_or(side, |a: f64| a.min(side)));
            if side < min_feature {
                m.small += 1;
            }
        }
    }
    m
}

/// The box of what is cut of an object in mat mm, from the input's cut
/// geometry ([`cutgeom::CutGeometry::bounds`]): the one box every check of
/// the report measures, and the rule `placed_bounds` follows too.
pub fn object_bounds(input: &JobInput, o: &JobObject) -> Option<Rect> {
    let cut = input.cut_geometry();
    if cut.per_object.contains_key(&o.id) {
        return cut.bounds(o.id);
    }
    let affine = o.transform.affine(o.local_bounds);
    let styled = o.line_styles.is_some();
    cutgeom::cut_bounds_of(&o.geometry, &o.cut, affine, input.knife(), styled)
}

/// What the report checks with: the cutting area, the flatten tolerance
/// and the minimum feature size of the job's plotter and mat.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub area: Option<Rect>,
    /// Set where only the size counts and not the place: `area` is then as
    /// large as this, and where it lies says nothing.
    pub largest: Option<Largest>,
    pub tolerance_mm: f64,
    pub min_feature_mm: f64,
    /// The narrowest filled shape the knife cuts ([`min_width_mm`]).
    pub min_width_mm: f64,
}

impl Limits {
    pub fn of(input: &JobInput) -> Self {
        let is_blade = |o: &JobObject| {
            let step = input.job.step(o.step);
            step.is_some_and(|s| s.tool == Tool::Blade)
        };
        let blade = input.objects.iter().any(is_blade);
        // The room is the one of the whole job, whatever the blade here is.
        let placing = input.plotter.with_blade_offset(input.placing_offset_mm);
        let largest = crate::start::largest(&placing, &input.job, blade);
        let by_size = largest.map(|l| Rect::new(0.0, 0.0, l.width_mm, l.height_mm));
        let in_place = || {
            crate::commands::effective_media(&input.plotter, &input.job)
                .ok()
                .and_then(|(m, _)| {
                    // The limit area: on a roll an object below the design is
                    // inside as long as the machine can feed that far.
                    input
                        .plotter
                        .cutting_area_for(&m.id, input.job.roll_width_mm)
                })
        };
        Self {
            area: by_size.or_else(in_place),
            largest,
            tolerance_mm: input.plotter.flatten_tolerance_mm,
            min_feature_mm: min_feature_mm(input.plotter.limit_offset_mm()),
            min_width_mm: input.min_width_mm(),
        }
    }
}

/// The geometry checks of the objects `ids` (every object when `None`):
/// open paths, hairlines, shapes below the minimum feature size, fills the
/// cut mode ignores, and objects outside or larger than the cutting area.
/// Hidden and skipped objects are checked too: they may be cut later.
/// Linked copies share their cut options and scale, so an issue of those
/// names every member once.
pub fn check(input: &JobInput, ids: Option<&[ObjectId]>) -> Report {
    check_until(input, ids, &|| false).expect("a check that is never stopped ends")
}

/// [`check`] that asks `stop` between objects and between pairs, and
/// gives up (`None`) as soon as it says so: a window drops a check whose
/// objects or document changed meanwhile.
pub fn check_until(
    input: &JobInput,
    ids: Option<&[ObjectId]>,
    stop: &dyn Fn() -> bool,
) -> Option<Report> {
    let mut report = check_light_until(input, ids, &|_, _| false, stop)?;
    add_bridges_fixes(input, &mut report.issues);
    Some(report)
}

thread_local! {
    /// Inside [`checks_later`].
    static LATER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Runs `f`, and in it the commands leave out the checks of the objects they
/// add or move: their reports have only what reading the files found. The
/// caller checks the objects once when all is done
/// ([`crate::unlocked::import_side_by_side`]).
pub(crate) fn checks_later<T>(f: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            LATER.set(self.0);
        }
    }
    let _reset = Reset(LATER.replace(true));
    f()
}

/// Whether the checks come later ([`checks_later`]).
pub(crate) fn are_checks_later() -> bool {
    LATER.get()
}

/// [`check`] of the objects `ids` without comparing the pairs `skip` names.
pub(crate) fn check_but(
    input: &JobInput,
    ids: &[ObjectId],
    skip: &dyn Fn(ObjectId, ObjectId) -> bool,
) -> Report {
    let mut report = check_light_until(input, Some(ids), skip, &|| false)
        .expect("a check that is never stopped ends");
    add_bridges_fixes(input, &mut report.issues);
    report
}

/// [`check`] without the "Add bridges" fix of `floating_islands`: that
/// fix asks Auto bridges whether a bridge can hold the parts, which reads
/// the waste of the whole cut. For a check in a frame; the window offers
/// the fix on the stencil hint card, whose check runs on a worker.
pub fn check_light(input: &JobInput, ids: Option<&[ObjectId]>) -> Report {
    check_light_until(input, ids, &|_, _| false, &|| false)
        .expect("a check that is never stopped ends")
}

fn check_light_until(
    input: &JobInput,
    ids: Option<&[ObjectId]>,
    skip: &dyn Fn(ObjectId, ObjectId) -> bool,
    stop: &dyn Fn() -> bool,
) -> Option<Report> {
    #[cfg(test)]
    tests::slow_step("check");
    let limits = Limits::of(input);
    let mut report = Report::default();
    let mut seen: Vec<(Code, Vec<u64>)> = Vec::new();
    for o in &input.objects {
        if stop() {
            return None;
        }
        if ids.is_some_and(|ids| !ids.contains(&o.id)) {
            continue;
        }
        let r = if crate::bridge::is_bridge(o) {
            Report {
                shapes: 0,
                issues: bridge_issues(input, o, &limits),
            }
        } else {
            check_object(input, o, &limits)
        };
        report.shapes += r.shapes;
        for i in r.issues {
            if i.object_ids.len() > 1 {
                let key = (i.code, i.object_ids.clone());
                if seen.contains(&key) {
                    continue;
                }
                seen.push(key);
            }
            report.issues.push(i);
        }
    }
    if let Some(t) = &input.too_large {
        // One word for the whole job, not one for each object of it.
        let counted = |id: &u64| t.counted.iter().any(|c| c.id.0 == *id);
        let asked = |c: &crate::start::Counted| ids.is_none_or(|ids| ids.contains(&c.id));
        report
            .issues
            .retain(|i| i.code != Code::LargerThanArea || !i.object_ids.iter().any(counted));
        if t.counted.iter().any(asked) {
            report.issues.push(job_too_large(input, t));
        }
    }
    report.issues.extend(overflow_issues(input, ids));
    let sides = Sides::of(input);
    report
        .issues
        .extend(pair_issues(&sides, ids, &limits, skip, stop)?);
    report.issues.extend(nowhere_for(&input.cut_nowhere, ids));
    report.issues.extend(handwriting_under_a_blade(input, ids));
    report.issues.extend(on_earlier_cuts(input, ids));
    mark_hidden(input, &mut report.issues);
    Some(report)
}

/// `on_earlier_cut`: the objects among `ids` (all when `None`) that lie on an
/// earlier cut or too near to one, the weeding that may run over one, and each
/// ticked job whose place is not known.
fn on_earlier_cuts(input: &JobInput, ids: Option<&[ObjectId]>) -> Vec<Issue> {
    let Some(found) = &input.earlier else {
        return Vec::new();
    };
    let issue = |object_ids: Vec<u64>, message: String, hint: &str| Issue {
        code: Code::OnEarlierCut,
        severity: Severity::Warning,
        hidden: false,
        object_ids,
        paths: 0,
        message,
        hint: hint.into(),
        fixes: Vec::new(),
    };
    let place = |mut issue: Issue| {
        issue.fixes.push(Fix {
            label: "Place next to earlier cuts".into(),
            description: "Moves the whole design as one block to the nearest free spot.".into(),
            command: crate::earlier::around::PLACE.into(),
            args: json!({}),
        });
        issue
    };
    let mut out = Vec::new();
    let named = |id: &ObjectId| ids.is_none_or(|ids| ids.contains(id));
    let near: Vec<&JobObject> = (input.objects.iter())
        .filter(|o| found.too_near.contains(&o.id) && named(&o.id))
        .collect();
    if !near.is_empty() {
        let list: Vec<&str> = near.iter().map(|o| o.name.as_str()).collect();
        let message = found.of_objects(&list);
        let hint = "Move the design to a free spot, or untick the earlier job when another sheet is on the mat.";
        out.push(place(issue(
            near.iter().map(|o| o.id.0).collect(),
            message,
            hint,
        )));
    }
    if ids.is_none()
        && let Some(message) = found.of_weeding()
    {
        let hint = "Place the whole design next to the earlier cuts, or switch the weeding off.";
        out.push(place(issue(Vec::new(), message, hint)));
    }
    let look = "Look at the mat before you cut, or untick that job.";
    out.extend((found.not_known().into_iter()).map(|m| issue(Vec::new(), m, look)));
    out
}

/// `handwriting_blade`: the handwriting among `ids` (all when `None`) that
/// a blade cuts itself, one issue for each step. Not one that is skipped,
/// hidden or left to its outline, and not one without a line to cut.
fn handwriting_under_a_blade(input: &JobInput, ids: Option<&[ObjectId]>) -> Vec<Issue> {
    let needs = match input.job.steps.len() {
        1 => crate::handwriting::NEEDS_A_PEN_ONE_STEP,
        _ => crate::handwriting::NEEDS_A_PEN_STEP,
    };
    let blades = input.job.steps.iter().filter(|s| s.tool == Tool::Blade);
    blades
        .filter_map(|step| {
            let object_ids: Vec<u64> = input
                .objects
                .iter()
                .filter(|o| o.handwriting && o.cut_enabled && o.step == step.id)
                .filter(|o| ids.is_none_or(|ids| ids.contains(&o.id)))
                .filter(|o| !input.cut_geometry().pieces(o.id).is_empty())
                .map(|o| o.id.0)
                .collect();
            (!object_ids.is_empty()).then(|| Issue {
                code: Code::HandwritingBlade,
                severity: Severity::Info,
                hidden: false,
                object_ids,
                paths: 0,
                message: crate::handwriting::FOR_A_PEN.into(),
                hint: format!("{needs} {}", crate::handwriting::VINYL_NEEDS_OFFSET),
                fixes: Vec::new(),
            })
        })
        .collect()
}

/// [`check`] of the objects `ids` that builds the cut geometry only of the
/// objects the result can depend on, not of the whole document:
///
/// - the objects themselves and their linked copies;
/// - every object a merged or visible outline among them is cut together
///   with (a weld's box is the box of all of it), as far as that reaches;
/// - every object whose box comes near one of those (a pair);
/// - the groups those move with, and every object within the largest
///   move a Move apart fix may try (it must not bring them near another);
/// - and again what a merged or visible outline among those reaches.
///
/// The boxes are [`cutgeom::loose_bounds`]: never smaller than what is
/// cut, and found without cutting. Gives the same report as
/// `check(input, Some(ids))`. The flag is true when that took every object
/// of the input: its cut geometry is then the document's and may go back
/// into the document's cache.
pub fn check_selection(input: &JobInput, ids: &[ObjectId]) -> (Report, bool) {
    check_selection_until(input, ids, &|| false).expect("a check that is never stopped ends")
}

/// [`check_selection`] that gives up (`None`) when `stop` says so, asked
/// between objects and between pairs (see [`check_until`]).
pub fn check_selection_until(
    input: &JobInput,
    ids: &[ObjectId],
    stop: &dyn Fn() -> bool,
) -> Option<(Report, bool)> {
    let limits = Limits::of(input);
    let limit = gap_limit_mm(limits.min_feature_mm);
    let tol = limits.tolerance_mm;
    let objects = &input.objects;
    let n = objects.len();
    // Boxes that hold all an object cuts, without cutting it: a box too
    // large only adds an object, never leaves one out.
    // And one that flips counts on both sides.
    let boxed = |o: &JobObject| {
        let b = cutgeom::loose_bounds(o)?;
        let axis = input.in_place.as_ref().and_then(|p| p.flip.axes.get(&o.id));
        Some(axis.map_or(b, |x| b.union(reflected(b, *x))))
    };
    let boxes: Vec<Option<Rect>> = objects.iter().map(boxed).collect();
    let near = |a: Option<Rect>, b: Option<Rect>, by: f64| matches!((a, b), (Some(a), Some(b)) if a.inflate(by, by).overlaps(b));
    // Merged and visible outlines are cut with the objects over them,
    // and those with theirs: a walk from every needed object.
    let cross_closure = |need: &mut Vec<bool>| {
        let mut todo: Vec<usize> = (0..n).filter(|&i| need[i]).collect();
        while let Some(i) = todo.pop() {
            for j in 0..n {
                if need[j] {
                    continue;
                }
                // A bridge changes the cut of the objects under it, like a
                // cross-object mode.
                let joins =
                    |o: &JobObject| o.cut.mode.is_cross_object() || crate::bridge::is_bridge(o);
                let cross = joins(&objects[i]) || joins(&objects[j]);
                if cross && near(boxes[i], boxes[j], tol) {
                    need[j] = true;
                    todo.push(j);
                }
            }
        }
    };
    let mut need: Vec<bool> = objects.iter().map(|o| ids.contains(&o.id)).collect();
    let links: std::collections::BTreeSet<_> = objects
        .iter()
        .zip(&need)
        .filter(|(_, n)| **n)
        .filter_map(|(o, _)| o.link_group)
        .collect();
    // The overflow issue of a group names every object it left over.
    let overflowing: std::collections::BTreeSet<_> = objects
        .iter()
        .zip(&need)
        .filter(|(_, n)| **n)
        .filter_map(|(o, _)| o.overflow_of)
        .collect();
    for (i, o) in objects.iter().enumerate() {
        if o.link_group.is_some_and(|g| links.contains(&g))
            || o.overflow_of.is_some_and(|g| overflowing.contains(&g))
        {
            need[i] = true;
        }
    }
    cross_closure(&mut need);
    // Their pairs.
    let core: Vec<usize> = (0..n).filter(|&i| need[i]).collect();
    for j in 0..n {
        if core.iter().any(|&i| near(boxes[i], boxes[j], limit + tol)) {
            need[j] = true;
        }
    }
    // What a pair's object moves with, and where a move may take it.
    let units: std::collections::BTreeSet<ObjectId> = (0..n)
        .filter(|&i| need[i])
        .map(|i| objects[i].unit)
        .collect();
    for (i, o) in objects.iter().enumerate() {
        if units.contains(&o.unit) {
            need[i] = true;
        }
    }
    let movers: Vec<usize> = (0..n).filter(|&i| need[i]).collect();
    // A Move apart shifts by at most 1.02 times (both sizes and two gap
    // limits) plus 0.01 mm, and then looks a gap limit around every moved
    // object, also a far member of the moved group.
    let largest = movers
        .iter()
        .filter_map(|&i| boxes[i])
        .map(|b| b.width().max(b.height()))
        .fold(0.0_f64, f64::max);
    let reach = 1.02 * (2.0 * largest + 2.0 * limit) + limit + tol + 0.01;
    for j in 0..n {
        if movers.iter().any(|&i| near(boxes[i], boxes[j], reach)) {
            need[j] = true;
        }
    }
    cross_closure(&mut need);
    if need.iter().all(|n| *n) {
        return Some((check_until(input, Some(ids), stop)?, true));
    }
    let mut narrow = input.clone();
    narrow.objects = objects
        .iter()
        .zip(&need)
        .filter(|(_, n)| **n)
        .map(|(o, _)| o.clone())
        .collect();
    narrow.cut = crate::job::CutSeed::new(input.cut.seed());
    Some((check_until(&narrow, Some(ids), stop)?, false))
}

/// True when `outline` is a linked outline that lists `source`.
fn follows(outline: &JobObject, source: &JobObject) -> bool {
    outline
        .outline
        .as_ref()
        .is_some_and(|f| f.sources.contains(&source.id))
}

/// The ids of `o` and its linked copies (only `o` when it is not linked),
/// in document order: a fix of shared settings changes all of them.
fn members(input: &JobInput, o: &JobObject) -> Vec<u64> {
    match o.link_group {
        None => vec![o.id.0],
        Some(g) => input
            .objects
            .iter()
            .filter(|x| x.link_group == Some(g))
            .map(|x| x.id.0)
            .collect(),
    }
}

/// The end of a fix description when the fix changes linked copies too.
fn shared_note(members: &[u64]) -> &'static str {
    if members.len() > 1 {
        " This object and its linked copies change together."
    } else {
        ""
    }
}

fn with_mode(o: &JobObject, mode: CutMode) -> CutOptions {
    CutOptions { mode, ..o.cut }
}

fn check_object(input: &JobInput, o: &JobObject, limits: &Limits) -> Report {
    // A bridge cuts nothing of its own: it changes the cuts of the objects
    // under it, which are checked as they are cut.
    if crate::bridge::is_bridge(o) {
        return Report::default();
    }
    let measure_as = |options: &CutOptions| measure(input, o, options, limits.min_feature_mm);
    let m = measure_as(&o.cut);
    let shared = members(input, o);
    let mut issues = Vec::new();
    let name = quoted(&o.name);
    let id = o.id.0;
    let affine = o.transform.affine(o.local_bounds);
    let broken = o.geometry.iter();
    let broken: usize = broken
        .map(|p| cutgeom::without_place(&(affine * &p.path)))
        .sum();
    if broken > 0 {
        let what = count(broken, "point has a", "points have a");
        issues.push(Issue {
            code: Code::PointsLeftOut,
            severity: Severity::Warning,
            hidden: false,
            object_ids: vec![id],
            paths: broken,
            message: format!(
                "{name}: {what} broken position, so the shape cannot be cut as it was drawn."
            ),
            hint: match o.linked {
                true => "The file has broken numbers there. Open it in your drawing app, draw that shape again or save the file again, then reload it here.",
                false => "Delete the shape and draw it again.",
            }
            .into(),
            fixes: Vec::new(),
        });
    }
    if m.open > 0 {
        // In all lines a filled path is cut as drawn; object outlines cut
        // the edge of its fill, which is closed. They do not close a gap.
        // The fix is withheld when object outlines would then cut nothing
        // of a filled line of the object (its fix would switch back).
        let filled = m.open - m.gaps;
        let outlines_ok = o.cut.mode == CutMode::AllLines
            && filled > 0
            && measure_as(&with_mode(o, CutMode::ObjectOutlines)).no_area == 0;
        let fixes = if outlines_ok {
            let rest = if m.gaps > 0 {
                format!(
                    " {} with a gap stay open; close them in your drawing app.",
                    count(m.gaps, "shape", "shapes")
                )
            } else {
                String::new()
            };
            vec![Fix {
                label: "Use object outlines".into(),
                description: format!(
                    "Cuts around the edge of every filled shape instead of along the lines as drawn, so each filled shape is closed and comes out.{rest}{}",
                    shared_note(&shared)
                ),
                command: "object.set_cut_options".into(),
                args: json!({ "ids": [id], "mode": "object_outlines" }),
            }]
        } else {
            Vec::new()
        };
        let what = count(m.open, "shape is", "shapes are");
        let hint = if outlines_ok && m.gaps == 0 {
            "Object outlines cut around the filled shapes, which closes them.".to_string()
        } else if o.cut.mode == CutMode::AllLines && filled > 0 && !outlines_ok {
            "Object outlines would close the filled shapes, but then cut nothing of the filled lines in this object. Close the shapes in your drawing app, or move the lines to their own object.".to_string()
        } else {
            "Close the gaps in your drawing app (in Inkscape: select both end nodes and join them), then reload the file.".to_string()
        };
        issues.push(Issue {
            code: Code::OpenPaths,
            severity: Severity::Warning,
            hidden: false,
            object_ids: if outlines_ok { shared.clone() } else { vec![id] },
            paths: m.open,
            message: format!(
                "{name}: {what} not closed, so the knife cuts a line there and the piece stays on the sheet."
            ),
            hint,
            fixes,
        });
    }
    if m.hairline > 0 {
        let (lo, hi) = m.hairline_widths;
        let widths = if mm(lo) == mm(hi) {
            mm(lo)
        } else {
            format!("{} to {}", mm(lo).trim_end_matches(" mm"), mm(hi))
        };
        let what = count(m.hairline, "line is", "lines are");
        issues.push(Issue {
            code: Code::Hairline,
            severity: Severity::Warning,
            hidden: false,
            object_ids: shared.clone(),
            paths: m.hairline,
            message: format!(
                "{name}: {what} cut along both edges but only {widths} wide. A strip thinner than {} tears.",
                mm(limits.min_feature_mm)
            ),
            hint: "Cut thin lines once, along their middle.".into(),
            fixes: vec![Fix {
                label: "Cut as single lines".into(),
                description: format!(
                    "Cuts every stroke of this object once, along its middle, instead of around both edges.{}",
                    shared_note(&shared)
                ),
                command: "object.set_cut_options".into(),
                args: json!({ "ids": [id], "strokes": "centre_line" }),
            }],
        });
    }
    let bounds = object_bounds(input, o);
    if m.small > 0 {
        let all_small = m.small == m.closed;
        let fix = match (all_small, m.smallest, bounds) {
            (true, Some(smallest), Some(b)) if smallest > 0.0 => scale_up_fix(
                id,
                b,
                limits.min_feature_mm / smallest,
                limits.area,
                &shared,
            ),
            _ => None,
        };
        let what = count(m.small, "shape is", "shapes are");
        issues.push(Issue {
            code: Code::BelowMinFeature,
            severity: Severity::Warning,
            hidden: false,
            object_ids: if fix.is_some() { shared.clone() } else { vec![id] },
            paths: m.small,
            message: format!(
                "{name}: {what} smaller than {}, the smallest shape this blade cuts cleanly. They may tear or not come off.",
                mm(limits.min_feature_mm)
            ),
            hint: if fix.is_some() {
                "Scale the object up until its smallest shape is big enough.".into()
            } else {
                "Scale the object up, or remove the tiny shapes in your drawing app.".into()
            },
            fixes: fix.into_iter().collect(),
        });
    }
    let strips = object_strips(input, o, limits);
    if m.left.slivers > 0 || strips > 0 {
        issues.push(thin_slivers(o, m.left, strips, limits, Severity::Warning));
    }
    // Made by the weld across objects, so read from the shared cut
    // geometry (it holds the weld under its backmost object), never from
    // a cut of this object alone.
    let weld_necks = input.cut_geometry().facts(o.id).weld_necks;
    if weld_necks > 0 {
        issues.push(weld_split(o, weld_necks, limits));
    }
    if m.cut_once > 0 {
        let threshold = mm(o.cut.threshold_or(limits.min_feature_mm));
        let (what, them) = if m.cut_once == 1 {
            (
                "1 stroke is thinner than".to_string(),
                ("it", "its", "Outline it"),
            )
        } else {
            (
                format!("{} strokes are thinner than", m.cut_once),
                ("they", "their", "Outline them"),
            )
        };
        issues.push(Issue {
            code: Code::StrokesCutOnce,
            severity: Severity::Info,
            hidden: false,
            object_ids: shared.clone(),
            paths: m.cut_once,
            message: format!(
                "{name}: {what} {threshold}, so {} {} cut once along {} middle. {} if you want the stroke width as vinyl.",
                them.0,
                if m.cut_once == 1 { "is" } else { "are" },
                them.1,
                them.2
            ),
            hint: format!(
                "To cut around the stroke instead, set Strokes to Outline in the Lines section in Layout. A band thinner than {} may tear; the report then says so.",
                mm(limits.min_feature_mm)
            ),
            // No fix: Outline makes a band under the minimum feature
            // size, whose own fix (cut as single lines) would undo it.
            fixes: Vec::new(),
        });
    }
    if m.no_area > 0 {
        issues.push(fill_ignored(
            input,
            o,
            m.no_area,
            limits.tolerance_mm,
            Severity::Warning,
        ));
    }
    // An object that does not fit its Auto-arrange group waits under the
    // frame, maybe off the mat: it is not cut, so its place is no issue.
    // Nor is a job by its size judged by what it does not cut.
    if let (Some(area), Some(b), None) = (limits.area, bounds, o.overflow_of)
        && (limits.largest.is_none() || o.cut_enabled)
    {
        issues.extend(area_issue(o, b, area, limits.largest, &shared));
    }
    issues.extend(outline_issues(o, limits));
    issues.extend(shapes_issues(o, &shared));
    issues.extend(too_many_dashes(input, o, &shared));
    issues.extend(dash_too_short(input, o, &shared));
    issues.extend(line_styles_unused(input, o, limits, &shared));
    if !input.material.backing {
        let n = crate::bridge::islands::count(
            input.cut_geometry().pieces(o.id),
            o.keep,
            limits.tolerance_mm,
        );
        if n > 0 {
            issues.push(Issue {
                code: Code::FloatingIslands,
                // A warning: the parts fall out unless the person acts.
                severity: Severity::Warning,
                hidden: false,
                // Linked copies share the keep mode: one line for all.
                object_ids: shared.clone(),
                paths: n,
                message: format!(
                    "{name}: {} out when you cut it.",
                    count(n, "part falls", "parts fall")
                ),
                hint: FLOATING_ISLANDS_HINT.into(),
                // "Add bridges" is decided for every such issue of a
                // check at once ([`add_bridges_fixes`]).
                fixes: Vec::new(),
            });
        }
    }
    Report {
        shapes: m.total,
        issues,
    }
}

/// True when `o` has lines with a style of their own, apart from the
/// object's (a hidden line's style is not counted: it is not cut).
fn has_exceptions(o: &JobObject) -> bool {
    o.line_styles
        .as_deref()
        .is_some_and(|s| s.per_path.iter().flatten().any(|(_, st)| *st != s.object))
}

/// `too_many_dashes`: the lines of `o` that are cut whole because no line has
/// so many dashes.
fn too_many_dashes(input: &JobInput, o: &JobObject, shared: &[u64]) -> Option<Issue> {
    let lines = input.cut_geometry().whole.get(&o.id)?.lines;
    Some(Issue {
        code: Code::TooManyDashes,
        severity: Severity::Warning,
        hidden: false,
        object_ids: shared.to_vec(),
        paths: lines,
        message: cutgeom::whole_warning(&o.name, lines),
        hint: "Use longer dashes and gaps, or cut the line in shorter parts.".into(),
        fixes: Vec::new(),
    })
}

/// `dash_too_short`: the shortest cut of the styles `o` cuts with (its own
/// style, the styles of its lines, a pattern from its file) when it is
/// below [`min_dash_mm`]. In Merged and Visible outline only the object's
/// own style is cut. A dash pattern is scaled with the object, as the cut
/// does. The fix raises the cut of the object's own Fold or Tear-off
/// style; a style of single lines or a pattern is the person's to change.
fn dash_too_short(input: &JobInput, o: &JobObject, shared: &[u64]) -> Option<Issue> {
    let styles = o.line_styles.as_deref()?;
    let min = min_dash_mm(input.plotter.limit_offset_mm());
    let scale = (o.transform.scale_x * o.transform.scale_y).abs().sqrt();
    let cut_of = |style: &flatcraft_core::line_style::LineStyle| {
        let v = style.shortest_cut_mm()?;
        Some(match style {
            flatcraft_core::line_style::LineStyle::Dashed { .. } => v * scale,
            _ => v,
        })
    };
    let used: Vec<&flatcraft_core::line_style::LineStyle> = if o.cut.mode.is_cross_object() {
        vec![&styles.object]
    } else {
        styles.per_path.iter().flatten().map(|(_, st)| st).collect()
    };
    // A line that is cut whole has no dash.
    let geometry = input.cut_geometry();
    let whole = geometry.whole.get(&o.id);
    let has_dashes =
        |st: &flatcraft_core::line_style::LineStyle| whole.is_none_or(|w| w.dashed.contains(st));
    let shortest = used
        .into_iter()
        .filter(|st| has_dashes(st))
        .filter_map(cut_of)
        .filter(|v| *v < min && mm(*v) != mm(min))
        .reduce(f64::min)?;
    let own_too_short = Some(&styles.object)
        .filter(|st| has_dashes(st))
        .and_then(cut_of)
        .is_some_and(|v| v < min && mm(v) != mm(min));
    let fix = match &styles.object {
        flatcraft_core::line_style::LineStyle::Fold { gap_mm, .. }
        | flatcraft_core::line_style::LineStyle::TearOff { gap_mm, .. }
            if own_too_short =>
        {
            Some(Fix {
                label: "Make the dashes longer".into(),
                description: format!(
                    "Sets the cut length to {}, {}.{}",
                    mm(min),
                    if input.plotter.limit_offset_mm() == 0.0 {
                        "the shortest dash a pen draws"
                    } else {
                        "the shortest cut the blade makes cleanly"
                    },
                    shared_note(shared)
                ),
                command: "object.set_line_style".into(),
                args: json!({
                    "ids": [o.id.0],
                    "style": styles.object.key(),
                    "cut_mm": min,
                    "gap_mm": gap_mm,
                }),
            })
        }
        _ => None,
    };
    Some(Issue {
        code: Code::DashTooShort,
        severity: Severity::Warning,
        hidden: false,
        object_ids: shared.to_vec(),
        paths: 0,
        message: format!(
            "{}: some of its dashes are {} long, shorter than the {} the blade cuts cleanly. They are cut {} long.",
            quoted(&o.name),
            mm(shortest),
            mm(min),
            mm(min)
        ),
        hint: "Make the dashes longer, or use a blade with a smaller offset.".into(),
        fixes: fix.into_iter().collect(),
    })
}

/// `line_styles_unused`: per-line styles of an object in Merged or Visible
/// outline, which cut only the object's own style. "Use object outlines"
/// is offered only when the object is alone: its box meets the box of no
/// other shown, cut object (bridges, its own linked outlines and the
/// members of its own family, its original and projections, left out). Then it welds with nothing, and after the fix it overlaps
/// nothing, so no `objects_overlap` asks to merge it again.
fn line_styles_unused(
    input: &JobInput,
    o: &JobObject,
    limits: &Limits,
    shared: &[u64],
) -> Option<Issue> {
    let mode = match o.cut.mode {
        CutMode::MergedOutline => "Merged outline",
        CutMode::VisibleOutline => "Visible outline",
        _ => return None,
    };
    if !has_exceptions(o) {
        return None;
    }
    let tol = limits.tolerance_mm;
    let alone = cutgeom::loose_bounds(o).is_some_and(|b| {
        let b = b.inflate(tol, tol);
        !input.objects.iter().any(|x| {
            x.id != o.id
                && x.original != o.original
                && x.visible
                && x.cut_enabled
                && !crate::bridge::is_bridge(x)
                && !follows(x, o)
                && !follows(o, x)
                && cutgeom::loose_bounds(x).is_some_and(|xb| xb.overlaps(b))
        })
    });
    let fix = alone.then(|| Fix {
        label: "Use object outlines".into(),
        description: format!(
            "Cuts around the edge of this object's own shapes instead of making outlines across objects, so its per-line styles are cut again.{}",
            shared_note(shared)
        ),
        command: "object.set_cut_options".into(),
        args: json!({ "ids": [o.id.0], "mode": "object_outlines" }),
    });
    Some(Issue {
        code: Code::LineStylesUnused,
        severity: Severity::Info,
        hidden: false,
        object_ids: shared.to_vec(),
        paths: 0,
        message: format!(
            "{}: its per-line styles are not used, because {mode} makes new outlines across objects.",
            quoted(&o.name)
        ),
        hint: "Per-line styles work with Object outlines and All lines.".into(),
        fixes: fix.into_iter().collect(),
    })
}

/// A `lines_cut_nowhere` issue with the objects whose check shows it:
/// the objects it names and every projection of them.
#[derive(Debug, Clone, PartialEq)]
pub struct NowhereIssue {
    pub family: Vec<ObjectId>,
    pub issue: Issue,
}

/// The `lines_cut_nowhere` issues among `found` that a check of `ids`
/// shows (every one when `None`): those with an object of `ids` in their
/// family.
pub fn nowhere_for(found: &[NowhereIssue], ids: Option<&[ObjectId]>) -> Vec<Issue> {
    found
        .iter()
        .filter(|n| ids.is_none_or(|ids| n.family.iter().any(|m| ids.contains(m))))
        .map(|n| n.issue.clone())
        .collect()
}

/// `lines_cut_nowhere` of the document: per original (an object that is
/// no projection; each linked copy is an original of its own) whose lines
/// are None in it and in every projection of it
/// ([`crate::line_styles::cut_nowhere`]). Hidden lines are left out.
/// Linked copies share their styles: copies with the same lines cut
/// nowhere come as one issue. Read from the whole document, as every step
/// counts; [`crate::job::JobInput`] carries the result to the checks.
///
/// The fixes:
/// - when the object and its projections are None as whole objects, with
///   no line of a style of its own, "Cut it here" sets the object back to
///   Solid (`object.set_line_style`), also for a text or a linked outline;
/// - else "Cut them here" sets the lines back to the object's style (Solid
///   when the object's style is None) with `shape.set_line_style`, which
///   does not work on a text, a linked outline or a test pattern: no fix
///   there;
/// - no fix when a linked copy of the object cuts one of the lines in a
///   step of its own: linked copies share their styles, so cutting them
///   here would cut them through in that copy's step too (a fold line cut
///   as a cut).
pub fn cut_nowhere_issues(doc: &flatcraft_core::document::Document) -> Vec<NowhereIssue> {
    use flatcraft_core::line_style::LineStyle;
    // Only a None line can be cut nowhere.
    let none = doc.objects.iter().any(|o| {
        o.line_style == LineStyle::None
            || o.line_styles
                .list
                .iter()
                .any(|e| e.style == LineStyle::None)
    });
    if !none {
        return Vec::new();
    }
    crate::line_styles::nowhere_memo(doc, find_cut_nowhere)
}

/// [`cut_nowhere_issues`], worked out.
fn find_cut_nowhere(doc: &flatcraft_core::document::Document) -> Vec<NowhereIssue> {
    use flatcraft_core::line_style::LineStyle;
    use std::collections::BTreeMap;
    // The originals of the objects with a None line: no other can have
    // one cut nowhere.
    let none = |o: &flatcraft_core::document::Object| {
        o.line_style == LineStyle::None
            || o.line_styles
                .list
                .iter()
                .any(|e| e.style == LineStyle::None)
    };
    if !doc.objects.iter().any(none) {
        return Vec::new();
    }
    let fam = crate::line_styles::Families::of(doc);
    let originals: std::collections::BTreeSet<ObjectId> = doc
        .objects
        .iter()
        .filter(|o| none(o))
        .filter_map(|o| fam.original(o.id))
        .collect();
    let mut linked: BTreeMap<flatcraft_core::document::GroupId, Vec<ObjectId>> = BTreeMap::new();
    for o in &doc.objects {
        if let Some(g) = o.link_group {
            linked.entry(g).or_default().push(o.id);
        }
    }
    let mut nowhere: BTreeMap<ObjectId, Vec<usize>> = BTreeMap::new();
    let mut rings_of = |id: ObjectId| {
        nowhere
            .entry(id)
            .or_insert_with(|| crate::line_styles::cut_nowhere_in(doc, &fam, id))
            .clone()
    };
    let mut out: Vec<(
        Option<flatcraft_core::document::GroupId>,
        Vec<usize>,
        NowhereIssue,
    )> = Vec::new();
    for o in &doc.objects {
        if o.projection.is_some() || o.bridge.is_some() || !originals.contains(&o.id) {
            continue;
        }
        let rings = rings_of(o.id);
        if rings.is_empty() {
            continue;
        }
        let family = fam.family(o.id);
        if let Some(g) = o.link_group
            && let Some((_, _, n)) = out
                .iter_mut()
                .find(|(lg, r, _)| *lg == Some(g) && *r == rings)
        {
            n.issue.object_ids.push(o.id.0);
            n.family.extend(family);
            continue;
        }
        let members = match o.link_group {
            Some(g) => linked.get(&g).cloned().unwrap_or_default(),
            None => vec![o.id],
        };
        let shared: Vec<u64> = members.iter().map(|m| m.0).collect();
        // A linked copy cuts one of these lines in a step of its own.
        let elsewhere = members.iter().filter(|&&m| m != o.id).any(|&m| {
            let theirs = rings_of(m);
            rings.iter().any(|r| !theirs.contains(r))
        });
        let whole = family.iter().all(|&m| {
            fam.get(doc, m).is_none_or(|x| {
                x.line_style == LineStyle::None
                    && (x.text.is_some()
                        || x.handwriting.is_some()
                        || x.line_styles.list.is_empty())
            })
        });
        let name = quoted(&o.name);
        let fix = if elsewhere {
            None
        } else if whole {
            Some(Fix {
                label: "Cut it here".into(),
                description: format!(
                    "Sets {name} back to Solid, so it is cut in its own step.{}",
                    shared_note(&shared)
                ),
                command: "object.set_line_style".into(),
                args: json!({ "ids": [o.id.0], "style": "cut" }),
            })
        } else if o.text.is_none()
            && o.handwriting.is_none()
            && o.offset.is_none()
            && o.test_pattern.is_none()
        {
            let index = crate::shapes::view::index_now(o);
            let shapes: Vec<_> = rings.iter().map(|&r| index.ref_of(r)).collect();
            let style = if o.line_style == LineStyle::None {
                "cut"
            } else {
                "object"
            };
            Some(Fix {
                label: "Cut them here".into(),
                description: format!(
                    "Sets these lines back to the object's style in {name}, so they are cut there.{}",
                    shared_note(&shared)
                ),
                command: "shape.set_line_style".into(),
                args: json!({ "id": o.id.0, "shapes": shapes, "style": style }),
            })
        } else {
            None
        };
        let n = rings.len();
        let what = if n == 1 {
            "1 of its lines is".to_string()
        } else {
            format!("{n} of its lines are")
        };
        out.push((
            o.link_group,
            rings,
            NowhereIssue {
                family,
                issue: Issue {
                    code: Code::LinesCutNowhere,
                    severity: Severity::Warning,
                    hidden: false,
                    object_ids: vec![o.id.0],
                    paths: n,
                    message: format!(
                        "{name}: {what} set to None in every step, so the blade never meets them."
                    ),
                    hint: "Cut them here, or move them to a step that cuts them.".into(),
                    fixes: fix.into_iter().collect(),
                },
            },
        ));
    }
    out.into_iter().map(|(_, _, n)| n).collect()
}

/// Gives every `floating_islands` issue among `issues` the fix "Add
/// bridges": Auto bridges on the object and its linked copies, with 2
/// bridges per island, as wide as the blade needs and at least 2 mm,
/// replacing the bridges it made before. Withheld when no bridge can hold
/// one of the parts that still fall out (read with the bridges there
/// now), so applying it always comes to an end. The waste of the cut is
/// worked out once for all these issues.
fn add_bridges_fixes(input: &JobInput, issues: &mut [Issue]) {
    use crate::bridge::auto;
    let mut floating: Vec<ObjectId> = Vec::new();
    for i in issues.iter().filter(|i| i.code == Code::FloatingIslands) {
        floating.extend(i.object_ids.iter().map(|id| ObjectId(*id)));
    }
    if floating.is_empty() {
        return;
    }
    let settings = auto::Settings {
        width_mm: Limits::of(input)
            .min_feature_mm
            .max(flatcraft_core::bridge::DEFAULT_WIDTH_MM),
        direction: auto::Direction::Shortest,
        per_island: 2,
        join_pieces: false,
    };
    let prepared = auto::prepare(input, &floating, false, false);
    for i in issues
        .iter_mut()
        .filter(|i| i.code == Code::FloatingIslands)
    {
        let ids: Vec<ObjectId> = i.object_ids.iter().map(|id| ObjectId(*id)).collect();
        if auto::place(&prepared, &ids, &settings).bridges.is_empty() {
            continue;
        }
        i.fixes.push(Fix {
            label: "Add bridges".into(),
            description: "Adds 2 bridges across each part that would fall out, 2 mm wide or as wide as your blade needs. Bridges it added before are replaced; bridges you drew stay.".into(),
            command: "object.auto_bridges".into(),
            args: json!({
                "ids": i.object_ids,
                "width_mm": settings.width_mm,
                "direction": "shortest",
                "per_island": settings.per_island,
                "replace": true,
            }),
        });
    }
}

/// The hint of [`Code::FloatingIslands`].
pub const FLOATING_ISLANDS_HINT: &str = "Bridges hold them to the sheet. Add bridges puts 2 across each, or open Auto bridges to choose.";

/// The checks of the bridge `o`: narrower than the blade cuts cleanly
/// (`bridge_thin`), and crossing no waste (`bridge_unused`). A hidden or
/// skipped bridge does nothing, which is no fault of its own.
fn bridge_issues(input: &JobInput, o: &JobObject, limits: &Limits) -> Vec<Issue> {
    let Some(b) = &o.bridge else {
        return Vec::new();
    };
    let mut issues = Vec::new();
    let name = quoted(&o.name);
    let id = o.id.0;
    let width = b.key.width_mm;
    if width < limits.min_feature_mm {
        let wider = (limits.min_feature_mm / 0.5).ceil() * 0.5;
        // Linked copies share the width: one line for all.
        let shared = members(input, o);
        issues.push(Issue {
            code: Code::BridgeThin,
            severity: Severity::Info,
            hidden: false,
            object_ids: shared.clone(),
            paths: 0,
            message: format!("{name} is {} wide.", mm(width)),
            hint: format!(
                "That is below the smallest detail your blade cuts cleanly ({}), so it may tear.",
                mm(limits.min_feature_mm)
            ),
            fixes: vec![Fix {
                label: "Make it wider".into(),
                description: format!(
                    "Sets the bridge to {} wide: the smallest detail your blade cuts cleanly, rounded up to half a millimetre.{}",
                    mm(wider),
                    shared_note(&shared)
                ),
                command: "object.set_bridge".into(),
                args: json!({ "ids": [id], "width_mm": wider }),
            }],
        });
    }
    let status = input
        .cut_geometry()
        .bridges
        .as_ref()
        .map_or(crate::bridge::Status::NoWaste, |l| l.status(o.id));
    if o.cut_enabled && status == crate::bridge::Status::NoWaste {
        issues.push(Issue {
            code: Code::BridgeUnused,
            severity: Severity::Info,
            hidden: false,
            object_ids: vec![id],
            paths: 0,
            message: format!("{name} crosses no waste, so it does nothing."),
            hint: "A bridge holds only where it crosses a cut, from kept material to kept material. Draw it across a cut, or delete it.".into(),
            fixes: vec![Fix {
                label: "Delete the bridge".into(),
                description: "Deletes this bridge. It holds nothing, so the cut stays the same.".into(),
                command: "object.delete".into(),
                args: json!({ "ids": [id] }),
            }],
        });
    }
    issues
}

/// `object.scale` to a size `factor` times the object's, by its larger
/// side, as an absolute size (so running it twice does no more). `None`
/// when it would not grow it, or when the result would not fit the
/// cutting area (then "Scale to fit" would shrink it back).
fn scale_up_fix(id: u64, b: Rect, factor: f64, area: Option<Rect>, shared: &[u64]) -> Option<Fix> {
    let factor = factor * SCALE_UP_SLACK;
    if !factor.is_finite() || factor <= 1.0 {
        return None;
    }
    if let Some(area) = area
        && (b.width() * factor > area.width() || b.height() * factor > area.height())
    {
        return None;
    }
    let args = if b.width() >= b.height() {
        json!({ "ids": [id], "width_mm": b.width() * factor })
    } else {
        json!({ "ids": [id], "height_mm": b.height() * factor })
    };
    Some(Fix {
        label: "Scale up".into(),
        description: format!(
            "Scales the object {} times, keeping its proportions and its centre, so its smallest shape reaches the minimum feature size.{}",
            round_factor(factor),
            shared_note(shared)
        ),
        command: "object.scale".into(),
        args,
    })
}

fn round_factor(f: f64) -> String {
    if f >= 10.0 {
        format!("{f:.0}")
    } else {
        format!("{f:.1}")
    }
}

/// The hint of [`Code::ThinSlivers`].
pub const THIN_SLIVERS_HINT: &str = "Both edges of such a thin strip lie inside the swing of the blade tip, so the knife cannot follow them. Make the shapes wider in your drawing app, or give them a stroke: a stroked thin shape is cut once, along its middle. A shape can also be thin in one place only, like a narrow bridge between two wide parts: that bridge is left out, so the shape may come out as several pieces.";

/// The hint of [`Code::ThinSlivers`] when it names only strips between
/// two shapes ([`thin_strips`]).
pub const THIN_STRIPS_HINT: &str = "Both edges of such a strip are cut, but it is so thin that it may tear when you weed or lift the piece. Move the shapes apart in your drawing app, or with Edit shapes.";

/// [`THIN_STRIPS_HINT`] for an object that cannot be entered to edit its
/// shapes (a linked outline): without Edit shapes.
pub const THIN_STRIPS_HINT_PLAIN: &str = "Both edges of such a strip are cut, but it is so thin that it may tear when you weed or lift the piece. Move the shapes apart in your drawing app.";

/// The hint of [`Code::ThinSlivers`] when it names both slivers and
/// strips between two shapes.
pub const THIN_SLIVERS_AND_STRIPS_HINT: &str = "Both edges of a part that is left out lie inside the swing of the blade tip, so the knife cannot follow them. Make such shapes wider in your drawing app, or give them a stroke: a stroked thin shape is cut once, along its middle. A shape can also be thin in one place only, like a narrow bridge between two wide parts: that bridge is left out too. A strip between two separate shapes is different: both of its edges are cut, but it is so thin that it may tear when you weed or lift the piece. Move those shapes apart in your drawing app, or with Edit shapes.";

/// [`THIN_SLIVERS_AND_STRIPS_HINT`] for an object that cannot be entered
/// to edit its shapes (a linked outline): without Edit shapes.
pub const THIN_SLIVERS_AND_STRIPS_HINT_PLAIN: &str = "Both edges of a part that is left out lie inside the swing of the blade tip, so the knife cannot follow them. Make such shapes wider in your drawing app, or give them a stroke: a stroked thin shape is cut once, along its middle. A shape can also be thin in one place only, like a narrow bridge between two wide parts: that bridge is left out too. A strip between two separate shapes is different: both of its edges are cut, but it is so thin that it may tear when you weed or lift the piece. Move those shapes apart in your drawing app.";

/// [`THIN_STRIPS_HINT`] for a text: its letters are made in FlatCraft,
/// so the advice is about the text's own settings. A text's strips lie
/// between its letters or lines ([`thin_strips`] takes a letter with its
/// holes as one shape). A text has no slivers: its paths are strokes,
/// cut along their middle, so it needs no hint of its own for them.
pub const THIN_TEXT_STRIPS_HINT: &str = "Both edges of such a strip are cut, but it is so thin that it may tear when you weed or lift the letters. Give the letters more room: more letter spacing or line spacing, or a bigger size.";

/// Whether the window can go inside `o` to edit its shapes, as
/// `commands::shapes::target` allows: not a test pattern, not a linked
/// outline, not a text or handwriting, not a basic shape.
fn can_edit_shapes(o: &JobObject) -> bool {
    o.test_pattern.is_none() && o.outline.is_none() && !o.text && !o.handwriting && !o.basic_shape
}

/// The thin strips between two shapes of `o` ([`thin_strips`]), on the
/// pieces of its own cut; a visible outline is measured as object
/// outlines, as [`measure`] does.
fn object_strips(input: &JobInput, o: &JobObject, limits: &Limits) -> usize {
    // A test pattern is thin on purpose: its small details find the
    // blade's limit.
    if o.test_pattern.is_some() {
        return 0;
    }
    let options = if o.cut.mode == CutMode::VisibleOutline {
        CutOptions {
            mode: CutMode::ObjectOutlines,
            ..o.cut
        }
    } else {
        o.cut
    };
    let (pieces, _) = pieces_as(input, o, &options);
    thin_strips(
        &pieces,
        options.mode,
        o.keep,
        limits.tolerance_mm,
        limits.min_feature_mm,
        o.text,
    )
}

/// The `thin_slivers` issue: the filled slivers in `facts` of `o` are dropped,
/// and `strips` thin strips between two of its shapes ([`thin_strips`])
/// are cut along both edges and may tear.
fn thin_slivers(
    o: &JobObject,
    facts: PieceFacts,
    strips: usize,
    limits: &Limits,
    severity: Severity,
) -> Issue {
    let slivers = facts.slivers;
    let sliver_text =
        (slivers > 0).then(|| crate::cutgeom::too_thin(facts, &mm(limits.min_width_mm)));
    let strip_text = (strips > 0).then(|| {
        let feature = mm(limits.min_feature_mm);
        if strips == 1 {
            format!(
                "1 strip between two of its shapes is thinner than {feature}, so it may tear when you cut or weed it."
            )
        } else {
            format!(
                "{strips} strips between its shapes are thinner than {feature}, so they may tear when you cut or weed them."
            )
        }
    });
    let edit = can_edit_shapes(o);
    let (text, hint) = match (sliver_text, strip_text) {
        // A text's letters are changed in its own settings, not in a
        // drawing app or as shapes.
        // No text arm for slivers: text paths are strokes only, so slivers cannot happen.
        (None, Some(strip)) if o.text => (strip, THIN_TEXT_STRIPS_HINT),
        (Some(sliver), Some(strip)) => (
            format!("{sliver} {strip}"),
            if edit {
                THIN_SLIVERS_AND_STRIPS_HINT
            } else {
                THIN_SLIVERS_AND_STRIPS_HINT_PLAIN
            },
        ),
        (None, Some(strip)) => (
            strip,
            if edit {
                THIN_STRIPS_HINT
            } else {
                THIN_STRIPS_HINT_PLAIN
            },
        ),
        (Some(sliver), None) => (sliver, THIN_SLIVERS_HINT),
        (None, None) => (String::new(), THIN_SLIVERS_HINT),
    };
    Issue {
        code: Code::ThinSlivers,
        severity,
        hidden: false,
        object_ids: vec![o.id.0],
        paths: slivers + strips,
        message: format!("{}: {text}", quoted(&o.name)),
        hint: hint.into(),
        fixes: Vec::new(),
    }
}

/// How many thin strips of kept material lie between two different paths
/// of one object: places where closed cut lines of two different source
/// paths come closer than `limit` (the minimum feature size, as for two
/// objects in `objects_close`) without crossing or touching, with kept
/// material between them. Both edges of such a strip are cut, so it may
/// tear when it is cut or weeded. What is kept follows `keep`, read at
/// the middle of the closest approach: inside an odd number of the
/// object's closed cut lines for pieces, outside them (the stencil's
/// sheet, a thin bridge between two letters) for a stencil, and either
/// side when both are kept. One strip per pair of lines.
///
/// A strip inside one path is the cut's own business: a fill thinner
/// than half the blade offset is dropped as a sliver and counted in
/// [`PieceFacts::slivers`]. So only pairs of lines from two different
/// paths count here, and no strip is counted twice. Lines that cross or
/// touch are the design (or a shape edit, `shapes_cross`), so such a pair
/// is never a strip.
///
/// Only the modes that cut every path on its own take part: all lines,
/// object outlines and visible outline (the check measures it as object
/// outlines; the job reads its clipped pieces, whose cut-off lines are
/// open and so never take part). A merged outline welds the paths, so
/// there is no line between them; its thin joins are `weld_split`.
///
/// Cost, for V points in R closed lines: flattening O(V); the pairs whose
/// boxes, grown by `limit`, meet come from the grid of [`touching_boxes`]
/// (about O(R) for boxes of like size). For each such pair, P, each line
/// is cut down to its segments near the other's box ([`near_runs`], a
/// scan of both lines), and only those are compared ([`closest`]: each
/// segment pair with a box test for short stretches, the grid of
/// [`approach`] for long ones). The material test of each of the K close pairs looks only
/// at the lines whose boxes hold the point, found in a grid of the boxes
/// ([`BoxIndex`]); a close pair whose gap crosses or touches another line
/// (a shape lies between the two) is no strip, asked of a grid of all segments
/// built once. In all about O(V + R + P * (points of a pair) + K * m),
/// m the lines over one point: a few for a trace.
///
/// With `by_shape` (a text, whose source writes every ring as its own
/// path), the rings are first grouped into shapes: an outer ring with the
/// holes it holds is one shape, so a letter's own stroke (the ring of an
/// O around its counter) is never a strip between shapes, as for a letter
/// imported as one path. Strips between letters or lines still count.
fn thin_strips(
    pieces: &[CutPiece],
    mode: CutMode,
    keep: KeepMode,
    tolerance: f64,
    limit: f64,
    by_shape: bool,
) -> usize {
    if mode == CutMode::MergedOutline || !(limit.is_finite() && limit > tolerance.max(0.0)) {
        return 0;
    }
    // Every closed cut line of a source path, on its own.
    let mut rings: Vec<(usize, Lines)> = Vec::new();
    for piece in pieces {
        let Some(source) = piece.source else {
            continue;
        };
        let Some(lines) = Lines::of(std::slice::from_ref(piece), tolerance) else {
            continue;
        };
        for (line, closed) in lines.lines {
            if !closed || line.len() <= 3 {
                continue;
            }
            let bounds = line
                .iter()
                .skip(1)
                .fold(Rect::from_points(line[0], line[0]), |b, p| b.union_pt(*p));
            rings.push((
                source,
                Lines {
                    lines: vec![(line, true)],
                    bounds,
                },
            ));
        }
    }
    if by_shape {
        group_by_shape(&mut rings);
    }
    let sources = rings
        .iter()
        .map(|(s, _)| *s)
        .collect::<std::collections::BTreeSet<_>>();
    if sources.len() < 2 {
        return 0;
    }
    let half = limit / 2.0;
    let boxes: Vec<Rect> = rings
        .iter()
        .map(|(_, l)| l.bounds.inflate(half, half))
        .collect();
    let index = BoxIndex::new(rings.iter().map(|(_, l)| l.bounds));
    // Kept material at `q`, by the keep mode.
    let kept = |q: Point| {
        let odd = index
            .holding(q)
            .filter(|&k| {
                let line = &rings[k].1.lines[0].0;
                flatcraft_path::containment::point_in_ring(q, &line[..line.len() - 1]) == Some(true)
            })
            .count()
            % 2
            == 1;
        match keep {
            KeepMode::Pieces => odd,
            KeepMode::Stencil => !odd,
            KeepMode::Both => true,
        }
    };
    // Every closed line's segments, tagged with the line, built at the
    // first close pair.
    let edges = std::cell::OnceCell::new();
    // True if the gap `p`-`q` between lines `i` and `j` crosses or
    // touches another line: a shape lies between them, so they leave no
    // strip.
    let crossed = |p: Point, q: Point, i: usize, j: usize| {
        let edges = edges.get_or_init(|| {
            let mut grid = flatcraft_path::grid::SegmentGrid::default();
            for (k, (_, l)) in rings.iter().enumerate() {
                for w in l.lines[0].0.windows(2) {
                    grid.insert(w[0], w[1], k);
                }
            }
            grid
        });
        edges.along(p, q).into_iter().any(|id| {
            let (a, b, k) = edges.segment(id);
            k != i && k != j && segment_gap(p, q, a, b).0 <= tolerance
        })
    };
    touching_boxes(&boxes)
        .into_iter()
        .filter(|&(i, j)| rings[i].0 != rings[j].0)
        .filter(|&(i, j)| {
            let (a, b) = (&rings[i].1, &rings[j].1);
            // Only the stretches of each line near the other's box: a hole
            // well inside its shape leaves nothing of the shape's line.
            let (Some(a), Some(b)) = (
                near_runs(a, b.bounds.inflate(limit, limit)),
                near_runs(b, a.bounds.inflate(limit, limit)),
            ) else {
                return false;
            };
            match closest(&a, &b, limit) {
                Some((gap, p, q)) if gap > tolerance && gap < limit => {
                    !crossed(p, q, i, j) && kept(p.midpoint(q))
                }
                _ => false,
            }
        })
        .count()
}

/// A grid of boxes, for the boxes that hold a point. The cells are about
/// one box wide; a box over too many cells is asked on every query.
struct BoxIndex {
    boxes: Vec<Rect>,
    cell: f64,
    cells: std::collections::HashMap<(i64, i64), Vec<usize>>,
    huge: Vec<usize>,
}

impl BoxIndex {
    /// Cells one box covers at most before it is kept apart.
    const MAX_CELLS: i64 = 64;

    fn new(boxes: impl IntoIterator<Item = Rect>) -> Self {
        let boxes: Vec<Rect> = boxes.into_iter().collect();
        let mean = boxes.iter().map(|b| b.width().max(b.height())).sum::<f64>()
            / boxes.len().max(1) as f64;
        let cell = if mean.is_finite() {
            mean.max(1e-3)
        } else {
            1.0
        };
        let mut index = Self {
            boxes,
            cell,
            cells: Default::default(),
            huge: Vec::new(),
        };
        for (i, b) in index.boxes.iter().enumerate() {
            let ((x0, y0), (x1, y1)) = (index.key(b.x0, b.y0), index.key(b.x1, b.y1));
            let cells = x1
                .checked_sub(x0)
                .and_then(|w| w.checked_add(1))
                .zip(y1.checked_sub(y0).and_then(|h| h.checked_add(1)))
                .and_then(|(w, h)| w.checked_mul(h));
            if cells.is_none_or(|c| c > Self::MAX_CELLS) {
                index.huge.push(i);
                continue;
            }
            for x in x0..=x1 {
                for y in y0..=y1 {
                    index.cells.entry((x, y)).or_default().push(i);
                }
            }
        }
        index
    }

    fn key(&self, x: f64, y: f64) -> (i64, i64) {
        (
            (x / self.cell).floor() as i64,
            (y / self.cell).floor() as i64,
        )
    }

    /// The boxes that hold `q`, each once.
    fn holding(&self, q: Point) -> impl Iterator<Item = usize> + '_ {
        let (x, y) = self.key(q.x, q.y);
        self.cells
            .get(&(x, y))
            .into_iter()
            .flatten()
            .chain(self.huge.iter())
            .copied()
            .filter(move |&k| {
                let b = self.boxes[k];
                b.x0 <= q.x && q.x <= b.x1 && b.y0 <= q.y && q.y <= b.y1
            })
    }
}

/// [`approach`] for the short stretches [`near_runs`] leaves: every pair
/// of segments, with a box test first, which costs less than the grid of
/// [`approach`] for a few dozen segments a side. Longer stretches go
/// through that grid.
fn closest(a: &Lines, b: &Lines, reach: f64) -> Option<(f64, Point, Point)> {
    /// Above this many segment pairs the grid of [`approach`] is cheaper.
    const PLAIN_PAIRS: usize = 1 << 14;
    let segments = |l: &Lines| -> Vec<(Point, Point, Rect)> {
        l.lines
            .iter()
            .flat_map(|(pts, _)| pts.windows(2))
            .map(|w| (w[0], w[1], Rect::from_points(w[0], w[1])))
            .collect()
    };
    let (sa, sb) = (segments(a), segments(b));
    if sa.len().saturating_mul(sb.len()) > PLAIN_PAIRS {
        return approach(a, b, reach);
    }
    let mut best: Option<(f64, Point, Point)> = None;
    for &(a0, a1, ba) in &sa {
        let r = best.map_or(reach, |b| b.0);
        let near = ba.inflate(r, r);
        for &(b0, b1, bb) in &sb {
            if !near.overlaps(bb) {
                continue;
            }
            let found = segment_gap(a0, a1, b0, b1);
            if found.0 <= reach && best.is_none_or(|b| found.0 < b.0) {
                best = Some(found);
            }
        }
    }
    best
}

/// The runs of segments of `lines` whose boxes meet `area`, as open
/// lines; `None` when there is none. The closest approach to anything
/// inside `area`, up to the distance `area` was grown by, lies on them.
fn near_runs(lines: &Lines, area: Rect) -> Option<Lines> {
    let mut runs: Vec<(Vec<Point>, bool)> = Vec::new();
    for (line, _) in &lines.lines {
        let mut run: Vec<Point> = Vec::new();
        for w in line.windows(2) {
            if Rect::from_points(w[0], w[1]).overlaps(area) {
                if run.is_empty() {
                    run.push(w[0]);
                }
                run.push(w[1]);
            } else if !run.is_empty() {
                runs.push((std::mem::take(&mut run), false));
            }
        }
        if !run.is_empty() {
            runs.push((run, false));
        }
    }
    let bounds = runs
        .iter()
        .flat_map(|(r, _)| r.iter())
        .fold(None, |b: Option<Rect>, p| {
            Some(b.map_or(Rect::from_points(*p, *p), |b| b.union_pt(*p)))
        })?;
    Some(Lines {
        lines: runs,
        bounds,
    })
}

/// The hint of [`Code::WeldSplit`].
pub const WELD_SPLIT_HINT: &str = "Where the shapes of a merged outline touch only along a very thin strip, the knife cannot cut that strip: both of its edges lie inside the swing of the blade tip. So the parts are cut as separate pieces, each in full. If they should stay one piece, move them so they overlap more. If separate pieces are fine, nothing needs to change.";

/// The `weld_split` issue: in the merged outline of `o`, `n` places where
/// parts meet only along a strip too thin to cut.
fn weld_split(o: &JobObject, n: usize, limits: &Limits) -> Issue {
    let what = if n == 1 {
        "two parts meet only along a strip".to_string()
    } else {
        format!("parts meet in {n} places only along strips")
    };
    Issue {
        code: Code::WeldSplit,
        severity: Severity::Info,
        hidden: false,
        object_ids: vec![o.id.0],
        paths: n,
        message: format!(
            "The merged outline of {}: {what} thinner than {}, so they are cut as separate pieces.",
            quoted(&o.name),
            mm(limits.min_width_mm)
        ),
        hint: WELD_SPLIT_HINT.into(),
        fixes: Vec::new(),
    }
}

/// Gives every ring of `rings` the source of its shape: an outer ring
/// (inside an even number of rings) keeps a source of its own, a hole
/// takes the one of the smallest ring around it. The rings do not cross.
fn group_by_shape(rings: &mut [(usize, Lines)]) {
    let n = rings.len();
    let inside = |i: usize, k: usize| {
        let p = rings[i].1.lines[0].0[0];
        let ring = &rings[k].1.lines[0].0;
        rings[k].1.bounds.contains(p)
            && flatcraft_path::containment::point_in_ring(p, &ring[..ring.len() - 1]) == Some(true)
    };
    let area = |k: usize| rings[k].1.bounds.area();
    let mut shape = vec![0; n];
    let mut parent = vec![None; n];
    let mut depth = vec![0; n];
    for i in 0..n {
        for k in (0..n).filter(|&k| k != i && inside(i, k)) {
            depth[i] += 1;
            if parent[i].is_none_or(|p: usize| area(k) < area(p)) {
                parent[i] = Some(k);
            }
        }
    }
    // A fresh number per outer ring, past every path's own.
    let base = rings.iter().map(|(s, _)| *s).max().unwrap_or(0) + 1;
    for i in 0..n {
        shape[i] = match parent[i] {
            Some(p) if depth[i] % 2 == 1 => base + p,
            _ => base + i,
        };
    }
    for (r, s) in rings.iter_mut().zip(shape) {
        r.0 = s;
    }
}

/// The `thin_slivers` issue of an object the job does cut.
pub(crate) fn thin_slivers_issue(
    input: &JobInput,
    o: &JobObject,
    facts: PieceFacts,
    pieces: &[CutPiece],
) -> Option<Issue> {
    let limits = Limits::of(input);
    // A test pattern is thin on purpose, as in `object_strips`.
    let strips = if o.test_pattern.is_some() {
        0
    } else {
        thin_strips(
            pieces,
            o.cut.mode,
            o.keep,
            limits.tolerance_mm,
            limits.min_feature_mm,
            o.text,
        )
    };
    (facts.slivers > 0 || strips > 0)
        .then(|| thin_slivers(o, facts, strips, &limits, Severity::Warning))
}

/// The `fill_ignored` issue of an object the job does cut.
pub(crate) fn fill_ignored_issue(
    input: &JobInput,
    o: &JobObject,
    n: usize,
    tolerance: f64,
) -> Option<Issue> {
    (n > 0).then(|| fill_ignored(input, o, n, tolerance, Severity::Warning))
}

/// The `fill_ignored` issue. Its fix (all lines) is withheld when all
/// lines would cut filled shapes of the object as open lines (the
/// `open_paths` fix would switch back).
fn fill_ignored(
    input: &JobInput,
    o: &JobObject,
    n: usize,
    tolerance: f64,
    severity: Severity,
) -> Issue {
    let what = count(
        n,
        "filled shape has no area or is",
        "filled shapes have no area or are",
    );
    let them = if n == 1 { "it" } else { "them" };
    let limits = Limits::of(input);
    let as_lines = measure(
        input,
        o,
        &with_mode(o, CutMode::AllLines),
        limits.min_feature_mm,
    );
    let lines_ok = as_lines.open == as_lines.gaps;
    let shared = members(input, o);
    Issue {
        code: Code::FillIgnored,
        severity,
        hidden: false,
        object_ids: if lines_ok {
            shared.clone()
        } else {
            vec![o.id.0]
        },
        paths: n,
        message: format!(
            "{}: {what} thinner than {}, so the line mode Object outlines cuts nothing of {them}.",
            quoted(&o.name),
            mm(tolerance)
        ),
        hint: if lines_ok {
            "The line mode All lines cuts every path as drawn, these too.".into()
        } else {
            "All lines would cut these, but cut the filled shapes of this object as open lines. Draw these lines as strokes, or move them to their own object.".into()
        },
        fixes: if lines_ok {
            vec![Fix {
                label: "Cut all lines".into(),
                description: format!(
                    "Switches this object to the line mode All lines: every path is cut as drawn, filled or not.{}",
                    shared_note(&shared)
                ),
                command: "object.set_cut_options".into(),
                args: json!({ "ids": [o.id.0], "mode": "all_lines" }),
            }]
        } else {
            Vec::new()
        },
    }
}

/// The hint of a test pattern larger than the cutting area.
pub const PATTERN_LARGER_HINT: &str = "Test patterns must be cut at their true size, so they are never scaled. Make the test pattern narrower in its panel, switch tests off, or pick a bigger mat or a wider material.";

/// The label of the fix that packs a test pattern as wide as the cutting
/// area.
pub const FIT_PATTERN_WIDTH: &str = "Fit the width";

/// "Fit the width" for the test pattern `o` on `area`: offered only when
/// the pattern's smallest width fits the area and, packed that wide, it
/// is not higher than the area. Then the pattern is no longer larger than
/// the area; it keeps its place, so a page whose left edge is right of the
/// area's left edge can still stick out, and that is the plain "outside
/// the cutting area" issue after the fix.
fn fit_pattern_width(o: &JobObject, area: Rect) -> Option<Fix> {
    // The slack `object.set_test_pattern` allows below the smallest.
    const EPS: f64 = 1e-6;
    let p = o.test_pattern.as_ref()?;
    let f = crate::patterns::frontier(&p.tests, &p.ladder);
    let width = area.width();
    // The frontier's widest entry is also its lowest (the height falls as
    // the width grows), so the height at the area's width is the lowest
    // the pattern can be there: one height check is enough.
    if f.min_width() > width + EPS
        || f.for_width(width).page.y > area.height() + crate::commands::AREA_SLACK_MM
    {
        return None;
    }
    Some(Fix {
        label: FIT_PATTERN_WIDTH.into(),
        description: "Packs the tests onto a page as wide as the cutting area. The tests keep their size, so the pattern gets taller.".into(),
        command: "object.set_test_pattern".into(),
        args: json!({ "id": o.id.0, "width_mm": width }),
    })
}

/// The hint of an outline that does not fit the cutting area: the
/// originals decide where it lies, so they are what to move.
const OUTLINE_AREA_HINT: &str =
    "The outline reaches past the cutting area. Move the original, or use a smaller distance.";

/// The hints of a linked outline: nothing left of it, parts of the
/// originals without one, and a band thinner than the blade cuts.
fn outline_issues(o: &JobObject, limits: &Limits) -> Vec<Issue> {
    let Some(f) = &o.outline else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if f.vanished {
        out.push(vanished_issue(o, f));
        return out;
    }
    if f.parts_lost > 0 {
        let original = quoted(&f.source_name);
        out.push(Issue {
            code: Code::OffsetPartsLost,
            severity: Severity::Info,
            hidden: false,
            object_ids: vec![o.id.0],
            paths: f.parts_lost,
            message: if f.parts_lost == 1 {
                format!("1 part of {original} has no outline.")
            } else {
                format!("{} parts of {original} have no outline.", f.parts_lost)
            },
            hint: format!(
                "They are thinner than twice {}, so an outline on the inside leaves nothing of them. Use a smaller distance if you need them.",
                mm(f.distance_mm)
            ),
            fixes: Vec::new(),
        });
    }
    let width = 2.0 * f.distance_mm;
    if f.side == flatcraft_core::offset::Side::Both && width < limits.min_feature_mm {
        out.push(Issue {
            code: Code::OffsetBandThin,
            severity: Severity::Info,
            hidden: false,
            object_ids: vec![o.id.0],
            paths: 0,
            message: format!("The band of {} is {} wide.", quoted(&o.name), mm(width)),
            hint: format!(
                "That is below the smallest detail your blade cuts cleanly ({}), so it may tear while you weed. Use a bigger distance.",
                mm(limits.min_feature_mm)
            ),
            fixes: Vec::new(),
        });
    }
    out
}

/// The hint of [`Code::ShapesCross`].
pub const SHAPES_CROSS_HINT: &str = "Where lines cross, the blade cuts both and the bits in between come out as extra pieces. A hole moved out of its shape comes out as a piece. Move the shape back, or reset it.";

/// The hint of [`Code::ShapesHidden`].
pub const SHAPES_HIDDEN_HINT: &str = "Hidden shapes are not cut. Show them again if you need them.";

/// The hints of an object with shape edits: shapes that cross after the
/// edits, and hidden shapes. Linked copies share their shapes, so each
/// names every member (`shared`) once.
fn shapes_issues(o: &JobObject, shared: &[u64]) -> Vec<Issue> {
    let Some(f) = &o.shapes else {
        return Vec::new();
    };
    let name = quoted(&o.name);
    let id = o.id.0;
    let mut out = Vec::new();
    if !f.crossing.is_empty() {
        out.push(Issue {
            code: Code::ShapesCross,
            severity: Severity::Warning,
            hidden: false,
            object_ids: shared.to_vec(),
            paths: f.crossing.len(),
            message: format!("Shapes of {name} cross after your edits."),
            hint: SHAPES_CROSS_HINT.into(),
            fixes: vec![Fix {
                label: "Reset these shapes".into(),
                description: format!(
                    "Puts these shapes back the way the file has them: same place, size and turn.{}",
                    shared_note(shared)
                ),
                command: "shape.reset".into(),
                args: json!({ "id": id, "shapes": f.crossing }),
            }],
        });
    }
    if f.hidden > 0 {
        out.push(Issue {
            code: Code::ShapesHidden,
            severity: Severity::Info,
            hidden: false,
            object_ids: shared.to_vec(),
            paths: f.hidden,
            message: if f.hidden == 1 {
                format!("1 shape of {name} is hidden.")
            } else {
                format!("{} shapes of {name} are hidden.", f.hidden)
            },
            hint: SHAPES_HIDDEN_HINT.into(),
            fixes: vec![Fix {
                label: "Show them".into(),
                description: format!(
                    "Shows every hidden shape of this object again, so it is cut again.{}",
                    shared_note(shared)
                ),
                command: "shape.show".into(),
                args: json!({ "id": id }),
            }],
        });
    }
    out
}

/// Why nothing is left of an outline: only an inside distance eats a
/// shape up; outside, the original itself has nothing to outline.
fn vanished_hint(f: &crate::job::OutlineFacts) -> String {
    let original = quoted(&f.source_name);
    if f.side != flatcraft_core::offset::Side::Inside {
        return format!("{original} has nothing left to outline.");
    }
    format!(
        "{} inside is more than half of the narrowest part of {original}. Use a smaller distance or Outside. Until then nothing of {original} is cut either.",
        mm(f.distance_mm)
    )
}

/// The issue of an outline that nothing is left of.
fn vanished_issue(o: &JobObject, f: &crate::job::OutlineFacts) -> Issue {
    Issue {
        code: Code::OffsetVanished,
        severity: Severity::Warning,
        hidden: false,
        object_ids: vec![o.id.0],
        paths: 0,
        message: format!("Nothing is left of the outline {}.", quoted(&o.name)),
        hint: vanished_hint(f),
        fixes: vec![Fix {
            label: "Delete the outline".into(),
            description: "Removes the empty outline. The original is cut again.".into(),
            command: "object.delete".into(),
            args: json!({ "ids": [o.id.0] }),
        }],
    }
}

/// The issue of an object with bounds `b` that is larger than `area` or
/// does not lie inside it. With `largest` only its size counts.
fn area_issue(
    o: &JobObject,
    b: Rect,
    area: Rect,
    largest: Option<Largest>,
    shared: &[u64],
) -> Option<Issue> {
    // The slack of `inside` on one edge: anything not larger than this
    // fits, and clamped to the left (top) edge it passes `inside`.
    // Anything larger gets "Scale to fit".
    const EPS: f64 = crate::commands::AREA_SLACK_MM;
    let name = quoted(&o.name);
    let id = o.id.0;
    if b.width() > area.width() + EPS || b.height() > area.height() + EPS {
        let too_large = largest.and_then(|l| l.too_large(b.size()));
        let in_place = || {
            format!(
                "{name} is {} x {}, larger than the cutting area ({} x {}).",
                mm(b.width()).trim_end_matches(" mm"),
                mm(b.height()),
                mm(area.width()).trim_end_matches(" mm"),
                mm(area.height())
            )
        };
        let message = too_large.map_or_else(in_place, |t| t.of_object(&name));
        // Test patterns only tell the truth at their true size: no
        // scaling for them. A pattern object can be packed narrower; tests
        // brought in from a file cannot.
        if o.outline.is_some() {
            // Scaling the originals keeps the distance, so the scaled
            // outline would not fit by the same factor: no scale fix.
            return Some(Issue {
                code: Code::LargerThanArea,
                severity: Severity::Error,
                hidden: false,
                object_ids: vec![id],
                paths: 0,
                message,
                hint: if largest.is_some() {
                    crate::start::OUTLINE_SIZE_HINT.into()
                } else {
                    OUTLINE_AREA_HINT.into()
                },
                fixes: Vec::new(),
            });
        }
        if !crate::patterns::sheet_tests(o.geometry.iter()).is_empty() {
            return Some(Issue {
                code: Code::LargerThanArea,
                severity: Severity::Error,
                hidden: false,
                object_ids: shared.to_vec(),
                paths: 0,
                message,
                hint: PATTERN_LARGER_HINT.into(),
                fixes: fit_pattern_width(o, area).into_iter().collect(),
            });
        }
        let wf = (area.width() - FIT_MARGIN_MM) / b.width();
        let hf = (area.height() - FIT_MARGIN_MM) / b.height();
        let f = wf.min(hf);
        let mut args = if wf <= hf {
            json!({ "ids": [id], "width_mm": b.width() * f })
        } else {
            json!({ "ids": [id], "height_mm": b.height() * f })
        };
        let anchor = fit_anchor(b, f, area);
        args["anchor"] = json!(anchor.0);
        let and_move = if anchor.1 {
            ""
        } else {
            " If it then sticks out, Move onto the mat puts it on."
        };
        if let Some(t) = too_large {
            // Any anchor: the place does not matter.
            args["anchor"] = json!("center");
            return Some(Issue {
                code: Code::LargerThanArea,
                severity: Severity::Error,
                hidden: false,
                object_ids: shared.to_vec(),
                paths: 0,
                message,
                hint: t.advice(),
                fixes: vec![Fix {
                    label: "Scale to fit the roll".into(),
                    description: format!(
                        "Scales the object down, keeping its proportions, until it fits on the roll.{}",
                        shared_note(shared)
                    ),
                    command: "object.scale".into(),
                    args,
                }],
            });
        }
        return Some(Issue {
            code: Code::LargerThanArea,
            severity: Severity::Error,
            hidden: false,
            object_ids: shared.to_vec(),
            paths: 0,
            message,
            hint: format!(
                "Scale it down to fit, or pick a bigger mat in the job settings.{and_move}"
            ),
            fixes: vec![Fix {
                label: "Scale to fit the mat".into(),
                description: format!(
                    "Scales the object down, keeping its proportions, until it fits the cutting area.{}",
                    shared_note(shared)
                ),
                command: "object.scale".into(),
                args,
            }],
        });
    }
    if largest.is_some() || crate::commands::inside(b, area) {
        return None;
    }
    // A box up to EPS wider than the area goes to its left (top) edge;
    // the upper bound never falls below the lower one.
    let x = clamp_in(b.x0, b.width(), area.x0, area.x1);
    let y = clamp_in(b.y0, b.height(), area.y0, area.y1);
    let overlaps = b.intersect(area).area() > 0.0;
    let message = if overlaps {
        format!("{name} sticks out of the cutting area.")
    } else {
        format!("{name} is outside the cutting area.")
    };
    Some(Issue {
        code: Code::OutsideArea,
        severity: Severity::Error,
        hidden: false,
        object_ids: vec![id],
        paths: 0,
        message,
        hint: if o.outline.is_some() {
            OUTLINE_AREA_HINT.into()
        } else {
            "The knife only reaches the cutting area. Move it onto the mat.".into()
        },
        fixes: vec![Fix {
            label: "Move onto the mat".into(),
            description: "Moves the object the shortest way into the cutting area. Its size stays."
                .into(),
            command: "object.move".into(),
            args: json!({ "ids": [id], "x_mm": x, "y_mm": y }),
        }],
    })
}

/// The start of a span of length `len` at `at`, moved the shortest way
/// into `lo..hi`. A span up to the slack longer than the range is centred
/// on it, so it reaches over each end by at most half the slack. The
/// bounds never cross.
fn clamp_in(at: f64, len: f64, lo: f64, hi: f64) -> f64 {
    if len >= hi - lo {
        lo - (len - (hi - lo)) / 2.0
    } else {
        at.clamp(lo, hi - len)
    }
}

/// The anchor for a "Scale to fit": the first one about which the scaled
/// box lies inside the area, and whether one did.
fn fit_anchor(b: Rect, f: f64, area: Rect) -> (&'static str, bool) {
    let anchors: [(&str, Point); 5] = [
        ("top_left", Point::new(b.x0, b.y0)),
        ("top_right", Point::new(b.x1, b.y0)),
        ("bottom_left", Point::new(b.x0, b.y1)),
        ("bottom_right", Point::new(b.x1, b.y1)),
        ("center", b.center()),
    ];
    for (name, p) in anchors {
        let scaled = Rect::new(
            p.x + (b.x0 - p.x) * f,
            p.y + (b.y0 - p.y) * f,
            p.x + (b.x1 - p.x) * f,
            p.y + (b.y1 - p.y) * f,
        );
        if crate::commands::inside(scaled, area) {
            return (name, true);
        }
    }
    ("center", false)
}

/// What to do about objects that do not fit their Auto-arrange group,
/// when its Layout is Grid.
pub const OVERFLOW_HINT: &str =
    "Make the frame bigger, take objects out of the group, or switch Layout to Pack tight.";

/// What to do about objects that do not fit their Auto-arrange group,
/// when its Layout is Pack tight already.
pub const OVERFLOW_HINT_PACKED: &str =
    "Make the frame bigger, lower the spacing, or take objects out of the group.";

/// One overflow issue per Auto-arrange or Auto-copy group with members
/// that do not fit its frame, in the order of their first object; with
/// `ids`, only the groups one of whose objects is in it. It names every
/// object the group left over; its code, message and hint are those of
/// the group's kind ([`crate::auto_group::texts`]): an Auto-arrange
/// group counts objects, an Auto-copy group copies.
fn overflow_issues(input: &JobInput, ids: Option<&[ObjectId]>) -> Vec<Issue> {
    use crate::auto_group::{Kind, overflow_note, texts};
    let mut groups: Vec<(ObjectId, Kind, Vec<u64>, bool)> = Vec::new();
    for o in &input.objects {
        let Some(g) = o.overflow_of else {
            continue;
        };
        let wanted = ids.is_none_or(|ids| ids.contains(&o.id));
        match groups.iter_mut().find(|(x, ..)| *x == g) {
            Some((_, _, list, any)) => {
                list.push(o.id.0);
                *any |= wanted;
            }
            None => groups.push((
                g,
                o.overflow_kind.unwrap_or(Kind::Arrange),
                vec![o.id.0],
                wanted,
            )),
        }
    }
    groups
        .into_iter()
        .filter(|(.., wanted)| *wanted)
        .map(|(g, kind, object_ids, _)| {
            let t = texts(kind);
            let (code, n) = match kind {
                Kind::Arrange => (Code::AutoArrangeOverflow, object_ids.len()),
                Kind::Copy => (
                    Code::AutoCopyOverflow,
                    input.auto_waiting.get(&g).copied().unwrap_or_default(),
                ),
            };
            Issue {
                code,
                severity: Severity::Warning,
                hidden: false,
                message: overflow_note(kind, n),
                object_ids,
                paths: 0,
                hint: match input.auto_layouts.get(&g) {
                    Some(flatcraft_core::auto_arrange::Layout::Grid) => t.overflow_hint,
                    _ => t.overflow_hint_packed,
                }
                .into(),
                fixes: Vec::new(),
            }
        })
        .collect()
}

// ---------------------------------------------------------------- pairs

/// The hint about objects that nearly touch, with the minimum gap.
fn objects_close_hint(limit: f64) -> String {
    format!(
        "Close shaves can be part of the design. If they are not, move the objects at least {} apart, the narrowest strip this blade cuts cleanly. If they are, hide this hint for the pair.",
        mm(limit)
    )
}

/// The hint about objects that overlap.
pub const OBJECTS_OVERLAP_HINT: &str = "Overlapping objects can be part of the design, like a sticker on a sticker. If they are not, move one of them away. If they are, hide this hint for the pair.";

/// The cut lines of one object for the pair checks: flattened polylines,
/// each with whether it is closed, and their box.
struct Lines {
    lines: Vec<(Vec<Point>, bool)>,
    bounds: Rect,
}

impl Lines {
    /// The lines of `pieces`, flattened; dashes are left out, since they
    /// hold the material together.
    fn of(pieces: &[CutPiece], tolerance: f64) -> Option<Self> {
        let mut lines: Vec<(Vec<Point>, bool)> = Vec::new();
        for piece in pieces.iter().filter(|p| !p.dash) {
            let mut cur: Vec<Point> = Vec::new();
            let finish =
                |cur: &mut Vec<Point>, closed: bool, lines: &mut Vec<(Vec<Point>, bool)>| {
                    if closed && cur.len() > 1 {
                        cur.push(cur[0]);
                    }
                    if cur.len() > 1 {
                        lines.push((std::mem::take(cur), closed));
                    } else {
                        cur.clear();
                    }
                };
            flatcraft_path::flatten::lines(piece.path.iter(), tolerance.max(0.01), |el| match el {
                PathEl::MoveTo(q) => {
                    finish(&mut cur, false, &mut lines);
                    cur.push(q);
                }
                PathEl::LineTo(q) => cur.push(q),
                PathEl::ClosePath => finish(&mut cur, true, &mut lines),
                _ => {}
            });
            finish(&mut cur, false, &mut lines);
        }
        let bounds = lines
            .iter()
            .flat_map(|(l, _)| l.iter())
            .fold(None, |b: Option<Rect>, p| {
                Some(b.map_or(Rect::from_points(*p, *p), |b| b.union_pt(*p)))
            })?;
        Some(Self { lines, bounds })
    }

    fn translated(&self, d: kurbo::Vec2) -> Self {
        Self {
            lines: self
                .lines
                .iter()
                .map(|(l, c)| (l.iter().map(|p| *p + d).collect(), *c))
                .collect(),
            bounds: self.bounds + d,
        }
    }

    /// True if `q` lies in this object's material: inside an odd number
    /// of its closed lines (the middle of an O is not).
    fn holds(&self, q: Point) -> bool {
        self.lines
            .iter()
            .filter(|(l, closed)| *closed && l.len() > 3)
            .filter(|(l, _)| {
                flatcraft_path::containment::point_in_ring(q, &l[..l.len() - 1]) == Some(true)
            })
            .count()
            % 2
            == 1
    }

    fn first_point(&self) -> Option<Point> {
        self.lines.first().map(|(l, _)| l[0])
    }
}

/// The closest points of the segments `a0 a1` and `b0 b1`, and their
/// distance (0 where they cross).
fn segment_gap(a0: Point, a1: Point, b0: Point, b1: Point) -> (f64, Point, Point) {
    let cross = |o: Point, p: Point, q: Point| (p - o).cross(q - o);
    let (d1, d2) = (cross(a0, a1, b0), cross(a0, a1, b1));
    let (d3, d4) = (cross(b0, b1, a0), cross(b0, b1, a1));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        let t = d3 / (d3 - d4);
        let p = a0.lerp(a1, t);
        return (0.0, p, p);
    }
    let nearest = |p: Point, s0: Point, s1: Point| {
        let d = s1 - s0;
        let len2 = d.hypot2();
        let t = if len2 > 0.0 {
            ((p - s0).dot(d) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        s0 + d * t
    };
    let options = [
        (a0, nearest(a0, b0, b1)),
        (a1, nearest(a1, b0, b1)),
        (nearest(b0, a0, a1), b0),
        (nearest(b1, a0, a1), b1),
    ];
    options
        .into_iter()
        .map(|(p, q)| (p.distance(q), p, q))
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .expect("four options")
}

/// The closest approach of the lines `a` and `b` if they come within
/// `reach`: the gap and the closest point on each. Segments are sorted
/// into a grid of cells two `reach` wide, by marks every half cell, so
/// only segments near each other are compared (as in `cutgeom::all_near`).
fn approach(a: &Lines, b: &Lines, reach: f64) -> Option<(f64, Point, Point)> {
    use std::collections::{HashMap, HashSet};
    let cell = 2.0 * reach.max(1e-3);
    let key = |p: Point| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64);
    let segments = |l: &Lines| -> Vec<(Point, Point)> {
        l.lines
            .iter()
            .flat_map(|(pts, _)| pts.windows(2).map(|w| (w[0], w[1])))
            .collect()
    };
    let marks = |(p, q): (Point, Point)| {
        let n = (p.distance(q) / (cell / 2.0)).ceil().max(1.0) as usize;
        (0..=n).map(move |m| p.lerp(q, m as f64 / n as f64))
    };
    let sa = segments(a);
    let sb = segments(b);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, s) in sa.iter().enumerate() {
        for m in marks(*s) {
            let cells = grid.entry(key(m)).or_default();
            if cells.last() != Some(&i) {
                cells.push(i);
            }
        }
    }
    let mut best: Option<(f64, Point, Point)> = None;
    let mut seen: HashSet<(usize, usize)> = HashSet::new();
    for (j, s) in sb.iter().enumerate() {
        for m in marks(*s) {
            let (cx, cy) = key(m);
            for ox in -1..=1 {
                for oy in -1..=1 {
                    let Some(near) = grid.get(&(cx + ox, cy + oy)) else {
                        continue;
                    };
                    for &i in near {
                        if !seen.insert((i, j)) {
                            continue;
                        }
                        let (a0, a1) = sa[i];
                        let found = segment_gap(a0, a1, s.0, s.1);
                        if found.0 <= reach && best.is_none_or(|b| found.0 < b.0) {
                            best = Some(found);
                        }
                    }
                }
            }
        }
    }
    best
}

/// What the pair check found about two objects.
enum Pair {
    Overlap,
    Close { gap: f64 },
}

/// How two objects lie: overlapping (their cut lines cross or touch, or
/// one lies in the other's material), closer than `limit`, or neither.
fn pair_of(a: &Lines, b: &Lines, limit: f64, tolerance: f64) -> Option<Pair> {
    let near = a.bounds.inflate(limit, limit);
    if near.x0 > b.bounds.x1
        || b.bounds.x0 > near.x1
        || near.y0 > b.bounds.y1
        || b.bounds.y0 > near.y1
    {
        return None;
    }
    let inside =
        b.first_point().is_some_and(|q| a.holds(q)) || a.first_point().is_some_and(|q| b.holds(q));
    let near = approach(a, b, limit);
    match near {
        Some((gap, _, _)) if gap <= tolerance => Some(Pair::Overlap),
        _ if inside => Some(Pair::Overlap),
        Some((gap, _, _)) if gap < limit => Some(Pair::Close { gap }),
        _ => None,
    }
}

/// The pairs of boxes in `boxes` (each already grown by half the reach on
/// every side) that touch, as index pairs `(i, j)` with `i < j`, in order.
/// The boxes are sorted into a grid of cells about one box wide, and only
/// boxes that share a cell are compared, so a sheet of many small objects
/// costs about as many comparisons as it has objects, not their square.
fn touching_boxes(boxes: &[Rect]) -> Vec<(usize, usize)> {
    use std::collections::{BTreeSet, HashMap};
    if boxes.len() < 2 {
        return Vec::new();
    }
    let mean = boxes.iter().map(|b| b.width().max(b.height())).sum::<f64>() / boxes.len() as f64;
    let cell = mean.max(1e-3);
    // A huge object would cover too many cells: limit the cells per box,
    // so it is compared with every object near its box instead.
    const MAX_CELLS: i64 = 4096;
    let range = |lo: f64, hi: f64| ((lo / cell).floor() as i64, (hi / cell).floor() as i64);
    let mut grid: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    let mut huge: Vec<usize> = Vec::new();
    for (i, b) in boxes.iter().enumerate() {
        let (x0, x1) = range(b.x0, b.x1);
        let (y0, y1) = range(b.y0, b.y1);
        // Checked: a huge coordinate saturates the cell numbers, and
        // their difference would overflow.
        let cells = x1
            .checked_sub(x0)
            .and_then(|w| w.checked_add(1))
            .zip(y1.checked_sub(y0).and_then(|h| h.checked_add(1)))
            .and_then(|(w, h)| w.checked_mul(h));
        if cells.is_none_or(|c| c > MAX_CELLS) {
            huge.push(i);
            continue;
        }
        for x in x0..=x1 {
            for y in y0..=y1 {
                grid.entry((x, y)).or_default().push(i);
            }
        }
    }
    let mut out: BTreeSet<(usize, usize)> = BTreeSet::new();
    let mut seen: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
    let mut test = |i: usize, j: usize, out: &mut BTreeSet<(usize, usize)>| {
        let (i, j) = (i.min(j), i.max(j));
        if i == j || !seen.insert((i, j)) {
            return;
        }
        #[cfg(test)]
        tests::PAIR_BOX_TESTS.with(|n| n.set(n.get() + 1));
        let (a, b) = (boxes[i], boxes[j]);
        if a.x0 <= b.x1 && b.x0 <= a.x1 && a.y0 <= b.y1 && b.y0 <= a.y1 {
            out.insert((i, j));
        }
    };
    for members in grid.values() {
        for (k, &i) in members.iter().enumerate() {
            for &j in &members[k + 1..] {
                test(i, j, &mut out);
            }
        }
    }
    for &h in &huge {
        for j in 0..boxes.len() {
            test(h, j, &mut out);
        }
    }
    out.into_iter().collect()
}

/// True when what is cut of `a` and `b` can meet on one sheet: they are in
/// one step, or in two blade steps that are not on different sheets
/// ([`crate::steps::on_different_sheets`]; `cutting` are the
/// [`cutting_steps`]). A pen cuts nothing, so what it draws never meets what
/// another step cuts or draws.
fn on_one_sheet(
    input: &JobInput,
    cutting: &std::collections::BTreeSet<StepId>,
    a: &JobObject,
    b: &JobObject,
) -> bool {
    a.step == b.step
        || !(drawn(input, a)
            || drawn(input, b)
            || crate::steps::on_different_sheets(&input.job, a.step, b.step, |id| {
                cutting.contains(&id)
            }))
}

/// The steps that hold something to cut; a job leaves out the others. The
/// rule of `jobs::freeze::holds_a_cut`.
fn cutting_steps(input: &JobInput) -> std::collections::BTreeSet<StepId> {
    input
        .objects
        .iter()
        .filter(|o| o.cut_enabled && !crate::bridge::is_bridge(o))
        .map(|o| o.step)
        .collect()
}

/// True when `o` is in a pen step.
fn drawn(input: &JobInput, o: &JobObject) -> bool {
    input.job.step(o.step).is_some_and(|s| s.tool == Tool::Pen)
}

/// A pair inside a group, and whether its hint is turned off.
type GroupPair = ([ObjectId; 2], bool);

/// `b` on the other side of the vertical line at `x`.
fn reflected(b: Rect, x: f64) -> Rect {
    Rect::new(2.0 * x - b.x1, b.y0, 2.0 * x - b.x0, b.y1)
}

/// The job as it is cut, and the design where the cut mirrors each group in
/// place and that may bring two objects together or apart.
struct Sides<'a> {
    cut: std::borrow::Cow<'a, JobInput>,
    design: Option<std::borrow::Cow<'a, JobInput>>,
}

impl<'a> Sides<'a> {
    fn of(input: &'a JobInput) -> Self {
        use std::borrow::Cow;
        let own = Cow::Borrowed(input);
        let moves = |p: &&crate::job::InPlace| moves_a_pair(input, &p.flip);
        let Some(in_place) = input.in_place.as_ref().filter(moves) else {
            return Self {
                cut: own,
                design: None,
            };
        };
        let other = Cow::Owned(input.turned_in_place(&in_place.flip));
        let (cut, design) = match in_place.done {
            true => (own, other),
            false => (other, own),
        };
        Self {
            cut,
            design: Some(design),
        }
    }
}

/// Whether `flip` can change how two objects lie to each other: they flip
/// across different lines, and on one of their sides they are near.
fn moves_a_pair(input: &JobInput, flip: &crate::mirror::CutFlip) -> bool {
    let cut = input.cut_geometry();
    let reach = gap_limit_mm(Limits::of(input).min_feature_mm) / 2.0;
    let (axes, boxes): (Vec<Option<f64>>, Vec<Rect>) = input
        .objects
        .iter()
        .filter(|o| o.visible && o.cut_enabled && !crate::bridge::is_bridge(o))
        .filter_map(|o| {
            let b = cut.bounds(o.id)?;
            let axis = flip.axes.get(&o.id).copied();
            let both = axis.map_or(b, |x| b.union(reflected(b, x)));
            Some((axis, both.inflate(reach, reach)))
        })
        .unzip();
    touching_boxes(&boxes)
        .into_iter()
        .any(|(i, j)| axes[i] != axes[j])
}

/// The pairs that are far enough apart in the design and meet in the cut,
/// which mirrors each group in place, for the plan of that cut. The other
/// pairs are for the check of the design ([`check`]).
pub(crate) fn crossing_in_the_cut(input: &JobInput) -> Vec<Issue> {
    if input.in_place.as_ref().is_none_or(|p| !p.done) {
        return Vec::new();
    }
    let sides = Sides::of(input);
    if sides.design.is_none() {
        return Vec::new();
    }
    let all = pair_issues(&sides, None, &Limits::of(input), &|_, _| false, &|| false);
    let mut all = all.unwrap_or_default();
    all.retain(Issue::is_only_in_the_cut);
    all
}

/// What becomes of two objects that overlap; `pen`: they are drawn.
fn cuts_both(pen: bool) -> &'static str {
    match pen {
        true => "the pen draws both, one over the other",
        false => "the knife cuts through both",
    }
}

/// The hint about a pair that only the cut brings together.
const IN_PLACE_HINT: &str = "Set Mirror to Whole layout, then everything keeps its place to each other. Or move the two apart, or arrange the design again.";

/// "Mirror the whole sheet": the answer that keeps the design as it lies.
fn whole_sheet_fix() -> Fix {
    Fix {
        label: "Mirror the whole sheet".into(),
        description: "Sets Mirror to Whole layout, so the whole cut is flipped as one piece. The design does not change. One undo step.".into(),
        command: SET_MIRROR.into(),
        args: json!({ "mirror": "layout" }),
    }
}

/// The hints about pairs of objects that nearly touch or overlap, for
/// the pairs with at least one object of `ids` (every pair when `None`),
/// but not the pairs `skip` names.
/// Only objects that are cut count: a hidden or skipped object is not on
/// the sheet. Objects on two different sheets are no pair ([`on_one_sheet`]),
/// and of the objects a pen draws in one step only an overlap is named: a
/// pen tears no thin strip. Pairs inside one top-level group (letters set as separate
/// objects) come as one `group_objects_close` hint per group, so a tight
/// word does not flood the report; pairs across groups or with a loose
/// object stay one hint each. The hint of a group the person turned off
/// (`Document::ignored_groups`) is marked as hidden here; a pair turned off
/// (`Document::ignored_pairs`) counts in its group's hint only when all of
/// them are, which hides that hint too.
///
/// It is about the job as it is cut. A pair that meets there and not in the
/// design gets words of its own, and nothing hides it.
fn pair_issues(
    sides: &Sides<'_>,
    ids: Option<&[ObjectId]>,
    limits: &Limits,
    skip: &dyn Fn(ObjectId, ObjectId) -> bool,
    stop: &dyn Fn() -> bool,
) -> Option<Vec<Issue>> {
    let input: &JobInput = &sides.cut;
    let cut = input.cut_geometry();
    let tolerance = limits.tolerance_mm.max(0.01);
    let limit = gap_limit_mm(limits.min_feature_mm);
    let cuttable: Vec<(&JobObject, Rect)> = input
        .objects
        .iter()
        .filter(|o| o.visible && o.cut_enabled)
        .filter(|o| !crate::bridge::is_bridge(o))
        // A dash holds the material together: an object of dashes only
        // is no neighbour.
        .filter(|o| cut.pieces(o.id).iter().any(|p| !p.dash))
        .filter_map(|o| Some((o, cut.bounds(o.id)?)))
        .collect();
    let grown: Vec<Rect> = cuttable
        .iter()
        .map(|(_, b)| b.inflate(limit / 2.0, limit / 2.0))
        .collect();
    let wanted = |o: &JobObject| ids.is_none_or(|ids| ids.contains(&o.id));
    let ignored = |code: Code, a: &JobObject, b: &JobObject| {
        input
            .ignored_pairs
            .contains(&flatcraft_core::document::IgnoredPair::new(
                code.as_str(),
                a.id.0,
                b.id.0,
            ))
    };
    let lines: Vec<std::cell::OnceCell<Option<Lines>>> = cuttable
        .iter()
        .map(|_| std::cell::OnceCell::new())
        .collect();
    let lines_of = |i: usize| {
        lines[i]
            .get_or_init(|| Lines::of(cut.pieces(cuttable[i].0.id), tolerance))
            .as_ref()
    };
    let near = touching_boxes(&grown);
    // The hosts of each bridge.
    let held: Vec<Vec<ObjectId>> = cut.bridges.as_ref().map_or_else(Vec::new, |l| {
        l.per_bridge.keys().map(|id| l.hosts_of(*id)).collect()
    });
    let cutting = cutting_steps(input);
    // Whether the pair is as near in the design: true without one of its own.
    let in_design = |a: &JobObject, b: &JobObject, overlap: bool| {
        let Some(design) = sides.design.as_deref() else {
            return true;
        };
        let cut = design.cut_geometry();
        let lines = |o: &JobObject| Lines::of(cut.pieces(o.id), tolerance);
        let (Some(la), Some(lb)) = (lines(a), lines(b)) else {
            return false;
        };
        match pair_of(&la, &lb, limit, tolerance) {
            Some(Pair::Overlap) => true,
            Some(Pair::Close { .. }) => !overlap,
            None => false,
        }
    };
    let ctx = PairContext {
        input,
        design: sides.design.as_deref().unwrap_or(input),
        cutting: &cutting,
        limits,
        limit,
        tolerance,
        cuttable: &cuttable,
        grown: &grown,
        near: &near,
    };
    let mut out = Vec::new();
    // Pairs inside one top-level group, collected into one hint per group:
    // the group and its pairs, each with whether it is turned off.
    let mut in_groups: Vec<(ObjectId, Vec<GroupPair>)> = Vec::new();
    for &(i, j) in &near {
        if stop() {
            return None;
        }
        let (a, b) = (cuttable[i].0, cuttable[j].0);
        if (!wanted(a) && !wanted(b)) || skip(a.id, b.id) {
            continue;
        }
        if follows(a, b) || follows(b, a) || !on_one_sheet(input, &cutting, a, b) {
            continue;
        }
        let pen = drawn(input, a);
        // Two objects one bridge holds together are meant to touch.
        if held
            .iter()
            .any(|hosts| hosts.contains(&a.id) && hosts.contains(&b.id))
        {
            continue;
        }
        let (Some(la), Some(lb)) = (lines_of(i), lines_of(j)) else {
            continue;
        };
        let mut pair = pair_of(la, lb, limit, tolerance);
        // A visible outline behind an object with painted area is clipped
        // by it: its cut ends on the front object's edge and never runs
        // through it, so the knife does not cut through both. What it
        // leaves to see can be a strip too thin to cut cleanly, though:
        // (width, back, front).
        let mut thin: Option<(f64, &JobObject, &JobObject)> = None;
        if matches!(pair, Some(Pair::Overlap)) {
            let at = |o: &JobObject| input.objects.iter().position(|x| x.id == o.id);
            let (back, front) = if at(a) < at(b) { (a, b) } else { (b, a) };
            if back.cut.mode == CutMode::VisibleOutline && covers(input, front) {
                pair = None;
                thin = thin_seen_strip(&cut, back, front, limit).map(|w| (w, back, front));
            }
        }
        if pen && !matches!(pair, Some(Pair::Overlap)) {
            continue;
        }
        let group = (a.unit == b.unit && a.unit != a.id && b.unit != b.id).then_some(a.unit);
        let in_group = match (&pair, thin) {
            (Some(Pair::Overlap), _) => Some(Code::ObjectsOverlap),
            (Some(Pair::Close { .. }), _) | (None, Some(_)) => Some(Code::ObjectsClose),
            (None, None) => None,
        };
        if let (Some(g), Some(code)) = (group, in_group) {
            // The group hint is about strips a blade cannot cut.
            if pen {
                continue;
            }
            let pair = ([a.id, b.id], ignored(code, a, b));
            match in_groups.iter_mut().find(|(x, _)| *x == g) {
                Some((_, pairs)) => pairs.push(pair),
                None => in_groups.push((g, vec![pair])),
            }
            continue;
        }
        let only_in_the_cut = match &pair {
            Some(p) => !in_design(a, b, matches!(p, Pair::Overlap)),
            None => false,
        };
        if let (true, Some(p)) = (only_in_the_cut, &pair) {
            let names = [capitalized(&seen_name(&cut, a)), seen_name(&cut, b)];
            let (code, how) = match p {
                Pair::Overlap => (
                    Code::ObjectsOverlap,
                    format!(
                        "overlap once each is flipped in its place, so {}",
                        cuts_both(pen)
                    ),
                ),
                Pair::Close { gap } => (
                    Code::ObjectsClose,
                    format!(
                        "are only {} apart once each is flipped in its place, so the blade may tear the strip between them",
                        mm(*gap)
                    ),
                ),
            };
            out.push(Issue {
                code,
                severity: match pen {
                    true => Severity::Info,
                    false => Severity::Warning,
                },
                hidden: false,
                object_ids: vec![a.id.0, b.id.0],
                paths: 0,
                message: format!("{} and {} {how}.", names[0], names[1]),
                hint: IN_PLACE_HINT.into(),
                fixes: std::iter::once(whole_sheet_fix())
                    .chain(move_apart_fix(&ctx, &lines_of, i, j))
                    .collect(),
            });
            continue;
        }
        match pair {
            Some(Pair::Overlap) => {
                out.push(Issue {
                    code: Code::ObjectsOverlap,
                    severity: Severity::Info,
                    hidden: false,
                    object_ids: vec![a.id.0, b.id.0],
                    paths: 0,
                    message: format!(
                        "{} and {} overlap, so {}.",
                        capitalized(&seen_name(&cut, a)),
                        seen_name(&cut, b),
                        cuts_both(pen)
                    ),
                    hint: OBJECTS_OVERLAP_HINT.into(),
                    fixes: merge_fix(input, a, b)
                        .into_iter()
                        .chain([ignore_fix(Code::ObjectsOverlap, a, b)])
                        .collect(),
                });
            }
            Some(Pair::Close { gap, .. }) => {
                let mut fixes: Vec<Fix> =
                    move_apart_fix(&ctx, &lines_of, i, j).into_iter().collect();
                fixes.push(ignore_fix(Code::ObjectsClose, a, b));
                out.push(Issue {
                    code: Code::ObjectsClose,
                    // A warning: the blade may tear the strip.
                    severity: Severity::Warning,
                    hidden: false,
                    object_ids: vec![a.id.0, b.id.0],
                    paths: 0,
                    message: format!(
                        "{} and {} are only {} apart. The strip between them is too thin to cut cleanly or to weed (peel the waste away), and the blade may tear it.",
                        capitalized(&seen_name(&cut, a)),
                        seen_name(&cut, b),
                        mm(gap)
                    ),
                    hint: objects_close_hint(limit),
                    fixes,
                });
            }
            None => {}
        }
        if let Some((width, back, front)) = thin {
            out.push(Issue {
                code: Code::ObjectsClose,
                severity: Severity::Warning,
                hidden: false,
                object_ids: vec![a.id.0, b.id.0],
                paths: 0,
                message: format!(
                    "{} leaves only a {} strip of {} to see. The strip is too thin to cut cleanly or to weed (peel the waste away), and the blade may tear it.",
                    capitalized(&seen_name(&cut, front)),
                    mm(width),
                    seen_name(&cut, back)
                ),
                hint: format!(
                    "Move the front object so at least {} of the one behind shows, or so it covers that edge completely. If the thin strip is on purpose, hide this hint for the pair.",
                    mm(limit)
                ),
                fixes: vec![ignore_fix(Code::ObjectsClose, a, b)],
            });
        }
    }
    for (group, mut pairs) in in_groups {
        let all_ignored = pairs.iter().all(|(_, ignored)| *ignored);
        if !all_ignored {
            pairs.retain(|(_, ignored)| !ignored);
        }
        let hidden = all_ignored || input.ignored_groups.contains(&group);
        let ids: std::collections::BTreeSet<ObjectId> =
            pairs.iter().flat_map(|(ids, _)| *ids).collect();
        let mut ids: Vec<ObjectId> = ids.into_iter().collect();
        let pairs = pairs.len();
        ids.sort_by_key(|id| input.objects.iter().position(|o| o.id == *id));
        let name = input
            .group_names
            .get(&group)
            .map_or_else(|| format!("group {}", group.0), |n| quoted(n));
        let what = if pairs == 1 {
            "1 pair of objects".to_string()
        } else {
            format!("{pairs} pairs of objects")
        };
        let verb = if pairs == 1 { "is" } else { "are" };
        out.push(Issue {
            code: Code::GroupObjectsClose,
            severity: Severity::Info,
            hidden,
            object_ids: ids.iter().map(|i| i.0).collect(),
            paths: pairs,
            message: format!("{what} in {name} {verb} very close or overlap."),
            hint: format!(
                "Parts of one design, like letters set as separate objects, often sit this close on purpose. If they do not, move them at least {} apart, the narrowest strip this blade cuts cleanly. If they do, hide this hint for the group.",
                mm(limit)
            ),
            fixes: vec![Fix {
                label: "Ignore for this group".into(),
                description: "Hides this hint for the whole group, for good: it is kept in the project. Nothing in the design changes. Undo brings it back.".into(),
                command: IGNORE_GROUP_HINT.into(),
                args: json!({ "group_id": group.0 }),
            }],
        });
    }
    Some(out)
}

/// What a "Move apart" looks at besides the pair: every cut object, its
/// grown box and which boxes touch.
struct PairContext<'a> {
    input: &'a JobInput,
    /// Where the objects are for a command that moves them.
    design: &'a JobInput,
    cutting: &'a std::collections::BTreeSet<StepId>,
    limits: &'a Limits,
    limit: f64,
    tolerance: f64,
    cuttable: &'a [(&'a JobObject, Rect)],
    grown: &'a [Rect],
    near: &'a [(usize, usize)],
}

/// True when `o` has painted area (a fill, or a stroke cut as an
/// outline): only such an object covers what lies behind it in visible
/// outline. A centre-line stroke or an all-lines line covers nothing.
fn covers(input: &JobInput, o: &JobObject) -> bool {
    // The same rule as the cut: a sliver that is not cut covers nothing.
    let affine = o.transform.affine(o.local_bounds);
    o.geometry.iter().any(|p| {
        !cutgeom::painted(
            p,
            &o.cut,
            affine,
            input.tolerance_mm(),
            input.min_width_mm(),
        )
        .area
        .is_empty()
    })
}

/// The width of the narrowest strip that `front` leaves to see of the
/// visible outline `back`, when it is thinner than `limit`. Only strips
/// near `front` count.
fn thin_seen_strip(
    cut: &cutgeom::CutGeometry,
    back: &JobObject,
    front: &JobObject,
    limit: f64,
) -> Option<f64> {
    let near = cut.bounds(front.id)?.inflate(limit, limit);
    cut.seen_shapes
        .get(&back.id)?
        .iter()
        .filter(|(w, b)| *w < limit && b.is_some_and(|b| b.overlaps(near)))
        .map(|(w, _)| *w)
        .reduce(f64::min)
}

/// How the person knows `o` on the canvas: its name, or "the merged
/// outline of 'X'" when `o` holds a weld of several objects of its own
/// keep mode. A piece a bridge took into a stencil's sheet leaves the
/// stencil's name as it is.
fn seen_name(cut: &cutgeom::CutGeometry, o: &JobObject) -> String {
    let holder = cut.keep_of(o.id);
    if cut
        .merged_into
        .iter()
        .any(|(member, b)| *b == o.id && cut.keep_of(*member) == holder)
    {
        format!("the merged outline of {}", quoted(&o.name))
    } else {
        quoted(&o.name)
    }
}

/// `text` with its first letter upper case, to start a sentence.
fn capitalized(text: &str) -> String {
    let mut c = text.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// "Merge into one outline": sets `a` and `b` to merged outline, so they
/// are cut as one welded shape and the knife no longer cuts through both.
/// Offered only when they would weld (shown, cut, in one step, the same
/// keep mode, painted areas that overlap): then the hint is gone after it. Not
/// offered for objects that are only close: merging does not bridge a gap,
/// so the hint would stay. Not offered when either object is in visible
/// outline, which the person chose for overlaps, nor when either has
/// per-line styles: a merged outline does not use them, and the fix of
/// `line_styles_unused` would undo it.
fn merge_fix(input: &JobInput, a: &JobObject, b: &JobObject) -> Option<Fix> {
    // A visible outline is a choice about overlaps already: merging would
    // undo it.
    let visible = |o: &JobObject| o.cut.mode == CutMode::VisibleOutline;
    if a.step != b.step
        || visible(a)
        || visible(b)
        || has_exceptions(a)
        || has_exceptions(b)
        || !cutgeom::would_weld(a, b, input.tolerance_mm(), input.min_width_mm())
    {
        return None;
    }
    let linked = members(input, a).len() > 1 || members(input, b).len() > 1;
    let note = if linked {
        " Their linked copies change together with them."
    } else {
        ""
    };
    Some(Fix {
        label: "Merge into one outline".into(),
        description: format!(
            "Sets both objects to Merged outline, so they are {} where they overlap. One undo step.{note}",
            if drawn(input, a) {
                "drawn as one shape: one line around both and none"
            } else {
                "cut as one piece: one cut around both and none"
            }
        ),
        command: "object.set_cut_options".into(),
        args: json!({ "ids": [a.id.0, b.id.0], "mode": "merged_outline" }),
    })
}

/// "Ignore for this object pair": turns the hint `code` off for `a` and
/// `b`, stored in the project.
fn ignore_fix(code: Code, a: &JobObject, b: &JobObject) -> Fix {
    Fix {
        label: "Ignore for this object pair".into(),
        description: "Hides this hint for these two objects, for good: it is kept in the project. Nothing in the design changes. Undo brings it back.".into(),
        command: IGNORE_ISSUE.into(),
        args: json!({ "code": code.as_str(), "object_ids": [a.id.0, b.id.0] }),
    }
}

/// Room a "Move apart" leaves over the minimum gap, so rounding never
/// leaves it just short.
const MOVE_APART_SLACK: f64 = 1.02;

/// "Move apart": moves the second object (`cuttable[j]`, with its group
/// when the two are not in the same group) along one of the four axis
/// directions until its gap to the first (`cuttable[i]`) reaches the
/// minimum. Of the directions that keep it in the cutting area and bring
/// none of the moved objects close to (or over) an object it was not close
/// to before, the one with the smallest move wins. As an absolute
/// position, so running it again does no harm. `None` when no direction
/// works.
fn move_apart_fix<'a>(
    ctx: &PairContext<'a>,
    lines_of: &dyn Fn(usize) -> Option<&'a Lines>,
    i: usize,
    j: usize,
) -> Option<Fix> {
    let (a, b) = (ctx.cuttable[i].0, ctx.cuttable[j].0);
    let la = lines_of(i)?;
    let limit = ctx.limit;
    // The whole group of `b` moves, unless `a` is in it too.
    let unit = if a.unit != b.unit { b.unit } else { b.id };
    let moves = |o: &JobObject| {
        if unit == b.id {
            o.id == b.id
        } else {
            o.unit == unit
        }
    };
    let movers: Vec<&JobObject> = ctx.design.objects.iter().filter(|o| moves(o)).collect();
    let any_shown = movers.iter().any(|o| o.visible);
    let start = movers
        .iter()
        .filter(|o| o.visible || !any_shown)
        .map(|o| {
            object_bounds(ctx.design, o)
                .unwrap_or_else(|| Rect::from_points(o.transform.center_mm, o.transform.center_mm))
        })
        .reduce(|x, y| x.union(y))?;
    // The moved objects that are cut, by their index in `cuttable`.
    let moved: Vec<usize> = (0..ctx.cuttable.len())
        .filter(|&k| moves(ctx.cuttable[k].0))
        .collect();
    let lb = lines_of(j)?;
    let ab = ctx.cuttable[i].1;
    let bb = ctx.cuttable[j].1;
    let directions = [
        (
            "to the right",
            kurbo::Vec2::new(1.0, 0.0),
            ab.x1 + limit - bb.x0,
        ),
        (
            "to the left",
            kurbo::Vec2::new(-1.0, 0.0),
            bb.x1 - (ab.x0 - limit),
        ),
        ("down", kurbo::Vec2::new(0.0, 1.0), ab.y1 + limit - bb.y0),
        ("up", kurbo::Vec2::new(0.0, -1.0), bb.y1 - (ab.y0 - limit)),
    ];
    let gap_after = |d: kurbo::Vec2| match pair_of(la, &lb.translated(d), limit, ctx.tolerance) {
        Some(Pair::Overlap) => 0.0,
        Some(Pair::Close { gap, .. }) => gap,
        None => limit,
    };
    let mut best: Option<(f64, &str, kurbo::Vec2)> = None;
    for (word, dir, clear) in directions {
        // The smallest shift that clears `a`: step up from the gap, and at
        // most until the boxes are a minimum gap apart, which always does.
        let clear = clear.max(0.0) * MOVE_APART_SLACK + 0.01;
        let mut shift = 0.01_f64.max(limit * 0.1);
        let mut found = None;
        for _ in 0..16 {
            if shift >= clear {
                found = Some(clear);
                break;
            }
            let now = gap_after(dir * shift);
            if now >= limit {
                found = Some(shift);
                break;
            }
            shift += (limit - now) * MOVE_APART_SLACK + 0.01;
        }
        let shift = found.unwrap_or(clear);
        if best.is_some_and(|(s, _, _)| s <= shift) {
            continue;
        }
        let d = dir * shift;
        if let Some(area) = ctx.limits.area
            && ctx.limits.largest.is_none()
            && !crate::commands::inside(start + d, area)
        {
            continue;
        }
        if creates_a_pair(ctx, lines_of, &moved, d) {
            continue;
        }
        best = Some((shift, word, d));
    }
    let (shift, word, d) = best?;
    let moved_box = start + d;
    let what = if unit == b.id {
        quoted(&b.name)
    } else {
        format!("{} and the rest of its group", quoted(&b.name))
    };
    Some(Fix {
        label: "Move apart".into(),
        description: format!(
            "Moves {what} {} {word}, away from {}, so the gap is at least {}. One undo step.",
            mm(shift),
            quoted(&a.name),
            mm(limit)
        ),
        command: "object.move".into(),
        args: json!({ "ids": [unit.0], "x_mm": moved_box.x0, "y_mm": moved_box.y0 }),
    })
}

/// True if moving the objects `moved` (indexes into `cuttable`) by `d`
/// brings one of them close to, or over, an object that stays and that it
/// was not close to before.
fn creates_a_pair<'a>(
    ctx: &PairContext<'a>,
    lines_of: &dyn Fn(usize) -> Option<&'a Lines>,
    moved: &[usize],
    d: kurbo::Vec2,
) -> bool {
    // How the two lay before the move: an overlap after a close pair is
    // new too.
    let before = |m: usize, k: usize| {
        let (x, y) = (m.min(k), m.max(k));
        if ctx.near.binary_search(&(x, y)).is_err() {
            return None;
        }
        match (lines_of(m), lines_of(k)) {
            (Some(lm), Some(lk)) => pair_of(lm, lk, ctx.limit, ctx.tolerance),
            _ => None,
        }
    };
    let worse = |after: &Pair, before: Option<Pair>| {
        matches!(
            (after, before),
            (_, None) | (Pair::Overlap, Some(Pair::Close { .. }))
        )
    };
    moved.iter().any(|&m| {
        let Some(lm) = lines_of(m) else {
            return false;
        };
        let shifted = lm.translated(d);
        let grown = ctx.grown[m] + d;
        (0..ctx.cuttable.len())
            .filter(|k| !moved.contains(k))
            .filter(|&k| on_one_sheet(ctx.input, ctx.cutting, ctx.cuttable[m].0, ctx.cuttable[k].0))
            .filter(|&k| {
                let g = ctx.grown[k];
                g.x0 <= grown.x1 && grown.x0 <= g.x1 && g.y0 <= grown.y1 && grown.y0 <= g.y1
            })
            .any(|k| {
                lines_of(k)
                    .and_then(|lk| pair_of(lk, &shifted, ctx.limit, ctx.tolerance))
                    .is_some_and(|after| worse(&after, before(m, k)))
            })
    })
}

// ---------------------------------------------------------------- nothing to cut

/// What the job build saw of each object, for the reasons a job has
/// nothing to cut.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BuildFacts {
    pub objects: usize,
    pub hidden: Vec<ObjectId>,
    pub skipped: Vec<ObjectId>,
    /// Test patterns a one-off send cut already, left out until they are
    /// put back (`Object::cut_alone`).
    pub cut_alone: Vec<ObjectId>,
    /// Shown originals with their Cut switch on that a linked outline
    /// leaves uncut. Not in `skipped`: turning the switch on would change
    /// nothing.
    pub greyed: Vec<ObjectId>,
    /// Members of Auto-arrange groups that do not fit the frame
    /// (`JobObject::overflow_of`). Not in `skipped` either.
    pub overflow: Vec<ObjectId>,
    /// Cut objects without any path to cut, with how many of their
    /// filled paths have no area.
    pub nothing_placed: Vec<(ObjectId, usize)>,
    /// Cut objects that gave cut paths.
    pub placed: Vec<ObjectId>,
}

/// The fix that shows hidden objects again: "Show it" or "Show them".
pub fn show_fix(ids: &[u64]) -> Fix {
    Fix {
        label: if ids.len() == 1 {
            "Show it".into()
        } else {
            "Show them".into()
        },
        description: "Makes the hidden objects visible again, so they are cut.".into(),
        command: "object.set_visible".into(),
        args: json!({ "ids": ids_value(ids), "visible": true }),
    }
}

/// The fix that takes skipped objects back into the job: "Include it
/// again" or "Include them again".
pub fn cut_fix(ids: &[u64]) -> Fix {
    Fix {
        label: if ids.len() == 1 {
            "Include it again".into()
        } else {
            "Include them again".into()
        },
        description: "Takes the skipped objects back into the job.".into(),
        command: "object.set_cut".into(),
        args: json!({ "ids": ids_value(ids), "cut": true }),
    }
}

/// Every reason the job has nothing to cut, each with its fixes.
/// `too_short` is true when the planner dropped every path as shorter
/// than half a plotter step.
pub fn nothing_to_cut(input: &JobInput, facts: &BuildFacts, too_short: bool) -> Vec<Issue> {
    let limits = Limits::of(input);
    let name_of = |id: ObjectId| -> &str {
        input
            .objects
            .iter()
            .find(|o| o.id == id)
            .map_or("", |o| o.name.as_str())
    };
    let mut out = Vec::new();
    if facts.objects == 0 {
        // Info: an empty document is where every project starts, not a
        // fault. It still stops the cut (there is nothing to cut).
        out.push(Issue {
            code: Code::EmptyDocument,
            severity: Severity::Info,
            hidden: false,
            object_ids: Vec::new(),
            paths: 0,
            message: "The document is empty, so there is nothing to send.".into(),
            hint: "Import a design in Layout, or drop a file on the window.".into(),
            fixes: Vec::new(),
        });
        return out;
    }
    if !facts.hidden.is_empty() {
        let ids: Vec<u64> = facts.hidden.iter().map(|i| i.0).collect();
        let list: Vec<&str> = facts.hidden.iter().map(|i| name_of(*i)).collect();
        let (verb, them) = if ids.len() == 1 {
            ("is", "it")
        } else {
            ("are", "them")
        };
        out.push(Issue {
            code: Code::Hidden,
            severity: Severity::Error,
            hidden: false,
            object_ids: ids.clone(),
            paths: 0,
            message: format!(
                "{} {verb} hidden, and hidden objects are not cut.",
                names(&list)
            ),
            hint: format!("Show {them} again to cut {them}."),
            fixes: vec![show_fix(&ids)],
        });
    }
    if !facts.skipped.is_empty() {
        let ids: Vec<u64> = facts.skipped.iter().map(|i| i.0).collect();
        let list: Vec<&str> = facts.skipped.iter().map(|i| name_of(*i)).collect();
        let (verb, them) = if ids.len() == 1 {
            ("is", "it")
        } else {
            ("are", "them")
        };
        out.push(Issue {
            code: Code::Skipped,
            severity: Severity::Error,
            hidden: false,
            object_ids: ids.clone(),
            paths: 0,
            message: format!(
                "{} {verb} set to Skip, so the job leaves {them} out.",
                names(&list)
            ),
            hint: format!("Include {them} again."),
            fixes: vec![cut_fix(&ids)],
        });
    }
    if !facts.cut_alone.is_empty() {
        let ids: Vec<u64> = facts.cut_alone.iter().map(|i| i.0).collect();
        let list: Vec<&str> = facts.cut_alone.iter().map(|i| name_of(*i)).collect();
        let (verb, its, it) = if ids.len() == 1 {
            ("was", "its", "it")
        } else {
            ("were", "their", "them")
        };
        out.push(Issue {
            code: Code::CutAlone,
            severity: Severity::Error,
            hidden: false,
            object_ids: ids,
            paths: 0,
            message: format!(
                "{} {verb} cut on {its} own already, so the job leaves {it} out.",
                names(&list)
            ),
            hint: format!("Put {it} back to cut {it} again."),
            fixes: vec![Fix {
                label: "Put it back".into(),
                description: "Puts the test back into the job, so the next Send cuts it too."
                    .into(),
                command: "job.put_back".into(),
                args: json!({}),
            }],
        });
    }
    if !facts.overflow.is_empty() {
        out.extend(overflow_issues(input, Some(&facts.overflow)));
    }
    // An outline nothing is left of: the reason for the empty job, and
    // for the greyed original that is not cut either.
    let mut told = Vec::new();
    for o in &input.objects {
        if !o.visible {
            continue;
        }
        if let Some(f) = o.outline.as_ref().filter(|f| f.vanished) {
            out.push(vanished_issue(o, f));
            told.push(o.id);
        }
    }
    for (id, no_area) in &facts.nothing_placed {
        if told.contains(id) {
            continue;
        }
        let Some(o) = input.objects.iter().find(|o| o.id == *id) else {
            continue;
        };
        let facts = input.cut_geometry().facts(*id);
        let slivers = facts.slivers;
        if slivers > 0 {
            out.push(thin_slivers(o, facts, 0, &limits, Severity::Error));
        }
        if slivers > 0 && *no_area == 0 {
            // The slivers are the reason; there is no other path.
        } else if *no_area > 0 {
            out.push(fill_ignored(
                input,
                o,
                *no_area,
                limits.tolerance_mm,
                Severity::Error,
            ));
        } else {
            let raster = o.geometry.is_empty();
            out.push(Issue {
                code: Code::NoPaths,
                severity: Severity::Error,
                hidden: false,
                object_ids: vec![id.0],
                paths: 0,
                message: format!("{} has no paths to cut.", quoted(&o.name)),
                hint: if raster {
                    "If it is a traced image, open Trace and try another threshold, or invert it."
                        .into()
                } else {
                    "Check the file in your drawing app: it needs visible shapes or lines.".into()
                },
                fixes: Vec::new(),
            });
        }
    }
    if too_short {
        for id in &facts.placed {
            let Some(o) = input.objects.iter().find(|o| o.id == *id) else {
                continue;
            };
            let fix = object_bounds(input, o).and_then(|b| {
                let side = b.width().max(b.height());
                (side > 0.0)
                    .then(|| {
                        scale_up_fix(
                            id.0,
                            b,
                            limits.min_feature_mm / side,
                            limits.area,
                            &members(input, o),
                        )
                    })
                    .flatten()
            });
            let n = measure(input, o, &o.cut, limits.min_feature_mm).total;
            out.push(Issue {
                code: Code::TooSmall,
                severity: Severity::Error,
                hidden: false,
                object_ids: if fix.is_some() {
                    members(input, o)
                } else {
                    vec![id.0]
                },
                paths: n,
                message: format!(
                    "{} is so tiny that the plotter would not move: every cut is shorter than half a plotter step.",
                    quoted(&o.name)
                ),
                hint: "Scale it up. Was it drawn in other units?".into(),
                fixes: fix.into_iter().collect(),
            });
        }
    }
    out
}

/// The one issue of a job that is larger than its roll: the words of the
/// refusal ([`crate::start::TooLarge::text`]), the objects that are too large
/// on their own (else every object that is cut), and the fix for one of them.
pub fn job_too_large(input: &JobInput, t: &Oversize) -> Issue {
    let alone = t.alone();
    let of_input = |id: ObjectId| input.objects.iter().find(|o| o.id == id);
    // One fix for one object, or for linked copies, which share their scale.
    let fixes = alone
        .first()
        .and_then(|first| of_input(first.id))
        .map(|o| (o, members(input, o)))
        .filter(|(_, shared)| alone.iter().all(|c| shared.contains(&c.id.0)))
        .and_then(|(o, shared)| {
            let (w, h) = (t.size.max_width_mm, t.size.max_height_mm);
            let largest = Largest {
                width_mm: w,
                height_mm: h,
                widest_mm: w,
            };
            let area = Rect::new(0.0, 0.0, w, h);
            area_issue(o, object_bounds(input, o)?, area, Some(largest), &shared)
        })
        .map_or_else(Vec::new, |i| i.fixes);
    let named: Vec<&crate::start::Counted> = if alone.is_empty() {
        t.counted.iter().collect()
    } else {
        alone
    };
    Issue {
        code: Code::JobTooLarge,
        severity: Severity::Error,
        hidden: false,
        object_ids: named.iter().map(|c| c.id.0).collect(),
        paths: 0,
        message: t.size.text(),
        hint: t.hint(),
        fixes,
    }
}

/// The issues of objects the planner found outside the cutting area.
pub fn out_of_area(input: &JobInput, ids: &[ObjectId]) -> Vec<Issue> {
    let limits = Limits::of(input);
    let Some(area) = limits.area else {
        return Vec::new();
    };
    let mut out: Vec<Issue> = Vec::new();
    for o in input
        .objects
        .iter()
        .filter(|o| ids.contains(&o.id) && o.overflow_of.is_none())
    {
        let Some(i) = object_bounds(input, o)
            .and_then(|b| area_issue(o, b, area, limits.largest, &members(input, o)))
        else {
            continue;
        };
        // Linked copies share their scale: one "Scale to fit" per group,
        // as `check` gives it.
        let dup = i.object_ids.len() > 1
            && out
                .iter()
                .any(|x| x.code == i.code && x.object_ids == i.object_ids);
        if !dup {
            out.push(i);
        }
    }
    out
}

#[cfg(test)]
pub(crate) mod tests {
    type SlowStep = Box<dyn Fn(&str)>;

    thread_local! {
        /// How many pairs of boxes the pair check compared on this thread.
        pub(crate) static PAIR_BOX_TESTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
        /// Called on this thread before each check ("check") and before an
        /// object is cut ("cut").
        pub(crate) static SLOW_STEPS: std::cell::RefCell<Option<SlowStep>> = const { std::cell::RefCell::new(None) };
    }

    pub(crate) fn slow_step(what: &str) {
        SLOW_STEPS.with(|f| {
            if let Some(f) = f.borrow().as_ref() {
                f(what);
            }
        });
    }

    use super::*;

    /// A hidden issue that became an error shows, whatever its kind.
    #[test]
    fn an_issue_that_becomes_an_error_shows_again() {
        let mut input = sheet(1);
        input.hidden_issues = vec![HiddenIssue::new("hairline", [ObjectId(1)])];
        let mut i = missing_font_issue(ObjectId(1), "Futura");
        i.code = Code::Hairline;
        for (severity, hidden) in [(Severity::Warning, true), (Severity::Error, false)] {
            i.severity = severity;
            assert_eq!(i.can_hide(), hidden);
            mark_hidden(&input, std::slice::from_mut(&mut i));
            assert_eq!(i.hidden, hidden);
        }
        // An issue about no object is nobody's to hide.
        i.severity = Severity::Warning;
        i.object_ids.clear();
        mark_hidden(&input, std::slice::from_mut(&mut i));
        assert!(!i.hidden);
    }

    /// A point that is no number has no place. It is told
    /// once for an object, however many there are.
    #[test]
    fn points_without_a_place_are_told_once() {
        let mut doc = sheet_doc(3);
        let id = doc.objects[1].id;
        let bad = |doc: &flatcraft_core::document::Document| -> Vec<Issue> {
            let all = check(&input_of(doc), None).issues;
            let of = |i: &Issue| i.code.as_str() == "points_left_out";
            all.into_iter().filter(of).collect()
        };
        assert!(bad(&doc).is_empty());
        let o = doc.get_mut(id).unwrap();
        let mut paths = o.geometry.to_vec();
        for y in [5.0, 6.0] {
            paths[0].path.line_to((f64::NAN, y));
        }
        o.geometry = std::sync::Arc::new(paths);
        let told = bad(&doc);
        assert_eq!(told.len(), 1, "{told:?}");
        assert_eq!((&told[0].object_ids, told[0].paths), (&vec![id.0], 2));
        assert_eq!(told[0].severity, Severity::Warning);
        let says = "'shape 1': 2 points have a broken position,";
        assert!(told[0].message.starts_with(says), "{told:?}");
        // Without a file there is nothing to repair and reload.
        assert_eq!(told[0].hint, "Delete the shape and draw it again.");
        doc.get_mut(id).unwrap().link = Some(flatcraft_core::document::SourceLink {
            path: "/drawings/star.svg".into(),
            relative: None,
            sha256: String::new(),
            modified: None,
            anchor_dir: None,
        });
        assert!(bad(&doc)[0].hint.ends_with("reload it here."));
    }

    /// Only an inside outline blames its distance; outside or both ways
    /// the original has nothing to outline.
    #[test]
    fn a_vanished_outline_says_what_is_true_for_its_side() {
        use flatcraft_core::offset::Side;
        let facts = |side| crate::job::OutlineFacts {
            sources: Vec::new(),
            source_name: "star".into(),
            distance_mm: 3.0,
            side,
            vanished: true,
            parts_lost: 0,
        };
        let inside = vanished_hint(&facts(Side::Inside));
        assert!(inside.contains("inside is more than half"), "{inside}");
        for side in [Side::Outside, Side::Both] {
            let hint = vanished_hint(&facts(side));
            assert_eq!(hint, "'star' has nothing left to outline.");
        }
    }

    /// A huge coordinate saturates the cell numbers: the box is compared
    /// with every other one instead of overflowing or walking all cells.
    #[test]
    fn touching_boxes_takes_huge_coordinates() {
        let boxes = [
            Rect::new(0.0, 0.0, 1.0, 1.0),
            Rect::new(-1e30, -1e30, 1e30, 1e30),
            Rect::new(1e25, 1e25, 1e25 + 1.0, 1e25 + 1.0),
        ];
        assert_eq!(touching_boxes(&boxes), vec![(0, 1), (1, 2)]);
    }

    /// `n` objects of four shapes (squares, circles, triangles, thin
    /// bars) on a grid at 9.2 mm, 25 to a row, so neighbouring squares are
    /// 1.2 mm apart: the same density whatever `n`.
    fn sheet(n: usize) -> JobInput {
        input_of(&sheet_doc(n))
    }

    fn sheet_doc(n: usize) -> flatcraft_core::document::Document {
        use flatcraft_core::document::{Document, JobSettings, Source};
        use flatcraft_core::geometry::CutPath;
        let mut doc = Document::new(JobSettings::single(
            "file-output-gpgl-cameo2",
            "copy-paper",
            "mat-12x12",
        ));
        for k in 0..n {
            let (x, y) = (5.0 + (k % 25) as f64 * 9.2, 5.0 + (k / 25) as f64 * 9.2);
            let path = match k % 4 {
                0 => kurbo::Rect::new(x, y, x + 8.0, y + 8.0).to_path(0.01),
                1 => kurbo::Circle::new((x + 4.0, y + 4.0), 4.0).to_path(0.01),
                2 => {
                    let mut p = BezPath::new();
                    p.move_to((x, y + 8.0));
                    p.line_to((x + 4.0, y));
                    p.line_to((x + 8.0, y + 8.0));
                    p.close_path();
                    p
                }
                _ => kurbo::Rect::new(x, y + 3.5, x + 8.0, y + 4.5).to_path(0.01),
            };
            let id = doc.add(
                format!("shape {k}"),
                Source::Svg {
                    name: String::new(),
                    bytes: std::sync::Arc::from(Vec::<u8>::new()),
                },
                vec![CutPath {
                    path,
                    color: None,
                    label: None,
                    paint: Default::default(),
                }],
            );
            let o = doc.get_mut(id).unwrap();
            o.transform.center_mm = o.local_bounds.center();
        }
        doc
    }

    fn input_of(doc: &flatcraft_core::document::Document) -> JobInput {
        let dir = tempfile::tempdir().unwrap();
        let store = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        let plotter = store.plotter("file-output-gpgl-cameo2").unwrap();
        let s = crate::session::Session::new(
            store,
            crate::prefs::Preferences::default(),
            false,
            dir.path().to_path_buf(),
        );
        let material = s
            .resolve_material(doc.job.primary(), &plotter, None)
            .unwrap();
        JobInput::from_parts(doc, plotter, &material)
    }

    /// The check reads the cut geometry that is there. It cuts no object
    /// again, and says the same as with a fresh cut.
    #[test]
    fn a_check_does_not_cut_a_design_twice() {
        use crate::cutgeom::tests::NECK_OPENINGS;
        let mut doc = sheet_doc(1);
        let id = doc.objects[0].id;
        // Two squares joined by a bar thinner than the knife can cut.
        let bell = "M10 10H20V14.97H40V10H50V20H40V15.03H20V20H10Z";
        let o = doc.get_mut(id).unwrap();
        let mut path = o.geometry[0].clone();
        path.path = BezPath::from_svg(bell).unwrap();
        path.paint.fill = Some(flatcraft_core::geometry::FillRule::NonZero);
        o.geometry = std::sync::Arc::new(vec![path]);
        let input = input_of(&doc);
        let o = &input.objects[0];
        assert_eq!(o.cut.auto_threshold_mm, None, "it follows the blade");
        let built = input.cut_geometry();
        assert_eq!(built.facts(id).slivers, 1);
        let filled_in = CutOptions {
            auto_threshold_mm: Some(o.cut.threshold_or(Limits::of(&input).min_feature_mm)),
            ..o.cut
        };
        let affine = o.transform.affine(o.local_bounds);
        let (tol, width) = (input.tolerance_mm(), input.min_width_mm());
        let (fresh, facts, _) = cutgeom::object_pieces(&o.geometry, &filled_in, affine, tol, width);
        NECK_OPENINGS.set(0);
        let report = check_light(&input, None);
        assert!(report.issues.iter().any(|i| i.code == Code::ThinSlivers));
        assert_eq!(NECK_OPENINGS.get(), 0, "nothing is cut again");
        let (pieces, found) = pieces_as(&input, o, &filled_in);
        assert_eq!((&*pieces, found), (&fresh, facts));
        // Another mode is another cut.
        let other = CutOptions {
            mode: CutMode::AllLines,
            ..o.cut
        };
        assert!(built.alone(o, &other).is_none());
    }

    /// The steps the hints count are the steps a send runs: a hidden,
    /// skipped or already cut object and a bridge cut nothing.
    #[test]
    fn the_hints_and_a_send_know_the_same_steps() {
        use flatcraft_core::bridge::Bridge;
        use flatcraft_core::document::Step;
        let mut doc = sheet_doc(6);
        for k in 1..6 {
            let id = StepId(k as u32 + 1);
            doc.job.steps.push(Step::new(id, "Step", "copy-paper"));
            doc.objects[k].step = id;
        }
        doc.objects[1].visible = false;
        doc.objects[2].cut_enabled = false;
        doc.objects[3].cut_alone = true;
        doc.objects[4].bridge = Some(Bridge::new(vec![[0.0, 0.0], [5.0, 0.0]], 2.0));
        let run = crate::journal::cutting_steps(&doc);
        assert_eq!(run, [StepId(1), StepId(6)]);
        let hints: Vec<StepId> = cutting_steps(&input_of(&doc)).into_iter().collect();
        assert_eq!(hints, run);
    }

    /// The pair check compares boxes only within grid cells: twice the
    /// objects at the same density is about twice the work, never four
    /// times (a quadratic blow-up).
    #[test]
    fn the_pair_check_grows_with_the_objects_not_their_square() {
        let count = |n: usize| {
            let input = sheet(n);
            let _ = input.cut_geometry();
            PAIR_BOX_TESTS.with(|c| c.set(0));
            let r = check(&input, None);
            let close = r
                .issues
                .iter()
                .filter(|i| i.code == Code::ObjectsClose)
                .count();
            (PAIR_BOX_TESTS.with(|c| c.get()), close)
        };
        let (small, close_small) = count(250);
        let (large, close_large) = count(500);
        assert!(close_small > 0, "the sheet has close pairs");
        assert!(close_large > close_small);
        assert!(
            large <= small * 5 / 2,
            "250 objects: {small} box tests, 500: {large}"
        );
        // Far below the 124750 pairs of 500 objects.
        assert!(large < 20_000, "{large}");
    }

    #[test]
    fn lengths_are_rounded_for_people() {
        assert_eq!(mm(254.0), "254 mm");
        assert_eq!(mm(1.5), "1.5 mm");
        assert_eq!(mm(1.0), "1 mm");
        assert_eq!(mm(0.25), "0.25 mm");
        assert_eq!(mm(0.01), "0.01 mm");
        assert_eq!(mm(12.46), "12 mm");
    }

    #[test]
    fn names_are_listed_shortly() {
        assert_eq!(names(&["a"]), "'a'");
        assert_eq!(names(&["a", "b"]), "'a' and 'b'");
        assert_eq!(names(&["a", "b", "c"]), "'a', 'b' and 'c'");
        assert_eq!(names(&["a", "b", "c", "d", "e"]), "'a', 'b' and 3 more");
        let mut many = vec!["Ellipse 1"; 398];
        many.push("Star");
        assert_eq!(names(&many), "'Ellipse 1' (398) and 'Star'");
        assert_eq!(names(&["a", "a"]), "'a' (2)");
    }

    #[test]
    fn codes_are_stable_snake_case() {
        for c in Code::ALL {
            assert_eq!(json!(c), json!(c.as_str()));
        }
    }

    #[test]
    fn a_missing_font_is_reported_with_a_hint_and_no_fix() {
        let issues = svg_issues(ObjectId(7), "o", &[ImportWarning::TextSkipped]);
        assert_eq!(issues.len(), 1);
        let i = &issues[0];
        assert_eq!(i.code, Code::MissingFont);
        assert_eq!(i.severity, Severity::Warning);
        assert_eq!(i.object_ids, vec![7]);
        assert!(i.fixes.is_empty());
        assert!(i.message.starts_with("Text uses a font"), "{}", i.message);
        assert!(i.hint.contains("Install the font"), "{}", i.hint);
    }

    #[test]
    fn a_pasted_text_without_its_font_names_it() {
        let i = missing_font_issue(ObjectId(3), "Futura-Medium");
        assert_eq!(i.code, Code::MissingFont);
        assert_eq!(i.severity, Severity::Warning);
        assert_eq!(i.object_ids, vec![3]);
        assert_eq!(i.paths, 0);
        assert!(i.fixes.is_empty());
        assert_eq!(
            i.message,
            "The copied text used Futura-Medium, which is not installed on this computer."
        );
        assert_eq!(
            i.hint,
            "FlatCraft set it in IBM Plex Sans at the same size. Install the font and pick it under Font, or keep Plex."
        );
        assert!(i.code.import_only());
        assert!(!i.message.contains('\u{2014}') && !i.hint.contains('\u{2014}'));
    }

    #[test]
    fn every_import_warning_has_a_code() {
        let all = [
            ImportWarning::ClipOrMaskIgnored { count: 2 },
            ImportWarning::ImagesSkipped { count: 1 },
            ImportWarning::NoPaths,
            ImportWarning::DashesUnusable { count: 3 },
            ImportWarning::TextSkipped,
        ];
        let codes: Vec<Code> = svg_issues(ObjectId(1), "o", &all)
            .iter()
            .map(|i| i.code)
            .collect();
        assert_eq!(
            codes,
            [
                Code::ClipIgnored,
                Code::ImagesSkipped,
                Code::NoPaths,
                Code::DashesUnusable,
                Code::MissingFont
            ]
        );
        let kinds = [
            LeftOut::Text,
            LeftOut::Dimension,
            LeftOut::Hatch,
            LeftOut::Picture,
            LeftOut::Solid3d,
            LeftOut::Point,
            LeftOut::Hidden,
            LeftOut::Other,
        ];
        let left_out = kinds.map(|what| ImportWarning::LeftOut { what, count: 4 });
        let issues = svg_issues(ObjectId(1), "o", &left_out);
        assert!(
            issues
                .iter()
                .all(|i| i.code == Code::PartsLeftOut && i.paths == 4)
        );
        for i in svg_issues(ObjectId(1), "o", &all).iter().chain(&issues) {
            assert!(i.code.import_only());
            assert!(!i.message.contains('\u{2014}') && !i.hint.contains('\u{2014}'));
        }
    }
}
