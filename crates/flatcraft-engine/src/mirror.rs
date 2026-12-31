//! Mirror for iron-on: material cut from the back lies face down on the
//! mat, so its cut is flipped left to right. The material only hints
//! ([`flatcraft_materials::MaterialProfile::cut_from_back`]); the job holds
//! one answer for every step ([`flatcraft_core::document::JobSettings::mirror`]).
//!
//! The flip happens at the last moment, on the input of a cut (freeze,
//! the Prepare workspace's preview, the Simulator, `job.preview`), never on
//! the document: the Layout canvas stays the right way round. Each object
//! is reflected as a whole (its placement), so the cut geometry, the keep
//! modes, the weeding, blade compensation and the cut order are all worked
//! out on the flipped design, exactly as for a design mirrored by hand.

use std::collections::{BTreeMap, BTreeSet};

use flatcraft_core::document::{
    Document, JobSettings, Mirror, Object, ObjectId, Step, StepId, Tool,
};
use flatcraft_core::transform::Transform;
use flatcraft_materials::Materials;
use kurbo::Rect;

use crate::cutgeom::Knife;

/// Why a job with an unanswered mirror question is not sent: Send's
/// dimmed reason and the refusal agents read.
pub const CHOOSE_FIRST: &str = "Choose how to mirror first.";

/// The question of the Prepare workspace's card.
pub const QUESTION: &str = "This material is cut from the back. How should FlatCraft mirror it?";

/// The material line of a step cut with the whole layout mirrored.
pub const LINE_LAYOUT: &str = "Cut mirrored (whole layout).";

/// The material line of a step cut with each group mirrored in place.
pub const LINE_EACH_GROUP: &str = "Cut mirrored (each group in place).";

/// The start check's line on an export machine for a mirrored job: the
/// file is written the right way round.
pub const EXPORT_LINE: &str = "The file is written the right way round. Turn on Mirror in the other app before you cut this material from the back.";

/// The material line of a step cut with `mirror`, `None` for a step cut
/// the right way round.
pub fn line(mirror: Option<Mirror>) -> Option<&'static str> {
    match mirror? {
        Mirror::Off => None,
        Mirror::Layout => Some(LINE_LAYOUT),
        Mirror::EachGroup => Some(LINE_EACH_GROUP),
    }
}

/// What a job knows about mirroring: the answer, and which steps are cut
/// from the back.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MirrorFacts {
    /// The job's answer; `None` is not chosen yet.
    pub choice: Option<Mirror>,
    /// The answer was chosen while no step was cut from the back, so it
    /// applies to every step while none is.
    pub for_plain: bool,
    /// The blade steps whose material is cut from the back: the steps the
    /// answer flips, whatever they hold.
    pub back: BTreeSet<StepId>,
    /// The steps of `back` that hold something to cut that a mirror flips:
    /// the steps the question is asked for.
    pub asking: BTreeSet<StepId>,
    /// Every step of the job, in cut order.
    pub steps: Vec<StepId>,
    /// The name of each step's material, where it is known.
    pub materials: BTreeMap<StepId, String>,
}

impl MirrorFacts {
    /// The facts of `doc`'s job, with `cut_from_back` telling for a
    /// material id whether it is cut from the back. Which steps are cut
    /// from the back is decided by their material alone, so skipping or
    /// hiding objects never changes which steps are flipped. The question
    /// is asked only for a step that has something to cut that a mirror
    /// flips: a shown, cut object that is no test pattern and no bridge.
    /// An empty step, or one with only test patterns, never asks.
    pub fn of(doc: &Document, cut_from_back: impl Fn(&Step) -> bool) -> Self {
        let left = crate::offset::links::left_out(doc);
        let holds = |step: StepId| {
            doc.objects.iter().any(|o| {
                o.step == step
                    && o.bridge.is_none()
                    && o.test_pattern.is_none()
                    && crate::offset::links::is_cut(o, &left)
            })
        };
        Self::of_job(&doc.job, cut_from_back, holds)
    }

    /// [`MirrorFacts::from_session`] of a design of which only the settings
    /// `job` are at hand and every step holds something to cut that a mirror
    /// flips, as on the cut list. Without the names of the materials.
    pub(crate) fn of_cutting_steps(job: &JobSettings, s: &crate::session::Session) -> Self {
        let back = |step: &Step| s.step_material(step).is_some_and(|m| m.facts.cut_from_back);
        Self::of_job(job, back, |_| true)
    }

    /// The facts of `job`; `holds` tells whether a step has something to cut
    /// that a mirror flips.
    fn of_job(
        job: &JobSettings,
        cut_from_back: impl Fn(&Step) -> bool,
        holds: impl Fn(StepId) -> bool,
    ) -> Self {
        let back = back_steps(job, cut_from_back);
        Self {
            choice: job.mirror,
            for_plain: job.mirror_for_plain,
            asking: back.iter().copied().filter(|id| holds(*id)).collect(),
            back,
            steps: job.steps.iter().map(|s| s.id).collect(),
            materials: BTreeMap::new(),
        }
    }

