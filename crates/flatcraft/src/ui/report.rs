//! The import report card in Layout and the "why nothing cuts" card in
//! Prepare. Both show the engine's issues (`flatcraft_engine::report`): the
//! message, and a button per fix that runs exactly the fix's registry
//! command with its arguments, the same that agents get over MCP.

use std::collections::BTreeSet;
use std::sync::Arc;

use crate::ui::metrics;
use egui::{RichText, Ui};
use flatcraft_core::colour::{parse_hex, same, to_hex};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::commands::arrange::NO_ROOM;
use flatcraft_engine::earlier::around::ByObject;
use flatcraft_engine::job::JobInput;
use flatcraft_engine::placement;
use flatcraft_engine::report::{self, Issue, Report, Severity};
use serde_json::{Value, json};

use super::Action;
use super::groups::{by_sentence, card};
use super::prepare::{ObjView, Snapshot};
use super::theme::Tokens;

/// The button beside the fix of parts that fall out: the Auto bridges
/// card on them, to choose the bridges with a preview.
pub const AUTO_BRIDGES: &str = "Auto bridges...";

/// The card of the "Show me" button.
pub const SHOW_ME_HINT: &str =
    "Selects the object and moves the view to it, so you can see what this is about.";
/// The card of the import report's Dismiss button.
pub const DISMISS_HINT: &str = "Hides this report. Nothing in the document changes.";
/// The import card's button that moves the new objects clear of the
/// design (`object.place_beside`).
pub const BESIDE: &str = "Place beside the design";
/// The card of [`BESIDE`].
pub const BESIDE_CARD: &str = "Moves the new objects to the nearest free spot, so they do not cover or cross your design.\nIf they stick out past the cutting area, it brings them back inside. Undo puts them back.";
/// The import card's lead when it shows only [`BESIDE`], for several new
/// objects.
pub const BESIDE_LEAD: &str =
    "They landed on your design or past the cutting area. Want them next door instead?";
/// [`BESIDE_LEAD`] for one new object.
pub const BESIDE_LEAD_ONE: &str =
    "It landed on your design or past the cutting area. Want it next door instead?";
/// [`BESIDE_CARD`] where only the size of a job counts and not its place.
pub const BESIDE_CARD_ROLL: &str = "Moves the new objects to the nearest free spot, so they do not cover or cross your design. Undo puts them back.";
/// [`BESIDE_LEAD`] there.
pub const BESIDE_LEAD_ROLL: &str = "They landed on your design. Want them next door instead?";
/// [`BESIDE_LEAD_ONE`] there.
pub const BESIDE_LEAD_ONE_ROLL: &str = "It landed on your design. Want it next door instead?";
/// The button that splits a design of several colours
/// (`object.split_by_colour`).
pub const SPLIT_BUTTON: &str = "Make one step per colour";
/// The card of [`SPLIT_BUTTON`].
pub const SPLIT_BUTTON_CARD: &str = "Puts every colour of your design into its own step, so you load one sheet or pen after the other.\nA shape under another colour stays whole, like stickers on top of each other. Not now? Split by colour is in the Edit list whenever you want it.";
/// The most colours the offer names; "+5" stands for the others.
pub const MAX_NAMED: usize = 9;
/// The card of the "N more below" line.
pub const MORE_HINT: &str = "More lines are below. A click scrolls down, or scroll the list.";

/// How many lines are not fully visible below the bottom of `view`.
pub fn hidden_below(rows: &[egui::Rect], view: egui::Rect) -> usize {
    rows.iter()
        .filter(|r| r.bottom() > view.bottom() + 0.5)
        .count()
}

/// The width of the import report card, in points.
pub const CARD_WIDTH: f32 = 360.0;

/// The offer of a step per colour after an import, from the fields
/// `colours` and `colour_steps` of its reply.
#[derive(Debug, Clone, PartialEq)]
pub struct ColourOffer {
    /// Each colour's name, the colour (`None` for gradients and patterns)
    /// and how many shapes have it, in drawing order.
    pub colours: Vec<(String, Option<[u8; 3]>, usize)>,
    /// How many steps the split makes; fewer than colours when some share.
    pub steps: usize,
    /// The objects the import added.
    pub ids: Vec<u64>,
    /// All of them are pages of files.
    pub pages: bool,
}

impl ColourOffer {
    fn from_result(result: &Value, ids: &[u64]) -> Option<Self> {
        let colours = result["colours"]
            .as_array()?
            .iter()
            .map(|c| {
                let colour = c["colour"].as_str().and_then(parse_hex);
                let shapes = c["shapes"].as_u64().unwrap_or_default() as usize;
                Some((c["name"].as_str()?.to_string(), colour, shapes))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            colours,
            steps: result["colour_steps"].as_u64()? as usize,
            ids: ids.to_vec(),
            pages: result["pages"].as_u64() == Some(ids.len() as u64),
        })
    }

