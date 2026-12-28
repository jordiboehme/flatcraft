//! Document model: objects on the mat plus job settings.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use kurbo::Rect;
use serde::{Deserialize, Serialize};

use crate::auto_arrange::AutoArrange;
use crate::geometry::{CutPath, bounds};
use crate::nodes::{GroupNode, Tree};
use crate::project::BASE_FORMAT_VERSION;
use crate::transform::Transform;
use crate::units::LengthUnit;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ObjectId(pub u64);

/// A group of linked copies (see [`Object::link_group`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GroupId(pub u64);

/// Raster trace settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TraceSettings {
    /// `None` = automatic (Otsu).
    pub threshold: Option<u8>,
    pub invert: bool,
    pub despeckle_mm2: f64,
    pub corner_threshold_deg: f64,
    /// 0-10.
    pub smoothing: u8,
    /// `None` = 6 * blade_offset_mm.
    pub min_feature_mm: Option<f64>,
    pub dpi_override: Option<f64>,
}

impl Default for TraceSettings {
    fn default() -> Self {
        Self {
            threshold: None,
            invert: false,
            despeckle_mm2: 0.5,
            corner_threshold_deg: 60.0,
            smoothing: 5,
            min_feature_mm: None,
            dpi_override: None,
        }
    }
}

/// Original imported file, kept so the project is self-contained. The bytes
/// are shared (`Arc`), so undo snapshots and duplicates do not copy them;
/// replace them as a whole, never change them in place. The bytes are not
/// part of the JSON: a project file keeps them as a file of their own in
/// the archive (see [`crate::project`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Source {
    Svg {
        name: String,
        #[serde(skip)]
        bytes: Arc<[u8]>,
    },
    Raster {
        name: String,
        #[serde(skip)]
        bytes: Arc<[u8]>,
        trace: TraceSettings,
    },
    /// One page of a PDF file (turned into SVG).
    Pdf {
        name: String,
        #[serde(skip)]
        bytes: Arc<[u8]>,
        /// The page, from 0. Not written for the first one, which is all
        /// that files from before pages hold.
        #[serde(default, skip_serializing_if = "is_zero")]
        page: u32,
        /// The page's unit (`/UserUnit`) counts: the size is the real one.
        /// Without it the object keeps the size it was saved with, so it is
        /// set only for an import of a page with a unit other than 1.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        real_size: bool,
    },
    /// A DXF drawing.
    Dxf {
        name: String,
        #[serde(skip)]
        bytes: Arc<[u8]>,
        /// What the drawing is made in when the file does not say: the
        /// answer of the person or agent, or what an earlier version of
        /// the file said. `None` when the file names its unit.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        unit: Option<LengthUnit>,
    },
}

/// Where an imported object's file lives on disk, so it can be reloaded
/// after the owner edits it in another app. Optional extra information: the
/// embedded `Source` stays the source of truth.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLink {
    /// Absolute path of the file when it was last read.
    pub path: PathBuf,
    /// Path relative to the folder of the project file, when the project had
    /// a path. Tried first, so a project folder can move as a whole.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relative: Option<PathBuf>,
    /// sha256 of the embedded bytes, lower-case hex.
    #[serde(default)]
    pub sha256: String,
    /// Modification time of the file when it was last read, RFC 3339 UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub modified: Option<String>,
    /// The folder `relative` was made against. `relative` is only used
    /// while the project file is in this folder; elsewhere (for example
    /// after "save as" and an undo) the absolute path is used, so a file
    /// with the same name next to the new project is never taken by
    /// mistake. Not stored: a relative path in a project file is relative
    /// to that file, so opening a project sets it to the project's folder.
    #[serde(skip)]
    pub anchor_dir: Option<PathBuf>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// A broken link loads as no link, so it never stops a project from opening.
fn is_zero_rect(r: &Rect) -> bool {
    *r == Rect::ZERO
}

fn lenient_link<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<SourceLink>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(d)?;
    Ok(value.and_then(|v| serde_json::from_value(v).ok()))
}

/// What of an object is cut. The two last modes look across objects (the
/// engine's cut geometry works them out for the whole document).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutMode {
    /// Every path as drawn (centre lines), whatever its fill or stroke.
    AllLines,
    /// The outline of every visible shape: fills plus strokes as set by
    /// `StrokeMode`.
    #[default]
    ObjectOutlines,
    /// One outline around everything painted: overlapping objects in this
    /// mode (with the same keep mode) are welded into one shape.
    MergedOutline,
    /// Only what is seen: the parts of the outlines that objects in front
    /// cover are left out.
    VisibleOutline,
}

impl CutMode {
    /// The name the project file, the commands and agents use.
    pub fn key(self) -> &'static str {
        match self {
            CutMode::AllLines => "all_lines",
            CutMode::ObjectOutlines => "object_outlines",
            CutMode::MergedOutline => "merged_outline",
            CutMode::VisibleOutline => "visible_outline",
        }
    }

    /// True for every mode that cuts the edges of painted shapes (fills
    /// and outlined strokes), that is every mode but `AllLines`.
    pub fn cuts_outlines(self) -> bool {
        self != CutMode::AllLines
    }

    /// True for the modes whose cut depends on other objects.
    pub fn is_cross_object(self) -> bool {
        matches!(self, CutMode::MergedOutline | CutMode::VisibleOutline)
    }
}

/// How strokes are cut in the outline modes (every `CutMode` but
/// `AllLines`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrokeMode {
    /// Outline when the placed stroke is at least `auto_threshold_mm` wide,
    /// else centre line.
    #[default]
    Auto,
    CentreLine,
    Outline,
}

/// Per-object cut settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CutOptions {
    pub mode: CutMode,
    pub strokes: StrokeMode,
    /// The stroke width from which Auto cuts a stroke around its outline,
    /// mm. `None` (the default, `null` in the file) follows the blade of
    /// the job's plotter: its minimum feature size (6 blade offsets,
    /// `report::min_feature_mm` in the engine), so a stroke outlined by
    /// default is never thinner than the strip the report calls a
    /// hairline, whatever the blade.
    pub auto_threshold_mm: Option<f64>,
    /// How far the blade cuts past the start of each closed ring of this
    /// object, mm, so the cut closes for sure. `None` (the default) takes
    /// the material's overcut.
    pub overcut_mm: Option<f64>,
}

impl CutOptions {
    /// Allowed `auto_threshold_mm`, mm.
    pub const AUTO_THRESHOLD_MM: std::ops::RangeInclusive<f64> = 0.05..=10.0;

    /// True if the threshold follows the blade or is a number in
    /// `AUTO_THRESHOLD_MM`, and the overcut follows the material or is 0
    /// to `MAX_OVERCUT_MM`.
    pub fn is_valid(&self) -> bool {
        self.auto_threshold_mm
            .is_none_or(|t| Self::AUTO_THRESHOLD_MM.contains(&t))
            && self
                .overcut_mm
                .is_none_or(|o| (0.0..=crate::limits::MAX_OVERCUT_MM).contains(&o))
    }

    /// The threshold in mm, with `blade_mm` (the minimum feature size of
    /// the job's blade) when it follows the blade.
    pub fn threshold_or(&self, blade_mm: f64) -> f64 {
        self.auto_threshold_mm.unwrap_or(blade_mm)
    }
}

impl Default for CutOptions {
    fn default() -> Self {
        Self {
            mode: CutMode::ObjectOutlines,
            strokes: StrokeMode::Auto,
            auto_threshold_mm: None,
            overcut_mm: None,
        }
    }
}

/// Which side of an object's cuts is kept material and which is waste.
/// The planner keeps lead-ins and overshoots in the waste, and weeding
/// cuts only waste.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KeepMode {
    /// The cut shapes are kept (a sticker): inside an odd number of the
    /// object's rings. The outside and the holes are waste.
    #[default]
    Pieces,
    /// The sheet is kept and the cut shapes fall out (a stencil): inside
    /// an odd number of the object's rings is waste, the rest of the
    /// cutting area is kept (the counter of an O too: on a backing sheet
    /// it stays in place). All stencils share that one sheet.
    Stencil,
    /// Both sides of its cuts are kept: its shapes, the middle of its O
    /// and the sheet around it, which it shares with the stencils (a
    /// piece of another object on that sheet keeps both sides too). Its
    /// own cuts get no lead-in and no corner overshoot, the blade only
    /// swivels in place on them, and no lead-in, overshoot or weed line of
    /// a neighbour lands on its sheet.
    Both,
}

