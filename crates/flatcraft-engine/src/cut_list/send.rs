//! One job from the packed designs.
//!
//! The sheet becomes the only document of a private session, and from there
//! it is a send like any other ([`crate::jobs::send`]): the same checks and
//! refusals, the same plan, the same queue. The job belongs to no open
//! project and to no file; it keeps the names and numbers of its designs
//! ([`crate::jobs::FrozenJob::designs`]).

use std::sync::{Mutex, PoisonError};

use super::CutDesign;
use super::fits;
use super::sheet::Sheet;
use crate::job::{MAX_NAME_LEN, display_name};
use crate::jobs::send::{self, Click};
use crate::jobs::{FrozenJob, JobId};
use crate::machines::MachineId;
use crate::session::{CommandError, Origin, Session, UnlockedHook};
use crate::unlocked;

const NOTHING_FITS: &str = "None of the ticked designs fits, so there is nothing to cut.";

const CHANGED: &str = "Something these designs are cut with changed while they were packed, so nothing was sent. Cut them together again.";

/// The name of the job of `designs`: "Rocket", "Rocket x 4" or
/// "Rocket + 2 more". A long name of a design is cut, not what follows it.
pub fn job_name(designs: &[CutDesign]) -> String {
    let (name, end) = match designs {
        [] => return String::new(),
        [one] if one.count == 1 => (&one.name, String::new()),
        [one] => (&one.name, format!(" x {}", one.count)),
        [first, more @ ..] => (&first.name, format!(" + {} more", more.len())),
    };
    let room = MAX_NAME_LEN.saturating_sub(end.chars().count());
    let name: String = display_name(name).chars().take(room).collect();
    name + &end
}

/// Queues `sheet` as one job on `machine` and returns its id at once; it is
/// planned on a thread of its own. `designs` are those of [`Sheet::placed`],
/// in that order and with those numbers.
///
/// What Send refuses at the click is refused here, and nothing is queued.
/// What it finds while it plans fails the job, in the same words
/// ([`send::prepared_reply`]). Call it without the session lock.
pub fn queue(
    session: &Mutex<Session>,
    sheet: &Sheet,
    designs: Vec<CutDesign>,
    machine: &MachineId,
    origin: Origin,
) -> Result<JobId, CommandError> {
    let (click, _) = click(session, sheet, designs, machine, origin, false)?;
    Ok(click.queue_preparing())
}

/// The job of [`queue`] for [`crate::save_file::save`], planned but not
/// queued. Slow: call it without the session lock.
pub fn freeze_for_file(
    session: &Mutex<Session>,
    sheet: &Sheet,
    designs: Vec<CutDesign>,
    machine: &MachineId,
    origin: Origin,
) -> Result<FrozenJob, CommandError> {
    let (click, hook) = click(session, sheet, designs, machine, origin, true)?;
    let ready = unlocked::compute("job.save_file", hook, || click.freeze(None))?;
    Ok(ready.into_job())
}

fn click(
    session: &Mutex<Session>,
    sheet: &Sheet,
    designs: Vec<CutDesign>,
    machine: &MachineId,
    origin: Origin,
    for_file: bool,
) -> Result<(Click, Option<UnlockedHook>), CommandError> {
    let on_sheet = designs.len() == sheet.placed.len()
        && (designs.iter().zip(&sheet.placed)).all(|(d, (id, count))| {
            d.count == *count && d.entry.as_ref().is_none_or(|entry| *entry == id.0)
        });
    let (lead, compared) = &sheet.compared;
    if !on_sheet || lead.machine.as_ref() != Some(machine) {
        return Err(CommandError::Failed(
            "internal: these are not the designs of the sheet".into(),
        ));
    }
    if designs.is_empty() {
        return Err(CommandError::Refused(NOTHING_FITS.into()));
    }

    let document = sheet.document.clone();
    let (own, hook) = {
        let mut s = session.lock().unwrap_or_else(PoisonError::into_inner);
        unlocked::begin(&mut s, origin);
        (s.for_sheet(document, machine), s.unlocked_hook.clone())
    };
    if own.machines.get(machine).is_none() {
        return Err(send::unknown_machine(&machine.0));
    }
    let as_compared = || match fits::facts(&own, lead) {
        Err(why) => Err(CommandError::Refused(why)),
        Ok(now) if fits::differs(compared, &now).is_some() => {
            Err(CommandError::Refused(CHANGED.into()))
        }
        Ok(_) => Ok(()),
    };
    // The job goes where the sheet's preset leads, as from a project with
    // this machine picked. Naming the machine would take its own preset,
    // and a design on an own File Output preset was compared with that one.
    let doc_id = own.doc().id();
    let to = own.destination(doc_id)?.machine;
    if to.is_none_or(|m| m.id != *machine) {
        as_compared()?;
        return Err(CommandError::Refused(CHANGED.into()));
    }
    let name = Some(job_name(&designs));
    let click = match for_file {
        true => send::click_for_file(&own, doc_id, None, name, None, origin),
        false => send::click(&own, doc_id, None, name, None, origin),
    }?;
    // After the refusals of Send, which say more. The job is planned on
    // what this session holds now, so nothing can change after it.
    as_compared()?;
    Ok((click.of_designs(designs, sheet.warnings.clone()), hook))
}
