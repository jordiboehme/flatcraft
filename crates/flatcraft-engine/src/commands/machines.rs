//! The machines, for agents. Machines are the person's: no command adds
//! or removes one. An agent may only set the folder a file machine saves
//! into (`machines.set_folder`), with a folder the person gave it.

use std::path::PathBuf;

use serde::Deserialize;
use serde_json::{Value, json};

use super::{NoParams, command};
use crate::machines::{self, MachineId, MachineKind, SaveTo};
use crate::session::{CommandError, Origin, Session};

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

fn run_list(s: &mut Session, _: NoParams, _: Origin) -> Result<Value, CommandError> {
    let jobs = s.jobs.jobs();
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
        let ready = match kind {
            Some(MachineKind::File | MachineKind::Export) => machines::save_folder(m).is_ok(),
            Some(MachineKind::Test) => true,
            // USB cutting is not there yet; an unknown profile cannot run.
            Some(MachineKind::Usb) | None => false,
        };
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
            "id": m.id,
            "name": m.name,
            "kind": kind.map_or("unknown", kind_name),
            "profile_id": m.profile_id,
            "ready": ready,
            "save_mode": save_mode,
            "folder": folder,
            "queue": queue,
        }));
    }
    Ok(json!({ "machines": list }))
}

command!(
    MachinesList,
    id: "machines.list",
    title: "Machines",
    mutates: false,
    params: NoParams,
    run: run_list,
    description: "The machines jobs are sent to (job.send machine_id). The person adds and removes machines in the window; an agent may only set the folder of a file machine that remembers its folder (machines.set_folder). Returns {machines: [{id, name, kind (usb: a plotter over USB; file: plotter commands written to a file; export: an SVG or DXF file for other cutting software; test: the developer's test machine, listed only while the developer preference is on; unknown: its plotter preset is missing), profile_id (its plotter preset, see profiles.get), ready (a job sent now runs without a folder from you: a file or export machine whose remembered folder exists, the test machine; USB cutting is not there yet), save_mode (file and export machines: \"remember\", it saves into the folder used last, or \"ask\", it asks where to save each file; null for the others), folder (file and export machines that remember: the folder, which may no longer exist, or \"no folder yet\"; null otherwise; set one the person gave you with machines.set_folder), queue (its jobs that are not finished)}]}.",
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
    "This machine asks where to save each file. The person chose that in Manage machines.";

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
    description: "Sets the folder a File Output or export machine saves into: from now on job.send on that machine writes there. A machine set to ask where to save each file (save_mode ask) is refused: that is the person's choice in Manage machines. Use a folder the person gave you, as an absolute path. A folder that does not exist is refused, unless create_folder is true: set it only when the person agreed, and FlatCraft makes the folder with its missing parent folders. A folder inside the FlatCraft config directory is always refused. Machines that do not save files (a plotter, the test machine) are refused. Returns {machine_id, name, save_mode, folder, created}.",
);
