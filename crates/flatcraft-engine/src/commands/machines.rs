//! The machines, for agents. Machines are the person's: no command adds
//! or removes one. An agent may only set the folder a file machine saves
//! into (`machines.set_folder`), with a folder the person gave it.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{NoParams, command};
use crate::devices::PlotterPick;
use crate::machines::{self, EjectReason, MachineId, MachineKind, SaveTo};
use crate::session::{CommandError, Origin, Session};
use flatcraft_device::link::Found;

/// The name of a machine kind: usb, file, export or test.
pub fn kind_name(kind: MachineKind) -> &'static str {
    match kind {
        MachineKind::Usb => "usb",
        MachineKind::File => "file",
        MachineKind::Export => "export",
        MachineKind::Test => "test",
    }
}

/// `machines.list`'s folder of a machine that remembers one but has none
/// yet.
pub const NO_FOLDER_YET: &str = "no folder yet";

/// `machines.list`'s `plotter` of a USB machine that another FlatCraft
/// process (a window, or another agent's server) is sending to.
pub const SENDING_ELSEWHERE_WORD: &str = "sending elsewhere";

/// What `machines.list` says about a USB machine.
struct UsbView {
    pick: Result<Found, PlotterPick>,
    needs_reset: bool,
    /// The Eject mark: unload the mat before the next job.
    eject: Option<EjectReason>,
    /// Another FlatCraft process is sending to it: its mark is that job's
    /// own.
    elsewhere: bool,
    tested: bool,
}

fn run_list(s: &mut Session, _: NoParams, _: Origin) -> Result<Value, CommandError> {
    let jobs = s.jobs.jobs();
    // A session without the window never polls, so a USB machine is listed
    // against a listing that is at most `LISTING_FRESH` old: the watch's
    // own, or one taken now (one USB enumeration, no open, no write). A
    // listing advances the reset watch (away and back) and never clears a
    // mark. A failed listing leaves the last one in place.
    if s.machines.list.iter().any(|m| {
        s.profiles
            .plotter(&m.profile_id)
            .is_ok_and(|p| machines::kind(&p) == MachineKind::Usb)
    }) {
        let finder = {
            let watch = crate::devices::lock(&s.devices);
            (!watch.listing_is_fresh()).then(|| watch.finder())
        };
        if let Some(finder) = finder {
            let listing = finder.try_find();
            crate::devices::lock(&s.devices).take_listing(listing);
        }
    }
    // The runner and another FlatCraft save the reset marks in the file
    // only, so the marks come from there; the session's copy is the
    // fallback when the file cannot be read.
    let on_disk = machines::Machines::read(&s.config_dir).ok();
    let mut list = Vec::new();
    for m in &s.machines.list {
        let profile = s.profiles.plotter(&m.profile_id).ok();
        let kind = profile.as_ref().map(machines::kind);
        // The test machine is the developer's: hidden without the
        // developer preference.
        if kind == Some(MachineKind::Test) && !s.prefs.developer {
            continue;
        }
        let saves = matches!(kind, Some(MachineKind::File | MachineKind::Export));
        // The window's rule (`shows_reset`): while a job of the machine is
        // being sent, the mark on disk is the job's own safety net.
        let sending = s.jobs.sending_on(&m.id);
        let usb = match (&profile, kind) {
            (Some(p), Some(MachineKind::Usb)) => {
                let pick = crate::devices::lock(&s.devices).plotter_for(m, p);
                let saved = on_disk.as_ref().and_then(|d| d.get(&m.id)).unwrap_or(m);
                // A job being sent keeps a mark of its own on disk (a reset
                // mark, or "end not seen" once its end went out): no mark
                // to report while it runs, here or in another process. The
                // window's `Plug::of` follows the same rule.
                let elsewhere = saved.has_mark()
                    && !sending
                    && crate::locks::sending_elsewhere(&s.config_dir, &m.id);
                let shown = !sending && !elsewhere;
                Some(UsbView {
                    pick,
                    needs_reset: saved.needs_reset && shown,
                    eject: saved.eject.filter(|_| shown),
                    elsewhere,
                    tested: p.tested,
                })
            }
            _ => None,
        };
        let ready = match (kind, &usb) {
            (Some(MachineKind::File | MachineKind::Export), _) => machines::save_folder(m).is_ok(),
            (Some(MachineKind::Test), _) => true,
            (_, Some(u)) => u.pick.is_ok() && !u.needs_reset && u.eject.is_none() && !u.elsewhere,
            // An unknown profile cannot run.
            _ => false,
        };
        let usb_field = |pick: fn(&UsbView) -> Value| usb.as_ref().map_or(Value::Null, pick);
        let (save_mode, folder) = match (&m.saving(), saves) {
            (_, false) => (Value::Null, Value::Null),
            (SaveTo::Ask, true) => (json!("ask"), Value::Null),
            (SaveTo::Remember(None), true) => (json!("remember"), json!(NO_FOLDER_YET)),
            (SaveTo::Remember(Some(p)), true) => {
                (json!("remember"), json!(p.display().to_string()))
            }
        };
        let queue = jobs
            .iter()
            .filter(|j| j.machine == m.id && j.state.is_active())
            .count();
        list.push(json!({
            "tools": tools_json(s, m),
            "blade_known": s.blade_known(m),
            "id": m.id,
            "name": m.name,
            "kind": kind.map_or("unknown", kind_name),
            "profile_id": m.profile_id,
            "ready": ready,
            "connected": usb_field(|u| json!(u.pick.is_ok())),
            "plotter": usb_field(|u| match u.pick {
                _ if u.elsewhere => json!(SENDING_ELSEWHERE_WORD),
                Ok(_) => Value::Null,
                Err(PlotterPick::NotConnected) => json!("not found"),
                Err(PlotterPick::SeveralConnected) => json!("several"),
                Err(PlotterPick::WrongSerial) => json!("other serial"),
            }),
            "needs_reset": usb_field(|u| json!(u.needs_reset)),
            "eject": usb_field(|u| json!(u.eject)),
            "tested": usb_field(|u| json!(u.tested)),
            "save_mode": save_mode,
            "folder": folder,
            "queue": queue,
        }));
    }
    let mut reply = json!({ "machines": list });
    if let Some(problem) = s.machines_problem() {
        reply["file_problem"] = json!(problem.for_agent());
    }
    Ok(reply)
}

