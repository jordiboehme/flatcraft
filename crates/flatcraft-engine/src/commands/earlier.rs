//! What was cut on the sheet on the mat before, for agents. They read it and
//! change nothing of it: only the person switches it on and ticks jobs. For one
//! call an agent names jobs itself, in `around` of the commands that place
//! ([`named_in`]).

use std::sync::{Arc, Mutex, PoisonError};

use serde::Deserialize;
use serde_json::{Value, json};

use super::shapes::round3;
use super::{command, cut_list};
use crate::cut_list::sheet::Pick;
use crate::cut_list::{fits, store};
use crate::cutlog::JobEnd;
use crate::earlier::around::sheets_of_picks;
use crate::earlier::{self, Look, Offer, SheetKey};
use crate::machines::MachineId;
use crate::session::{CommandError, Origin, Session};
use crate::unlocked::{begin, compute};

pub(crate) const GET: &str = "earlier.get";

/// The earlier cuts that a call of the command `id` names in `params`; `None`
/// when it names none, not even an empty list, or takes none. For the
/// commands that place objects of a design.
pub(crate) fn named_in(id: &str, params: &Value) -> Option<Vec<String>> {
    matches!(id, "arrange.auto" | "object.place_beside")
        .then(|| params.get("around"))
        .flatten()
        .and_then(|around| serde_json::from_value(around.clone()).ok())
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetParams {
    /// Look at the sheets of this design of the cut list (its id, see cut_list.get). Default: the sheets of the active document.
    pub cut_list_id: Option<String>,
}

/// Runs `earlier.get`. Call it without the session lock.
pub(crate) fn execute(
    session: &Mutex<Session>,
    params: Value,
    origin: Origin,
) -> Result<Value, CommandError> {
    cut_list::told(session, super::parse(params)?, origin, get)
}

fn get(session: &Mutex<Session>, p: GetParams, origin: Origin) -> Result<Value, CommandError> {
    let (own, entry, hook) = {
        let mut s = session.lock().unwrap_or_else(PoisonError::into_inner);
        begin(&mut s, origin);
        let entry = match &p.cut_list_id {
            Some(id) => Some(cut_list::find(&s, id)?),
            None => None,
        };
        let own = match entry {
            Some(_) => fits::apart(&s),
            None => s.scratch_of(s.active),
        };
        (own, entry, s.unlocked_hook.clone())
    };
    compute(GET, hook, || {
        let (keys, cannot, machine) = match entry {
            None => {
                let machine = own
                    .destination(own.doc().id())
                    .ok()
                    .and_then(|to| to.machine);
                let (keys, why) = match earlier::sheets(&own) {
                    Ok(keys) => (keys, None),
                    Err(why) => (Vec::new(), Some(why)),
                };
                (keys, why, machine.map(|m| m.id))
            }
            Some(entry) => {
                let machine = entry.machine.clone();
                let design = store::design(&own.config_dir, &entry.id)
                    .map_err(|e| CommandError::Failed(fits::reason(e)))?;
                let pick = Pick {
                    entry,
                    design: Arc::new(design),
                    count: 1,
                    recent: false,
                };
                let (keys, why) = sheets_of_picks(&own, &[pick]);
                (keys, why, machine)
            }
        };
        Ok(shown(&own, &keys, cannot, machine))
    })
}

/// The answer for the sheets `keys` of `machine`, or why there are none. Reads
/// the outlines.
fn shown(
    s: &Session,
    keys: &[SheetKey],
    cannot: Option<String>,
    machine: Option<MachineId>,
) -> Value {
    let machine = machine.and_then(|id| s.machines.get(&id));
    let set = machine.map(|m| &m.remembered.earlier);
    let mat_id = keys.first().map(|key| key.mat_id.as_str());
    let mat = machine.zip(mat_id).and_then(|(m, id)| {
        let plotter = s.profiles.plotter(&m.profile_id).ok()?;
        let media = plotter.media.iter().find(|media| media.id == id)?;
        Some(media.name.clone())
    });
    let sheets: Vec<Value> = keys.iter().map(|key| sheet_json(s, key)).collect();
    json!({
        "machine_id": machine.map(|m| &m.id),
        "machine": machine.map(|m| &m.name),
        "mat_id": mat_id,
        "mat": mat,
        "on": !keys.is_empty() && set.is_some_and(|e| e.on),
        "distance_mm": set.map(|e| e.distance_mm.unwrap_or(s.prefs.object_distance())),
        "cannot": cannot,
        "sheets": sheets,
    })
}

fn sheet_json(s: &Session, key: &SheetKey) -> Value {
    let look = Look::at(s, key.clone());
    let material = s.materials.data.material_ref(&key.material_id);
    let material = material.map(|m| m.display_name());
    let jobs: Vec<Value> = look.offers().iter().map(job_json).collect();
    json!({
        "material_id": key.material_id,
        "material": material,
        "material_colour": key.colour.map(flatcraft_core::colour::to_hex),
        "ticked": look.sheet.jobs,
        "note": (look.sheet.on && look.sheet.moved).then_some(earlier::MOVED),
        "jobs": jobs,
    })
}

fn job_json(offer: &Offer) -> Value {
    let ended = match &offer.end {
        end if end.is_unknown() => "unknown",
        JobEnd::Done => "done",
        JobEnd::Failed { .. } => "failed",
        JobEnd::Stopped => "stopped",
        JobEnd::CancelledAtPlotter => "cancelled_at_plotter",
    };
    let date = Some(&offer.date).filter(|date| !date.is_empty());
    json!({
        "id": offer.id,
        "name": offer.name,
        "date": date,
        "ended": ended,
        "size_mm": offer.size_mm.map(|size| size.map(round3)),
        "outline": offer.usable.is_ok(),
        "why": offer.usable.as_ref().err(),
    })
}

fn run_get(s: &mut Session, p: GetParams, origin: Origin) -> Result<Value, CommandError> {
    cut_list::under_lock(s, p, origin, get)
}

command!(
    EarlierGet,
    id: "earlier.get",
    title: "Earlier cuts",
    mutates: false,
    params: GetParams,
    run: run_get,
    description: "Which earlier jobs may still be cut into the sheet on the mat, so a new job can go beside them: the person leaves the vinyl on the mat and cuts the next design next to the last one. FlatCraft cannot see the mat. It only knows the jobs of its journal that were cut on the same machine, mat and material, and which of them the person ticked. This only reads: only the person switches earlier cuts on, sets the distance and ticks jobs, in the window. Ask the person which of the jobs are on the sheet, then name those in around of arrange.auto, object.place_beside or cut_list.cut_together. It is for mats and a plotter on USB. Returns {machine_id, machine (its name), mat_id, mat (its name), on (whether the person switched it on for this machine: then new objects keep clear of the ticked jobs on their own), distance_mm (the least distance to an earlier cut, set by the person for this machine; it counts for around too), cannot (null, or why there is no sheet to ask about, for example a roll or a file: then sheets is empty), sheets: [{material_id, material (its name), material_colour (\"#RRGGBB\", or null when no colour is set: then jobs of every colour are listed), ticked: [job id], note (null, or that the ticks do not count any more because the mat was lined up again), jobs: [{id, name, date (when it ended, RFC 3339 UTC, or null when nobody knows), ended (done, failed, stopped, cancelled_at_plotter, or unknown when FlatCraft was closed while it was cut: also a job that was stopped has cut something), size_mm: [width, height] (of all it cut on this sheet, null without an outline), outline (whether it is known where it cut; only such a job can be named in around), why (null, or why it is not known, also when it was cut before the mat was lined up)}] (newest first)}] (one for each material and colour the design is cut from, that of the active step first)}. Jobs from before FlatCraft kept outlines have none.",
);
