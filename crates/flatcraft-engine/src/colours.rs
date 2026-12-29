//! Split by colour: the colours of imported designs, and the step each
//! one would go into. Nothing here changes a document;
//! `object.split_by_colour` carries a [`plan`] out.
//!
//! A shape has one colour, as the import gives it: its fill, else its
//! line; gradients and patterns have none and stay together. Colours that
//! look the same ([`colour::same`]) are one colour, always measured against
//! the first one of the group, so a row of shades never becomes one.

use std::collections::{HashMap, HashSet};

use flatcraft_core::colour;
use flatcraft_core::document::{Document, MAX_STEPS, Object, ObjectId, Source, Step, StepId};
use flatcraft_core::geometry::CutPath;

use crate::line_styles::Families;

/// The most colours a design may have to be split.
pub const MAX_COLOURS: usize = 64;
/// The name of the part and the step of gradients and patterns.
pub const MIXED: &str = "Mixed colours";
/// Refused: all shapes have one colour.
pub const ONE_COLOUR: &str = "This design has only one colour, so there is nothing to split.";
/// Refused: all shapes have gradients or patterns.
pub const ONLY_MIXED: &str =
    "This design has only gradients and patterns, so there is nothing to split.";
/// Refused: the object does not come from a file with colours.
pub const NO_COLOURS: &str = "Only designs from an SVG, PDF or DXF file bring their colours along.";
/// Refused: more than [`MAX_COLOURS`] colours.
pub const TOO_MANY_COLOURS: &str = "This design has more than 64 colours, more a photo than a poster. Use fewer colours in your drawing app, then import it again.";
/// Refused: the project has no place for at least two colours.
pub const NO_ROOM: &str =
    "There is no room for more colours. A project has at most 9 steps, so remove a step first.";
/// Refused: the object is in a group.
pub const IN_GROUP: &str = "A group stays in one step. Ungroup it first, then split it by colour.";
/// Refused: something follows the object, or it follows something.
pub const FOLLOWED: &str = "An outline, a bridge or lines in another step follow this design. Remove or detach them first, then split it by colour.";
/// Refused: the objects do not share one step.
pub const SEVERAL_STEPS: &str =
    "These objects are in different steps. Move them into one step first.";

/// One colour of a design: its colour (`None` for gradients and patterns)
/// and its paths, by object and index in `Object::geometry`, in drawing
/// order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Colour {
    pub colour: Option<[u8; 3]>,
    pub paths: Vec<(ObjectId, usize)>,
}

/// Where a colour goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// A step that is there already for this colour.
    Step(StepId),
    /// The step the design is in, which becomes this colour's.
    Own,
    /// A new step.
    New,
}

/// What a split would do.
#[derive(Debug, Clone)]
pub struct SplitPlan {
    /// The step all objects are in now.
    pub own: StepId,
    /// In the order the colours first appear in the drawing, bottom first.
    pub parts: Vec<(Colour, Place)>,
    /// Colours before some had to share a step.
    pub found: usize,
    /// Objects that cannot be split, with the reason. They stay as they are.
    pub skipped: Vec<(ObjectId, String)>,
}