    /// Whether it still fits the document: its objects are all there, on
    /// their own, in one step and with the colours it names.
    fn fits(&self, snap: &Snapshot) -> bool {
        let objects: Vec<&ObjView> = self.ids.iter().filter_map(|id| snap.object(*id)).collect();
        if objects.len() != self.ids.len()
            || objects
                .iter()
                .any(|o| o.parent.is_some() || o.step != objects[0].step)
        {
            return false;
        }
        // What has no colours to split says nothing about them, nor does a
        // shape the worker still builds.
        let of_file: Vec<&ObjView> = objects
            .into_iter()
            .filter(|o| !super::inside::without_file_colours(o))
            .collect();
        if of_file.iter().any(|o| o.shapes_pending) {
            return true;
        }
        let mut now: Vec<Option<[u8; 3]>> = Vec::new();
        for o in &of_file {
            match &o.colours {
                Some(c) => now.extend(c.iter()),
                None => return false,
            }
        }
        let alike = |a: Option<[u8; 3]>, b: Option<[u8; 3]>| match (a, b) {
            (Some(a), Some(b)) => same(a, b),
            (a, b) => a == b,
        };
        self.colours
            .iter()
            .all(|(_, c, _)| now.iter().any(|n| alike(*n, *c)))
            && now
                .iter()
                .all(|n| self.colours.iter().any(|(_, c, _)| alike(*n, *c)))
    }
}

/// The question of the offer.
pub fn colours_lead(o: &ColourOffer) -> String {
    let n = o.colours.len();
    let design = match (o.ids.len(), o.pages) {
        (0 | 1, _) => "This design has",
        (_, true) => "These pages have",
        (_, false) => "These files have",
    };
    if o.steps < n {
        format!(
            "{design} {n} colours. A project has at most 9 steps, so the closest colours share one. Split it?"
        )
    } else {
        format!("{design} {n} colours. Make one step per colour?")
    }
}

/// The hover card of a colour of the offer.
pub fn colour_card((name, colour, shapes): &(String, Option<[u8; 3]>, usize)) -> String {
    let name = crate::ui::groups::kept(name);
    let shapes = if *shapes == 1 {
        "1 shape".to_string()
    } else {
        format!("{shapes} shapes")
    };
    match colour {
        Some(c) => format!("{name}, {}: {shapes}.", to_hex(*c)),
        None => format!("{name}: {shapes}."),
    }
}

/// What left the report with its objects while the card keeps an offer:
/// an Undo brings the objects back, and this with them.
#[derive(Debug, Clone, Default)]
struct Parked {
    ids: Vec<u64>,
    beside_ids: Vec<u64>,
    found: Vec<Issue>,
}

/// Moves what is no longer `alive` from `list` to `parked`, and what is
/// again back.
fn park<T>(list: &mut Vec<T>, parked: &mut Vec<T>, alive: impl Fn(&T) -> bool) {
    list.append(parked);
    let (here, gone) = std::mem::take(list).into_iter().partition(alive);
    *list = here;
    *parked = gone;
}

/// The import report of the last import, until it is dismissed or every
/// issue is gone.
#[derive(Debug, Clone)]
pub struct ImportCard {
    pub doc_id: u64,
    /// The kinds of hint switched off in the settings: kept, not shown.
    pub off: Vec<flatcraft_engine::report::Code>,
    /// The card's heading: "Import report", "Reload report" or "Parts
    /// that fall out", what the card is about.
    pub header: String,
    /// "Imported 'logo'" or "Imported 3 files".
    pub title: String,
    /// The imported objects.
    pub ids: Vec<u64>,
    pub shapes: usize,
    /// What the import found in the files; `document.check` cannot see
    /// it again, so it stays while its objects exist.
    pub found: Vec<Issue>,
    /// The geometry checks, run again whenever the document changed.
    pub issues: Vec<Issue>,
    /// The new objects overlap another visible object (or the frame of an
    /// Auto-arrange group that arranges around others) or stick out of
    /// the cutting area: the card offers [`BESIDE`]. Worked out in
    /// [`ImportCard::refresh`].
    pub beside: bool,
    /// Only the size of the job counts and not its place, so [`BESIDE`] is
    /// about the design alone.
    pub anywhere: bool,
    /// Why [`BESIDE`] is dimmed (no free spot), `None` when it can run.
    pub beside_blocked: Option<&'static str>,
    /// The objects the import added, which [`BESIDE`] moves (`ids` also
    /// gets the objects a reload read again); empty for a card that does
    /// not offer it (a reload's or a hint's).
    beside_ids: Vec<u64>,
    /// What [`BESIDE`] sends as `ids`: the new objects, and for new
    /// objects that make up a whole Auto-arrange group, that group. A new
    /// object that joined a group with other objects is left out: the
    /// group places it.
    pub beside_send: Vec<u64>,
    /// [`ImportCard::beside`] is worked out; until then a card with no
    /// issues does not show.
    decided: bool,
    /// [`ImportCard::beside`] is not worked out for the last checks yet
    /// (a new object's shape may still be on the worker).
    beside_stale: bool,
    /// The earlier cuts it was worked out with.
    earlier: Option<Arc<ByObject>>,
    /// The job input the checks ran on.
    key: Option<JobInput>,
    /// The checks ran again after the document changed and found parts
    /// that fall out: their "Add bridges" fix is the last one known until
    /// a whole check on a worker gives it again ([`ImportCard::take_fixes`]).
    pub wants_fixes: bool,
    /// The colours of the design, when it could have a step for each.
    pub colours: Option<ColourOffer>,
    /// [`ImportCard::colours`] fits the document as it is now
    /// ([`ImportCard::look_at_offer`]).
    offered: bool,
    /// The project has room for the offer; [`ColourOffer::steps`] is what a
    /// split makes at the revision in [`Self::steps_at`].
    room: bool,
    /// The document's revision the steps of the offer were worked out for.
    steps_at: Option<u64>,
    /// The objects the title is about, when the card also has the issues of
    /// an earlier import.
    titled: Option<Vec<u64>>,
    /// Why [`SPLIT_BUTTON`] is dimmed, `None` when it can run.
    pub split_blocked: Option<String>,
    parked: Parked,
}

