//! What else lies on the sheet a step cuts: the alignment cut
//! ([`flatcraft_path::align`]) must not touch any of it.
//!
//! Counted in is what the whole document has on that sheet, not only the
//! job: the other steps, before and after, pen steps too, and what this job
//! leaves out (hidden, also as one shape of an object, skipped, cut on its own before, or not selected),
//! since it may be cut already. Not counted are objects that wait outside
//! the frame of their Auto group, since nothing is ever cut there, lines
//! with the style None, and steps that surely lie on another sheet
//! ([`on_the_sheet_of`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use flatcraft_core::document::{
    CutMode, Document, KeepMode, ObjectId, Step, StepId, Tool, WeedSettings,
};
use flatcraft_core::line_style::LineStyle;
use flatcraft_path::touching::touching_outlines;
use flatcraft_path::{Compensation, OtherStep, PipelineSettings, PlacedPath, Polyline};
use kurbo::{Point, Rect, Vec2};

use crate::cutgeom::{self, CutGeometry, CutPiece};
use crate::job::{JOIN_TOLERANCE_MM, JobInput, JobObject, Moved, place_pieces, plan_area};
use crate::line_styles::RingStyles;
use crate::step_tools::StepOffsets;
use crate::steps::{CutFrom, surely_another_sheet};

/// The settings of a step that say what it cuts, and on which sheet.
#[derive(Debug, Clone, PartialEq)]
struct PartStep {
    id: StepId,
    tool: Tool,
    weed: WeedSettings,
    material_id: String,
    material_colour: Option<[u8; 3]>,
    mat_stays_loaded: bool,
}

impl PartStep {
    fn of(s: &Step) -> Self {
        Self {
            id: s.id,
            tool: s.tool,
            weed: s.weed,
            material_id: s.material_id.clone(),
            material_colour: s.material_colour,
            mat_stays_loaded: s.mat_stays_loaded,
        }
    }
}

/// One step and its objects.
#[derive(Debug, Clone)]
struct Part {
    step: PartStep,
    objects: Vec<JobObject>,
    /// Where the objects were, for a cut that moved them.
    moved: Option<Moved>,
}

/// Where the objects were follows from what is compared elsewhere: the move
/// of the [`Sheet`].
impl PartialEq for Part {
    fn eq(&self, other: &Self) -> bool {
        self.step == other.step && self.objects == other.objects
    }
}

impl Part {
    fn of(step: &Step, all: &[JobObject]) -> Self {
        let own = all.iter().filter(|o| o.step == step.id).cloned();
        let mut part = Self {
            step: PartStep::of(step),
            objects: own.collect(),
            moved: None,
        };
        if step.tool == Tool::Pen {
            // As `JobInput::for_step`: a pen draws every line as it is.
            part.step.weed = WeedSettings::default();
            part.objects.retain(|o| o.bridge.is_none());
            for o in &mut part.objects {
                o.cut.mode = CutMode::AllLines;
            }
        }
        part
    }

    /// Whether the job runs it ([`crate::jobs::freeze`]): an empty step is
    /// left out, and what it says about the mat with it.
    fn runs(&self) -> bool {
        self.objects
            .iter()
            .any(|o| o.cut_enabled && o.bridge.is_none())
    }

    fn cuts_the_same(&self, other: &Self) -> bool {
        self.step.tool == other.step.tool
            && self.step.weed == other.step.weed
            && self.objects.len() == other.objects.len()
            && self
                .objects
                .iter()
                .zip(&other.objects)
                .all(|(a, b)| same_lines(a, b))
    }

    /// The part with its objects reflected across the lines of `flip`, then
    /// moved by `by`.
    fn placed(&self, flip: Option<&BTreeMap<ObjectId, f64>>, by: Vec2) -> Self {
        let mut out = self.clone();
        for o in &mut out.objects {
            if let Some(x) = flip.and_then(|f| f.get(&o.id)) {
                crate::mirror::reflect(&mut o.transform, *x);
            }
        }
        if by != Vec2::ZERO {
            out.moved = Some(Moved::of(&out.objects, by));
            for o in &mut out.objects {
                o.transform.center_mm += by;
            }
        }
        out
    }

