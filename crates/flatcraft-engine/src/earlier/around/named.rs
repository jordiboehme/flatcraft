//! The earlier cuts an agent names in `around`, for one call: they take the
//! place of the person's ticks for what the call places, and nothing of it is
//! stored. The check before the cut goes on by the ticks.
//!
//! Which sheets the call is about is asked under the session lock ([`Asked`]),
//! the outlines are read without it ([`Asked::read`]), and the call takes what
//! was read ([`Named`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use flatcraft_core::document::{Document, StepId};
use serde_json::{Value, json};

use super::{Around, Found, Known, NoGo, OnSheet, UNREAD, bridges_beside, needed, sheets_of_picks};
use crate::cut_list::sheet::Pick;
use crate::cutlog::CutEntry;
use crate::destination::Destination;
use crate::earlier::{ANOTHER_SHEET, DELETED, Look, OnMat, SheetKey, entry_of, reason};
use crate::mirror::MirrorFacts;
use crate::session::{CommandError, CutLogKey, DocState, Session};

/// How many jobs that could be named an error lists.
const MOST_NAMES: usize = 20;

/// What `around` names, before anything is read.
#[derive(Debug)]
pub(crate) struct Asked {
    ids: Vec<String>,
    /// The sheets the call is about, each once.
    looks: Vec<Look>,
    /// Why there is no such sheet, as [`crate::earlier::key`] says it.
    why_not: Option<String>,
    /// The names of the machines by their id, for the reasons.
    machines: BTreeMap<String, String>,
}

impl Asked {
    /// For what is placed in the design `st`: the sheets of all its steps.
    pub(crate) fn of_design(s: &Session, st: &DocState, ids: Vec<String>) -> Self {
        let to = s.destination(st.id()).map_err(reason);
        match to.and_then(|to| OnMat::of(to, &st.document.job)) {
            Ok(at) => {
                let keys = needed(&st.document).map(|step| at.key(&st.document, step));
                Self::of(s, keys, None, ids)
            }
            Err(why) => Self::of(s, [], Some(why), ids),
        }
    }

    /// For designs of the cut list that are cut together.
    pub(crate) fn of_picks(s: &Session, picks: &[Pick], ids: Vec<String>) -> Self {
        let (keys, why_not) = sheets_of_picks(s, picks);
        Self::of(s, keys, why_not, ids)
    }

    fn of(
        s: &Session,
        keys: impl IntoIterator<Item = SheetKey>,
        why_not: Option<String>,
        ids: Vec<String>,
    ) -> Self {
        let mut own = Self {
            ids: Vec::new(),
            looks: Vec::new(),
            why_not,
            machines: BTreeMap::new(),
        };
        for id in ids {
            if !own.ids.contains(&id) {
                own.ids.push(id);
            }
        }
        for key in keys {
            if own.looks.iter().all(|look| look.key != key) {
                own.looks.push(Look::at(s, key));
            }
        }
        let names = s.machines.list.iter();
        own.machines = names.map(|m| (m.id.0.clone(), m.name.clone())).collect();
        own
    }

    /// Reads the outlines of the named jobs. Refused when one of them cannot be
    /// used on any of the sheets. Slow: never on the UI thread or under the
    /// session lock.
    pub(crate) fn read(mut self) -> Result<Named, CommandError> {
        let distance_mm = self.looks.first().map(|look| look.sheet.distance_mm);
        if !self.ids.is_empty() {
            let Some(first) = self.looks.first() else {
                let why = self.why_not.unwrap_or_default();
                return Err(CommandError::Refused(format!(
                    "No earlier cut can be named in around here. {why}"
                )));
            };
            let log = Arc::clone(&first.with_archives(&self.ids).log);
            for look in &mut self.looks {
                look.log = Arc::clone(&log);
            }
        }
        let mut fits: Vec<Vec<String>> = vec![Vec::new(); self.looks.len()];
        let mut jobs = Vec::new();
        for id in &self.ids {
            let mut name = None;
            for (look, fits) in self.looks.iter().zip(&mut fits) {
                let offer = look.ticked_offer(id);
                if self.why_no_cut(id).is_none() && offer.usable.is_ok() {
                    fits.push(id.clone());
                    name.get_or_insert(offer.name);
                }
            }
            let name = name.ok_or_else(|| self.refusal(id))?;
            jobs.push((id.clone(), name));
        }
        let sheets = self.looks.iter().zip(fits).map(|(look, jobs)| {
            let known = Known {
                key: look.key.clone(),
                ghosts: look.ghosts_of(&jobs),
                jobs,
                colour: look.sheet.colour,
                log: CutLogKey::default(),
            };
            Arc::new(known)
        });
        let sheets: Vec<_> = sheets.collect();
        // Gone between the two looks at it.
        if let Some(why) = sheets.iter().find_map(|k| k.ghosts.missing.first()) {
            return Err(CommandError::Refused(format!("{NOT_AROUND} {why}")));
        }
        Ok(Named {
            distance_mm,
            jobs,
            sheets,
        })
    }