impl ImportCard {
    /// The card of an `object.import` result, or `None` when there is
    /// nothing to report. The card of an import also waits for
    /// [`ImportCard::refresh`] to tell whether the new objects need
    /// [`BESIDE`], so a clean import gets a card too (it shows only when
    /// they do).
    pub fn from_result(doc_id: u64, title: String, result: &Value) -> Option<Self> {
        let report: Report = serde_json::from_value(result["report"].clone()).ok()?;
        // The objects an import added ("imported" or "id"), not the ones a
        // reload read again or a hint names.
        let offers_beside = result.get("imported").is_some()
            || ["reloaded", "ids"].iter().all(|k| result.get(*k).is_none());
        let ids: Vec<u64> = match result
            .get("imported")
            .or_else(|| result.get("reloaded"))
            .or_else(|| result.get("ids"))
        {
            Some(list) => list
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_u64)
                .collect(),
            None => result["id"].as_u64().into_iter().collect(),
        };
        let beside_ids = if offers_beside {
            ids.clone()
        } else {
            Vec::new()
        };
        let colours = ColourOffer::from_result(result, &ids);
        let (found, issues) = report
            .issues
            .into_iter()
            .filter(|i: &Issue| !i.hidden)
            .partition(|i: &Issue| i.code.import_only());
        let card = Self {
            doc_id,
            off: Vec::new(),
            header: "Import report".into(),
            title,
            ids,
            shapes: report.shapes,
            found,
            issues,
            beside: false,
            anywhere: false,
            beside_blocked: None,
            decided: beside_ids.is_empty(),
            beside_ids,
            beside_send: Vec::new(),
            beside_stale: false,
            earlier: None,
            key: None,
            wants_fixes: false,
            offered: colours.is_some(),
            room: true,
            steps_at: None,
            titled: None,
            colours,
            split_blocked: None,
            parked: Parked::default(),
        };
        (!card.is_empty()).then_some(card)
    }

    /// This card, with its issues, also offering [`BESIDE`] for the
    /// objects of `newer` (a later import into the same document that
    /// found nothing to report), so that import does not hide these
    /// issues. The offer of a step per colour is the newer one's, and comes
    /// with its title.
    pub fn with_beside_of(mut self, newer: ImportCard) -> Self {
        for id in &newer.ids {
            if !self.ids.contains(id) {
                self.ids.push(*id);
            }
        }
        self.beside_ids = newer.beside_ids;
        self.beside = false;
        self.beside_send.clear();
        self.decided = self.beside_ids.is_empty();
        self.beside_stale = false;
        if newer.colours.is_some() {
            self.title = newer.title;
            self.shapes = newer.shapes;
            self.titled = Some(newer.ids);
        }
        self.colours = newer.colours;
        self.offered = newer.offered;
        self.room = newer.room;
        self.steps_at = None;
        self.split_blocked = newer.split_blocked;
        self.parked = Parked::default();
        self.key = None;
        self
    }

    /// The card with another heading.
    pub fn with_header(mut self, header: &str) -> Self {
        self.header = header.into();
        self
    }

    /// Every issue, the most severe first (stable within a severity, the
    /// file's own issues first), so what blocks the cut is never below the
    /// fold.
    pub fn all(&self) -> Vec<&Issue> {
        by_severity(
            self.found
                .iter()
                .chain(&self.issues)
                .filter(|i| !super::inspector::hide::is_off(&self.off, i)),
        )
    }

    /// Takes the report of a reload or relink: what the old files had is
    /// forgotten for the objects read again, and what their new files have
    /// is added; the geometry checks run again.
    pub fn reloaded(&mut self, ids: &[u64], result: &Value) {
        self.found
            .retain(|i| !i.object_ids.iter().all(|id| ids.contains(id)));
        if let Ok(r) = serde_json::from_value::<Report>(result["report"].clone()) {
            self.found
                .extend(r.issues.into_iter().filter(|i| i.code.import_only()));
        }
        for id in ids {
            if !self.ids.contains(id) {
                self.ids.push(*id);
            }
        }
        self.key = None;
    }

    /// Nothing to report: no issue, no offer of a step per colour, and
    /// [`BESIDE`] is not needed (once that is known). A card whose offer
    /// does not fit right now is not empty: an Undo brings it back.
    pub fn is_empty(&self) -> bool {
        self.colours.is_none()
            && self.found.is_empty()
            && self.issues.is_empty()
            && !self.beside
            && self.decided
    }

    /// Whether the card has anything to show now: an issue, [`BESIDE`] or
    /// the offer of a step per colour.
    pub fn shows(&self) -> bool {
        !self.all().is_empty() || self.beside || self.offer().is_some()
    }

    /// Whether the checks have to run: not for a card that only waits for
    /// an Undo to bring its offer back.
    pub fn wants_check(&self) -> bool {
        self.shows() || !self.decided
    }

    /// The offer of a step per colour, while it fits the document.
    pub fn offer(&self) -> Option<&ColourOffer> {
        self.colours.as_ref().filter(|_| self.offered && self.room)
    }

    /// Looks whether the offer still fits the document of `snap`, on every
    /// frame and before the card is drawn, so a click never splits a
    /// design that is gone or has other colours now.
    pub fn look_at_offer(&mut self, snap: &Snapshot) {
        if snap.doc_id != self.doc_id {
            return;
        }
        let Some(offer) = &self.colours else { return };
        let fits = offer.fits(snap);
        if fits && !self.offered {
            // Back after an Undo: the checks run again on its objects.
            self.key = None;
        }
        self.offered = fits;
        self.split_blocked = if snap.busy {
            Some(super::long::BUSY_CARD.to_string())
        } else if snap
            .objects
            .iter()
            .any(|o| o.shapes_pending && offer.ids.contains(&o.id))
        {
            // Nobody knows yet whether the colours are still the same.
            Some(super::inside::EDIT_READING.to_string())
        } else {
            super::inside::split_by_colour_why(snap, &offer.ids)
        };
    }

    /// Whether [`Self::take_steps`] has to look at the document of `snap`:
    /// the offer fits, its button can run and the document changed.
    pub fn wants_steps(&self, snap: &Snapshot) -> bool {
        snap.doc_id == self.doc_id
            && self.offered
            && self.split_blocked.is_none()
            && self.steps_at != Some(snap.doc_rev)
    }

    /// Works out how many steps a split makes in `doc` at `revision`, so
    /// the question stays true when steps come and go. Without room there
    /// is no offer.
    pub fn take_steps(&mut self, doc: &flatcraft_core::document::Document, revision: u64) {
        let Some(offer) = &mut self.colours else {
            return;
        };
        let ids: Vec<ObjectId> = offer.ids.iter().map(|id| ObjectId(*id)).collect();
        let colours: Vec<_> = offer.colours.iter().map(|(_, c, n)| (*c, *n)).collect();
        let steps = flatcraft_engine::colours::steps_now(doc, &ids, &colours);
        if steps.is_some() && !self.room {
            self.key = None;
        }
        self.room = steps.is_some();
        self.steps_at = Some(revision);
        if let Some(steps) = steps {
            offer.steps = steps;
        }
    }

    /// Takes the fixes of the parts that fall out from `issues`, a whole
    /// check of the document as it is now (see [`ImportCard::wants_fixes`]).
    pub fn take_fixes(&mut self, issues: &[Issue]) {
        let floating = report::Code::FloatingIslands;
        for i in self.issues.iter_mut().filter(|i| i.code == floating) {
            if let Some(now) = issues
                .iter()
                .find(|n| n.code == floating && n.object_ids == i.object_ids)
            {
                i.fixes = now.fixes.clone();
            }
        }
    }

    /// Runs the geometry checks again when the snapshot's job input
    /// changed (a fix ran, an object moved, undo), so a line that is fixed
    /// goes away. Objects that are gone leave the report.
    pub fn refresh(&mut self, snap: &Snapshot) {
        self.look_at_offer(snap);
        if snap.doc_id != self.doc_id {
            return;
        }
        let Some(Ok(input)) = &snap.job_input else {
            return;
        };
        if self.key.as_ref() != Some(input) {
            // Only on the document's cached cut geometry: a frame never
            // builds it. Until the plan's worker has filled the cache, the
            // last check stays. With the geometry ready the check is cheap
            // enough for a frame: 0.7 ms on the dense-trace benchmark (196
            // traced shapes) and 0.2 ms on the test sheet, best of five,
            // measured in the final review. It runs only when the job
            // input changed.
            if input.cut_geometry_if_ready().is_none() {
                return;
            }
            let alive = |id: &u64| snap.objects.iter().any(|o| o.id == *id);
            let known = |i: &Issue| i.object_ids.iter().any(alive);
            park(&mut self.ids, &mut self.parked.ids, alive);
            park(&mut self.beside_ids, &mut self.parked.beside_ids, alive);
            park(&mut self.found, &mut self.parked.found, known);
            if self.colours.is_none() {
                self.parked = Parked::default();
            }
            let ids: Vec<flatcraft_core::document::ObjectId> = self
                .ids
                .iter()
                .map(|i| flatcraft_core::document::ObjectId(*i))
                .collect();
            // Without the "Add bridges" fix, which reads the waste of the
            // whole cut: the fix the card had stays until a check on a
            // worker gives it again.
            let mut report = report::check_light(input, Some(&ids));
            // A hint the person hid in the project shows nowhere.
            report.issues.retain(|i| !i.hidden);
            let floating = report::Code::FloatingIslands;
            for i in report.issues.iter_mut().filter(|i| i.code == floating) {
                if let Some(was) = self
                    .issues
                    .iter()
                    .find(|w| w.code == floating && w.object_ids == i.object_ids)
                {
                    i.fixes = was.fixes.clone();
                }
            }
            self.wants_fixes |=
                self.key.is_some() && report.issues.iter().any(|i| i.code == floating);
            self.shapes = match &self.titled {
                Some(ids) => {
                    let ids: Vec<ObjectId> = ids.iter().map(|id| ObjectId(*id)).collect();
                    report::check_light(input, Some(&ids)).shapes
                }
                None => report.shapes,
            };
            self.issues = report.issues;
            self.key = Some(input.clone());
            self.beside_stale = true;
        }
        // Ticked jobs are no part of the design.
        let earlier = snap.earlier.by_object();
        if earlier.map(Arc::as_ptr) != self.earlier.as_ref().map(Arc::as_ptr) {
            self.earlier = earlier.cloned();
            self.beside_stale = true;
        }
        if !self.beside_stale {
            return;
        }
        if self.beside || !self.beside_ids.is_empty() {
            let (send, leaves) = beside_candidates(&snap.tree, &self.beside_ids);
            let view = if send.is_empty() {
                Some(None)
            } else {
                beside_view(snap, &leaves)
            };
            // A new object's shape is still being built on the worker:
            // wait for it, however long it takes. The checks above do not
            // run again meanwhile, only this look at the boxes.
            let Some(beside) = view else {
                return;
            };
            self.beside_send = send;
            self.anywhere = snap.on_roll.is_some();
            self.beside = beside.as_ref().is_some_and(|(b, area)| {
                // Beside the roll is as good as on it.
                let anywhere = kurbo::Rect::new(-1e9, -1e9, 1e9, 1e9);
                b.needed(if self.anywhere { anywhere } else { *area })
            });
            self.beside_blocked = match &beside {
                Some((b, area)) if self.beside => b
                    .shift(*area, snap.object_distance_mm)
                    .is_none()
                    .then_some(NO_ROOM),
                _ => None,
            };
            self.decided = true;
        }
        self.beside_stale = false;
    }
}

