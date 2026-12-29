//! One job from the packed designs.
//!
//! The sheet becomes the only document of a private session, and from there
//! it is a send like any other ([`crate::jobs::send`]): the same checks and
//! refusals, the same plan, the same queue. The job belongs to no open
//! project and to no file; it keeps the names and numbers of its designs
//! ([`crate::jobs::FrozenJob::designs`]).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use flatcraft_core::document::{Document, Mirror};
use serde_json::Value;

use super::sheet::{CHANGED, Sheet};
use super::ticks::Row;
use super::{CutDesign, fits, lock, store};
use crate::earlier::around::Named;
use crate::job::{MAX_NAME_LEN, display_name};
use crate::jobs::Joined;
use crate::jobs::draft::Draft;
use crate::jobs::send::{self, Click};
use crate::jobs::{FrozenJob, JobId};
use crate::machines::MachineId;
use crate::session::{CommandError, DocState, Origin, Session, UnlockedHook};
use crate::unlocked;

/// Why a sheet without a piece is not cut.
pub const NOTHING_FITS: &str = "None of the ticked designs fits, so there is nothing to cut.";

/// Why nothing is made of a sheet with the design `name`, whose file is gone.
pub fn gone_text(name: &str) -> String {
    format!(
        "{name} is not on the cut list any more: another FlatCraft took it off, or its file is gone. Nothing was sent."
    )
}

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
/// ([`send::prepared_reply`]). `still` is asked last, as in [`cut_now`], and
/// has to be quick. Call it without the session lock.
pub fn queue(
    session: &Mutex<Session>,
    sheet: &Sheet,
    designs: Vec<CutDesign>,
    machine: &MachineId,
    origin: Origin,
    still: impl FnOnce(&Session) -> Result<(), CommandError>,
) -> Result<JobId, CommandError> {
    let (click, hook) = click(session, sheet, designs, machine, (origin, None), false)?;
    click.queue_preparing_after(hook, || held_while(session, still))
}

/// [`queue`] as `job.send` does it: the job is planned first, so what the
/// planning refuses is the error and nothing is queued. The reply is that of
/// `job.send` ([`send::Ready::send`]), also for a job that fails on a machine
/// that is waited for. `still` is asked last, under the session lock that is
/// held until the job is queued. Its warm-up cut also goes around `around`, the
/// jobs an agent named. Slow: call it without the session lock.
pub(crate) fn cut_now(
    session: &Mutex<Session>,
    sheet: &Sheet,
    designs: Vec<CutDesign>,
    machine: &MachineId,
    origin: Origin,
    around: Option<Arc<Named>>,
    still: impl FnOnce(&Session) -> Result<(), CommandError>,
) -> Result<Value, CommandError> {
    let (click, hook) = click(session, sheet, designs, machine, (origin, around), false)?;
    let ready = unlocked::compute("job.send", hook, || click.freeze(None))?;
    let sent = ready.send_after(|| held_while(session, still))?;
    Ok(sent.value)
}

/// The session, held, when `still` agrees.
fn held_while(
    session: &Mutex<Session>,
    still: impl FnOnce(&Session) -> Result<(), CommandError>,
) -> Result<MutexGuard<'_, Session>, CommandError> {
    let mut s = session.lock().unwrap_or_else(PoisonError::into_inner);
    // A job that just ended may be ticked as an earlier cut.
    s.follow_machines();
    still(&s).map(|()| s)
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
    let (click, hook) = click(session, sheet, designs, machine, (origin, None), true)?;
    let ready = unlocked::compute("job.save_file", hook, || click.freeze(None))?;
    Ok(ready.into_job())
}

/// The job of [`queue`] before it is planned, only to look at: what it cuts
/// and where. What Send refuses at the click is refused here in the same
/// words, but for the open question how to mirror, which is asked at the
/// click: until then the job shows the right way round. `s` is a private
/// session ([`super::fits::apart`]). Call it without the session lock.
pub fn draft(s: &Session, sheet: &Sheet) -> Result<Draft, CommandError> {
    unnamed(s, sheet)?.draft()
}

/// The job of [`queue`] as it would be planned right now, only to look at:
/// it goes nowhere. It refuses what [`draft`] refuses and what only the
/// planning finds. Its designs have no names. Slow: call it without the
/// session lock.
pub fn look(s: &Session, sheet: &Sheet) -> Result<FrozenJob, CommandError> {
    Ok(unnamed(s, sheet)?.freeze(None)?.into_job())
}

