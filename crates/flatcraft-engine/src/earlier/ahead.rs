//! What a job says of the earlier cuts before it is cut: in the preview, in
//! the answer of a send, in Jobs and in the start check, everywhere in the
//! words of [`Found::said`].
//!
//! It goes by the machine, mat and materials of the job, not by those the
//! design is set to. A job keeps where it cuts ([`Ahead`]) and looks again
//! when its start check comes: the job before it is ticked by then.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use flatcraft_core::document::{Document, ObjectId, Step, StepId};
use flatcraft_path::ToolpathKind;
use kurbo::{Point, Rect};

use super::around::{Around, Found, Known, Lines, Weeding, as_cut, weeding};
use super::start::{self, Folders, Starts};
use super::{Look, OnMat, SheetKey, boxes_of_lines, sheet_colour_among, sheet_of};
use crate::cutgeom::{Knife, Traced};
use crate::cutlog;
use crate::destination::Destination;
use crate::jobs::state::{FrozenJob, FrozenStep};
use crate::machines::Machines;
use crate::machines_problem::ReadError;
use crate::mirror::CutFlip;
use crate::outlines;
use crate::prefs::Preferences;
use crate::session::{DocState, Session};

/// How much more than its shapes the lines of a job may reach, mm: the
/// overcut. A job that is known only by its lines counts as too near that much
/// later.
const LINES_BEYOND_MM: f64 = 1.0;

/// How far the lines of a plan may be off the ones the design was placed by,
/// mm: both are curves in short lines.
const PLANNED_OFF_MM: f64 = 0.01;

/// Of a job that waited while its mat was lined up. The ticks of before may be
/// gone by then, and those since are about another place of the mat.
const MADE_BEFORE: &str = "This job was made before this mat was lined up, so I cannot say whether it lies on an earlier cut. Cancel it and send the design again.";

/// What a frozen job knows of the earlier cuts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ahead {
    cuts: Cuts,
    /// What there was to say when the job was planned.
    pub said: Vec<String>,
}

/// Where a job cuts on which sheets.
#[derive(Debug, Clone, Default, PartialEq)]
struct Cuts {
    /// Of the steps that cut something; empty when it is not cut on a mat of a
    /// plotter.
    sheets: BTreeMap<StepId, SheetKey>,
    lies: Vec<(ObjectId, StepId, Rect)>,
    weeding: Vec<Weeding>,
    /// The lines of the warm-up cuts, which belong to no object. Empty when
    /// only the lines are known: then they are among `lies`.
    warm_ups: Vec<(StepId, Vec<Point>)>,
    /// Empty when only the lines are known.
    objects: BTreeMap<ObjectId, String>,
    steps: BTreeMap<StepId, String>,
    beyond_mm: f64,
}

impl Ahead {
    /// For the job that cuts `doc`, all of the design `st` or a part of it, on
    /// `to`, flipped by `flip`. `sheets` has what is ticked there, `planned`
    /// are its steps with their lines.
    pub(crate) fn of_design(
        s: &Session,
        st: &DocState,
        to: Destination,
        sheets: &JobSheets,
        (doc, flip, knife): (&Document, Option<&CutFlip>, Knife),
        planned: &[FrozenStep],
    ) -> Self {
        let Ok(at) = OnMat::of(to, &st.document.job) else {
            return Self::default();
        };
        let lies = as_cut(doc, flip, knife);
        let cuts = Cuts {
            // The whole design says which sheet a step is cut from.
            sheets: (st.document.job.steps.iter())
                .filter(|step| lies.iter().any(|(_, own, _)| *own == step.id))
                .map(|step| (step.id, at.key(&st.document, step)))
                .collect(),
            weeding: weeding(doc, &lies),
            warm_ups: planned.iter().flat_map(warm_ups).collect(),
            objects: (doc.objects.iter())
                .map(|o| (o.id, o.name.clone()))
                .collect(),
            steps: (doc.job.steps.iter())
                .map(|s| (s.id, s.name.clone()))
                .collect(),
            lies,
            beyond_mm: 0.0,
        };
        let around = sheets.around(s, cuts.sheets.clone());
        let said = cuts.said(&around, planned);
        Self { cuts, said }
    }

    /// What there is to say of `job` now, as the files have it; `None` when
    /// they cannot be read. A tick counts for it when the grid started where it
    /// starts for the job, whatever it is now. Slow: never on the UI thread or
    /// under a lock.
    pub(crate) fn now(job: &FrozenJob, at: &Folders) -> Option<Vec<String>> {
        let mut now = None;
        outlines::guarded(|| {
            let own = &job.earlier.cuts;
            now = match own.sheets.is_empty() {
                false => own.now(job, at),
                true => Cuts::of_lines(job).now(job, at),
            }
        });
        now
    }
}

impl Cuts {
    /// Of a job that keeps no design of its own: one that is run again, or an
    /// offset series.
    fn of_lines(job: &FrozenJob) -> Self {
        let mut cuts = Self {
            beyond_mm: LINES_BEYOND_MM,
            ..Self::default()
        };
        if !outlines::takes_room(job) || outlines::on_a_roll(job) {
            return cuts;
        }
        let at = OnMat {
            machine: job.machine.clone(),
            mat_id: job.mat_id.clone(),
        };
        let steps: Vec<&Step> = job.steps.iter().map(|s| &s.step).collect();
        for s in &job.steps {
            let step = &s.step;
            let colour = sheet_colour_among(&steps, step);
            cuts.sheets.insert(step.id, at.sheet(step, colour));
            let lines = s.toolpaths().map_or(&[][..], |(lines, _)| lines);
            let lines = lines.iter().filter(|t| !t.points.is_empty());
            let boxes = boxes_of_lines(lines.map(|t| (&t.points[..], t.kind, t.source.object.0)));
            let own = boxes.into_iter().map(|b| (ObjectId(0), step.id, b));
            cuts.lies.extend(own);
        }
        cuts
    }