/// The report of the files read again by a reload or relink (`result`) in
/// the document `doc_id`: it goes into the card that shows, else into a
/// card of its own. A card that waits unseen, for an Undo to bring its offer
/// back, gives way only when there is something to report.
pub fn read_again(card: &mut Option<ImportCard>, doc_id: u64, reloaded: &[u64], result: &Value) {
    let waits = match card {
        Some(c) if c.doc_id == doc_id && c.wants_check() => {
            c.reloaded(reloaded, result);
            if c.is_empty() {
                *card = None;
            }
            return;
        }
        Some(c) => c.doc_id == doc_id,
        None => false,
    };
    if reloaded.is_empty() {
        return;
    }
    let title = if reloaded.len() == 1 {
        "Reloaded 1 object".to_string()
    } else {
        format!("Reloaded {} objects", reloaded.len())
    };
    let new =
        ImportCard::from_result(doc_id, title, result).map(|c| c.with_header("Reload report"));
    if new.is_some() || !waits {
        *card = new;
    }
}

/// What [`BESIDE`] may move of the new objects `ids`: the ids it sends
/// and the objects that move. An object in an Auto-arrange group is the
/// group's: a group made of new objects only moves as a whole (by its
/// id), and an object that joined a group with others is left out, as
/// `object.place_beside` refuses it.
fn beside_candidates(tree: &flatcraft_core::nodes::Tree, ids: &[u64]) -> (Vec<u64>, Vec<u64>) {
    let new: BTreeSet<u64> = ids.iter().copied().collect();
    let (mut send, mut leaves) = (Vec::new(), Vec::new());
    for id in ids {
        let Some(g) = tree.auto_of(ObjectId(*id)) else {
            send.push(*id);
            leaves.push(*id);
            continue;
        };
        let group: Vec<u64> = tree.leaves_of(g).iter().map(|l| l.0).collect();
        if !send.contains(&g.0) && group.iter().all(|l| new.contains(l)) {
            send.push(g.0);
            leaves.extend(group);
        }
    }
    (send, leaves)
}