#[cfg(feature = "build-counters")]
thread_local! {
    static COMPARED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many times two colours of a design were compared on this thread.
/// Test instrumentation: only with the `build-counters` feature.
#[cfg(feature = "build-counters")]
pub fn compared_here() -> u64 {
    COMPARED.with(std::cell::Cell::get)
}

/// [`colour::same`], counted.
fn same(a: [u8; 3], b: [u8; 3]) -> bool {
    #[cfg(feature = "build-counters")]
    COMPARED.with(|n| n.set(n.get() + 1));
    colour::same(a, b)
}

/// The colours met so far, and the one each colour value belongs to, so a
/// value is looked up once however many paths have it.
#[derive(Default)]
struct Groups {
    leaders: Vec<Option<[u8; 3]>>,
    known: HashMap<Option<[u8; 3]>, usize>,
}

impl Groups {
    /// The place of the group of `c` in `leaders`; `None` when it would be
    /// one more than [`MAX_COLOURS`].
    fn of(&mut self, c: Option<[u8; 3]>) -> Option<usize> {
        if let Some(&at) = self.known.get(&c) {
            return Some(at);
        }
        let like = c.and_then(|c| {
            self.leaders
                .iter()
                .position(|l| l.is_some_and(|l| same(l, c)))
        });
        let at = match like {
            Some(at) => at,
            None if self.leaders.len() >= MAX_COLOURS => return None,
            None => {
                self.leaders.push(c);
                self.leaders.len() - 1
            }
        };
        self.known.insert(c, at);
        Some(at)
    }
}

/// The colours of `paths`, colours that look the same as one, the first one
/// giving the colour. `Err(())` with more than [`MAX_COLOURS`].
#[allow(
    clippy::result_unit_err,
    reason = "there is one way to fail, and each caller has its own words for it"
)]
pub fn leaders(paths: &[CutPath]) -> Result<Vec<Option<[u8; 3]>>, ()> {
    leaders_of(paths.iter().map(|p| p.color))
}

/// [`leaders`] of the colours `colours`.
#[allow(clippy::result_unit_err, reason = "as for `leaders`")]
pub fn leaders_of(
    colours: impl IntoIterator<Item = Option<[u8; 3]>>,
) -> Result<Vec<Option<[u8; 3]>>, ()> {
    let mut groups = Groups::default();
    for c in colours {
        groups.of(c).ok_or(())?;
    }
    Ok(groups.leaders)
}

/// What follows what in a document, read once for many objects.
struct Ties {
    families: Families,
    /// The sources of linked outlines and the objects bridges hold.
    held: HashSet<ObjectId>,
}

impl Ties {
    fn of(doc: &Document) -> Self {
        let mut held = HashSet::new();
        for o in &doc.objects {
            if let Some(f) = &o.offset {
                held.extend(f.sources.iter().map(|s| s.object));
            }
            if let Some(b) = &o.bridge {
                held.extend(b.hosts.iter().copied());
            }
        }
        Self {
            families: Families::of(doc),
            held,
        }
    }

    /// As [`why_not`].
    fn why_not(&self, o: &Object) -> Option<String> {
        if o.test_pattern.is_some()
            || o.bridge.is_some()
            || o.basic_shape.is_some()
            || o.text.is_some()
            || o.handwriting.is_some()
            || matches!(o.source, Source::Raster { .. })
            || o.offset.is_some()
        {
            return Some(NO_COLOURS.into());
        }
        if o.geometry.is_empty() {
            return Some(crate::commands::shapes::no_lines(&o.name));
        }
        if o.parent.is_some() {
            return Some(IN_GROUP.into());
        }
        if o.projection.is_some()
            || self.families.family(o.id).len() > 1
            || self.held.contains(&o.id)
        {
            return Some(FOLLOWED.into());
        }
        None
    }
}

/// Why `o` alone cannot be split, whatever its colours are.
pub fn why_not(doc: &Document, o: &Object) -> Option<String> {
    Ties::of(doc).why_not(o)
}

/// One colour while the plan is made.
struct Group {
    /// Its colour, as a place in [`Found::leaders`].
    leader: usize,
    /// Its paths in drawing order: the object's place in
    /// [`Found::objects`], and the path's in the object.
    paths: Vec<(usize, usize)>,
}

/// The colours of a design, before any had to share a step.
struct Found {
    own: StepId,
    /// The objects to split, in drawing order.
    objects: Vec<ObjectId>,
    leaders: Vec<Option<[u8; 3]>>,
    /// One per leader, in the same order.
    groups: Vec<Group>,
    skipped: Vec<(ObjectId, String)>,
}