    /// [`MirrorFacts::of`] with the materials of the material database
    /// `materials` (a step whose material is not here goes by its type,
    /// else `default`, see [`crate::materials::step_material`]).
    pub fn from_materials(doc: &Document, materials: &Materials, default: &str) -> Self {
        let of = |s: &Step| crate::materials::step_material(materials, s, default);
        let mut facts = Self::of(doc, |s| of(s).is_some_and(|m| m.facts.cut_from_back));
        facts.materials = doc
            .job
            .steps
            .iter()
            .filter_map(|s| Some((s.id, of(s)?.display_name())))
            .collect();
        facts
    }

    /// [`MirrorFacts::from_materials`] with the session's database and
    /// default material.
    pub fn from_session(doc: &Document, s: &crate::session::Session) -> Self {
        Self::from_materials(doc, &s.materials.data, &s.prefs.default_material)
    }

    /// The names of the materials of `steps`, each once, in cut order
    /// ("Heat transfer vinyl (smooth) and Flock"), and whether there are
    /// several; `None` when none is known.
    pub fn material_names<'a>(
        &self,
        steps: impl IntoIterator<Item = &'a StepId>,
    ) -> Option<(String, bool)> {
        let wanted: BTreeSet<StepId> = steps.into_iter().copied().collect();
        let mut names: Vec<&str> = Vec::new();
        for id in self.steps.iter().filter(|id| wanted.contains(id)) {
            if let Some(n) = self.materials.get(id)
                && !names.contains(&n.as_str())
            {
                names.push(n);
            }
        }
        match names.as_slice() {
            [] => None,
            [one] => Some(((*one).to_string(), false)),
            [rest @ .., last] => Some((format!("{} and {last}", rest.join(", ")), true)),
        }
    }

    /// True while the question is open: a step cut from the back has
    /// something to cut and the job has no answer yet.
    pub fn asks(&self) -> bool {
        self.choice.is_none() && !self.asking.is_empty()
    }

    /// The steps the cut flips. The answer applies to every blade step
    /// whose material is cut from the back. When no step is, an answer
    /// chosen for a plain job applies to every step, and an answer given
    /// for material cut from the back (a preset turned plain since)
    /// flips nothing.
    pub fn mirrored(&self) -> BTreeSet<StepId> {
        match self.choice {
            Some(m) if m.flips() => {
                if !self.back.is_empty() {
                    self.back.clone()
                } else if self.for_plain {
                    self.steps.iter().copied().collect()
                } else {
                    BTreeSet::new()
                }
            }
            _ => BTreeSet::new(),
        }
    }

    /// The answer as the cut follows it: Off for an answer that flips
    /// nothing now (given for material cut from the back, in a job with
    /// no such step).
    pub fn effective(&self) -> Option<Mirror> {
        match self.choice {
            Some(m) if m.flips() && self.mirrored().is_empty() => Some(Mirror::Off),
            other => other,
        }
    }

    /// How step `step` is cut: the answer for a mirrored step, else
    /// `None` (the right way round).
    pub fn applied(&self, step: StepId) -> Option<Mirror> {
        self.mirrored()
            .contains(&step)
            .then_some(self.choice)
            .flatten()
    }

    /// The Mirror group's pressed button: `None` while the question is
    /// open, else the answer (Off when there is none).
    pub fn pressed(&self) -> Option<Mirror> {
        if self.asks() {
            None
        } else {
            Some(self.effective().unwrap_or(Mirror::Off))
        }
    }
}

/// The blade steps of `job` whose material is cut from the back, with
/// `cut_from_back` telling it for a material id.
fn back_steps(job: &JobSettings, cut_from_back: impl Fn(&Step) -> bool) -> BTreeSet<StepId> {
    job.steps
        .iter()
        .filter(|s| s.tool == Tool::Blade && cut_from_back(s))
        .map(|s| s.id)
        .collect()
}

/// Forgets the job's answer when a change from `before` to `after`
/// turns a job with no step cut from the back into one with such a step,
/// or the other way round (a material or tool changed, a step added or
/// removed): the answer was given for other material. A job with nothing
/// cut from the back is then cut the right way round, and one with
/// iron-on asks again. A change that keeps a step cut from the back (a
/// second iron-on layer) or keeps none keeps the answer.
pub(crate) fn forget_on_change(
    before: &Document,
    after: &mut Document,
    materials: &Materials,
    default: &str,
) {
    if after.job.mirror.is_none() {
        return;
    }
    let back = |s: &Step| {
        crate::materials::step_material(materials, s, default)
            .is_some_and(|m| m.facts.cut_from_back)
    };
    if back_steps(&before.job, back).is_empty() != back_steps(&after.job, back).is_empty() {
        after.job.mirror = None;
        after.job.mirror_for_plain = false;
    }
}