    /// The entry of `id` in the cut log or an archive.
    fn entry(&self, id: &str) -> Option<&CutEntry> {
        self.looks.first()?.log.get(entry_of(id))
    }

    /// Why nothing of the job `id` can lie on a sheet: no plotter got it.
    fn why_no_cut(&self, id: &str) -> Option<&'static str> {
        let entry = self.entry(id)?;
        (entry.reached_plotter() != Some(true))
            .then_some("I do not know that a plotter cut anything of it.")
    }

    /// Why the job `id` cannot be named, or that there is none with that id.
    fn refusal(&self, id: &str) -> CommandError {
        let Some(look) = self.looks.first() else {
            return CommandError::Refused(NOT_AROUND.into());
        };
        let Some(entry) = self.entry(id) else {
            return match look.log.removed.contains(entry_of(id)) {
                true => {
                    let name = look.name(entry_of(id));
                    CommandError::Refused(format!("{NOT_AROUND} {name} ({id}): {DELETED}"))
                }
                false => self.unknown(id),
            };
        };
        let here = |material: &str| self.looks.iter().any(|l| l.key.material_id == material);
        let why = if entry.machine_id.as_ref() != Some(&look.key.machine) {
            let id = entry.machine_id.as_ref().map(|id| &id.0);
            let now = id.and_then(|id| self.machines.get(id));
            match now.or(entry.machine.as_ref()) {
                Some(name) => format!("It was cut on another machine ({name})."),
                None => "It was cut on another machine.".to_string(),
            }
        } else if entry.mat_id != look.key.mat_id {
            format!("It was cut on another mat ({}).", entry.mat)
        } else if !entry.steps.iter().any(|s| here(&s.material_id)) {
            format!("It was cut from another material ({}).", entry.material)
        } else if let Some(why) = self.why_no_cut(id) {
            why.to_string()
        } else {
            // The reason that says most: a file that is gone is gone for all.
            let mut whys = self
                .looks
                .iter()
                .filter_map(|l| l.ticked_offer(id).usable.err());
            match whys.find(|why| why != ANOTHER_SHEET) {
                Some(why) => why,
                None => "No sheet of it has this material and colour.".to_string(),
            }
        };
        let name = &entry.document;
        CommandError::Refused(format!(
            "{NOT_AROUND} {name} ({id}): {why} earlier.get names the jobs that can be used."
        ))
    }

    /// Nobody knows the job `id`: the error has those that would do.
    fn unknown(&self, id: &str) -> CommandError {
        let mut names: Vec<(String, String)> = Vec::new();
        for offer in self.looks.iter().flat_map(Look::offers) {
            if offer.usable.is_ok() && names.iter().all(|(id, _)| *id != offer.id) {
                names.push((offer.id, offer.name));
            }
        }
        let more = names.len().saturating_sub(MOST_NAMES);
        let listed = names.iter().take(MOST_NAMES);
        let listed: Vec<String> = listed.map(|(id, name)| format!("{id} ({name})")).collect();
        let works = match (listed.is_empty(), more) {
            (true, _) => "No earlier cut can be named here: I know of none on this machine, mat and material.".to_string(),
            (false, 0) => format!("These can be named: {}.", listed.join(", ")),
            (false, more) => format!(
                "These can be named: {} and {more} more, see earlier.get.",
                listed.join(", ")
            ),
        };
        CommandError::NotFound(format!(
            "There is no earlier cut with the id '{id}'. {works}"
        ))
    }
}

const NOT_AROUND: &str = "This job cannot be used in around, so nothing was done.";