    /// The part as a job of its own on the plotter of `input`, with the
    /// offset of its own blade.
    fn input(&self, input: &JobInput) -> JobInput {
        let mut one = input.without_objects();
        let step = one.job.primary_mut();
        step.id = self.step.id;
        step.tool = self.step.tool;
        step.weed = self.step.weed;
        one.objects = self.objects.clone();
        one.cut.set_moved(self.moved.clone());
        let own = input.sheet.offsets.as_ref();
        if let Some(mm) = own.and_then(|o| o.get(&self.step.id)) {
            one.plotter = one.plotter.with_blade_offset(Some(*mm));
        }
        one
    }
}

/// Whether two objects give the same lines in the same job.
fn same_lines(a: &JobObject, b: &JobObject) -> bool {
    (a.id, a.visible, a.cut_enabled, a.cut_alone, a.keep, a.unit)
        == (b.id, b.visible, b.cut_enabled, b.cut_alone, b.keep, b.unit)
        && a.overflow_of.is_some() == b.overflow_of.is_some()
        && Arc::ptr_eq(&a.geometry, &b.geometry)
        && crate::job::same_shapes(a.hidden_shapes.as_ref(), b.hidden_shapes.as_ref())
        && a.transform == b.transform
        && a.cut == b.cut
        && a.bridge == b.bridge
        && cutgeom::same_styles(a.line_styles.as_ref(), b.line_styles.as_ref())
}

/// The steps of a document, or of a job, in the order they are cut.
#[derive(Debug, Clone, PartialEq)]
struct Layout {
    parts: Vec<Part>,
}

thread_local! {
    static BUILT_HERE: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times this thread read the objects of a document for its sheets,
/// for tests.
pub fn built_here() -> u64 {
    BUILT_HERE.with(std::cell::Cell::get)
}

/// Everything that may lie on the sheets of a job, for [`others`]. Empty
/// for a step that gets no alignment cut. A clone shares it.
#[derive(Debug, Clone, Default)]
pub struct Sheet {
    layouts: Vec<Arc<Layout>>,
    /// The line each object is reflected across in a mirrored cut.
    flip: Option<Arc<BTreeMap<ObjectId, f64>>>,
    /// The move of a job that starts at the origin, after the flip.
    by: Vec2,
    /// The blade offset of each blade step, when they are not all that of
    /// the preset: a weed box keeps that far from the edge.
    offsets: Option<Arc<StepOffsets>>,
}

impl PartialEq for Sheet {
    fn eq(&self, other: &Self) -> bool {
        self.flip == other.flip
            && self.by == other.by
            && self.offsets == other.offsets
            && self.layouts.len() == other.layouts.len()
            && self
                .layouts
                .iter()
                .zip(&other.layouts)
                .all(|(a, b)| Arc::ptr_eq(a, b) || a == b)
    }
}

impl Sheet {
    /// What `doc` has, all steps of it.
    pub(crate) fn of(doc: &Document) -> Self {
        Self::of_objects(&doc.job.steps, &JobInput::objects_of(doc))
    }

    /// [`Sheet::of`], of the document's `steps` and `objects`.
    pub(crate) fn of_objects(steps: &[Step], objects: &[JobObject]) -> Self {
        BUILT_HERE.with(|n| n.set(n.get() + 1));
        let parts = steps.iter().map(|s| Part::of(s, objects)).collect();
        Self {
            layouts: vec![Arc::new(Layout { parts })],
            flip: None,
            by: Vec2::ZERO,
            offsets: None,
        }
    }

    /// The sheets with the offset each blade step is cut with; nothing
    /// changes for no offsets and on an empty sheet.
    pub(crate) fn with_offsets(mut self, offsets: &StepOffsets) -> Self {
        let any = !offsets.is_empty() && !self.layouts.is_empty();
        self.offsets = any.then(|| Arc::new(offsets.clone()));
        self
    }

    /// Adds the runs of a job that cuts something else than the document as
    /// it is: a selection welds and covers in another way, and each run of
    /// a force ladder cuts a part of its pattern.
    pub(crate) fn with_runs<'a>(
        mut self,
        runs: impl Iterator<Item = (&'a Step, &'a Document)>,
    ) -> Self {
        let parts = runs
            .map(|(step, doc)| Part::of(step, &JobInput::objects_of(doc)))
            .collect();
        self.layouts.push(Arc::new(Layout { parts }));
        self
    }

    /// The sheets as a mirrored cut has them ([`crate::mirror::CutFlip`]).
    pub(crate) fn flipped(mut self, flip: &crate::mirror::CutFlip) -> Self {
        self.flip = Some(Arc::new(flip.axes.clone()));
        self
    }

    /// The sheets as a cut has them that moves by `by`.
    pub(crate) fn moved(mut self, by: Vec2) -> Self {
        self.by += by;
        self
    }

    /// The parts that may lie on the sheet of step `own`, each once, where
    /// the cut puts them.
    fn parts_for(&self, own: StepId) -> Vec<Part> {
        let mut out: Vec<Part> = Vec::new();
        for Layout { parts } in self.layouts.iter().map(|l| &**l) {
            let steps: Vec<OnSheet> = parts.iter().map(OnSheet::of_part).collect();
            // Of a force ladder several runs are this step, all on one
            // sheet. Of a step nobody knows, everything counts.
            let own = parts.iter().position(|p| p.step.id == own);
            let here = own.map_or(vec![true; parts.len()], |i| on_the_sheet_of(&steps, i));
            for (part, _) in parts.iter().zip(here).filter(|(_, here)| *here) {
                let part = part.placed(self.flip.as_deref(), self.by);
                if !out.iter().any(|p| p.cuts_the_same(&part)) {
                    out.push(part);
                }
            }
        }
        out
    }
}