impl KeepMode {
    /// The name in project files, commands and the cut log.
    pub fn key(self) -> &'static str {
        match self {
            KeepMode::Pieces => "pieces",
            KeepMode::Stencil => "stencil",
            KeepMode::Both => "both",
        }
    }

    fn is_pieces(&self) -> bool {
        *self == KeepMode::Pieces
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Object {
    pub id: ObjectId,
    pub name: String,
    pub source: Source,
    pub transform: Transform,
    pub visible: bool,
    /// The step this object is cut in. Not written for the first step (the
    /// project file leaves it out and reading puts it back).
    #[serde(default = "first_step_id")]
    pub step: StepId,
    /// Set when this object is a live copy of another object in another
    /// step. Per object: linked copies do not share it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection: Option<Projection>,
    /// False keeps the object visible but leaves it out of the cut. Per
    /// copy, like `visible`. Projects from before this load as true, and
    /// true is not written, so they save as they were.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub cut_enabled: bool,
    /// A test pattern a one-off send (Send selected only) cut already: it
    /// is left out of the full job until it is put back (`job.put_back`).
    /// Per copy, like `visible`. False is not written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut_alone: bool,
    /// Projects from before cut options load with the defaults.
    #[serde(default)]
    pub cut: CutOptions,
    /// What is kept after cutting. Shared by linked copies. Pieces (the
    /// default) is not written, so older projects load and save as they
    /// were.
    #[serde(default, skip_serializing_if = "KeepMode::is_pieces")]
    pub keep: KeepMode,
    /// The file this object was imported from. Projects from before links,
    /// imports from text and unlinked objects have none.
    #[serde(
        default,
        deserialize_with = "lenient_link",
        skip_serializing_if = "Option::is_none"
    )]
    pub link: Option<SourceLink>,
    #[serde(skip)]
    pub geometry: Arc<Vec<CutPath>>,
    /// Saved in the project, empty geometry or not: the transform is
    /// relative to its centre, so `project.open` needs it to keep the
    /// object in place when the rebuilt geometry differs. Older projects
    /// load `Rect::ZERO`.
    #[serde(
        default,
        rename = "local_bounds_mm",
        skip_serializing_if = "is_zero_rect"
    )]
    pub local_bounds: Rect,
    /// The source's page frame in local mm (SVG page box, image pixel
    /// frame). `Rect::ZERO` when unknown; see `anchor_frame`. Saved in the
    /// project for the same reason as `local_bounds`.
    #[serde(default, rename = "frame_mm", skip_serializing_if = "is_zero_rect")]
    pub frame: Rect,
    /// The group of linked copies this object belongs to. Members share
    /// the source (with the trace settings), the geometry, the cut options,
    /// the keep mode, the scale, the file link and the shape edits; each
    /// keeps its own position, rotation, mirror, name, visibility and
    /// whether it is cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link_group: Option<GroupId>,
    /// The group ([`crate::nodes::GroupNode`]) this object is in, `None` at
    /// the top level. Not the same as `link_group`: a group only keeps
    /// objects together, each with its own source and settings.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ObjectId>,
    /// The tests, size and ladder when this object is a test pattern. Its
    /// source and geometry are made again from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub test_pattern: Option<crate::test_pattern::TestPattern>,
    /// The outline's settings and sources while it is linked; `None` for
    /// every other object. Its source and geometry are made again from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<crate::offset::Offset>,
    /// The words and settings when this object is a text; linked copies
    /// share it. Its source and geometry are made again from it while its
    /// font is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<crate::text::Text>,
    /// The line and width when this object is a bridge; linked copies
    /// share the points and the width. Its source and geometry are made
    /// again from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge: Option<crate::bridge::Bridge>,
    /// The per-ring edits on top of the base geometry (the import or
    /// trace); `geometry` is rebuilt from the source plus these. `None`
    /// when no shape is edited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shapes: Option<crate::shapes::ShapeEdits>,
    /// The kind and settings when this object is a basic shape; linked
    /// copies share it. Its source and geometry are made again from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basic_shape: Option<crate::basic_shape::BasicShape>,
    /// How the lines are cut; linked copies share it.
    #[serde(default, skip_serializing_if = "crate::line_style::LineStyle::is_cut")]
    pub line_style: crate::line_style::LineStyle,
    /// The lines that differ from `line_style`; linked copies share them.
    #[serde(
        default,
        skip_serializing_if = "crate::line_style::LineStyles::is_empty"
    )]
    pub line_styles: crate::line_style::LineStyles,
    /// The words and settings when this object is handwriting; linked
    /// copies share it. Its source holds the strokes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handwriting: Option<crate::handwriting::Handwriting>,
}

/// Two bridges agree on the shared fields; two plain objects agree; a
/// bridge and a plain object do not.
fn same_bridge(a: &Option<crate::bridge::Bridge>, b: &Option<crate::bridge::Bridge>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => a.shared_eq(b),
        (None, None) => true,
        _ => false,
    }
}

impl Object {
    /// An object with only what drawing and bounds read: its geometry,
    /// placement and cut options. No source, name or file link; id 0. For
    /// views that draw a shape outside a document.
    pub fn shape_only(
        geometry: Arc<Vec<CutPath>>,
        local_bounds: Rect,
        transform: Transform,
        cut: CutOptions,
    ) -> Self {
        Self {
            id: ObjectId(0),
            name: String::new(),
            source: Source::Svg {
                name: String::new(),
                bytes: Arc::from(Vec::new()),
            },
            transform,
            visible: true,
            step: StepId(1),
            projection: None,
            cut_enabled: true,
            cut_alone: false,
            cut,
            keep: KeepMode::Pieces,
            link: None,
            geometry,
            local_bounds,
            frame: Rect::ZERO,
            link_group: None,
            parent: None,
            test_pattern: None,
            offset: None,
            text: None,
            bridge: None,
            shapes: None,
            basic_shape: None,
            line_style: Default::default(),
            line_styles: Default::default(),
            handwriting: None,
        }
    }

    /// Sets the local geometry and recomputes `local_bounds`
    /// (`Rect::ZERO` when empty).
    pub fn set_geometry(&mut self, geometry: Vec<CutPath>) {
        self.local_bounds = bounds(&geometry).unwrap_or(Rect::ZERO);
        self.geometry = Arc::new(geometry);
    }

    /// The page frame, or `local_bounds` when the frame is unknown.
    pub fn anchor_frame(&self) -> Rect {
        if self.frame == Rect::ZERO {
            self.local_bounds
        } else {
            self.frame
        }
    }

    /// Replaces the geometry and the page frame and keeps the frame where
    /// it was on the mat: the new frame's top-left lands where the old
    /// frame's top-left was, with the same scale, rotation and mirror. Only
    /// `center_mm` changes, because the placement is relative to the centre
    /// of `local_bounds`.
    pub fn set_geometry_anchored(&mut self, geometry: Vec<CutPath>, frame: Rect) {
        let local_bounds = bounds(&geometry).unwrap_or(Rect::ZERO);
        self.share_geometry_anchored(Arc::new(geometry), local_bounds, frame);
    }

    /// [`Object::set_geometry_anchored`] with geometry another object
    /// already holds: the `Arc` is shared, not copied. `local_bounds` must
    /// be the bounds of `geometry`.
    pub fn share_geometry_anchored(
        &mut self,
        geometry: Arc<Vec<CutPath>>,
        local_bounds: Rect,
        frame: Rect,
    ) {
        let old_origin = self.anchor_frame().origin();
        let old_placement = self.transform.affine(self.local_bounds);
        self.geometry = geometry;
        self.local_bounds = local_bounds;
        self.frame = frame;
        let offset = old_origin - self.anchor_frame().origin();
        self.transform.center_mm = old_placement * (self.local_bounds.center() + offset);
    }