/// The jobs named in one call, with what was read of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Named {
    /// `None` where there is no sheet to ask about.
    distance_mm: Option<f64>,
    /// The id and the name of each.
    jobs: Vec<(String, String)>,
    /// Every sheet the call is about.
    sheets: Vec<Arc<Known>>,
}

impl Named {
    /// What a command that places objects of the design `st` keeps clear of:
    /// the jobs `around` names in this call, else the ticked ones. Refused
    /// when that was not read.
    pub(crate) fn or_ticked(
        around: Option<&[String]>,
        s: &Session,
        st: &DocState,
    ) -> Result<Around, CommandError> {
        match (around, &s.earlier_call) {
            (None, _) => Around::of(s, st).ready(),
            (Some([]), _) => Ok(Around::default()),
            (Some(_), Some(named)) => named.of_design(s, st).ready(),
            (Some(_), None) => Err(CommandError::Refused(UNREAD.into())),
        }
    }

    fn of_design(&self, s: &Session, st: &DocState) -> Around {
        let doc = &st.document;
        let Ok(to) = s.destination(st.id()) else {
            return self.nowhere();
        };
        let mut around = self.on(doc, to);
        if !around.sheets.is_empty() {
            let knife = crate::commands::knife_for(&s.profiles, &doc.job.plotter_id);
            around.beside_mm = bridges_beside(doc, knife);
        }
        around
    }

    /// On the sheets of `doc` when it goes to `to`.
    fn on(&self, doc: &Document, to: Destination) -> Around {
        let Ok(at) = OnMat::of(to, &doc.job) else {
            return self.nowhere();
        };
        let steps = needed(doc).map(|step| (step.id, at.key(doc, step)));
        self.over(steps)
    }

    /// Without a mat no sheet is known: the design went to a roll since the
    /// call read the jobs it names.
    fn nowhere(&self) -> Around {
        Around {
            unread: !self.jobs.is_empty(),
            ..Around::default()
        }
    }

    fn over(&self, steps: impl Iterator<Item = (StepId, SheetKey)>) -> Around {
        let mut around = Around {
            distance_mm: self.distance_mm.unwrap_or_default(),
            ..Around::default()
        };
        for (step, key) in steps {
            // A sheet the call did not know of: the design was changed since.
            let Some(known) = self.sheets.iter().find(|k| k.key == key) else {
                around.unread |= !self.jobs.is_empty();
                continue;
            };
            if known.jobs.is_empty() {
                continue;
            }
            let there = around.sheets.iter().position(|k| k.key == key);
            let i = there.unwrap_or_else(|| {
                around.sheets.push(Arc::clone(known));
                around.sheets.len() - 1
            });
            around.of.insert(step, i);
        }
        around
    }

    /// Where the warm-up cuts of a job of `doc` on `to` may not go.
    pub(crate) fn no_go(&self, doc: &Document, to: Destination) -> NoGo {
        self.on(doc, to).no_go()
    }

    /// What they take on the sheet of designs that are cut together.
    pub(crate) fn on_sheet(&self) -> OnSheet {
        let mut own = OnSheet {
            distance_mm: self.distance_mm.unwrap_or_default(),
            ..OnSheet::NOTHING
        };
        for known in &self.sheets {
            own.take(&known.key, &known.ghosts);
        }
        own
    }

    /// The `around` of a command's answer: what it went around.
    pub(crate) fn answer(&self) -> Value {
        let jobs = self.jobs.iter();
        let jobs: Vec<Value> = jobs
            .map(|(id, name)| json!({ "id": id, "name": name }))
            .collect();
        json!({ "distance_mm": self.distance_mm, "jobs": jobs })
    }

    /// [`Self::answer`] with how the design `st` lies to them now.
    pub(crate) fn answer_in(&self, s: &Session, st: &DocState) -> Value {
        let doc = &st.document;
        let knife = crate::commands::knife_for(&s.profiles, &doc.job.plotter_id);
        let facts = MirrorFacts::from_session(doc, s);
        let with = (&s.outlines, knife);
        let found: Found = self.of_design(s, st).found(doc, &facts, with);
        let said = found.answer();
        let mut answer = self.answer();
        answer["too_near"] = said["too_near"].clone();
        answer["warnings"] = said["warnings"].clone();
        answer
    }
}