/// What tells the sheet of a step.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OnSheet<'a> {
    from: CutFrom<'a>,
    /// The mat comes out after this step.
    mat_out: bool,
    /// The job runs it. An empty step asks nothing of the person.
    runs: bool,
}

impl<'a> OnSheet<'a> {
    fn new(from: CutFrom<'a>, mat_stays_loaded: bool, runs: bool) -> Self {
        Self {
            from,
            mat_out: !mat_stays_loaded,
            runs,
        }
    }

    /// A step that runs.
    pub(crate) fn of_run(s: &'a Step) -> Self {
        Self::new(s.into(), s.mat_stays_loaded, true)
    }

    fn of_part(p: &'a Part) -> Self {
        let from = CutFrom {
            tool: p.step.tool,
            material_id: &p.step.material_id,
            material_colour: p.step.material_colour,
        };
        Self::new(from, p.step.mat_stays_loaded, p.runs())
    }
}

/// Which of `steps` may lie on the sheet of the step `own`.
///
/// Another sheet comes only where the mat comes out and the two steps surely
/// need different ones ([`surely_another_sheet`]): another material or
/// another known colour. A step that may be cut from the first one's sheet
/// comes back to it, with all that shares its sheet. So a step nobody knows
/// the colour of joins all colours of its material: a cut left out costs
/// nothing, one in a finished piece ruins it. What the person is told to
/// load is another question and no answer here.
pub(crate) fn on_the_sheet_of(steps: &[OnSheet], own: usize) -> Vec<bool> {
    let runs: Vec<usize> = (0..steps.len())
        .filter(|&i| steps[i].runs || i == own)
        .collect();
    let same = |a: usize, b: usize| !surely_another_sheet(steps[a].from, steps[b].from);
    // `b` is the next step after `a`.
    let stays = |a: usize, b: usize| same(a, b) || !steps[a].mat_out;
    let mut here = vec![false; steps.len()];
    here[own] = true;
    let mut todo = vec![own];
    while let Some(i) = todo.pop() {
        for (n, &k) in runs.iter().enumerate() {
            let before = n.checked_sub(1).map(|n| runs[n]);
            let after = runs.get(n + 1).copied();
            let joined =
                same(i, k) || before == Some(i) && stays(i, k) || after == Some(i) && stays(k, i);
            if joined && !here[k] {
                here[k] = true;
                todo.push(k);
            }
        }
    }
    // A step that does not run may have run before, between its neighbours.
    // It joins nobody else to the sheet.
    for k in (0..steps.len()).filter(|k| !runs.contains(k)) {
        let before = runs.iter().rev().find(|&&i| i < k);
        let after = runs.iter().find(|&&i| i > k);
        here[k] = runs.iter().any(|&i| here[i] && same(i, k))
            || before.is_some_and(|&i| here[i] && stays(i, k))
            || after.is_some_and(|&i| here[i] && stays(k, i));
    }
    here
}