    /// True if `self` and `other` agree on every field linked copies share:
    /// the same geometry and source bytes (one `Arc` each), the same source
    /// with its trace settings, cut options, keep mode, file link, test
    /// pattern, text, handwriting, local bounds, frame, scale and shape
    /// edits.
    pub fn shares_with(&self, other: &Object) -> bool {
        let bytes = |o: &Object| match &o.source {
            Source::Svg { bytes, .. }
            | Source::Raster { bytes, .. }
            | Source::Pdf { bytes, .. }
            | Source::Dxf { bytes, .. } => bytes.clone(),
        };
        Arc::ptr_eq(&self.geometry, &other.geometry)
            && Arc::ptr_eq(&bytes(self), &bytes(other))
            && self.source == other.source
            && self.cut == other.cut
            && self.keep == other.keep
            && self.link == other.link
            && self.test_pattern == other.test_pattern
            && self.text == other.text
            && self.handwriting == other.handwriting
            && self.basic_shape == other.basic_shape
            && self.line_style == other.line_style
            && self.line_styles == other.line_styles
            && same_bridge(&self.bridge, &other.bridge)
            && self.shapes == other.shapes
            && self.local_bounds == other.local_bounds
            && self.frame == other.frame
            && self.transform.scale_x == other.transform.scale_x
            && self.transform.scale_y == other.transform.scale_y
    }

    /// True if `self` and `other` hold equal values in every shared field
    /// (see [`Object::shares_with`]), whether or not they share `Arc`s.
    /// The geometry is not compared: a loaded project has none yet. Shape
    /// edits damaged the same way in every member are equal: open drops
    /// them from the whole group.
    pub fn shared_values_eq(&self, other: &Object) -> bool {
        let same_shapes = match (&self.shapes, &other.shapes) {
            (Some(a), Some(b)) => a.same_values(b),
            (a, b) => a.is_none() && b.is_none(),
        };
        self.source == other.source
            && self.cut == other.cut
            && self.keep == other.keep
            && self.link == other.link
            && self.test_pattern == other.test_pattern
            && self.text == other.text
            && self.handwriting == other.handwriting
            && self.basic_shape == other.basic_shape
            && self.line_style == other.line_style
            && self.line_styles == other.line_styles
            && same_bridge(&self.bridge, &other.bridge)
            && same_shapes
            && self.local_bounds == other.local_bounds
            && self.frame == other.frame
            && self.transform.scale_x == other.transform.scale_x
            && self.transform.scale_y == other.transform.scale_y
    }

    /// Takes the shared fields of `from` (see [`Object::shares_with`]) and
    /// keeps its own place: new geometry stays anchored to its frame, as a
    /// reload does, and a new scale keeps its own centre. Position,
    /// rotation, mirror, name, visibility, cut flag and group stay its own.
    /// The shape edits come with their `Basis`, so the members keep one
    /// edited geometry.
    pub fn take_shared(&mut self, from: &Object) {
        if !Arc::ptr_eq(&self.geometry, &from.geometry)
            || self.local_bounds != from.local_bounds
            || self.frame != from.frame
        {
            self.share_geometry_anchored(from.geometry.clone(), from.local_bounds, from.frame);
        }
        self.source = from.source.clone();
        self.cut = from.cut;
        self.keep = from.keep;
        self.link = from.link.clone();
        self.test_pattern = from.test_pattern.clone();
        self.text = from.text.clone();
        self.handwriting = from.handwriting.clone();
        self.basic_shape = from.basic_shape.clone();
        self.line_style = from.line_style.clone();
        self.line_styles = from.line_styles.clone();
        // A link between a bridge and a plain object is refused, so only
        // two bridges take each other's points and width.
        if let (Some(mine), Some(theirs)) = (&mut self.bridge, &from.bridge) {
            mine.take_shared(theirs);
        }
        self.shapes = from.shapes.clone();
        self.transform.scale_x = from.transform.scale_x;
        self.transform.scale_y = from.transform.scale_y;
    }

    /// True if the object's placement is one `project.open` accepts: a
    /// valid transform, and its local bounds and frame placed on the mat
    /// stay finite and within `MAX_PLACEMENT_MM`. Commands that change a
    /// transform must keep this true, so every saved project reopens.
    pub fn placement_is_valid(&self) -> bool {
        use crate::transform::MAX_PLACEMENT_MM;
        if !self.transform.is_valid() {
            return false;
        }
        let affine = self.transform.affine(self.local_bounds);
        [self.local_bounds, self.frame].iter().all(|r| {
            let p = affine.transform_rect_bbox(*r);
            [p.x0, p.y0, p.x1, p.y1]
                .iter()
                .all(|v| v.is_finite() && v.abs() <= MAX_PLACEMENT_MM)
        })
    }

    /// The paths in mat millimetres.
    pub fn placed_paths(&self) -> Vec<CutPath> {
        let affine = self.transform.affine(self.local_bounds);
        self.geometry
            .iter()
            .map(|p| CutPath {
                path: affine * &p.path,
                color: p.color,
                label: p.label.clone(),
                paint: p.paint,
            })
            .collect()
    }
}

/// What the cut order optimises for (spec 8.3, R8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CutStrategy {
    /// Clean corners first: entries on waste-side corners, few blade
    /// turns, short travel.
    #[default]
    Quality,
    /// Short travel first: blade turns cost nothing, except a start too
    /// wide to swivel in place when FlatCraft steers the knife.
    Fast,
    /// As Quality, but every outline comes after every hole and inner
    /// piece, so the sheet holds together until the end.
    OutlinesLast,
}

/// The name of the first step of a new job.
pub const FIRST_STEP_NAME: &str = "Step 1";

/// Names a step inside its job. Ids are never reused within a job.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StepId(pub u32);

/// How many step colours there are.
pub const STEP_COLOURS: usize = 9;
/// The most steps a project has.
pub const MAX_STEPS: usize = 9;

/// The colour of a step, as an index into the palette of
/// [`STEP_COLOURS`] colours. The window maps it to a real colour.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct StepColour(pub u8);

impl StepColour {
    fn is_first(&self) -> bool {
        self.0 == 0
    }
}

/// An object that is a live copy of another object in a different step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Projection {
    /// The object (or group) this one follows.
    pub source: ObjectId,
}

/// Which step the person is editing and which steps are hidden. A view
/// state: it is saved with the project but is not an edit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepView {
    pub active: StepId,
    #[serde(default)]
    pub hidden: std::collections::BTreeSet<StepId>,
}

/// What a step puts in the machine's tool holder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    #[default]
    Blade,
    Pen,
}

/// One run of a job: its tool, material and cut settings. `None` options
/// mean the material value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub id: StepId,
    pub name: String,
    #[serde(default)]
    pub tool: Tool,
    pub material_id: String,
    pub speed: Option<u8>,
    pub force: Option<u8>,
    pub passes: Option<u32>,
    /// A file without it gets the default.
    #[serde(default)]
    pub strategy: CutStrategy,
    /// Extra cuts through the waste that make weeding easier. Off unless
    /// the person turns them on; not written while off.
    #[serde(default, skip_serializing_if = "WeedSettings::is_default")]
    pub weed: WeedSettings,
    /// A line for the person, shown before the step starts.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The mat stays loaded after this step, so the next one cuts in place.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub mat_stays_loaded: bool,
    /// The colour that marks this step's objects. Not written for the
    /// first colour.
    #[serde(default, skip_serializing_if = "StepColour::is_first")]
    pub colour: StepColour,
    /// The job waits for the person before this step. Not written while on.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub pause_before: bool,
    /// The blade setting (1 to 10) the person dials in for this step, shown
    /// before it starts. Not written while unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade_setting: Option<u8>,
    /// The type id of `material_id`: what the step cuts with on a computer
    /// that does not know the material. Not written while empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material_type: String,
    /// The name of `material_id`, for the line that says it is missing.
    /// Not written while empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub material_name: String,
    /// The colour of the sheet this step is cut from, or of the pen it
    /// draws with, so the person can tell them apart and is asked for the
    /// right one. Not a step marker colour, and it changes no line of the
    /// design. `"#RRGGBB"` in the file, not written while unset;
    /// new in 0.4.0 (older versions read the file and drop it).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::colour::hex_opt"
    )]
    pub material_colour: Option<[u8; 3]>,
    /// The tool of the machine the person picked for this step, by its id.
    /// It stays when a machine does not have that tool: a similar one steps
    /// in there. New in 0.5.0, like the next two (older versions read the
    /// file and drop them).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_id: Option<String>,
    /// The name of the tool `tool_id`, to find a similar one on another
    /// machine.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool_name: String,
    /// The values of the tool `tool_id`, for the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_like: Option<ToolLike>,
    /// The id of the blade `speed`, `force` and `passes` were typed for, on
    /// a machine with several. New in 0.5.0, not written while unset (older
    /// versions read the file and drop it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub values_for: Option<String>,
}