/// The colours of the objects `ids`, or why they cannot be split.
fn find(doc: &Document, ids: &[ObjectId]) -> Result<Found, String> {
    let ties = Ties::of(doc);
    let at: HashMap<ObjectId, usize> = doc
        .objects
        .iter()
        .enumerate()
        .map(|(i, o)| (o.id, i))
        .collect();
    let mut skipped = Vec::new();
    let mut picked = Vec::new();
    let mut seen = HashSet::new();
    for id in ids {
        let Some(&i) = at.get(id) else { continue };
        if !seen.insert(*id) {
            continue;
        }
        match ties.why_not(&doc.objects[i]) {
            Some(why) => skipped.push((*id, why)),
            None => picked.push(i),
        }
    }
    picked.sort_unstable();
    let Some(&first) = picked.first() else {
        let why = skipped.into_iter().next().map(|(_, why)| why);
        return Err(why.unwrap_or_else(|| NO_COLOURS.into()));
    };
    let own = doc.objects[first].step;
    if picked.iter().any(|&i| doc.objects[i].step != own) {
        return Err(SEVERAL_STEPS.into());
    }
    let mut colours = Groups::default();
    let mut groups: Vec<Group> = Vec::new();
    for (k, &i) in picked.iter().enumerate() {
        for (n, p) in doc.objects[i].geometry.iter().enumerate() {
            let g = colours
                .of(p.color)
                .ok_or_else(|| TOO_MANY_COLOURS.to_string())?;
            if g == groups.len() {
                groups.push(Group {
                    leader: g,
                    paths: Vec::new(),
                });
            }
            groups[g].paths.push((k, n));
        }
    }
    if groups.len() < 2 {
        let mixed = colours.leaders.first() == Some(&None);
        return Err(if mixed { ONLY_MIXED } else { ONE_COLOUR }.into());
    }
    Ok(Found {
        own,
        objects: picked.iter().map(|&i| doc.objects[i].id).collect(),
        leaders: colours.leaders,
        groups,
        skipped,
    })
}

/// True for a step of the gradients and patterns of a split: it has the
/// name [`MIXED`], maybe with a number ([`labels`]), and no material colour.
/// A person who renames it makes it a step like any other.
pub fn is_mixed(step: &Step) -> bool {
    step.material_colour.is_none()
        && step.name.strip_prefix(MIXED).is_some_and(|rest| {
            rest.is_empty()
                || rest
                    .strip_prefix(' ')
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
        })
}

/// How far the material colour of a step is from the colour `c` with the
/// name `name`; `None` when it is not a step for that colour. `sheet`: the
/// step's material colour and its name.
fn fit(step: &Step, sheet: Option<([u8; 3], &str)>, c: Option<[u8; 3]>, name: &str) -> Option<f64> {
    match (sheet, c) {
        (Some((sheet, sheet_name)), Some(c)) => {
            (sheet_name == name || colour::same(sheet, c)).then(|| colour::difference(sheet, c))
        }
        (None, None) => (step.name == MIXED).then_some(0.0),
        _ => None,
    }
}