/// What the alignment cut of `input` keeps clear of besides the lines of its
/// own plan, on the sheet `area`. `own` is false for a plan that does not cut
/// what `input` does (the offset series): then those lines are in here too.
pub(crate) fn others(input: &JobInput, area: Rect, own: bool) -> Vec<OtherStep> {
    let step = input.job.primary();
    let itself = Part {
        step: PartStep::of(step),
        objects: input.objects.clone(),
        moved: input.cut.moved_from(),
    };
    let mut parts: Vec<(&Part, bool)> = Vec::new();
    let around = input.sheet.parts_for(step.id);
    if own || around.is_empty() {
        parts.push((&itself, own));
    }
    parts.extend(
        around
            .iter()
            .filter(|p| !own || !p.cuts_the_same(&itself))
            .map(|p| (p, false)),
    );

    let mut out = Vec::new();
    let mut found = Outlines::default();
    for (part, planned) in parts {
        let of_part;
        let job = if planned {
            input
        } else {
            of_part = part.input(input);
            &of_part
        };
        let (cut, rest): (Vec<_>, Vec<_>) = part
            .objects
            .iter()
            .filter(|o| o.overflow_of.is_none())
            .partition(|o| is_cut(o));
        if cut.iter().any(|o| o.bridge.is_none()) {
            let geometry = job.cut_geometry();
            if !planned {
                out.extend(as_cut(job, &cut, &geometry, area));
            }
            found.read(job, &cut, &geometry);
        }
        let mut left: Vec<JobObject> = rest.into_iter().map(solid).collect();
        out.extend(left_out(job, &mut left, area, &mut found));
        // A shape hidden inside an object is left out like a hidden object.
        let mut shapes: Vec<JobObject> = part.objects.iter().filter_map(hidden_shapes).collect();
        let before = found.closed.len();
        out.extend(left_out(job, &mut shapes, area, &mut found));
        // Two that overlap are two pieces, not a piece and its hole.
        let shapes = found.closed[before..].iter().cloned();
        found.rings.extend(shapes);
    }
    let rings = match touching_outlines(&found.open, &found.closed) {
        Some(outlines) => {
            found.rings.extend(outlines);
            found.rings
        }
        // Nobody knows what these lines hold: then it is everything.
        None => vec![corners(area.inflate(100.0, 100.0))],
    };
    if !rings.is_empty() {
        out.push(OtherStep::outlines(rings, area));
    }
    out.extend(input.no_go.of_step(step.id, area));
    out
}

fn is_cut(o: &JobObject) -> bool {
    o.visible && o.cut_enabled && !o.cut_alone
}

fn corners(r: Rect) -> Vec<Point> {
    [(r.x0, r.y0), (r.x1, r.y0), (r.x1, r.y1), (r.x0, r.y1)]
        .map(Point::from)
        .to_vec()
}

/// The settings that say where the lines of `job` are.
fn settings(job: &JobInput, area: Rect) -> PipelineSettings {
    let mut s = PipelineSettings {
        flatten_tolerance_mm: job.plotter.flatten_tolerance_mm,
        join_tolerance_mm: JOIN_TOLERANCE_MM,
        min_cut_mm: 0.5 / job.plotter.units_per_mm,
        ..PipelineSettings::with_defaults(area, Point::ZERO)
    };
    if !job.pen() {
        s.keep_modes = job.keep_modes();
        s.weed = job.job.primary().weed;
        if let Some(start) = &job.start {
            s.weed_area = start.weed_area;
            s.weed_line_end_mm = flatcraft_path::weed::PLACED_LINE_END_MM;
        }
        s.weed_units = job.weed_units();
        if let flatcraft_device::KnifeCompensation::Host { offset_mm, .. } =
            job.plotter.knife_compensation
        {
            // It says how near the edge a weed box may go.
            s.compensation = Compensation::Host(flatcraft_path::HostSettings::new(offset_mm, 0.0));
        }
    }
    s
}

/// The lines `job` cuts of `objects`, `None` without any.
fn as_cut(
    job: &JobInput,
    objects: &[&JobObject],
    cut: &CutGeometry,
    area: Rect,
) -> Option<OtherStep> {
    let mut placed: Vec<PlacedPath> = Vec::new();
    for o in objects.iter().filter(|o| o.bridge.is_none()) {
        place_pieces(o.id, cut.pieces(o.id), &mut placed);
    }
    let regions = cut.kept_regions(|id| placed.iter().any(|p| p.source.object == id));
    // On a roll a step has a used part of its own.
    let own = crate::commands::effective_media(&job.plotter, &job.job)
        .and_then(|(media, _)| plan_area(job, media))
        .unwrap_or(area);
    (!placed.is_empty())
        .then(|| OtherStep::of(&placed, &settings(job, own), &regions, area.union(own)))
}