/// The values of the tool a person picked for a step: angle and offset of a
/// blade, speed and force of a pen.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ToolLike {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_mm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub force: Option<u8>,
}

/// The speed and the force a plotter preset allows, lowest and highest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PenRanges {
    pub speed: [u8; 2],
    pub force: [u8; 2],
}

impl Step {
    /// A blade step with the material's own settings.
    pub fn new(id: StepId, name: impl Into<String>, material_id: impl Into<String>) -> Self {
        Self {
            id,
            name: name.into(),
            tool: Tool::Blade,
            material_id: material_id.into(),
            speed: None,
            force: None,
            passes: None,
            strategy: CutStrategy::default(),
            weed: WeedSettings::default(),
            note: String::new(),
            mat_stays_loaded: true,
            colour: StepColour::default(),
            pause_before: true,
            blade_setting: None,
            material_type: String::new(),
            material_name: String::new(),
            material_colour: None,
            tool_id: None,
            tool_name: String::new(),
            tool_like: None,
            values_for: None,
        }
    }

    /// Takes the tool the person picked for `from`: the kind, and the one of
    /// the machine's list. Speed and force belong to it, so they go along.
    pub fn take_tool(&mut self, from: &Self) {
        self.tool = from.tool;
        self.tool_id.clone_from(&from.tool_id);
        self.tool_name.clone_from(&from.tool_name);
        self.tool_like.clone_from(&from.tool_like);
    }

    /// Forgets which tool of the machine's list the person picked: the step
    /// uses the blade its material was last cut well with, else the one in
    /// the machine, or any pen.
    pub fn forget_tool(&mut self) {
        self.tool_id = None;
        self.tool_name.clear();
        self.tool_like = None;
    }

    /// Settles the step once a speed, force or passes was taken away:
    /// whoever takes one away calls it. A pen the person picked brings its
    /// own speed and force back, so it never draws with a material's: kept
    /// inside `ranges`, those of the preset the step is cut with now (`None`
    /// while it cannot be read), as the preset may allow less than it did
    /// when the pen was picked. The blade the values were typed for is
    /// forgotten once none is left.
    pub fn settle_values_for(&mut self, ranges: Option<PenRanges>) {
        if self.tool == Tool::Pen
            && self.tool_id.is_some()
            && let Some(like) = &self.tool_like
        {
            let within = |v: Option<u8>, range: Option<[u8; 2]>| match range {
                Some([lo, hi]) => v.map(|v| v.clamp(lo, hi.max(lo))),
                None => v,
            };
            let speed = within(like.speed, ranges.map(|r| r.speed));
            let force = within(like.force, ranges.map(|r| r.force));
            self.speed = self.speed.or(speed);
            self.force = self.force.or(force);
        }
        if self.speed.is_none() && self.force.is_none() && self.passes.is_none() {
            self.values_for = None;
        }
    }
}

/// How a job is mirrored at cut time, for material cut from the back
/// (iron-on). The Layout canvas is never flipped: only the cut is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mirror {
    /// Cut the right way round.
    Off,
    /// "Whole layout": every mirrored step flips left to right across one
    /// common line, the middle of their combined cut box.
    Layout,
    /// "Each group in place": each top-level group, and each object in no
    /// group, flips across its own middle.
    EachGroup,
}

impl Mirror {
    /// The name agents use.
    pub fn key(self) -> &'static str {
        match self {
            Mirror::Off => "off",
            Mirror::Layout => "layout",
            Mirror::EachGroup => "each_group",
        }
    }

    /// True when it flips the cut.
    pub fn flips(self) -> bool {
        self != Mirror::Off
    }
}

/// Job settings: the machine and the mat, and the steps run on them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobSettings {
    pub plotter_id: String,
    pub media_id: String,
    /// At least one.
    pub steps: Vec<Step>,
    /// How the cut is mirrored: one answer for the whole job. `None` is
    /// not chosen yet. Not written while unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mirror: Option<Mirror>,
    /// True when `mirror` was chosen while no step was cut from the back:
    /// it then applies to every step. An answer given for material cut
    /// from the back (false) never mirrors a job with no such step. Not
    /// written while false.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mirror_for_plain: bool,
    /// The width of the roll this job cuts from, in mm. `None` is the
    /// machine's widest roll. Only read while the media is a roll. Not
    /// written while unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roll_width_mm: Option<f64>,
    /// Start at the origin on a roll: the whole job moves to the corner
    /// where the cut starts, whatever place it has in Layout. Not written
    /// while on; new in 0.4.0 (older versions read the file and cut at the
    /// place in Layout).
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    pub start_at_origin: bool,
    /// Distance from the edge of the roll to the first cut, mm, 0 included.
    /// `None` takes the default of the preferences. Not written while unset.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_gap_mm: Option<f64>,
}

fn yes() -> bool {
    true
}

fn is_yes(on: &bool) -> bool {
    *on
}

impl JobSettings {
    /// A job with one blade step named [`FIRST_STEP_NAME`].
    pub fn single(
        plotter_id: impl Into<String>,
        material_id: impl Into<String>,
        media_id: impl Into<String>,
    ) -> Self {
        Self {
            plotter_id: plotter_id.into(),
            media_id: media_id.into(),
            steps: vec![Step::new(StepId(1), FIRST_STEP_NAME, material_id)],
            mirror: None,
            mirror_for_plain: false,
            roll_width_mm: None,
            start_at_origin: true,
            start_gap_mm: None,
        }
    }

    /// The first step: the only step until the Steps feature lands.
    pub fn primary(&self) -> &Step {
        &self.steps[0]
    }

    /// [`primary`](Self::primary), to change.
    pub fn primary_mut(&mut self) -> &mut Step {
        &mut self.steps[0]
    }

    pub fn step(&self, id: StepId) -> Option<&Step> {
        self.steps.iter().find(|s| s.id == id)
    }

    /// Step `id`, to change it.
    pub fn step_mut(&mut self, id: StepId) -> Option<&mut Step> {
        self.steps.iter_mut().find(|s| s.id == id)
    }

    /// The position of step `id` in the job.
    pub fn index_of(&self, id: StepId) -> Option<usize> {
        self.steps.iter().position(|s| s.id == id)
    }

    /// The first colour no step uses, or the first colour when all are
    /// taken.
    pub fn next_colour(&self) -> StepColour {
        (0..STEP_COLOURS as u8)
            .map(StepColour)
            .find(|c| self.steps.iter().all(|s| s.colour != *c))
            .unwrap_or_default()
    }

    /// A new step for the end of the job: named "Step n" with the smallest
    /// free n, with the material (id, type and name), speed, force, passes
    /// and blade setting of
    /// step `after` (the first step when `after` is unknown). It is a blade
    /// step, with the blade the person picked for that one.
    pub fn new_step(&self, after: StepId) -> Step {
        let from = self.step(after).unwrap_or_else(|| self.primary());
        let n = (1..)
            .find(|n| {
                let name = format!("Step {n}");
                self.steps.iter().all(|s| s.name != name)
            })
            .unwrap_or(1);
        let id = StepId(self.steps.iter().map(|s| s.id.0).max().unwrap_or(0) + 1);
        let mut step = Step::new(id, format!("Step {n}"), from.material_id.clone());
        step.material_type.clone_from(&from.material_type);
        step.material_name.clone_from(&from.material_name);
        step.speed = from.speed;
        step.force = from.force;
        step.passes = from.passes;
        step.values_for.clone_from(&from.values_for);
        step.blade_setting = from.blade_setting;
        if from.tool == step.tool {
            step.take_tool(from);
        }
        step.colour = self.next_colour();
        step
    }
}

/// Which weed lines a job cuts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WeedLines {
    #[default]
    Off,
    /// Lines across the carriage (along x).
    Horizontal,
    /// Lines in the feed direction (along y).
    Vertical,
    Both,
}

impl WeedLines {
    /// Cuts horizontal lines.
    pub fn horizontal(self) -> bool {
        matches!(self, WeedLines::Horizontal | WeedLines::Both)
    }