impl Found {
    /// The steps of the colours, joining the closest colours until there
    /// is room.
    fn plan(mut self, doc: &Document) -> Result<SplitPlan, String> {
        let found = self.groups.len();
        let own = doc
            .job
            .step(self.own)
            .ok_or_else(|| crate::steps::missing(self.own).to_string())?;
        let names: Vec<&str> = self
            .leaders
            .iter()
            .map(|c| c.map_or(MIXED, colour::name))
            .collect();
        // Per step with the same tool and material, and per colour, how far
        // they are apart: the closest first, then the earlier colour, then
        // (the sort is stable) the earlier step.
        let mut fits: Vec<(f64, usize, StepId)> = Vec::new();
        for step in &doc.job.steps {
            if step.tool != own.tool || step.material_id != own.material_id {
                continue;
            }
            let sheet = step.material_colour.map(|c| (c, colour::name(c)));
            for (l, c) in self.leaders.iter().enumerate() {
                if let Some(d) = fit(step, sheet, *c, names[l]) {
                    fits.push((d, l, step.id));
                }
            }
        }
        fits.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let split: HashSet<ObjectId> = self.objects.iter().copied().collect();
        let own_is_free = own.material_colour.is_none()
            && doc
                .objects
                .iter()
                .all(|o| o.step != self.own || split.contains(&o.id));

        // Worked out only when some colours have to join.
        let mut close: Option<Vec<(f64, usize, usize)>> = None;
        let (steps, mut free) = loop {
            let steps = self.pair(&fits);
            // The own step may be taken already, as the step of the mixed
            // colours.
            let free = own_is_free && !steps.contains(&Some(self.own));
            let room = MAX_STEPS.saturating_sub(doc.job.steps.len()) + usize::from(free);
            if steps.iter().filter(|s| s.is_none()).count() <= room {
                break (steps, free);
            }
            let close = close.get_or_insert_with(|| self.distances());
            self.join_closest(close, &steps)?;
        };

        let parts = self
            .groups
            .iter()
            .zip(steps)
            .map(|(g, step)| {
                let place = match step {
                    Some(id) => Place::Step(id),
                    None if std::mem::take(&mut free) => Place::Own,
                    None => Place::New,
                };
                (self.colour(g), place)
            })
            .collect();
        Ok(SplitPlan {
            own: self.own,
            parts,
            found,
            skipped: self.skipped,
        })
    }

    fn colour(&self, g: &Group) -> Colour {
        Colour {
            colour: self.leaders[g.leader],
            paths: g.paths.iter().map(|&(k, n)| (self.objects[k], n)).collect(),
        }
    }

    /// The step each group takes of `fits` (the closest first), each step
    /// and each group once.
    fn pair(&self, fits: &[(f64, usize, StepId)]) -> Vec<Option<StepId>> {
        let mut steps: Vec<Option<StepId>> = vec![None; self.groups.len()];
        for (_, leader, id) in fits {
            if let Some(g) = self.groups.iter().position(|g| g.leader == *leader)
                && steps[g].is_none()
                && !steps.contains(&Some(*id))
            {
                steps[g] = Some(*id);
            }
        }
        steps
    }

    /// Every two real colours with how different they look, the closest
    /// first.
    fn distances(&self) -> Vec<(f64, usize, usize)> {
        let real: Vec<(usize, [u8; 3])> = self
            .leaders
            .iter()
            .enumerate()
            .filter_map(|(l, c)| c.map(|c| (l, c)))
            .collect();
        let mut out = Vec::new();
        for (i, &(a, ca)) in real.iter().enumerate() {
            for &(b, cb) in &real[i + 1..] {
                out.push((colour::difference(ca, cb), a, b));
            }
        }
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        out
    }

    /// Joins the two closest real colours of `close` ([`distances`]) of
    /// which at least one has no step in `steps`, the earlier pair on a
    /// tie: two that have their steps would make no room. The earlier one
    /// gives the place. The one with a step gives the colour, so it keeps
    /// that step; of two without, the one with more paths. [`NO_ROOM`] when
    /// no such pair is left (only gradients still need a step), or when
    /// fewer than two groups would be.
    ///
    /// [`distances`]: Self::distances
    fn join_closest(
        &mut self,
        close: &[(f64, usize, usize)],
        steps: &[Option<StepId>],
    ) -> Result<(), String> {
        let at = |l: usize| self.groups.iter().position(|g| g.leader == l);
        let mut best: Option<(f64, (usize, usize))> = None;
        for &(d, a, b) in close {
            if best.is_some_and(|(least, _)| d > least) {
                break;
            }
            if let (Some(a), Some(b)) = (at(a), at(b))
                && (steps[a].is_none() || steps[b].is_none())
            {
                let pair = (a.min(b), a.max(b));
                if best.is_none_or(|(_, p)| pair < p) {
                    best = Some((d, pair));
                }
            }
        }
        let Some((_, (a, b))) = best.filter(|_| self.groups.len() > 2) else {
            return Err(NO_ROOM.into());
        };
        let later = self.groups.remove(b);
        let earlier = &mut self.groups[a];
        let later_leads = match (steps[a], steps[b]) {
            (None, None) => later.paths.len() > earlier.paths.len(),
            (_, step) => step.is_some(),
        };
        if later_leads {
            earlier.leader = later.leader;
        }
        earlier.paths.extend(later.paths);
        earlier.paths.sort_unstable();
        Ok(())
    }
}