/// What Place beside sees when the objects `ids` move, and the cutting
/// area, as `object.place_beside` builds it (`placement::beside_boxes`).
/// `None` while the shape of one of them is still being built (its box
/// may be missing or old); one without a box when its shape is built
/// counts as none, as the engine counts it. `Some(None)` without a cutting area.
fn beside_view(snap: &Snapshot, ids: &[u64]) -> Option<Option<(placement::Beside, kurbo::Rect)>> {
    let mut moving: BTreeSet<u64> = ids.iter().copied().collect();
    // Given an outline, its sources move; an outline whose sources all
    // move follows them.
    for id in ids {
        if let Some(sources) = snap.links.by_outline.get(id) {
            moving.extend(sources.iter().copied());
        }
    }
    let follows: Vec<u64> = snap
        .links
        .by_outline
        .iter()
        .filter(|(_, sources)| !sources.is_empty() && sources.iter().all(|s| moving.contains(s)))
        .map(|(outline, _)| *outline)
        .collect();
    moving.extend(follows);
    let earlier = snap.earlier.by_object();
    if earlier.is_some() {
        // A bridge follows the objects it holds: it is not in their way.
        let held = |b: &flatcraft_core::bridge::Bridge| {
            !b.hosts.is_empty() && b.hosts.iter().all(|h| moving.contains(&h.0))
        };
        let bridges = snap
            .objects
            .iter()
            .filter(|o| o.bridge.as_ref().is_some_and(held));
        let bridges: Vec<u64> = bridges.map(|o| o.id).collect();
        moving.extend(bridges);
    }
    let mut objects = Vec::with_capacity(snap.objects.len());
    for o in &snap.objects {
        let b = o.arrange_bounds();
        if o.visible && o.shapes_pending && moving.contains(&o.id) {
            return None;
        }
        objects.push((ObjectId(o.id), o.visible, b));
    }
    let Some(area) = snap.placement_area() else {
        return Some(None);
    };
    let moving: Vec<ObjectId> = moving.into_iter().map(ObjectId).collect();
    let mut beside = placement::beside_boxes(&snap.tree, &objects, &moving);
    if let Some(earlier) = earlier {
        let ids: Vec<ObjectId> = ids.iter().map(|id| ObjectId(*id)).collect();
        earlier.beside(&mut beside, &ids);
    }
    Some(Some((beside, area)))
}

