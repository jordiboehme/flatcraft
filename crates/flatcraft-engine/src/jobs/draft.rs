//! Where a job will lie and what it cuts, before its cut is planned: the
//! window shows this while [`freeze`](super::freeze()) still works. It has no
//! order and no bytes, so nobody can send it.

use flatcraft_core::document::Step;
use flatcraft_device::{Media, PlotterProfile};
use flatcraft_path::{PlacedPath, Toolpath, shape_lines};

use super::freeze::{holds_a_cut, lies};
use super::state::{Bounds, StepShape};
use crate::commands::{effective_media, knife_of_plotter, profile_error};
use crate::job::{JOIN_TOLERANCE_MM, JobInput, cut_media, plan_area};
use crate::machines::Machine;
use crate::session::{CommandError, Session};
use crate::sheet::Sheet;
use crate::start::Start;

/// What a job cuts, where it cuts it.
#[derive(Debug, Clone)]
pub struct Draft {
    /// The preset the job is made for.
    pub profile: PlotterProfile,
    pub mat_id: String,
    pub mat: String,
    pub roll_width_mm: Option<f64>,
    /// How it starts at the origin of a roll.
    pub start: Option<Start>,
    /// The medium it is cut on, as long as the job; `None` with nothing to
    /// cut.
    pub media: Option<Media>,
    /// How far a weed box reaches below the design, mm.
    pub reach_mm: f64,
    /// The steps that cut something.
    pub steps: Vec<DraftStep>,
}

/// One step of a [`Draft`].
#[derive(Debug, Clone)]
pub struct DraftStep {
    pub step: Step,
    /// The lines it cuts, one after another as the document has them, without
    /// weeding, overcut and passes.
    pub toolpaths: Vec<Toolpath>,
    /// The shapes its material colour fills.
    pub shapes: Vec<StepShape>,
}

impl Draft {
    /// The box around everything it cuts.
    pub fn bounds(&self) -> Option<Bounds> {
        let steps = self.steps.iter();
        steps
            .filter_map(|s| Bounds::of_toolpaths(&s.toolpaths))
            .reduce(Bounds::union)
    }
}

/// The open document `doc_id` of `s` as [`freeze`](super::freeze()) lays it on
/// `machine`. Refused in the same words for what needs no plan: a job that is
/// larger than the roll, and a material nothing is known about.
pub(super) fn draft(s: &Session, doc_id: u64, machine: &Machine) -> Result<Draft, CommandError> {
    let profile = s
        .profiles
        .plotter(&machine.profile_id)
        .map_err(profile_error)?;
    let mut doc = s.docs[s.doc_index(doc_id)?].document.clone();
    doc.job.plotter_id = profile.id.clone();
    let (media, _) = effective_media(&profile, &doc.job)?;
    let lies = lies(s, &doc, &profile, machine, knife_of_plotter(&profile));
    if let Some(t) = &lies.place.too_large {
        return Err(CommandError::Refused(t.size.text()));
    }
    let roll_end = crate::roll::mirror_end(&doc, &profile);
    let left = crate::offset::links::left_out(&doc);
    let mut steps = Vec::new();
    let mut medium = None;
    for step in doc.job.steps.iter() {
        if !holds_a_cut(&doc, &left, step) {
            continue;
        }
        let material = s.resolve_material(step, &profile, Some(&machine.id))?;
        crate::materials::refuse_no_data(step, &material)?;
        let plotter = s.plotter_of_step(step, &profile, Some(&machine.id));
        // Only the alignment cut reads what else is on the sheet.
        let alone = Sheet::default();
        let input = JobInput::for_step_on(&doc, step.id, plotter, &material, Some(&alone))
            .with_roll_end(roll_end)
            .with_mirror(lies.facts.clone())
            .in_job_on(&lies.placing)
            .placed(&lies.place);
        if medium.is_none() {
            let own = effective_media(&input.plotter, &input.job)?.0;
            medium = Some(cut_media(&input, own, plan_area(&input, own)?));
        }
        steps.push(DraftStep {
            step: step.clone(),
            toolpaths: lines_of(&input),
            shapes: StepShape::of_step(step, &input.objects),
        });
    }
    Ok(Draft {
        mat_id: media.id.clone(),
        mat: media.name.clone(),
        roll_width_mm: doc.job.roll_width_mm,
        start: lies.place.start,
        media: medium,
        reach_mm: crate::roll::weed_reach(&doc.job),
        steps,
        profile,
    })
}

fn lines_of(input: &JobInput) -> Vec<Toolpath> {
    let tolerance = input.plotter.flatten_tolerance_mm;
    let line = |p: &PlacedPath| {
        let lines = shape_lines(&p.path, tolerance, JOIN_TOLERANCE_MM);
        let source = p.source;
        lines
            .into_iter()
            .map(move |l| Toolpath::new(l.points, l.closed, source))
    };
    input.placed_cuts().iter().flat_map(line).collect()
}
