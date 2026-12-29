//! Export of what will be cut: the cut geometry of the objects as placed
//! on the mat, as closed and open polylines in millimetres, written as SVG,
//! DXF or PDF.
//!
//! The geometry is the cut's own (one source of truth): the objects'
//! cut pieces placed by [`crate::job::place_pieces`] (tracing, scale,
//! rotation, mirror and the cut options applied), then flattened, joined
//! and cleaned by [`flatcraft_path::shape_lines`] with the plotter's
//! flatten tolerance, exactly as the cut plan reads them. The weed box and
//! weed lines of the job settings are cut too, so they are exported as
//! well: [`flatcraft_path::weed::generate`] on the exported shapes, the
//! same function and the same geometry the plan cuts. Not included:
//! overcut, passes, lead-ins, swivels, knife compensation and travel.
//!
//! Coordinates: the mat's grid origin is 0,0 and y points down (the app's
//! own frame). The page is the size of the mat's grid ([`selection`], a
//! copy for other apps, crops it to the shapes' box instead). Each writer maps
//! this frame onto its format: SVG keeps it, DXF and PDF flip y so the
//! layout shows the right way round.

pub mod dxf;
pub mod pdf;
pub mod svg;

use flatcraft_core::document::{ObjectId, Step, StepColour};
use kurbo::Point;
use serde::Deserialize;

use crate::cutgeom::CutGeometry;
use crate::job::{JobInput, JobObject};
use crate::session::CommandError;

/// A file format of the export.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportFormat {
    /// Scalable Vector Graphics, for vector editors and the web.
    Svg,
    /// AutoCAD R12 ASCII drawing, for CAD, laser and cutter software.
    Dxf,
    /// One PDF page at 1:1, for printing and viewing.
    Pdf,
}

impl ExportFormat {
    pub const ALL: [ExportFormat; 3] = [ExportFormat::Svg, ExportFormat::Dxf, ExportFormat::Pdf];

    /// The file name extension, without the dot.
    pub fn extension(self) -> &'static str {
        match self {
            ExportFormat::Svg => "svg",
            ExportFormat::Dxf => "dxf",
            ExportFormat::Pdf => "pdf",
        }
    }

    /// The short name people know it by.
    pub fn label(self) -> &'static str {
        match self {
            ExportFormat::Svg => "SVG",
            ExportFormat::Dxf => "DXF",
            ExportFormat::Pdf => "PDF",
        }
    }
}

/// Which objects an export takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportScope {
    /// The selected objects.
    Selected,
    /// Every object of the document.
    All,
}

impl ExportScope {
    /// The scope when none is given: the selection when there is one.
    pub fn default_for(has_selection: bool) -> Self {
        if has_selection {
            ExportScope::Selected
        } else {
            ExportScope::All
        }
    }
}

/// What the layers of an export are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExportLayers {
    /// One layer per step, in the colour of the step.
    Steps,
    /// One layer per object, all in black.
    Objects,
}

impl ExportLayers {
    /// The layers when none are asked for, for an export whose objects lie
    /// on `steps` different steps: a file with one step has nothing to tell
    /// apart. The command and the window both ask here.
    pub fn default_for(steps: usize) -> Self {
        if steps > 1 {
            ExportLayers::Steps
        } else {
            ExportLayers::Objects
        }
    }

    /// Its name in `document.export`.
    pub fn id(self) -> &'static str {
        match self {
            ExportLayers::Steps => "steps",
            ExportLayers::Objects => "objects",
        }
    }
}

/// One cut shape: a polyline in mat millimetres. A closed shape does not
/// repeat its first point at the end.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportShape {
    pub points: Vec<Point>,
    pub closed: bool,
}

/// The shapes of one object.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportObject {
    pub id: ObjectId,
    pub name: String,
    pub shapes: Vec<ExportShape>,
}

/// Everything an export writes: the page (the mat's grid), the objects
/// with their shapes, in document order, and the weed box and weed lines
/// around the exported objects.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportDoc {
    pub width_mm: f64,
    pub height_mm: f64,
    pub objects: Vec<ExportObject>,
    /// The weed lines, then the weed boxes (see [`flatcraft_path::weed`]).
    pub weeds: Vec<ExportShape>,
}

/// What an export takes from one step: never without an object.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportStep {
    /// Its place in the cut order, from 0.
    pub index: usize,
    pub objects: Vec<ExportObject>,
    /// The weed lines, then the weed boxes, made for these objects.
    pub weeds: Vec<ExportShape>,
}