    /// Cuts vertical lines.
    pub fn vertical(self) -> bool {
        matches!(self, WeedLines::Vertical | WeedLines::Both)
    }
}

/// The default margin of the weed box, mm.
pub const DEFAULT_WEED_MARGIN_MM: f64 = 3.0;
/// The default spacing of weed lines, mm.
pub const DEFAULT_WEED_SPACING_MM: f64 = 20.0;

/// The weed box and weed lines of a job (Task 51): extra cuts through the
/// waste only, so the waste peels off in pieces.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WeedSettings {
    /// Cut a rectangle around the design.
    #[serde(rename = "box")]
    pub weed_box: bool,
    /// How far the box stays from the design, mm.
    pub margin_mm: f64,
    /// One box per object instead of one around everything. Boxes that
    /// would overlap become one.
    pub per_object: bool,
    pub lines: WeedLines,
    /// The distance between weed lines, mm.
    pub spacing_mm: f64,
}

impl Default for WeedSettings {
    fn default() -> Self {
        Self {
            weed_box: false,
            margin_mm: DEFAULT_WEED_MARGIN_MM,
            per_object: false,
            lines: WeedLines::Off,
            spacing_mm: DEFAULT_WEED_SPACING_MM,
        }
    }
}

impl WeedSettings {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// True when the job cuts any weed path.
    pub fn any(&self) -> bool {
        self.weed_box || self.lines != WeedLines::Off
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Document {
    /// What the file it was read from said. A save writes what the document
    /// needs then ([`crate::project::format_version_of`]), not this.
    pub format_version: u32,
    /// One line that says what the project is, for the Start page and the
    /// tab's hover card. Not written when empty; builds from before notes
    /// ignore it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Plain-text notes the person keeps with the project (what mat, which
    /// side up). Not written when empty; builds from before notes ignore
    /// it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub objects: Vec<Object>,
    /// Groups of objects (see [`crate::nodes`]). Not written when there are
    /// none; files from before groups load without any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<GroupNode>,
    pub job: JobSettings,
    pub next_id: u64,
    /// Hints about two objects (too close, overlapping) the person turned
    /// off for that pair, so they stay gone. Not written when there are
    /// none; files from before load without any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignored_pairs: Vec<IgnoredPair>,
    /// Top-level groups whose hint about close or overlapping members the
    /// person turned off. Not written when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ignored_groups: Vec<ObjectId>,
    /// Every other hint about the design the person hid in this project.
    /// New in 0.5.0, not written when there are none (older versions read
    /// the file and drop them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hidden_issues: Vec<HiddenIssue>,
    /// The step being edited and the hidden steps. Not an edit: undo keeps
    /// the current one. Not written while it is the default.
    #[serde(default = "unset_step_view")]
    pub step_view: StepView,
}

/// One hint about a pair of objects that is turned off: the hint's code
/// (as the engine's report names it, like `objects_close`) and the two
/// object ids, the lower first.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct IgnoredPair {
    pub code: String,
    pub ids: [u64; 2],
}

impl IgnoredPair {
    /// The pair of `a` and `b` for `code`, in either order.
    pub fn new(code: &str, a: u64, b: u64) -> Self {
        Self {
            code: code.to_string(),
            ids: [a.min(b), a.max(b)],
        }
    }
}

/// One hint that is hidden in this project: the hint's code (as the
/// engine's report names it, like `hairline`) and the objects it was about
/// when it was hidden, the lowest id first. A code this version does not
/// know stays in the file and hides nothing.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HiddenIssue {
    pub code: String,
    pub ids: Vec<ObjectId>,
}

impl HiddenIssue {
    /// The hint `code` about `ids`, in any order.
    pub fn new(code: &str, ids: impl IntoIterator<Item = ObjectId>) -> Self {
        let ids: std::collections::BTreeSet<ObjectId> = ids.into_iter().collect();
        Self {
            code: code.to_string(),
            ids: ids.into_iter().collect(),
        }
    }
}

impl Document {
    pub fn new(job: JobSettings) -> Self {
        let step_view = StepView {
            active: job.primary().id,
            hidden: Default::default(),
        };
        Self {
            format_version: BASE_FORMAT_VERSION,
            description: String::new(),
            notes: String::new(),
            objects: Vec::new(),
            groups: Vec::new(),
            job,
            next_id: 1,
            ignored_pairs: Vec::new(),
            ignored_groups: Vec::new(),
            hidden_issues: Vec::new(),
            step_view,
        }
    }

    /// The id of the first step of the job.
    pub fn first_step(&self) -> StepId {
        self.job.primary().id
    }

    /// The step being edited; the first step when the view names one that
    /// is gone.
    pub fn active_step(&self) -> StepId {
        let id = self.step_view.active;
        if self.job.step(id).is_some() {
            id
        } else {
            self.first_step()
        }
    }

    /// Forgets the steps of the view that the job does not have: hidden
    /// ids of steps that are gone, and an active step that is gone (the
    /// first step becomes active). Step ids are used again, so a step that
    /// comes later with such an id must not inherit the view of the old one.
    pub fn prune_step_view(&mut self) {
        let job = &self.job;
        self.step_view.hidden.retain(|id| job.step(*id).is_some());
        if job.step(self.step_view.active).is_none() {
            self.step_view.active = self.first_step();
        }
    }

    /// Forgets which hints are hidden for objects and groups that are gone:
    /// a pair with one of its two, a group, and of every other hint only
    /// the object, as the others may still have the problem.
    pub fn prune_hidden_issues(&mut self) {
        if !self.ignored_groups.is_empty() {
            let groups: std::collections::BTreeSet<ObjectId> =
                self.groups.iter().map(|g| g.id).collect();
            self.ignored_groups.retain(|g| groups.contains(g));
        }
        if self.ignored_pairs.is_empty() && self.hidden_issues.is_empty() {
            return;
        }
        let ids: std::collections::BTreeSet<u64> = self.objects.iter().map(|o| o.id.0).collect();
        self.ignored_pairs
            .retain(|p| p.ids.iter().all(|id| ids.contains(id)));
        self.hidden_issues.retain_mut(|h| {
            h.ids.retain(|id| ids.contains(&id.0));
            !h.ids.is_empty()
        });
    }

    /// True if the hint `code` about objects `a` and `b` is turned off.
    pub fn is_ignored(&self, code: &str, a: u64, b: u64) -> bool {
        self.ignored_pairs.contains(&IgnoredPair::new(code, a, b))
    }

    pub fn add(&mut self, name: String, source: Source, geometry: Vec<CutPath>) -> ObjectId {
        self.add_shared(name, source, Arc::new(geometry))
    }

    /// [`Document::add`] with geometry held elsewhere too: the `Arc` is
    /// shared, not copied, so caches keyed on it (the cut pieces) carry
    /// over. The new object is in the active step.
    pub fn add_shared(
        &mut self,
        name: String,
        source: Source,
        geometry: Arc<Vec<CutPath>>,
    ) -> ObjectId {
        let id = ObjectId(self.next_id);
        self.next_id += 1;
        let mut object = Object {
            id,
            name,
            source,
            transform: Transform::default(),
            visible: true,
            step: self.active_step(),
            projection: None,
            cut_enabled: true,
            cut_alone: false,
            cut: CutOptions::default(),
            keep: KeepMode::Pieces,
            link: None,
            geometry: Arc::default(),
            local_bounds: Rect::ZERO,
            frame: Rect::ZERO,
            link_group: None,
            parent: None,
            test_pattern: None,
            offset: None,
            text: None,
            bridge: None,
            shapes: None,
            basic_shape: None,
            line_style: Default::default(),
            line_styles: Default::default(),
            handwriting: None,
        };
        object.local_bounds = bounds(&geometry).unwrap_or(Rect::ZERO);
        object.geometry = geometry;
        self.objects.push(object);
        id
    }

    pub fn get(&self, id: ObjectId) -> Option<&Object> {
        self.objects.iter().find(|o| o.id == id)
    }

    pub fn get_mut(&mut self, id: ObjectId) -> Option<&mut Object> {
        self.objects.iter_mut().find(|o| o.id == id)
    }

    pub fn remove(&mut self, id: ObjectId) -> Option<Object> {
        let index = self.objects.iter().position(|o| o.id == id)?;
        Some(self.objects.remove(index))
    }