/// The step every colour of the objects `ids` would go into, or why they
/// cannot be split. Nothing changes.
pub fn plan(doc: &Document, ids: &[ObjectId]) -> Result<SplitPlan, String> {
    find(doc, ids)?.plan(doc)
}

/// Every colour of the objects `ids`, before any had to share a step, and
/// how many steps a split would use; `None` when [`plan`] refuses.
pub(crate) fn colours_and_steps(doc: &Document, ids: &[ObjectId]) -> Option<(Vec<Colour>, usize)> {
    let found = find(doc, ids).ok()?;
    let colours = found.groups.iter().map(|g| found.colour(g)).collect();
    let steps = found.plan(doc).ok()?.parts.len();
    Some((colours, steps))
}

/// How many steps a split of the objects `ids` uses in the document as it is
/// now; `None` when there is no room. `colours` are their colours as
/// [`colours_and_steps`] found them, with how many paths each has, so the
/// paths are not read again.
pub fn steps_now(
    doc: &Document,
    ids: &[ObjectId],
    colours: &[(Option<[u8; 3]>, usize)],
) -> Option<usize> {
    let ties = Ties::of(doc);
    let objects: Vec<&Object> = doc
        .objects
        .iter()
        .filter(|o| ids.contains(&o.id) && ties.why_not(o).is_none())
        .collect();
    let mut next = 0;
    let groups = colours
        .iter()
        .enumerate()
        .map(|(leader, (_, paths))| {
            let from = next;
            next += paths;
            Group {
                leader,
                paths: (from..next).map(|p| (0, p)).collect(),
            }
        })
        .collect();
    let found = Found {
        own: objects.first()?.step,
        objects: objects.iter().map(|o| o.id).collect(),
        leaders: colours.iter().map(|(c, _)| *c).collect(),
        groups,
        skipped: Vec::new(),
    };
    Some(found.plan(doc).ok()?.parts.len())
}

/// A name per colour: [`colour::name`], or [`MIXED`]. A name that `taken`
/// or an earlier colour has gets " 2", " 3" and so on.
pub fn labels(colours: &[Option<[u8; 3]>], taken: &[String]) -> Vec<String> {
    let mut used: HashSet<String> = taken.iter().cloned().collect();
    colours
        .iter()
        .map(|c| {
            let name = c.map_or(MIXED, colour::name);
            let mut label = name.to_string();
            let mut n = 2;
            while !used.insert(label.clone()) {
                label = format!("{name} {n}");
                n += 1;
            }
            label
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two pairs as close as each other: the pair whose colours come first
    /// in the drawing joins, whatever order the distances are in.
    #[test]
    fn the_earlier_pair_joins_on_a_tie() {
        let red = |r: u8| Some([r, 0, 0]);
        for close in [
            [(1.0, 2, 3), (1.0, 0, 3), (1.0, 0, 1)],
            [(1.0, 0, 1), (1.0, 0, 3), (1.0, 2, 3)],
        ] {
            let mut found = Found {
                own: StepId(1),
                objects: vec![ObjectId(1)],
                leaders: vec![red(0), red(60), red(120), red(180)],
                groups: (0..4)
                    .map(|k| Group {
                        leader: k,
                        paths: vec![(0, k)],
                    })
                    .collect(),
                skipped: Vec::new(),
            };
            found.join_closest(&close, &[None; 4]).unwrap();
            let paths: Vec<_> = found.groups.iter().map(|g| g.paths.clone()).collect();
            assert_eq!(paths, [vec![(0, 0), (0, 1)], vec![(0, 2)], vec![(0, 3)]]);
        }
    }
}