/// An export that still knows the steps, in cut order. A step with nothing
/// to export is not there.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportSteps {
    pub width_mm: f64,
    pub height_mm: f64,
    pub steps: Vec<ExportStep>,
}

impl ExportSteps {
    /// The export without its steps.
    pub fn joined(self) -> ExportDoc {
        let (mut objects, mut weeds) = (Vec::new(), Vec::new());
        for step in self.steps {
            objects.extend(step.objects);
            weeds.extend(step.weeds);
        }
        ExportDoc {
            width_mm: self.width_mm,
            height_mm: self.height_mm,
            objects,
            weeds,
        }
    }

    /// One layer per step in the colour of the step, named
    /// `"<n> <step name>"` with the step's number in the job, and right
    /// after it one for its weed box and weed lines. `steps` are the steps
    /// of the job. No two layers have the same name.
    pub fn layers(&self, steps: &[Step]) -> Vec<ExportLayer> {
        let mut out: Vec<ExportLayer> = Vec::new();
        let mut add = |name: String, colour, shapes: Vec<ExportShape>| {
            if shapes.is_empty() {
                return;
            }
            // No format takes control characters in a name, nor XML these two.
            let clean = |c: char| c.is_control() || matches!(c, '\u{FFFE}' | '\u{FFFF}');
            let name = name.replace(clean, " ").trim().to_string();
            let taken = |name: &str| out.iter().any(|l| l.name == name);
            let name = std::iter::once(name.clone())
                .chain((2..).map(|k| format!("{name} ({k})")))
                .find(|n| !taken(n))
                .unwrap_or(name);
            out.push(ExportLayer {
                name,
                colour,
                shapes,
            });
        };
        for part in &self.steps {
            let step = steps.get(part.index);
            let name = step.map_or("", |s| s.name.as_str());
            let colour = flatcraft_core::colour::step_on_paper(
                step.map_or_else(StepColour::default, |s| s.colour),
            );
            let n = part.index + 1;
            let shapes = part.objects.iter().flat_map(|o| o.shapes.iter().cloned());
            add(layer_name(n, name), colour, shapes.collect());
            add(layer_name(n, WEED_NAME), colour, part.weeds.clone());
        }
        out
    }
}

impl ExportDoc {
    /// The names of the objects with a shape that leaves the page (the
    /// mat grid): that part is off the PDF page and outside the SVG view.
    pub fn off_page(&self) -> Vec<&str> {
        const EPS: f64 = 1e-6;
        let inside = |p: &Point| {
            p.x >= -EPS && p.y >= -EPS && p.x <= self.width_mm + EPS && p.y <= self.height_mm + EPS
        };
        self.objects
            .iter()
            .filter(|o| o.shapes.iter().any(|s| !s.points.iter().all(inside)))
            .map(|o| o.name.as_str())
            .collect()
    }

    /// The page cut down to the box of the objects' shapes, exactly (no
    /// margin), with the shapes moved so that box starts at 0,0, and where
    /// the cropped page's 0,0 stood on the mat: a paste back puts every
    /// shape exactly where it was. A side shorter than [`MIN_PAGE_MM`]
    /// grows to it, the shapes centred on it. The weed box and weed lines
    /// are dropped.
    pub fn crop(mut self) -> (ExportDoc, Point) {
        let points = || {
            self.objects
                .iter()
                .flat_map(|o| &o.shapes)
                .flat_map(|s| &s.points)
        };
        let (mut x0, mut y0) = (f64::INFINITY, f64::INFINITY);
        let (mut x1, mut y1) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
        for p in points() {
            (x0, y0) = (x0.min(p.x), y0.min(p.y));
            (x1, y1) = (x1.max(p.x), y1.max(p.y));
        }
        if x0 > x1 {
            (x0, y0, x1, y1) = (0.0, 0.0, 0.0, 0.0);
        }
        // A side under the minimum (a straight line has none) grows to it,
        // the shapes in its middle: a page with a zero side shows nothing.
        let widen = |lo: f64, hi: f64| {
            let grow = (MIN_PAGE_MM - (hi - lo)).max(0.0) / 2.0;
            (lo - grow, hi + grow)
        };
        ((x0, x1), (y0, y1)) = (widen(x0, x1), widen(y0, y1));
        let origin = Point::new(x0, y0);
        let shift = kurbo::Vec2::new(-x0, -y0);
        for p in self
            .objects
            .iter_mut()
            .flat_map(|o| &mut o.shapes)
            .flat_map(|s| &mut s.points)
        {
            *p += shift;
        }
        self.width_mm = x1 - x0;
        self.height_mm = y1 - y0;
        self.weeds.clear();
        (self, origin)
    }