/// The shapes hidden inside `o`, as an object of their own.
fn hidden_shapes(o: &JobObject) -> Option<JobObject> {
    let hidden = o
        .hidden_shapes
        .clone()
        .filter(|_| o.overflow_of.is_none())?;
    Some(JobObject {
        geometry: hidden,
        line_styles: None,
        shapes: None,
        hidden_shapes: None,
        ..o.clone()
    })
}

/// The lines of the `objects` that `job` leaves out: each as if it were cut
/// alone.
fn left_out(
    job: &JobInput,
    objects: &mut [JobObject],
    area: Rect,
    found: &mut Outlines,
) -> Option<OtherStep> {
    let mut placed: Vec<PlacedPath> = Vec::new();
    let mut regions = flatcraft_path::Regions::new();
    for alone in objects.iter_mut().filter(|o| o.bridge.is_none()) {
        alone.visible = true;
        alone.cut_enabled = true;
        let o = &*alone;
        let cut = geometry(job, std::slice::from_ref(o));
        place_pieces(o.id, cut.pieces(o.id), &mut placed);
        regions.extend(cut.kept_regions(|_| true));
        found.lines(job, cut.pieces(o.id));
    }
    let mut s = settings(job, area);
    s.weed = WeedSettings::default();
    (!placed.is_empty()).then(|| OtherStep::of(&placed, &s, &regions, area))
}

/// The cut geometry of `objects` with the knife of `job`.
fn geometry(job: &JobInput, objects: &[JobObject]) -> Arc<CutGeometry> {
    job.cut_of(objects, None, &|| false)
        .expect("a build that is never stopped ends")
}

/// `o` with every line cut solid that is cut at all.
fn solid(o: &JobObject) -> JobObject {
    let whole = |s: &LineStyle| match s {
        LineStyle::None => LineStyle::None,
        _ => LineStyle::Cut,
    };
    let mut o = o.clone();
    o.line_styles = o.line_styles.map(|s| {
        Arc::new(RingStyles {
            object: whole(&s.object),
            per_path: s
                .per_path
                .iter()
                .map(|p| p.iter().map(|(ring, s)| (*ring, whole(s))).collect())
                .collect(),
        })
    });
    o
}

/// The outlines of finished pieces that no plan shows as rings.
#[derive(Debug, Default)]
struct Outlines {
    /// Closed lines cut in dashes: tear-off, fold and dashed ones.
    rings: Vec<Vec<Point>>,
    /// Open lines, whole. Some may make an outline together, or with a
    /// closed one, also from different steps ([`touching_outlines`]).
    open: Vec<Vec<Point>>,
    closed: Vec<Vec<Point>>,
}

impl Outlines {
    /// Reads the `objects` that `job` cuts as `cut` says.
    fn read(&mut self, job: &JobInput, objects: &[&JobObject], cut: &Arc<CutGeometry>) {
        // Dashes make no ring, and a bridge opens a line. Both hold a piece
        // all the same.
        let plain = objects
            .iter()
            .all(|o| o.line_styles.is_none() && o.bridge.is_none());
        let whole = if plain {
            cut.clone()
        } else {
            let whole: Vec<JobObject> = objects
                .iter()
                .filter(|o| o.bridge.is_none())
                .map(|o| solid(o))
                .collect();
            geometry(job, &whole)
        };
        let keep: BTreeMap<ObjectId, KeepMode> = if job.pen() {
            BTreeMap::new()
        } else {
            job.keep_modes()
        };
        for o in objects.iter().filter(|o| o.bridge.is_none()) {
            let pieces = whole.pieces(o.id);
            self.lines(job, pieces);
            // The sheet of another keep mode stays, and it is known without
            // a ring (`KeptMaterial::keeps_sheet_without_shape`).
            let a_piece = keep.get(&o.id).is_none_or(|k| *k == KeepMode::Pieces);
            if !a_piece || pieces == cut.pieces(o.id) {
                continue;
            }
            let lines = pieces.iter().flat_map(|p| lines(job, p));
            self.rings
                .extend(lines.filter(|l| l.closed).map(|l| l.points));
            let seen = whole.kept_regions(|id| id == o.id);
            self.rings.extend(seen.into_values().flatten());
        }
    }

    fn lines(&mut self, job: &JobInput, pieces: &[CutPiece]) {
        for l in pieces.iter().flat_map(|p| lines(job, p)) {
            if l.closed {
                self.closed.push(l.points);
            } else {
                self.open.push(l.points);
            }
        }
    }
}