    fn now(&self, job: &FrozenJob, at: &Folders) -> Option<Vec<String>> {
        let config_dir = &at.config;
        let Some(first) = self.sheets.values().next() else {
            return Some(Vec::new());
        };
        let all = match Machines::read_checked(config_dir) {
            Ok(all) => all,
            Err(ReadError::Missing(_)) => return Some(Vec::new()),
            Err(_) => return None,
        };
        let machine = all.list.into_iter().find(|m| m.id == first.machine);
        let Some(machine) = machine.filter(|m| m.remembered.earlier.on) else {
            return Some(Vec::new());
        };
        let earlier = &machine.remembered.earlier;
        // The settings only when the machine has no distance of its own. A
        // file that cannot be read counts as the defaults, as at the start.
        let between_mm = match earlier.distance_mm {
            Some(mm) => mm,
            None => (Preferences::read(config_dir).unwrap_or_default()).object_distance(),
        };
        // What was said when it was planned stays.
        let today = Starts::read(at, &machine, &first.mat_id)
            .map_err(|why| say_on_stderr!("warning: the earlier cuts are not looked at: {why}"))
            .ok()?;
        let own = start::of_job(job);
        let starts = Starts { now: own, ..today };
        let log = OnceLock::new();
        let mut around = Around::over(
            self.sheets.clone(),
            |key| sheet_of(earlier, key, between_mm, &starts),
            |key, ticks| {
                let look = Look {
                    key: key.clone(),
                    sheet: ticks.clone(),
                    starts,
                    config_dir: config_dir.to_path_buf(),
                    log: Arc::clone(log.get_or_init(|| Arc::new(cutlog::read(config_dir)))),
                };
                Some(Arc::new(Known::read(look, Default::default())))
            },
        );
        // Ticks of before that are still there are looked at as ever.
        let made_before = !today.is_now(own) && (around.is_idle() || around.moved);
        around.moved &= !made_before;
        let mut said = self.said(&around, &job.steps);
        if made_before {
            said.push(MADE_BEFORE.into());
        }
        Some(said)
    }

    /// What there is to say when the job cuts the lines of the steps `planned`.
    fn said(&self, around: &Around, planned: &[FrozenStep]) -> Vec<String> {
        if around.says_nothing() {
            return Vec::new();
        }
        let step = |id: StepId| self.steps.get(&id).cloned();
        let near = |around: &Around, id: ObjectId, step: StepId| {
            let off = [self.beyond_mm, PLANNED_OFF_MM];
            let own = self.lines(planned, id, step);
            own.is_none_or(|own| around.is_near_lines(step, &own, off))
        };
        let lines = Lines {
            near: &near,
            beyond_mm: self.beyond_mm,
        };
        let found = Found {
            warm_up: (self.warm_ups.iter()).any(|(step, line)| around.is_on_line(*step, line)),
            ..around.found_of((&self.lies, &lines), &self.weeding, step)
        };
        found.said(|id| self.objects.get(&id).map(String::as_str))
    }

    /// The lines that `planned` has of the object `id` in `step`: what lies
    /// there is what is cut. All of the step when none is its own, because it
    /// is cut together with another one or nobody knows the objects.
    fn lines(&self, planned: &[FrozenStep], id: ObjectId, step: StepId) -> Option<Traced> {
        let own = planned.iter().find(|s| s.step.id == step)?;
        let (lines, _) = own.toolpaths()?;
        let design = !self.objects.is_empty();
        let cut = || {
            lines
                .iter()
                .filter(|t| !design || t.kind == ToolpathKind::Cut)
        };
        let mut traced = Traced::default();
        for t in cut().filter(|t| design && t.source.object == id) {
            traced.add_cut(&t.points, 0.0);
        }
        if traced.outline.loops.is_empty() {
            for t in cut() {
                traced.add_cut(&t.points, 0.0);
            }
        }
        (!traced.outline.loops.is_empty()).then(|| Traced {
            tolerance_mm: 0.0,
            ..traced.simple()
        })
    }
}

/// The warm-up cuts of a planned step.
fn warm_ups(s: &FrozenStep) -> impl Iterator<Item = (StepId, Vec<Point>)> {
    let lines = s.toolpaths().map_or(&[][..], |(lines, _)| lines);
    let own = (lines.iter()).filter(|t| t.kind == ToolpathKind::Alignment);
    own.map(|t| (s.step.id, t.points.clone()))
}

/// The sheets of a job with what is ticked on them, read.
pub(crate) struct JobSheets {
    /// Of every step that holds something, and the active one.
    keys: BTreeMap<StepId, SheetKey>,
    read: Vec<Arc<Known>>,
}

impl JobSheets {
    pub(crate) fn new(keys: BTreeMap<StepId, SheetKey>, read: Vec<Known>) -> Self {
        let read = read.into_iter().map(Arc::new).collect();
        Self { keys, read }
    }

    fn around(&self, s: &Session, mut sheets: BTreeMap<StepId, SheetKey>) -> Around {
        // Empty while it is off.
        sheets.retain(|step, _| self.keys.contains_key(step));
        Around::over(
            sheets,
            |key| super::sheet(s, key),
            |key, ticks| {
                let new = self.read.iter().find(|k| k.key == *key).cloned();
                new.or_else(|| super::around::current(s, key, ticks))
            },
        )
    }

    /// Where the alignment cut of each step may not go.
    pub(crate) fn no_go(&self, s: &Session) -> super::around::NoGo {
        self.around(s, self.keys.clone()).no_go()
    }
}