    /// How many shapes the export holds, weeds included.
    pub fn shape_count(&self) -> usize {
        self.objects.iter().map(|o| o.shapes.len()).sum::<usize>() + self.weeds.len()
    }
}

/// The shortest side of a cropped page ([`ExportDoc::crop`]), mm: a
/// straight line has a box with no height or no width, and a page with a
/// zero side shows nothing in other apps.
pub const MIN_PAGE_MM: f64 = 1.0;

/// The name of the weed group (SVG) and layer (DXF).
pub const WEED_NAME: &str = "Weed box and weed lines";

/// The weed shapes for the exported `design` (one lap per toolpath, as
/// the plan reads them), with the job's weed settings.
fn weed_shapes(
    design: &[flatcraft_path::Toolpath],
    input: &JobInput,
    area: kurbo::Rect,
) -> Vec<ExportShape> {
    // The keep mode of each object, as in the plan.
    let units = input.weed_units();
    let keep = input.keep_modes();
    // A clipped visible outline is no ring: what is seen of it stands for
    // its rings, as in the plan.
    let exported: std::collections::BTreeSet<_> = design.iter().map(|t| t.source.object).collect();
    let regions = input
        .cut_geometry()
        .kept_regions(|id| exported.contains(&id));
    let weeds = flatcraft_path::weed::generate_with_regions(
        design,
        &regions,
        |o| keep.get(&o).copied().unwrap_or_default(),
        |o| units.get(&o).copied().unwrap_or(o),
        area,
        // Clamped as the job's weeds are, so the export shows the box
        // that is cut.
        flatcraft_path::weed::Within::new(flatcraft_path::weed::clamp_area(
            area,
            match input.plotter.knife_compensation {
                flatcraft_device::KnifeCompensation::Host { offset_mm, .. } => Some(offset_mm),
                _ => None,
            },
        )),
        &input.job.primary().weed,
    );
    let lines = weeds.lines.iter().map(|l| ExportShape {
        points: l.to_vec(),
        closed: false,
    });
    let boxes = weeds.boxes.iter().map(|r| ExportShape {
        points: vec![
            Point::new(r.x0, r.y0),
            Point::new(r.x1, r.y0),
            Point::new(r.x1, r.y1),
            Point::new(r.x0, r.y1),
        ],
        closed: true,
    });
    lines.chain(boxes).collect()
}

/// Whether an object is exported: hidden objects never are (as in the
/// cut), skipped ones only with `include_skipped`, and an original a
/// linked outline greys never (its outline is what is cut), nor an object
/// that does not fit its Auto-arrange or Auto-copy group (both are
/// `greyed` here).
pub fn is_exported(visible: bool, cut: bool, include_skipped: bool, greyed: bool) -> bool {
    visible && !greyed && (cut || include_skipped)
}

/// Why an object of an export is left out.
enum NotExported {
    /// A bridge: its hosts carry it.
    Bridge,
    Hidden,
    /// Not cut, and skipped objects are not asked for.
    Skipped,
    /// Does not fit its Auto-arrange or Auto-copy group.
    Overflow(crate::auto_group::Kind),
    /// An original a linked outline greys.
    Greyed,
}

/// Why `o` is left out of an export, `None` when it is exported (see
/// [`is_exported`]).
fn why_not_exported(o: &JobObject, include_skipped: bool) -> Option<NotExported> {
    if crate::bridge::is_bridge(o) {
        return Some(NotExported::Bridge);
    }
    if !o.visible {
        return Some(NotExported::Hidden);
    }
    // A greyed original and an object that does not fit its auto group's
    // frame are not among the skipped ones: including them would not
    // export them.
    let kept_out = o.greyed_by.is_some() || o.overflow_of.is_some();
    if is_exported(o.visible, o.cut_enabled, include_skipped, kept_out) {
        None
    } else if o.overflow_of.is_some() {
        Some(NotExported::Overflow(
            o.overflow_kind.unwrap_or(crate::auto_group::Kind::Arrange),
        ))
    } else if kept_out {
        Some(NotExported::Greyed)
    } else {
        Some(NotExported::Skipped)
    }
}