/// What a fix's button runs: exactly the fix's registry command with its
/// arguments, the same an agent runs. `None` when the command is unknown.
pub fn fix_action(doc_id: u64, fix: &report::Fix) -> Option<Action> {
    // The registry's own id: a fix names a real command.
    let command = flatcraft_engine::registry::get(&fix.command)?;
    Some(Action::run(doc_id, command.id(), fix.args.clone()))
}

/// Issues, the most severe first, keeping their order within a severity.
pub fn by_severity<'a>(issues: impl Iterator<Item = &'a Issue>) -> Vec<&'a Issue> {
    let mut v: Vec<&Issue> = issues.collect();
    v.sort_by_key(|i| std::cmp::Reverse(i.severity));
    v
}

/// The colour of a severity.
pub fn severity_colour(s: Severity, t: &Tokens) -> egui::Color32 {
    match s {
        Severity::Error => t.danger,
        Severity::Warning => t.warn,
        Severity::Info => t.text_dim,
    }
}

/// The issues one under the other: a dot in the severity's colour, the
/// message (its card says what to do), then a button per fix and "Show
/// me". An issue without a fix shows its hint instead. Returns true when
/// a button was clicked.
pub fn issue_list(
    ui: &mut Ui,
    issues: &[&Issue],
    doc_id: u64,
    t: &Tokens,
    show_me: bool,
    actions: &mut Vec<Action>,
) -> bool {
    issue_rows(ui, issues, doc_id, t, show_me, actions).0
}

/// [`issue_list`], and the screen rect of each line.
fn issue_rows(
    ui: &mut Ui,
    issues: &[&Issue],
    doc_id: u64,
    t: &Tokens,
    show_me: bool,
    actions: &mut Vec<Action>,
) -> (bool, Vec<egui::Rect>) {
    let mut clicked = false;
    let mut rows = Vec::with_capacity(issues.len());
    for (n, issue) in issues.iter().enumerate() {
        if n > 0 {
            ui.add_space(metrics::SPACE_4);
        }
        let row = ui.horizontal_top(|ui| {
            let (dot, _) = ui.allocate_exact_size(
                egui::vec2(
                    metrics::MARKER_W,
                    metrics::line_height(ui, &metrics::body()),
                ),
                egui::Sense::hover(),
            );
            ui.painter()
                .circle_filled(dot.center(), 3.5, severity_colour(issue.severity, t));
            ui.vertical(|ui| {
                let r = ui.add(egui::Label::new(issue.message.as_str()).wrap());
                card(
                    &r,
                    issue.code.title(),
                    &by_sentence(&issue.hint),
                    None,
                    false,
                );
                if issue.fixes.is_empty() {
                    ui.add(
                        egui::Label::new(RichText::new(issue.hint.as_str()).color(t.text_dim))
                            .wrap(),
                    );
                }
                let wants_show = show_me && !issue.object_ids.is_empty();
                // Parts that fall out can be bridged by hand on the card,
                // also before the worker found the fix.
                let auto = issue.code == report::Code::FloatingIslands;
                if issue.fixes.is_empty() && !wants_show && !auto {
                    return;
                }
                ui.horizontal_wrapped(|ui| {
                    for fix in &issue.fixes {
                        let Some(action) = fix_action(doc_id, fix) else {
                            continue;
                        };
                        let r = ui.button(fix.label.as_str());
                        card(&r, &fix.label, &by_sentence(&fix.description), None, false);
                        if r.clicked() {
                            actions.push(action);
                            clicked = true;
                        }
                    }
                    if auto {
                        let r = ui.button(AUTO_BRIDGES);
                        card(
                            &r,
                            AUTO_BRIDGES,
                            super::bridge_tool::HINT_AUTO_BRIDGES_CARD,
                            None,
                            false,
                        );
                        if r.clicked() {
                            actions.push(Action::OpenAutoBridges {
                                doc_id,
                                ids: issue.object_ids.clone(),
                            });
                            clicked = true;
                        }
                    }
                    if wants_show {
                        let r = ui.button("Show me");
                        card(&r, "Show me", SHOW_ME_HINT, None, false);
                        if r.clicked() {
                            actions.push(Action::ShowMe {
                                doc_id,
                                ids: issue.object_ids.clone(),
                            });
                            clicked = true;
                        }
                    }
                });
            });
        });
        rows.push(row.response.rect);
    }
    (clicked, rows)
}