/// The lines of `piece`. Unlike in a plan, open ones whose ends meet stay
/// apart: [`touching_outlines`] takes them together, and joining thousands
/// of them is slow.
fn lines(job: &JobInput, piece: &CutPiece) -> Vec<Polyline> {
    let parts = crate::shapes::index::subpaths(&piece.path);
    let lines = parts.into_iter().map(|(part, closed)| {
        let mut points: Vec<Point> = Vec::new();
        flatcraft_path::flatten::lines(part.iter(), job.tolerance_mm(), |el| {
            if let kurbo::PathEl::MoveTo(p) | kurbo::PathEl::LineTo(p) = el {
                points.push(p);
            }
        });
        let meet = |(a, b): (&Point, &Point)| a.distance(*b) < JOIN_TOLERANCE_MM;
        let closed =
            closed || points.len() > 2 && points.first().zip(points.last()).is_some_and(meet);
        Polyline { points, closed }
    });
    lines.filter(|l| l.points.len() > 1).collect()
}

#[cfg(test)]
mod tests {
    use flatcraft_path::ToolpathKind;
    use serde_json::json;

    use super::*;
    use crate::machine_tools::NewTool;
    use crate::session::{Origin, Session};

    /// The weed lines of another step lie where that step cuts them: its own
    /// blade says how near the edge they go.
    #[test]
    fn a_weed_box_beside_a_step_is_that_of_its_own_blade() {
        // A mat: on a roll the room of the whole job holds for all steps.
        let dir = tempfile::tempdir().unwrap();
        let presets = dir.path().join("plotters");
        std::fs::create_dir_all(&presets).unwrap();
        std::fs::write(
            presets.join("mine.toml"),
            "id = \"mine\"\nname = \"mine\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = { Host = { offset_mm = 0.45, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.45\n",
        )
        .unwrap();
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        let id = "mine";
        let mut machines = crate::machines::Machines::seeded(None);
        machines.list[0].profile_id = id.into();
        let m = machines.list[0].id.clone();
        machines.save(dir.path()).unwrap();
        let prefs = crate::prefs::Preferences::default();
        let mut s = Session::new(profiles, prefs, false, dir.path().into());
        let mut run = |id: &str, what| s.execute(id, what, Origin::User).unwrap();
        run("job.set_plotter", json!({ "id": id }));
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z"/></svg>"#;
        for _ in 0..2 {
            run("object.import_svg", json!({ "svg": svg, "name": "a" }));
        }
        let step = run("steps.add", json!({}))["id"].clone();
        let weed = json!({ "box": true, "margin_mm": 50.0, "lines": "both", "spacing_mm": 20.0 });
        run("steps.set", json!({ "id": step, "weed": weed }));
        let last = s.doc().document.objects.last().unwrap().id.0;
        let what = json!({ "ids": [last], "step": step });
        s.execute("object.set_step", what, Origin::User).unwrap();
        let blade = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 1.8,
            name: "60".into(),
        };
        let blade = s.add_tool(&m, blade, None).unwrap();

        // The lines as the second step cuts them, and as the first sees them.
        let boxes = |s: &Session| {
            let machine = s.machines.get(&m).unwrap();
            let job = crate::jobs::freeze(s, s.doc().id(), machine, None, None).unwrap();
            let cut = job.steps[1].result.as_ref().unwrap();
            let input = JobInput::of_step(s, job.steps[0].step.id).unwrap();
            let (media, _) = crate::commands::effective_media(&input.plotter, &input.job).unwrap();
            let area = plan_area(&input, media).unwrap();
            let seen = others(&input, area, true);
            [weed_box(&cut.plan.toolpaths), weed_box(&seen[0].paths)]
        };
        let [cut, seen] = boxes(&s);
        assert!(near(cut, seen), "{cut:?} {seen:?}");
        s.doc_mut().document.job.steps[1].tool_id = Some(blade);
        let [far, seen] = boxes(&s);
        assert!(far.y0 > cut.y0 + 1.0, "{far:?} {cut:?}");
        assert!(near(far, seen), "{far:?} {seen:?}");
    }

    fn weed_box(paths: &[flatcraft_path::Toolpath]) -> Rect {
        let weeds = paths.iter().filter(|t| t.kind == ToolpathKind::Weed);
        let points = weeds.flat_map(|t| &t.points);
        let of = |p: &Point| Rect::from_points(*p, *p);
        points.map(of).reduce(|a, b| a.union(b)).unwrap()
    }

    fn near(a: Rect, b: Rect) -> bool {
        let d = [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1];
        d.iter().all(|mm| mm.abs() < 0.02)
    }
}