/// Whether `o` is among `ids` (all when `None`). A welded group's pieces
/// belong to its backmost object: it is exported when any member is.
fn is_wanted(cut: &CutGeometry, ids: Option<&[ObjectId]>, o: &JobObject) -> bool {
    ids.is_none_or(|ids| {
        ids.contains(&o.id)
            || cut
                .merged_into
                .iter()
                .any(|(member, back)| *back == o.id && ids.contains(member))
    })
}

/// The cut shapes of `o` as placed on the mat: its pieces flattened,
/// joined and cleaned as the cut plan reads them, without what is shorter
/// than `min_cut`.
fn object_shapes(
    cut: &CutGeometry,
    o: &JobObject,
    tolerance: f64,
    min_cut: f64,
) -> Vec<ExportShape> {
    let mut placed = Vec::new();
    crate::job::place_pieces(o.id, cut.pieces(o.id), &mut placed);
    placed
        .iter()
        .flat_map(|p| {
            flatcraft_path::shape_lines(&p.path, tolerance, crate::job::JOIN_TOLERANCE_MM)
        })
        .filter(|l| flatcraft_path::clean::length(&l.points) >= min_cut)
        .map(|l| {
            let mut points = l.points;
            if l.closed {
                points.pop();
            }
            ExportShape {
                points,
                closed: l.closed,
            }
        })
        .collect()
}

/// The flatten tolerance and the shortest cut of `input`'s plotter: the
/// cut leaves out what is shorter than half a plotter step.
fn tolerances(input: &JobInput) -> (f64, f64) {
    (
        input.plotter.flatten_tolerance_mm,
        0.5 / input.plotter.units_per_mm,
    )
}

/// The export of `input`: the objects in `ids` (all when `None`) that are
/// exported (see [`is_exported`]), with their cut shapes. Refused with the
/// reason when nothing is left to export.
pub fn collect(
    input: &JobInput,
    ids: Option<&[ObjectId]>,
    include_skipped: bool,
) -> Result<ExportDoc, CommandError> {
    collect_steps(std::slice::from_ref(input), ids, include_skipped).map(ExportSteps::joined)
}

/// [`collect`] of a document of several steps: one input per step (see
/// [`JobInput::for_step`]), so the objects of each step are exported with
/// that step's cut modes and weed box and weed lines. The objects come in
/// step order. Refused only when no step has anything to export.
pub fn collect_steps(
    inputs: &[JobInput],
    ids: Option<&[ObjectId]>,
    include_skipped: bool,
) -> Result<ExportSteps, CommandError> {
    let first = inputs
        .first()
        .ok_or_else(|| CommandError::Failed("the job has no steps".into()))?;
    let (media, _) = crate::commands::effective_media(&first.plotter, &first.job)?;
    let area = crate::job::plan_area(first, media).ok();
    let no_area = || CommandError::Failed("the mat has no cutting area".into());
    let mut steps = Vec::new();
    let (mut hidden, mut skipped) = (0, 0);
    let mut overflow = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        let (tolerance, min_cut) = tolerances(input);
        let cut = input.cut_geometry();
        let mut design = Vec::new();
        let mut objects = Vec::new();
        for o in input.objects.iter().filter(|o| is_wanted(&cut, ids, o)) {
            match why_not_exported(o, include_skipped) {
                Some(NotExported::Bridge | NotExported::Greyed) => continue,
                Some(NotExported::Hidden) => {
                    hidden += 1;
                    continue;
                }
                Some(NotExported::Skipped) => {
                    skipped += 1;
                    continue;
                }
                Some(NotExported::Overflow(kind)) => {
                    overflow.push(kind);
                    continue;
                }
                None => {}
            }
            let shapes = object_shapes(&cut, o, tolerance, min_cut);
            // The weeds read the shapes as the plan does: a closed ring ends
            // on its first point.
            design.extend(shapes.iter().map(|shape| {
                let mut points = shape.points.clone();
                if shape.closed
                    && let Some(first) = points.first().copied()
                {
                    points.push(first);
                }
                flatcraft_path::Toolpath::new(
                    points,
                    shape.closed,
                    flatcraft_path::PathRef {
                        object: o.id,
                        path_index: 0,
                    },
                )
            }));
            if !shapes.is_empty() {
                objects.push(ExportObject {
                    id: o.id,
                    name: o.name.clone(),
                    shapes,
                });
            }
        }
        // A step with nothing to export adds no weeds.
        if !objects.is_empty() {
            steps.push(ExportStep {
                index,
                objects,
                weeds: weed_shapes(&design, input, area.ok_or_else(no_area)?),
            });
        }
    }
    if steps.is_empty() {
        let mut text = String::from("Nothing to export: no object has cut paths.");
        if hidden > 0 {
            text.push_str(&format!(
                " {} hidden; hidden objects are never exported, show them first.",
                count(hidden)
            ));
        }
        if skipped > 0 {
            text.push_str(&format!(
                " {} skipped for cutting; tick \"Include objects that are not cut\" (include_skipped) to export them.",
                count(skipped)
            ));
        }
        if !overflow.is_empty() {
            text.push(' ');
            text.push_str(crate::auto_group::overflow_only(overflow));
        }
        return Err(CommandError::Refused(text));
    }
    Ok(ExportSteps {
        width_mm: media.grid.width_mm,
        height_mm: media.grid.height_mm,
        steps,
    })
}