/// The question whether every colour gets its own step: the lead, the
/// colours with their names, and the button.
fn colour_offer(
    ui: &mut Ui,
    doc_id: u64,
    offer: &ColourOffer,
    blocked: Option<&str>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    ui.label(colours_lead(offer));
    ui.add_space(metrics::SPACE_4);
    let (named, others) = offer.colours.split_at(offer.colours.len().min(MAX_NAMED));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(metrics::SPACE_12, metrics::SPACE_4);
        for c in named {
            let r = colour_name(ui, &c.0, &c.0, Some(c.1), t);
            card(&r, &c.0, &colour_card(c), None, false);
        }
        if !others.is_empty() {
            let names: Vec<&str> = others.iter().map(|(name, ..)| name.as_str()).collect();
            let more = if others.len() == 1 {
                "1 more colour".to_string()
            } else {
                format!("{} more colours", others.len())
            };
            let names = names.join(", ");
            let sign = format!("+{}", others.len());
            let r = colour_name(ui, &sign, &format!("{more}: {names}"), None, t);
            card(
                &r,
                &more,
                &crate::ui::groups::kept(&format!("{names}.")),
                None,
                false,
            );
        }
    });
    ui.add_space(metrics::SPACE_4);
    let r = ui.add_enabled(blocked.is_none(), egui::Button::new(SPLIT_BUTTON));
    card(&r, SPLIT_BUTTON, SPLIT_BUTTON_CARD, blocked, false);
    if r.clicked() {
        actions.push(super::tools::split_by_colour_action(doc_id, &offer.ids));
    }
    ui.add_space(metrics::SPACE_8);
}

/// `name` as one piece that never breaks over two lines, behind a swatch
/// of `swatch` when there is one: a square of the colour, or a ring with a
/// slash for no single colour. A screen reader says `spoken`.
fn colour_name(
    ui: &mut Ui,
    name: &str,
    spoken: &str,
    swatch: Option<Option<[u8; 3]>>,
    t: &Tokens,
) -> egui::Response {
    let text = ui
        .painter()
        .layout_no_wrap(name.to_string(), metrics::body(), t.text);
    let slot = match swatch {
        Some(_) => metrics::MARKER_W + metrics::SPACE_4,
        None => 0.0,
    };
    let (rect, r) = ui.allocate_exact_size(
        egui::vec2(slot + text.size().x, text.size().y),
        egui::Sense::hover(),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, spoken));
    let p = ui.painter();
    let side = metrics::MARKER_W;
    let edge = egui::Stroke::new(metrics::HAIRLINE, t.field_border);
    let at = egui::Rect::from_center_size(
        rect.left_center() + egui::vec2(side / 2.0, 0.0),
        egui::Vec2::splat(side),
    );
    match swatch {
        Some(Some([red, green, blue])) => {
            let fill = egui::Color32::from_rgb(red, green, blue);
            p.rect(at, 0.0, fill, edge, egui::StrokeKind::Inside);
        }
        Some(None) => {
            let ring = egui::Stroke::new(metrics::HAIRLINE, t.text_dim);
            let radius = (side - metrics::HAIRLINE) / 2.0;
            let d = radius * std::f32::consts::FRAC_1_SQRT_2;
            p.circle_stroke(at.center(), radius, ring);
            p.line_segment(
                [
                    at.center() + egui::vec2(-d, d),
                    at.center() + egui::vec2(d, -d),
                ],
                ring,
            );
        }
        None => {}
    }
    p.galley(rect.min + egui::vec2(slot, 0.0), text, t.text);
    r
}