/// The flip of a cut: the line each flipped object is reflected across.
#[derive(Debug, Clone, PartialEq)]
pub struct CutFlip {
    pub mirror: Mirror,
    /// The steps it flips.
    pub steps: BTreeSet<StepId>,
    /// The x of the vertical line, mm, per flipped object.
    pub axes: BTreeMap<ObjectId, f64>,
}

/// `t` reflected left to right across the vertical line at `x`: the
/// placement of the object as a mirror across that line would put it.
pub fn reflect(t: &mut Transform, x: f64) {
    t.center_mm.x = 2.0 * x - t.center_mm.x;
    t.mirror = !t.mirror;
    t.rotation_deg = crate::commands::normalize_deg(-t.rotation_deg);
}

/// The flip of `doc`'s cut, `None` when nothing flips. Test patterns
/// never flip and count in no box. The box of an object is the box of
/// what is cut of it ([`crate::cutgeom::cut_bounds`]); objects that are
/// not cut flip along but count in no box.
///
/// - Whole layout: every object of the mirrored steps flips across the
///   middle of their combined box, so layers keep their places to each
///   other and the layout stays on the same part of the mat.
/// - Each group in place: each top-level group, and each object in no
///   group, flips across the middle of its own box. A bridge goes with
///   the object it holds, a linked outline with its originals.
pub fn cut_flip(doc: &Document, facts: &MirrorFacts, knife: Knife) -> Option<CutFlip> {
    let mirror = facts.choice.filter(|m| m.flips())?;
    let steps = facts.mirrored();
    if steps.is_empty() {
        return None;
    }
    let left = crate::offset::links::left_out(doc);
    let flips = |o: &Object| steps.contains(&o.step) && o.test_pattern.is_none();
    let boxed = |o: &Object| -> Option<Rect> {
        (o.bridge.is_none() && crate::offset::links::is_cut(o, &left))
            .then(|| crate::cutgeom::cut_bounds(o, knife))
            .flatten()
    };
    let mut axes = BTreeMap::new();
    match mirror {
        Mirror::Off => return None,
        Mirror::Layout => {
            let b = doc
                .objects
                .iter()
                .filter(|o| flips(o))
                .filter_map(boxed)
                .reduce(|a, b| a.union(b))?;
            let x = b.center().x;
            for o in doc.objects.iter().filter(|o| flips(o)) {
                axes.insert(o.id, x);
            }
        }
        Mirror::EachGroup => {
            let units = flip_units(doc);
            let mut boxes: BTreeMap<ObjectId, Rect> = BTreeMap::new();
            for o in doc.objects.iter().filter(|o| flips(o)) {
                if let Some(b) = boxed(o) {
                    boxes
                        .entry(units[&o.id])
                        .and_modify(|u| *u = u.union(b))
                        .or_insert(b);
                }
            }
            for o in doc.objects.iter().filter(|o| flips(o)) {
                if let Some(b) = boxes.get(&units[&o.id]) {
                    axes.insert(o.id, b.center().x);
                }
            }
        }
    }
    (!axes.is_empty()).then_some(CutFlip {
        mirror,
        steps,
        axes,
    })
}

/// What each object of `doc` flips with where each group flips in place: its
/// top-level group, or itself. A bridge goes with the object it holds, a
/// linked outline with its originals.
pub(crate) fn flip_units(doc: &Document) -> BTreeMap<ObjectId, ObjectId> {
    let tops = doc.tree().top_of_each();
    let unit = |o: &Object| {
        let host = o.bridge.as_ref().and_then(|b| b.hosts.first()).copied();
        let source = || Some(crate::offset::links::sources_of(doc, o).first()?.id);
        let with = host.or_else(source).unwrap_or(o.id);
        tops.get(&with).copied().unwrap_or(with)
    };
    doc.objects.iter().map(|o| (o.id, unit(o))).collect()
}

/// How many objects of the mirrored steps are mirrored by hand
/// (`object.mirror`) and cut: with a cut that mirrors too, they come out
/// mirrored twice. Their ids, in document order.
pub fn mirrored_twice(doc: &Document, facts: &MirrorFacts) -> Vec<ObjectId> {
    let steps = facts.mirrored();
    if steps.is_empty() {
        return Vec::new();
    }
    let left = crate::offset::links::left_out(doc);
    doc.objects
        .iter()
        .filter(|o| {
            steps.contains(&o.step)
                && o.test_pattern.is_none()
                && o.bridge.is_none()
                && o.transform.mirror
                && crate::offset::links::is_cut(o, &left)
        })
        .map(|o| o.id)
        .collect()
}

/// The info line for objects mirrored by hand in a cut that mirrors: `n`
/// of them.
pub fn twice_line(n: usize) -> String {
    if n == 1 {
        "1 object is mirrored by hand, and the cut mirrors it again, so it comes out backwards. Turn it back with Mirror horizontally in Layout.".to_string()
    } else {
        format!(
            "{n} objects are mirrored by hand, and the cut mirrors them again, so they come out backwards. Turn them back with Mirror horizontally in Layout."
        )
    }
}