/// The export of the objects `ids` of `input` for other apps (a copy to
/// the system clipboard): their cut shapes as [`collect`] gives them
/// without the skipped objects, on a page cropped to their box
/// ([`ExportDoc::crop`]), with no weed box or weed lines. Needs no mat.
/// `None` when no shape is left. With it, where the page's 0,0 stood on
/// the mat ([`ExportDoc::crop`]).
pub fn selection(input: &JobInput, ids: &[ObjectId]) -> Option<(ExportDoc, Point)> {
    let (tolerance, min_cut) = tolerances(input);
    let cut = input.cut_geometry();
    let objects: Vec<ExportObject> = input
        .objects
        .iter()
        .filter(|o| is_wanted(&cut, Some(ids), o) && why_not_exported(o, false).is_none())
        .filter_map(|o| {
            let shapes = object_shapes(&cut, o, tolerance, min_cut);
            (!shapes.is_empty()).then(|| ExportObject {
                id: o.id,
                name: o.name.clone(),
                shapes,
            })
        })
        .collect();
    if objects.is_empty() {
        return None;
    }
    Some(
        ExportDoc {
            width_mm: 0.0,
            height_mm: 0.0,
            objects,
            weeds: Vec::new(),
        }
        .crop(),
    )
}

fn count(n: usize) -> String {
    if n == 1 {
        "1 object is".to_string()
    } else {
        format!("{n} objects are")
    }
}

/// The colours of the step layers of an export machine: step 1 to 4, then repeating.
pub const LAYER_COLOURS: [[u8; 3]; 4] = [
    [0x25, 0x63, 0xEB],
    [0xB0, 0x14, 0x5A],
    [0x0A, 0x74, 0x68],
    [0x94, 0x52, 0x00],
];

/// The colour an export machine gives the layer of step number `n` (1-based).
pub fn layer_colour(n: usize) -> [u8; 3] {
    LAYER_COLOURS[n.saturating_sub(1) % LAYER_COLOURS.len()]
}

/// The name of the layer of step number `n` (1-based): `"<n> <step name>"`.
pub fn layer_name(n: usize, step_name: &str) -> String {
    format!("{n} {step_name}")
}

/// One layer of a layered export: the shapes of one step, in the step's
/// colour.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportLayer {
    pub name: String,
    pub colour: [u8; 3],
    pub shapes: Vec<ExportShape>,
}

/// The bytes of one SVG or DXF file with a layer per entry of `layers`,
/// on a page of `page_mm`. `FilledShapes` fills the closed shapes of SVG
/// in the layer colour (DXF has no fill and is unaffected).
pub fn write_layers(
    file: flatcraft_device::profile::ExportFile,
    flavour: flatcraft_device::profile::ExportFlavour,
    page_mm: (f64, f64),
    layers: &[ExportLayer],
) -> Vec<u8> {
    match file {
        flatcraft_device::profile::ExportFile::Svg => svg::write_layers(flavour, page_mm, layers),
        flatcraft_device::profile::ExportFile::Dxf => dxf::write_layers(page_mm, layers),
    }
    .into_bytes()
}

/// The bytes of a File > Export in `format` with `layers`
/// ([`ExportSteps::layers`]) on a page of `page_mm`: each layer in its
/// colour, with its name.
pub fn write_coloured(
    page_mm: (f64, f64),
    layers: &[ExportLayer],
    format: ExportFormat,
) -> Vec<u8> {
    match format {
        ExportFormat::Svg => svg::write_coloured(page_mm, layers).into_bytes(),
        ExportFormat::Dxf => dxf::write_coloured(page_mm, layers).into_bytes(),
        ExportFormat::Pdf => pdf::write_coloured(page_mm, layers),
    }
}