/// The import report card at the top right of the Layout canvas. Returns
/// false when it was dismissed, and the rect it took (notices go below).
pub fn import_card(
    ui: &mut Ui,
    canvas: egui::Rect,
    c: &ImportCard,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> (bool, egui::Rect) {
    let mut keep = true;
    let worst = c
        .all()
        .iter()
        .map(|i| i.severity)
        .max()
        .unwrap_or(Severity::Info);
    let width = CARD_WIDTH
        .min(canvas.width() - 2.0 * metrics::SPACE_8)
        .max(120.0);
    let max = egui::Rect::from_min_size(
        egui::pos2(
            canvas.right() - width - metrics::SPACE_8,
            canvas.top() + super::canvas::RULER + metrics::SPACE_8,
        ),
        egui::vec2(width, canvas.height() * 0.7),
    );
    let shown = ui.scope_builder(egui::UiBuilder::new().max_rect(max), |ui| {
        egui::Frame::new()
            .fill(t.surface)
            .stroke(egui::Stroke::new(1.0, severity_colour(worst, t)))
            .corner_radius(t.radius)
            .inner_margin(metrics::SPACE_8)
            .show(ui, |ui| {
                ui.set_width(width - 2.0 * metrics::SPACE_8);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&c.header).font(metrics::heading()));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let r = ui.button("Dismiss");
                        card(&r, "Dismiss", DISMISS_HINT, None, false);
                        if r.clicked() {
                            keep = false;
                        }
                    });
                });
                let shapes = if c.shapes == 1 {
                    "1 shape".to_string()
                } else {
                    format!("{} shapes", c.shapes)
                };
                let clean = c.all().is_empty();
                let beside_lead = match (c.beside_ids.len() == 1, c.anywhere) {
                    (true, false) => BESIDE_LEAD_ONE,
                    (true, true) => BESIDE_LEAD_ONE_ROLL,
                    (false, false) => BESIDE_LEAD,
                    (false, true) => BESIDE_LEAD_ROLL,
                };
                let beside_card = if c.anywhere {
                    BESIDE_CARD_ROLL
                } else {
                    BESIDE_CARD
                };
                let mut title = format!("{}: {shapes}.", c.title);
                if worst == Severity::Error {
                    title.push_str(" Houston, we have a problem.");
                } else if !clean {
                    title.push_str(" A few things to know before you cut.");
                } else if c.offer().is_none() {
                    title.push(' ');
                    title.push_str(beside_lead);
                }
                ui.label(RichText::new(title).color(t.text_dim));
                ui.add_space(metrics::SPACE_4);
                if let Some(offer) = c.offer() {
                    colour_offer(ui, c.doc_id, offer, c.split_blocked.as_deref(), t, actions);
                    // What its button is about stands right above it.
                    if clean && c.beside {
                        ui.label(RichText::new(beside_lead).color(t.text_dim));
                        ui.add_space(metrics::SPACE_4);
                    }
                }
                if c.beside {
                    let r = ui.add_enabled(c.beside_blocked.is_none(), egui::Button::new(BESIDE));
                    card(&r, BESIDE, beside_card, c.beside_blocked, false);
                    if r.clicked() {
                        actions.push(Action::run(
                            c.doc_id,
                            "object.place_beside",
                            json!({ "ids": c.beside_send }),
                        ));
                    }
                    ui.add_space(metrics::SPACE_4);
                }
                // A solid bar that shows whenever more lines are below,
                // not a floating one that shows only on hover.
                ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                // Room for the "N more below" line under the list.
                let more_h = ui.text_style_height(&egui::TextStyle::Body) + metrics::SPACE_4;
                let jump_id = egui::Id::unique("flatcraft-report-scroll-down");
                let jump: Option<f32> = ui.ctx().data_mut(|d| d.remove_temp(jump_id));
                let mut area = egui::ScrollArea::vertical()
                    .max_height((ui.available_height() - more_h).max(40.0))
                    .scroll_bar_visibility(
                        egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded,
                    );
                if let Some(offset) = jump {
                    area = area.vertical_scroll_offset(offset);
                }
                let out = area.show(ui, |ui| {
                    issue_rows(ui, &c.all(), c.doc_id, t, true, actions).1
                });
                let hidden = hidden_below(&out.inner, out.inner_rect);
                if hidden > 0 {
                    let text = if hidden == 1 {
                        "1 more below".to_string()
                    } else {
                        format!("{hidden} more below")
                    };
                    let r = ui.add(
                        egui::Label::new(RichText::new(text).color(t.text_dim))
                            .sense(egui::Sense::click()),
                    );
                    card(&r, "More below", MORE_HINT, None, false);
                    if r.clicked() {
                        let down = out.state.clamped_offset().y + out.inner_rect.height();
                        ui.ctx().data_mut(|d| d.insert_temp(jump_id, down));
                        ui.ctx().request_repaint();
                    }
                }
            });
    });
    (keep, shown.response.rect)
}

/// The title of the Prepare workspace's card for these issues.
pub fn nothing_title(nothing_to_cut: bool) -> &'static str {
    if nothing_to_cut {
        "Nothing to send"
    } else {
        "Houston, we have a problem"
    }
}

/// Why the job cannot be cut, in the Prepare workspace's stage panel: every
/// reason with its fixes.
pub fn reasons_box(
    ui: &mut Ui,
    issues: &[Issue],
    nothing_to_cut: bool,
    doc_id: u64,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    egui::Frame::new()
        .fill(t.danger.gamma_multiply(0.12))
        .stroke(egui::Stroke::new(1.0, t.danger))
        .corner_radius(t.radius)
        .inner_margin(metrics::SPACE_8)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(nothing_title(nothing_to_cut)).font(metrics::section_title()));
            let lead = if nothing_to_cut {
                "The knife is ready, but nothing is in its way. Here is why:"
            } else {
                "This is what stops the cut:"
            };
            ui.label(RichText::new(lead).color(t.text_dim));
            ui.add_space(metrics::SPACE_4);
            issue_list(ui, &by_severity(issues.iter()), doc_id, t, true, actions);
        });
}
