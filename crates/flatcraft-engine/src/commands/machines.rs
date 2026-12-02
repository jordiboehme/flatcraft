//! The machines, for agents: read only. Machines are the person's, like
//! the preferences: no command adds, changes or removes one.

use serde_json::{Value, json};

use super::{NoParams, command};
use crate::machines::{self, MachineKind, SaveTo};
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
        let (save_mode, folder) = match (&m.save_to, saves) {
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
    description: "The machines jobs are sent to (job.send machine_id). Read only: the person sets machines up in the window. Returns {machines: [{id, name, kind (usb: a plotter over USB; file: plotter commands written to a file; export: an SVG or DXF file for other cutting software; test: the developer's test machine, listed only while the developer preference is on; unknown: its plotter preset is missing), profile_id (its plotter preset, see profiles.get), ready (a job sent now runs without a folder from you: a file or export machine whose remembered folder exists, the test machine; USB cutting is not there yet), save_mode (file and export machines: \"remember\", it saves into the folder used last, or \"ask\", it asks where to save each file; null for the others), folder (file and export machines that remember: the folder, which may no longer exist, or \"no folder yet\"; null otherwise; a send to a machine that is not ready needs job.send folder, a folder the person gave you), queue (its jobs that are not finished)}]}.",
);