/// The bytes of `doc` in `format`, one layer per object in black.
pub fn write(doc: &ExportDoc, format: ExportFormat) -> Vec<u8> {
    match format {
        ExportFormat::Svg => svg::write(doc).into_bytes(),
        ExportFormat::Dxf => dxf::write(doc).into_bytes(),
        ExportFormat::Pdf => pdf::write(doc),
    }
}

/// A number for a text format: at most four decimals (0.1 micrometre),
/// no trailing zeros, never `-0`.
pub fn num(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".to_string()
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short_and_never_minus_zero() {
        assert_eq!(num(1.0), "1");
        assert_eq!(num(12.5), "12.5");
        assert_eq!(num(0.123456), "0.1235");
        assert_eq!(num(-0.00001), "0");
        assert_eq!(num(-2.25), "-2.25");
        assert_eq!(num(300.0), "300");
    }

    #[test]
    fn hidden_never_and_skipped_only_when_asked() {
        assert!(is_exported(true, true, false, false));
        assert!(!is_exported(true, false, false, false));
        assert!(is_exported(true, false, true, false));
        assert!(!is_exported(false, true, true, false));
        assert!(!is_exported(false, false, true, false));
        // A greyed original: never, also with the skipped ones.
        assert!(!is_exported(true, false, true, true));
        assert!(!is_exported(true, false, false, true));
    }

    #[test]
    fn crop_moves_the_shapes_to_the_origin_and_drops_weeds() {
        let ring = |x0: f64, y0: f64, x1: f64, y1: f64| ExportShape {
            points: vec![
                Point::new(x0, y0),
                Point::new(x1, y0),
                Point::new(x1, y1),
                Point::new(x0, y1),
            ],
            closed: true,
        };
        let doc = ExportDoc {
            width_mm: 300.0,
            height_mm: 300.0,
            objects: vec![
                ExportObject {
                    id: ObjectId(1),
                    name: "a".into(),
                    shapes: vec![ring(40.0, 40.0, 50.0, 50.0)],
                },
                ExportObject {
                    id: ObjectId(2),
                    name: "b".into(),
                    shapes: vec![ExportShape {
                        points: vec![Point::new(55.0, 45.0), Point::new(60.0, 60.0)],
                        closed: false,
                    }],
                },
            ],
            weeds: vec![ring(10.0, 10.0, 90.0, 90.0)],
        };
        let c = doc.crop().0;
        assert_eq!((c.width_mm, c.height_mm), (20.0, 20.0));
        assert_eq!(c.objects[0].shapes[0].points[0], Point::new(0.0, 0.0));
        assert_eq!(c.objects[1].shapes[0].points[1], Point::new(20.0, 20.0));
        assert!(c.weeds.is_empty());
        assert_eq!(c.objects.len(), 2);
    }

    #[test]
    fn a_straight_line_gets_a_page_of_the_minimum_size_around_it() {
        let line = |a: Point, b: Point| ExportDoc {
            width_mm: 300.0,
            height_mm: 300.0,
            objects: vec![ExportObject {
                id: ObjectId(1),
                name: "line".into(),
                shapes: vec![ExportShape {
                    points: vec![a, b],
                    closed: false,
                }],
            }],
            weeds: Vec::new(),
        };
        // Horizontal: 30 mm wide, the minimum high, the line in the middle.
        let c = line(Point::new(10.0, 50.0), Point::new(40.0, 50.0))
            .crop()
            .0;
        assert_eq!((c.width_mm, c.height_mm), (30.0, MIN_PAGE_MM));
        let p = &c.objects[0].shapes[0].points;
        assert_eq!(p[0], Point::new(0.0, MIN_PAGE_MM / 2.0));
        assert_eq!(p[1], Point::new(30.0, MIN_PAGE_MM / 2.0));
        // Vertical: the same the other way round.
        let c = line(Point::new(70.0, 5.0), Point::new(70.0, 25.0)).crop().0;
        assert_eq!((c.width_mm, c.height_mm), (MIN_PAGE_MM, 20.0));
        assert_eq!(
            c.objects[0].shapes[0].points[0],
            Point::new(MIN_PAGE_MM / 2.0, 0.0)
        );
    }

    #[test]
    fn extensions_match_the_formats() {
        let exts: Vec<&str> = ExportFormat::ALL.iter().map(|f| f.extension()).collect();
        assert_eq!(exts, ["svg", "dxf", "pdf"]);
    }
}