/// [`look`] that gives up soon after `stop` is set; `None` when it was.
pub fn look_until(
    s: &Session,
    sheet: &Sheet,
    stop: &Arc<AtomicBool>,
) -> Option<Result<FrozenJob, CommandError>> {
    let seen = flatcraft_path::stop::until(stop, || look(s, sheet));
    (!stop.load(Ordering::Relaxed)).then_some(seen)
}

/// The send of `sheet` from the private session `s`, without the names of its
/// designs.
fn unnamed(s: &Session, sheet: &Sheet) -> Result<Click, CommandError> {
    let Some(machine) = sheet
        .first
        .machine
        .as_ref()
        .filter(|_| !sheet.placed.is_empty())
    else {
        return Err(CommandError::Refused(NOTHING_FITS.into()));
    };
    let mut document = sheet.document.clone();
    if fits::asks_mirror(s, &sheet.first) {
        document.job.mirror = Some(Mirror::Off);
    }
    let own = s.for_sheet(document, machine);
    let doc_id = own.doc().id();
    let click = send::click(&own, doc_id, None, None, None, Origin::User)?;
    let designs = (sheet.placed.iter())
        .map(|(_, count)| CutDesign {
            entry: None,
            name: String::new(),
            count: *count,
        })
        .collect();
    let warnings = sheet.warnings.clone();
    Ok(click.of_designs(Joined { designs, warnings }))
}

/// Opens `sheet`, as [`Sheet::for_layout`] gives it, in a new project that is
/// active and not saved yet; its id. The cut list stays as it is. The window
/// picks the machine of the sheet for it: no command of the engine picks.
pub fn open_in_layout(s: &mut Session, sheet: Document) -> u64 {
    let mut doc = DocState::new(sheet);
    doc.dirty = true;
    let id = doc.id();
    s.docs.push(doc);
    s.active = s.docs.len() - 1;
    id
}

fn click(
    session: &Mutex<Session>,
    sheet: &Sheet,
    designs: Vec<CutDesign>,
    machine: &MachineId,
    (origin, around): (Origin, Option<Arc<Named>>),
    for_file: bool,
) -> Result<(Click, Option<UnlockedHook>), CommandError> {
    let on_sheet = designs.len() == sheet.placed.len()
        && (designs.iter().zip(&sheet.placed)).all(|(d, (row, count))| {
            let entry = match row {
                Row::Entry(id) => Some(&id.0),
                Row::Recent(_) => None,
            };
            d.count == *count && d.entry.as_ref() == entry
        });
    if !on_sheet || sheet.first.machine.as_ref() != Some(machine) {
        return Err(CommandError::Failed(
            "internal: these are not the designs of the sheet".into(),
        ));
    }
    if designs.is_empty() {
        return Err(CommandError::Refused(NOTHING_FITS.into()));
    }

    // Another FlatCraft may have taken one off that this session still has.
    let config_dir = lock(session).config_dir.clone();
    for (d, (row, _)) in designs.iter().zip(&sheet.placed) {
        if let Row::Entry(id) = row
            && store::is_gone(&config_dir, id)
        {
            return Err(CommandError::Refused(gone_text(&d.name)));
        }
    }

    let document = sheet.document.clone();
    let (own, hook) = {
        let mut s = session.lock().unwrap_or_else(PoisonError::into_inner);
        unlocked::begin(&mut s, origin);
        let mut own = s.for_sheet(document, machine);
        own.earlier_call = around;
        (own, s.unlocked_hook.clone())
    };
    if own.machines.get(machine).is_none() {
        return Err(send::unknown_machine(&machine.0));
    }
    // The job goes where the sheet's preset leads, as from a project with
    // this machine picked. Naming the machine would take its own preset,
    // and a design on an own File Output preset was compared with that one.
    let doc_id = own.doc().id();
    let to = own.destination(doc_id)?.machine;
    if to.is_none_or(|m| m.id != *machine) {
        sheet.still_as_compared(&own)?;
        return Err(CommandError::Refused(CHANGED.into()));
    }
    let name = Some(job_name(&designs));
    let click = match for_file {
        true => send::click_for_file(&own, doc_id, None, name, None, origin),
        false => send::click(&own, doc_id, None, name, None, origin),
    }?;
    // After the refusals of Send, which say more. The job is planned with
    // the presets, materials, machines and settings of this session. Only
    // the cut log is read again then: a cut rated in that moment can still
    // change values nobody typed.
    sheet.still_as_compared(&own)?;
    let warnings = sheet.warnings.clone();
    Ok((click.of_designs(Joined { designs, warnings }), hook))
}