    /// The members of `id`'s group of linked copies in document order, or
    /// just `id` when it is not linked. Empty for an unknown id.
    pub fn members(&self, id: ObjectId) -> Vec<ObjectId> {
        match self.get(id).map(|o| o.link_group) {
            None => Vec::new(),
            Some(None) => vec![id],
            Some(Some(g)) => self.group_members(g),
        }
    }

    /// The members of group `g` in document order.
    pub fn group_members(&self, g: GroupId) -> Vec<ObjectId> {
        self.objects
            .iter()
            .filter(|o| o.link_group == Some(g))
            .map(|o| o.id)
            .collect()
    }

    /// The first member of every group of linked copies, in document order.
    pub fn group_leads(&self) -> Vec<ObjectId> {
        let mut seen = Vec::new();
        let mut out = Vec::new();
        for o in &self.objects {
            if let Some(g) = o.link_group
                && !seen.contains(&g)
            {
                seen.push(g);
                out.push(o.id);
            }
        }
        out
    }

    /// A group id no object uses.
    pub fn new_group_id(&self) -> GroupId {
        let max = self
            .objects
            .iter()
            .filter_map(|o| o.link_group)
            .map(|g| g.0)
            .max()
            .unwrap_or(0);
        GroupId(max + 1)
    }

    /// Gives the shared fields of `from` to every other member of its group
    /// ([`Object::take_shared`]): each keeps its own position, rotation and
    /// mirror. Commands that change a shared field of one member call this,
    /// so the whole group changes in the same undo step.
    pub fn spread_shared(&mut self, from: ObjectId) {
        let Some(lead) = self.get(from).filter(|o| o.link_group.is_some()).cloned() else {
            return;
        };
        for o in &mut self.objects {
            if o.id != from && o.link_group == lead.link_group {
                o.take_shared(&lead);
            }
        }
    }

    /// Makes the members of every group share their shared fields as one
    /// `Arc` each, without moving anything. For a freshly loaded project,
    /// whose members hold equal values in separate `Arc`s. Members whose
    /// shared fields differ (a hand-edited file) are never overwritten: the
    /// group keeps its majority ([`Document::unlink_minority`]) and the
    /// others leave it with their own design. Returns the ids of those.
    pub fn share_link_groups(&mut self) -> Vec<ObjectId> {
        let unlinked = self.unlink_minority(Object::shared_values_eq);
        let mut leads: Vec<Object> = Vec::new();
        for o in &mut self.objects {
            let Some(g) = o.link_group else { continue };
            match leads.iter().find(|l| l.link_group == Some(g)) {
                Some(lead) => {
                    o.source = lead.source.clone();
                    o.geometry = lead.geometry.clone();
                    o.shapes = lead.shapes.clone();
                }
                None => leads.push(o.clone()),
            }
        }
        unlinked
    }

    /// Unlinks every member that does not share its fields with the
    /// majority of its group ([`Object::shares_with`]); each keeps its own
    /// design. Returns the ids of the unlinked members.
    pub fn unlink_mismatched(&mut self) -> Vec<ObjectId> {
        self.unlink_minority(Object::shares_with)
    }

    /// Splits each group into classes of members that are `same` as each
    /// other and keeps the largest class linked (on a tie, the one with the
    /// earliest member). Members outside it leave the group and keep their
    /// own data. Groups of one are dissolved. Returns the unlinked ids in
    /// document order.
    fn unlink_minority(&mut self, same: impl Fn(&Object, &Object) -> bool) -> Vec<ObjectId> {
        let mut unlinked = Vec::new();
        let groups: Vec<GroupId> = self
            .group_leads()
            .into_iter()
            .filter_map(|id| self.get(id)?.link_group)
            .collect();
        for g in groups {
            // Classes in order of their first member: (first index, members).
            let mut classes: Vec<(usize, Vec<usize>)> = Vec::new();
            for (i, o) in self.objects.iter().enumerate() {
                if o.link_group != Some(g) {
                    continue;
                }
                match classes
                    .iter_mut()
                    .find(|(first, _)| same(o, &self.objects[*first]))
                {
                    Some((_, members)) => members.push(i),
                    None => classes.push((i, vec![i])),
                }
            }
            // The first class of the largest size has the earliest member.
            let largest = classes.iter().map(|(_, m)| m.len()).max().unwrap_or(0);
            let keep = classes.iter().position(|(_, m)| m.len() == largest);
            for (k, (_, members)) in classes.iter().enumerate() {
                if Some(k) != keep {
                    for &i in members {
                        self.objects[i].link_group = None;
                        unlinked.push(i);
                    }
                }
            }
        }
        unlinked.sort_unstable();
        let ids = unlinked.into_iter().map(|i| self.objects[i].id).collect();
        self.dissolve_lonely_groups();
        ids
    }

    /// Drops groups with a single member: a group of one is no group.
    pub fn dissolve_lonely_groups(&mut self) {
        let mut counts = std::collections::HashMap::<GroupId, usize>::new();
        for g in self.objects.iter().filter_map(|o| o.link_group) {
            *counts.entry(g).or_default() += 1;
        }
        for o in &mut self.objects {
            if o.link_group.is_some_and(|g| counts[&g] < 2) {
                o.link_group = None;
            }
        }
    }

    /// True if the members of every group agree on their shared fields
    /// ([`Object::shares_with`]). The engine checks this after every
    /// command, so linked copies never drift apart.
    pub fn link_groups_agree(&self) -> bool {
        let mut first = std::collections::HashMap::<GroupId, &Object>::new();
        self.objects.iter().all(|o| match o.link_group {
            None => true,
            Some(g) => {
                let lead = *first.entry(g).or_insert(o);
                std::ptr::eq(lead, o) || o.shares_with(lead)
            }
        })
    }
}

impl Document {
    /// The group tree (see [`crate::nodes`]).
    pub fn tree(&self) -> Tree {
        Tree::new(
            self.groups.clone(),
            self.objects.iter().map(|o| (o.id, o.parent)).collect(),
        )
    }

    /// The group with this id.
    pub fn group_node(&self, id: ObjectId) -> Option<&GroupNode> {
        self.groups.iter().find(|g| g.id == id)
    }

    pub fn group_node_mut(&mut self, id: ObjectId) -> Option<&mut GroupNode> {
        self.groups.iter_mut().find(|g| g.id == id)
    }

    /// True if `id` names an object or a group.
    pub fn has_node(&self, id: ObjectId) -> bool {
        self.get(id).is_some() || self.group_node(id).is_some()
    }