/// The `tools` of a machine in `machines.list`.
fn tools_json(s: &Session, m: &machines::Machine) -> Vec<Value> {
    let is_in = m.holds().and_then(|t| t.id);
    let unpicked = m.blade_tool().map(|t| t.id.as_str());
    (m.tools.iter())
        .map(|t| {
            let mut row = json!({
                "id": t.id,
                "kind": t.kind,
                "name": t.name,
                "angle_deg": t.angle_deg,
                "offset_mm": t.offset_mm,
                "numbered_cap": t.is_blade().then(|| s.has_numbered_cap(m, t)),
                "speed": t.speed,
                "force": t.force,
                "in_machine": is_in.as_deref().is_some_and(|id| id == t.id),
                "for_unpicked_step": unpicked == Some(t.id.as_str()),
            });
            if !t.is_known() {
                row["note"] = json!(if t.needs_newer() {
                    "This tool needs a newer FlatCraft."
                } else {
                    "This tool is damaged in the machines file."
                });
            }
            row
        })
        .collect()
}

command!(
    MachinesList,
    id: "machines.list",
    title: "Machines",
    mutates: false,
    params: NoParams,
    run: run_list,
    description: "The machines jobs are sent to (job.send machine_id). The person adds and removes machines in the window; an agent may only set the folder of a file machine that remembers its folder (machines.set_folder). An agent cannot change a machine's plotter preset; the person picks it in Machines. Returns {machines: [{id, name, kind (usb: a plotter over USB; file: plotter commands written to a file; export: an SVG or DXF file for other cutting software; test: the developer's test machine, listed only while the developer preference is on; unknown: its plotter preset is missing), profile_id (its plotter preset, see profiles.get), ready (a job sent now can run without anything else from you. A file or export machine: its remembered folder exists, and it has no start check. The test machine: always. A USB plotter: it is connected, does not need a reset, has no Eject mark and no other FlatCraft is sending to it, and its start check still comes first. A USB send can still be refused when the plotter is busy with another job or needs a reset. job.send then says why), connected (usb: the plotter FlatCraft would send to was found, by a listing at most 2 seconds old; null for the others), plotter (usb: why connected is false, or why a connected plotter is not ready: \"not found\" (not plugged in or not switched on), \"several\" (several plotters of the model, and the machine has no saved serial: the person picks one in Machines), \"other serial\" (only another plotter of the model is there), \"sending elsewhere\" (another FlatCraft window or another agent is sending a job to it right now: wait until that job ends); null when it was found and for the others), needs_reset (usb: a write to the plotter failed or broke off, so it may hold half a command, and FlatCraft sends nothing more to that plotter until the person has switched it off and on and said so in the window. An agent cannot clear this and cannot point the machine at another plotter; only the person can. null for the others), eject (usb: the Eject mark, null when there is none: end_not_seen (the plotter had the whole job, but FlatCraft never saw it finish), cancelled_at_plotter (someone cancelled the job on the touchscreen) or stopped_before_home (a job was stopped before the plotter got all of it). Press Eject on the plotter and load the mat again before the next job; the start check asks, and jobs.start confirms it when the person allowed agents to start jobs. needs_reset wins over it: switch the plotter off and on first. null for the others), tested (usb: false means the plotter model says \"Untested\": nobody has cut with it yet, so suggest a test cut first; true: it was tested on hardware; null for the others), save_mode (file and export machines: \"remember\", it saves into the folder used last, or \"ask\", it asks where to save each file; null for the others), folder (file and export machines that remember: the folder, which may no longer exist, or \"no folder yet\"; null otherwise; set one the person gave you with machines.set_folder), queue (its jobs that are not finished), tools (the blades and pens of the machine; empty while it has one blade and no pen of its own, and nothing is to pick then. Only the person adds, changes and removes them, in the window; an agent picks one for a step with steps.set tool_id): [{id, kind (blade or pen; any other is from a newer FlatCraft and is never used), name, angle_deg (a blade's angle, null when nobody said it), offset_mm (a blade's own offset, null: it uses that of the plotter preset; null for a pen), numbered_cap (true: the blade has a cap with numbers that sets how deep it cuts, so a step takes a blade_setting for it; false: it has none; null for a pen), speed, force (a pen's; null for a blade, whose values come from the material), in_machine (true: FlatCraft takes this one to be in the machine now), for_unpicked_step (true on one blade: a blade step without a picked tool cuts with it, unless its material was cut well with another blade here: uses_tool_id in steps.list says which one a step takes. The start check asks for that blade when another tool is in), note (only on a tool that cannot be used: why)}], blade_known (false: FlatCraft steers the blade of this plotter itself, and nobody set the offset of the blade that is in: it is not said which blade it is, or only its angle is known (angle_deg in tools) and another offset belongs to that. With the wrong value small circles do not close. Tell the person: they pick the blade in Machines, and \"Show all hints\" in Settings brings the question back when they put it away. You cannot answer for them. true: they said it; null: there is nothing to ask on this machine, like on every Silhouette)}]}. While the file with the machines cannot be read, the reply also has file_problem (text): why, and which machines these are instead. Tell the person.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetFolderParams {
    /// The machine (an id from machines.list). Only File Output and export machines save files.
    pub machine_id: String,
    /// The folder to save into from now on: an absolute path the person gave you.
    pub folder: PathBuf,
    /// Make the folder (with its missing parent folders) when it does not exist. Only set it when the person agreed to create it. Default: false.
    #[serde(default)]
    pub create_folder: bool,
}