    /// A new id for an object or a group.
    pub fn take_id(&mut self) -> ObjectId {
        let id = ObjectId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Puts `id` (an object or a group) into group `parent`, or at the top
    /// level for `None`. Nothing on the mat moves.
    pub fn set_parent(&mut self, id: ObjectId, parent: Option<ObjectId>) {
        if let Some(o) = self.get_mut(id) {
            o.parent = parent;
        } else if let Some(g) = self.group_node_mut(id) {
            g.parent = parent;
        }
    }

    /// A group name no group has yet: "Group 1", "Group 2", ...
    pub fn new_group_name(&self) -> String {
        (1..)
            .map(|n| format!("Group {n}"))
            .find(|name| self.groups.iter().all(|g| g.name != *name))
            .unwrap_or_default()
    }

    /// Puts the nodes `ids` (objects or groups, none inside another of
    /// them) into a new group named `name` and returns its id. The new
    /// group sits in the nearest group that holds all of them, or at the
    /// top level. Nothing on the mat moves. A group left with one member
    /// dissolves ([`Document::normalize_groups`]).
    pub fn group(&mut self, ids: &[ObjectId], name: String) -> ObjectId {
        self.group_with(ids, name, None)
    }

    /// Like [`Document::group`], but the new group is an Auto-arrange
    /// group with `auto`, so one member is enough. Nothing on the mat
    /// moves here; the engine arranges the members afterwards.
    pub fn group_auto(&mut self, ids: &[ObjectId], name: String, auto: AutoArrange) -> ObjectId {
        self.group_with(ids, name, Some(auto))
    }

    fn group_with(
        &mut self,
        ids: &[ObjectId],
        name: String,
        auto_arrange: Option<AutoArrange>,
    ) -> ObjectId {
        let tree = self.tree();
        let chains: Vec<Vec<ObjectId>> = ids.iter().map(|id| tree.ancestors(*id)).collect();
        let parent = chains.first().and_then(|first| {
            first
                .iter()
                .copied()
                .find(|g| chains.iter().all(|c| c.contains(g)))
        });
        let id = self.take_id();
        self.groups.push(GroupNode {
            id,
            name,
            parent,
            rotation_deg: 0.0,
            auto_arrange,
            projection: None,
        });
        for member in ids {
            self.set_parent(*member, Some(id));
        }
        self.normalize_groups();
        id
    }

    /// Ungroup: a group in `ids` dissolves (its children go one level up),
    /// an object in `ids` that is in a group leaves it for the group's
    /// parent. Nothing on the mat moves. A plain group left with fewer
    /// than 2 members dissolves too, an Auto-arrange group only when it is
    /// left empty. Returns the nodes that moved up a level.
    pub fn ungroup(&mut self, ids: &[ObjectId]) -> Vec<ObjectId> {
        let mut moved = Vec::new();
        for id in ids {
            let tree = self.tree();
            if tree.is_group(*id) {
                let up = tree.parent(*id);
                for child in tree.children(Some(*id)) {
                    self.set_parent(child, up);
                    moved.push(child);
                }
                self.groups.retain(|g| g.id != *id);
            } else if let Some(p) = tree.parent(*id) {
                self.set_parent(*id, tree.parent(p));
                moved.push(*id);
            }
        }
        self.normalize_groups();
        moved.retain(|id| self.has_node(*id));
        moved
    }

    /// Keeps the group tree sound after any change: a parent that does not
    /// exist (or a loop, from a hand-edited file) is dropped, and a plain
    /// group with fewer than 2 members dissolves into its own parent. An
    /// Auto-arrange group keeps a single member and is removed only with
    /// none. An Auto-arrange group inside another one (a broken file)
    /// becomes a plain group. `turned` and `overflow` entries that are not
    /// children of their group are dropped. An Auto-copy source that is no
    /// child of its group becomes the group's first child. A group whose
    /// id is also an object's id is dropped. `next_id` stays past every id.
    pub fn normalize_groups(&mut self) {
        if self.groups.is_empty() && self.objects.iter().all(|o| o.parent.is_none()) {
            return;
        }
        // No new id may name a group that is gone (an undo brings it back).
        if let Some(max) = self.groups.iter().map(|g| g.id.0).max() {
            self.next_id = self.next_id.max(max + 1);
        }
        let objects: BTreeSet<ObjectId> = self.objects.iter().map(|o| o.id).collect();
        let mut seen = BTreeSet::new();
        self.groups
            .retain(|g| !objects.contains(&g.id) && seen.insert(g.id));
        loop {
            let ids: BTreeSet<ObjectId> = self.groups.iter().map(|g| g.id).collect();
            for o in &mut self.objects {
                if o.parent.is_some_and(|p| !ids.contains(&p)) {
                    o.parent = None;
                }
            }
            for g in &mut self.groups {
                if g.parent.is_some_and(|p| !ids.contains(&p) || p == g.id) {
                    g.parent = None;
                }
            }
            // Break loops: a group that is its own ancestor goes to the top.
            for i in 0..self.groups.len() {
                let start = self.groups[i].id;
                let mut at = self.groups[i].parent;
                let mut steps = 0;
                while let Some(p) = at {
                    if p == start || steps > self.groups.len() {
                        self.groups[i].parent = None;
                        break;
                    }
                    at = self.group_node(p).and_then(|g| g.parent);
                    steps += 1;
                }
            }
            // An Auto-arrange group inside another one becomes plain; the
            // outermost keeps its value.
            let nested_auto: Vec<usize> = (0..self.groups.len())
                .filter(|i| self.groups[*i].auto_arrange.is_some() && self.has_auto_ancestor(*i))
                .collect();
            for i in nested_auto {
                self.groups[i].auto_arrange = None;
            }
            let mut count = BTreeMap::<ObjectId, usize>::new();
            for p in self
                .objects
                .iter()
                .filter_map(|o| o.parent)
                .chain(self.groups.iter().filter_map(|g| g.parent))
            {
                *count.entry(p).or_default() += 1;
            }
            let Some(lonely) = self
                .groups
                .iter()
                .find(|g| {
                    let members = count.get(&g.id).copied().unwrap_or(0);
                    if g.auto_arrange.is_some() {
                        members == 0
                    } else {
                        members < 2
                    }
                })
                .map(|g| (g.id, g.parent))
            else {
                break;
            };
            for o in &mut self.objects {
                if o.parent == Some(lonely.0) {
                    o.parent = lonely.1;
                }
            }
            for g in &mut self.groups {
                if g.parent == Some(lonely.0) {
                    g.parent = lonely.1;
                }
            }
            self.groups.retain(|g| g.id != lonely.0);
        }
        // What an arrange stored keeps only the group's own children, and
        // an Auto-copy source that left falls to the first child.
        let tree = self
            .groups
            .iter()
            .any(|g| g.auto_arrange.as_ref().is_some_and(|a| a.copies.is_some()))
            .then(|| self.tree());
        let parents: BTreeMap<ObjectId, Option<ObjectId>> = self
            .objects
            .iter()
            .map(|o| (o.id, o.parent))
            .chain(self.groups.iter().map(|g| (g.id, g.parent)))
            .collect();
        for g in &mut self.groups {
            let id = g.id;
            if let Some(auto) = &mut g.auto_arrange {
                let child = |c: &ObjectId| parents.get(c) == Some(&Some(id));
                auto.turned.retain(child);
                auto.overflow.retain(child);
                if let Some(copies) = &mut auto.copies
                    && !child(&copies.source)
                {
                    let first = tree
                        .as_ref()
                        .and_then(|t| t.children(Some(id)).first().copied());
                    match first {
                        Some(first) => copies.source = first,
                        None => auto.copies = None,
                    }
                }
            }
        }
    }

    /// True when the group at `index` lies in an Auto-arrange group, at any
    /// depth. Loops are already broken when this is asked.
    fn has_auto_ancestor(&self, index: usize) -> bool {
        let mut at = self.groups[index].parent;
        let mut steps = 0;
        while let Some(p) = at {
            let Some(g) = self.group_node(p) else {
                return false;
            };
            if g.auto_arrange.is_some() {
                return true;
            }
            at = g.parent;
            steps += 1;
            if steps > self.groups.len() {
                return false;
            }
        }
        false
    }

    /// True if the group tree is sound: every parent exists, no loops,
    /// every plain group has 2 or more members and every Auto-arrange
    /// group 1 or more, no Auto-arrange group inside another, `turned`,
    /// `overflow` and an Auto-copy source name only children of their
    /// group, no id is used twice.
    /// The engine mends the tree after every command and asserts this in
    /// debug builds.
    pub fn groups_valid(&self) -> bool {
        let mut copy = self.clone();
        copy.normalize_groups();
        copy.groups == self.groups
            && copy
                .objects
                .iter()
                .zip(&self.objects)
                .all(|(a, b)| a.parent == b.parent)
    }

    /// Every object in a unit that some Auto-arrange group lists in its
    /// `overflow` (a unit is an object or a nested group, so a nested
    /// group gives all its objects), mapped to that group.
    pub fn overflow_leaves(&self) -> BTreeMap<ObjectId, ObjectId> {
        let mut out = BTreeMap::new();
        let mut tree = None;
        for g in &self.groups {
            let Some(auto) = &g.auto_arrange else {
                continue;
            };
            if auto.overflow.is_empty() {
                continue;
            }
            let tree = tree.get_or_insert_with(|| self.tree());
            for unit in &auto.overflow {
                for leaf in tree.leaves_of(*unit) {
                    out.insert(leaf, g.id);
                }
            }
        }
        out
    }
}

fn first_step_id() -> StepId {
    StepId(1)
}

/// The view of a file without one: names no step, so the first step is
/// the active one.
fn unset_step_view() -> StepView {
    StepView {
        active: StepId(0),
        hidden: Default::default(),
    }
}

fn default_true() -> bool {
    true
}

fn is_true(b: &bool) -> bool {
    *b
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auto_arrange::AutoCopies;

    fn doc_with(n: usize) -> (Document, Vec<ObjectId>) {
        let mut doc = Document::new(JobSettings::single(
            String::new(),
            String::new(),
            String::new(),
        ));
        let ids = (0..n)
            .map(|i| {
                doc.add(
                    format!("o{i}"),
                    Source::Svg {
                        name: format!("o{i}"),
                        bytes: Vec::new().into(),
                    },
                    Vec::new(),
                )
            })
            .collect();
        (doc, ids)
    }

    fn frame() -> Rect {
        Rect::new(0.0, 0.0, 100.0, 80.0)
    }

    #[test]
    fn an_auto_arrange_group_of_one_stays_and_of_none_goes() {
        let (mut doc, ids) = doc_with(2);
        let a = ids[0];
        let g = doc.group_auto(&[a], "Group 1".into(), AutoArrange::new(frame()));
        assert!(doc.group_node(g).unwrap().auto_arrange.is_some());
        assert_eq!(doc.get(a).unwrap().parent, Some(g));
        assert!(doc.groups_valid());
        doc.remove(a);
        doc.normalize_groups();
        assert!(doc.group_node(g).is_none());
    }

    #[test]
    fn a_plain_group_of_one_still_dissolves() {
        let (mut doc, ids) = doc_with(2);
        let g = doc.group(&[ids[0]], "Group 1".into());
        assert!(doc.group_node(g).is_none());
        assert!(doc.groups.is_empty());
        assert_eq!(doc.get(ids[0]).unwrap().parent, None);
    }

    #[test]
    fn an_auto_group_inside_an_auto_group_becomes_plain() {
        let (mut doc, ids) = doc_with(4);
        let outer = doc.group_auto(&ids[0..2], "Outer".into(), AutoArrange::new(frame()));
        let inner = doc.group_auto(&ids[2..4], "Inner".into(), AutoArrange::new(frame()));
        doc.group_node_mut(inner).unwrap().parent = Some(outer);
        assert!(!doc.groups_valid());
        doc.normalize_groups();
        assert!(doc.group_node(outer).unwrap().auto_arrange.is_some());
        let inner_node = doc.group_node(inner).unwrap();
        assert_eq!(inner_node.parent, Some(outer));
        assert!(inner_node.auto_arrange.is_none());
        assert!(doc.groups_valid());
    }

    #[test]
    fn turned_and_overflow_keep_only_children_of_their_group() {
        let (mut doc, ids) = doc_with(3);
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        let g = doc.group_auto(&[a, b], "Group 1".into(), AutoArrange::new(frame()));
        let auto = doc
            .group_node_mut(g)
            .unwrap()
            .auto_arrange
            .as_mut()
            .unwrap();
        auto.turned = vec![a, c, ObjectId(999)];
        auto.overflow = vec![c, b];
        assert!(!doc.groups_valid());
        doc.normalize_groups();
        let auto = doc.group_node(g).unwrap().auto_arrange.as_ref().unwrap();
        assert_eq!(auto.turned, vec![a]);
        assert_eq!(auto.overflow, vec![b]);
        assert!(doc.groups_valid());
    }

    #[test]
    fn a_source_that_left_its_auto_copy_group_is_mended() {
        let (mut doc, ids) = doc_with(5);
        let (a, b, c, d, e) = (ids[0], ids[1], ids[2], ids[3], ids[4]);
        let set_source = |doc: &mut Document, g: ObjectId, source: ObjectId| {
            doc.group_node_mut(g)
                .unwrap()
                .auto_arrange
                .as_mut()
                .unwrap()
                .copies = Some(AutoCopies {
                source,
                count: Some(3),
            });
        };
        let source = |doc: &Document, g: ObjectId| {
            doc.group_node(g)
                .unwrap()
                .auto_arrange
                .as_ref()
                .unwrap()
                .copies
                .unwrap()
        };
        let g = doc.group_auto(&[a, b], "Group 1".into(), AutoArrange::new(frame()));
        set_source(&mut doc, g, c);
        assert!(!doc.groups_valid());
        doc.normalize_groups();
        assert_eq!(
            source(&doc, g),
            AutoCopies {
                source: a,
                count: Some(3)
            }
        );
        assert!(doc.groups_valid());

        let p = doc.group(&[d, e], "Plain".into());
        let h = doc.group_auto(&[c, p], "Group 2".into(), AutoArrange::new(frame()));
        set_source(&mut doc, h, p);
        assert!(doc.groups_valid());
        doc.normalize_groups();
        assert_eq!(source(&doc, h).source, p);
        assert!(doc.groups_valid());
    }

    #[test]
    fn linked_copies_see_and_take_a_differing_text() {
        let (mut doc, ids) = doc_with(2);
        let (a, b) = (ids[0], ids[1]);
        let lead = doc.get(a).unwrap().clone();
        doc.get_mut(b).unwrap().take_shared(&lead);
        let font = crate::text::FontId {
            postscript_name: "IBMPlexSans-SmBld".into(),
            family: "IBM Plex Sans".into(),
            style: "SemiBold".into(),
            weight: 600,
            italic: false,
            stretch: 5,
            coords: Vec::new(),
        };
        let words = crate::text::new_text("Hi".into(), font, 10.0);
        doc.get_mut(a).unwrap().text = Some(words.clone());
        let (x, y) = (doc.get(a).unwrap(), doc.get(b).unwrap());
        assert!(!x.shares_with(y));
        assert!(!x.shared_values_eq(y));
        let lead = x.clone();
        let other = doc.get_mut(b).unwrap();
        other.take_shared(&lead);
        assert_eq!(other.text, Some(words));
        assert!(lead.shares_with(other));
        assert!(lead.shared_values_eq(other));
    }

    #[test]
    fn linked_bridges_share_points_and_width_only() {
        use crate::bridge::Bridge;
        let (mut doc, ids) = doc_with(2);
        let (a, b) = (ids[0], ids[1]);
        let lead = doc.get(a).unwrap().clone();
        doc.get_mut(b).unwrap().take_shared(&lead);
        let mut mine = Bridge::new(vec![[0.0, 0.0], [5.0, 0.0]], 2.0);
        mine.auto = true;
        mine.hosts = vec![ObjectId(7)];
        let theirs = Bridge::new(vec![[0.0, 0.0], [5.0, 0.0]], 2.0);
        doc.get_mut(a).unwrap().bridge = Some(mine);
        doc.get_mut(b).unwrap().bridge = Some(theirs);
        let (x, y) = (doc.get(a).unwrap(), doc.get(b).unwrap());
        assert!(x.shares_with(y), "auto and hosts are not shared");
        assert!(x.shared_values_eq(y));
        doc.get_mut(a).unwrap().bridge.as_mut().unwrap().width_mm = 3.0;
        let lead = doc.get(a).unwrap().clone();
        assert!(!lead.shares_with(doc.get(b).unwrap()));
        assert!(!lead.shared_values_eq(doc.get(b).unwrap()));
        let other = doc.get_mut(b).unwrap();
        other.take_shared(&lead);
        let got = other.bridge.as_ref().unwrap();
        assert_eq!(got.width_mm, 3.0);
        assert!(!got.auto, "keeps its own auto");
        assert!(got.hosts.is_empty(), "keeps its own hosts");
        // A bridge and a plain object are never equal and never mix.
        let mut plain = lead.clone();
        plain.bridge = None;
        assert!(!lead.shared_values_eq(&plain));
        assert!(!plain.shared_values_eq(&lead));
        assert!(plain.shared_values_eq(&plain.clone()));
        let mut kept = plain.clone();
        kept.take_shared(&lead);
        assert!(kept.bridge.is_none());
        let mut kept = lead.clone();
        kept.take_shared(&plain);
        assert!(kept.bridge.is_some());
    }

    #[test]
    fn overflow_leaves_expand_nested_units() {
        let (mut doc, ids) = doc_with(4);
        let (a, b, c, d) = (ids[0], ids[1], ids[2], ids[3]);
        let p = doc.group(&[b, c], "Plain".into());
        let g = doc.group_auto(&[a, p], "Group 1".into(), AutoArrange::new(frame()));
        doc.group_node_mut(g)
            .unwrap()
            .auto_arrange
            .as_mut()
            .unwrap()
            .overflow = vec![p];
        assert!(doc.groups_valid());
        assert_eq!(doc.overflow_leaves(), BTreeMap::from([(b, g), (c, g)]));
        assert!(!doc.overflow_leaves().contains_key(&d));
    }
}