/// Refusal of `machines.set_folder` on an "Always ask" machine.
pub const ALWAYS_ASKS: &str =
    "This machine asks where to save each file. The person chose that in Machines.";

/// Refusal of a folder that is not there.
pub fn folder_does_not_exist(dir: &std::path::Path) -> String {
    format!(
        "The folder {} does not exist. Run machines.set_folder again with create_folder: true if the person agreed to create it.",
        dir.display()
    )
}

fn run_set_folder(s: &mut Session, p: SetFolderParams, _: Origin) -> Result<Value, CommandError> {
    let unknown = || {
        CommandError::NotFound(format!(
            "There is no machine with the id '{}'. machines.list names them.",
            p.machine_id
        ))
    };
    let id = MachineId(p.machine_id.clone());
    let machine = s.machines.get(&id).ok_or_else(unknown)?.clone();
    let kind = s
        .profiles
        .plotter(&machine.profile_id)
        .ok()
        .map(|p| machines::kind(&p));
    if kind == Some(MachineKind::Test) && !s.prefs.developer {
        return Err(unknown());
    }
    if !matches!(kind, Some(MachineKind::File | MachineKind::Export)) {
        return Err(CommandError::Refused(format!(
            "{} does not save files, so it has no folder.",
            machine.name
        )));
    }
    // "Always ask" is the person's choice; an agent does not change it.
    if machine.saving() == SaveTo::Ask {
        return Err(CommandError::Refused(ALWAYS_ASKS.into()));
    }
    let folder = p.folder;
    if !folder.is_absolute() {
        return Err(CommandError::Refused(format!(
            "The folder {} is not an absolute path. Use a full path, like /Users/me/Cuts or C:\\Cuts.",
            folder.display()
        )));
    }
    // Never inside the config dir, also when it is made now; the runner
    // checks again when a job writes.
    let target = crate::job::agent_folder(&folder, &s.config_dir).map_err(CommandError::Refused)?;
    let created = match std::fs::symlink_metadata(&folder) {
        Ok(_) if folder.is_dir() => false,
        Ok(_) => {
            return Err(CommandError::Refused(format!(
                "{} is not a folder.",
                folder.display()
            )));
        }
        // Only a folder that is not there is missing; any other error is
        // refused with its reason and never leads to making a folder.
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(CommandError::Refused(format!(
                "FlatCraft cannot check the folder {}: {e}.",
                folder.display()
            )));
        }
        Err(_) if p.create_folder => {
            // Made along the checked path without following links.
            flatcraft_core::fsio::Dir::open_deepest(&target)
                .and_then(|(base, missing)| base.create_dirs(&missing))
                .map_err(|e| {
                    CommandError::Failed(format!("cannot create {}: {e}", folder.display()))
                })?;
            true
        }
        Err(_) => return Err(CommandError::Refused(folder_does_not_exist(&folder))),
    };
    let config_dir = s.config_dir.clone();
    s.machines
        .set_folder(&config_dir, &id, &folder)
        .map_err(|e| CommandError::Failed(format!("cannot save the machines: {e}")))?;
    Ok(json!({
        "machine_id": id,
        "name": machine.name,
        "save_mode": "remember",
        "folder": folder.display().to_string(),
        "created": created,
    }))
}

command!(
    MachinesSetFolder,
    id: "machines.set_folder",
    title: "Set machine folder",
    mutates: false,
    session: true,
    params: SetFolderParams,
    run: run_set_folder,
    description: "Sets the folder a File Output or export machine saves into: from now on job.send on that machine writes there. A machine set to ask where to save each file (save_mode ask) is refused: that is the person's choice in Machines. Use a folder the person gave you, as an absolute path. A folder that does not exist is refused, unless create_folder is true: set it only when the person agreed, and FlatCraft makes the folder with its missing parent folders. A folder inside the FlatCraft config directory is always refused. Machines that do not save files (a plotter, the test machine) are refused. Returns {machine_id, name, save_mode, folder, created}.",
);
