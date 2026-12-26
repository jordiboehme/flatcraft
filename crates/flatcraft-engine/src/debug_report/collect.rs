//! The sections of a debug report: machines, presets, materials, jobs,
//! the byte log and the cut log tail. Each builder turns what the snapshot
//! copied into JSON, with the names a person typed swapped for
//! placeholders through [`Names`]. The [`Redactor`] runs over the result.

use std::collections::{BTreeSet, HashMap};

use flatcraft_device::PlotterProfile;
use serde_json::{Value, json};

use super::{Redactor, SERIAL_MARK};
use crate::cutlog::{CutEntry, Target};
use crate::jobs::JobView;
use crate::jobs::log::LogRow;
use crate::machines::{self, Machine, MachineId, MachineKind, SaveTo};

/// What a machine whose id is no longer in the list is called.
pub const REMOVED_MACHINE: &str = "machine (removed)";

/// What a cut log line of a machine without an id (an old line) is
/// called when its name is not a machine's of today.
pub const UNKNOWN_MACHINE: &str = "machine (unknown)";

/// The "maker model" text a job marker names a plotter by, else the
/// preset's name (as the runner writes it).
pub(crate) fn marker_plotter(p: &PlotterProfile) -> String {
    match (p.vendor.trim(), p.model.trim()) {
        (_, "") => p.name.clone(),
        ("", model) => model.to_string(),
        (vendor, model) => format!("{vendor} {model}"),
    }
}

/// An own plotter preset as the snapshot saw it.
#[derive(Debug, Clone)]
pub(crate) struct OwnPreset {
    pub id: String,
    pub name: String,
    /// The text a job marker names it by, when that text is the person's
    /// own and not the model of the preset it copies.
    pub marker: Option<String>,
}

/// A machine with its preset, as the snapshot saw it.
#[derive(Debug, Clone)]
pub(crate) struct MachineCopy {
    pub machine: Machine,
    pub preset: Option<PlotterProfile>,
    /// The preset is one of the person's own.
    pub own_preset: bool,
    pub modified_fields: Vec<String>,
    /// For each of its tools: FlatCraft gave it its name.
    pub given_tool_names: Vec<bool>,
}

/// The placeholders of a report: which label each machine, own preset and
/// own material gets, and the redactor that knows them all.
#[derive(Debug)]
pub(crate) struct Names {
    /// Each machine's label, by id.
    machines: HashMap<MachineId, String>,
    /// Each machine's name as it is today, with its label.
    machine_names: Vec<(String, String)>,
    /// Own preset ids, in the order they were first seen; n is index + 1.
    presets: Vec<String>,
    /// Own preset texts a job marker may name, with the placeholder.
    preset_markers: Vec<(String, String)>,
    /// Own material ids, in the order they were first seen.
    materials: Vec<String>,
    /// Tool names a person typed, in the order they were first seen.
    tools: Vec<String>,
    /// Step names a person typed, in the order they were first seen.
    steps: Vec<String>,
    /// Every system preset id: any other preset id is the person's own.
    system_presets: BTreeSet<String>,
    pub redactor: Redactor,
}

/// `name` is a name FlatCraft gave the machine: the seed's, its preset's,
/// or its preset's with a number after it (`Machines::add_with_serial`).
fn default_name(name: &str, preset: Option<&str>) -> bool {
    if name == machines::SEED_NAME {
        return true;
    }
    let Some(p) = preset else {
        return false;
    };
    name == p
        || name
            .strip_prefix(p)
            .and_then(|r| r.strip_prefix(' '))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

impl Names {
    pub fn new(
        redactor: Redactor,
        machines: &[MachineCopy],
        own_presets: &[OwnPreset],
        system_presets: BTreeSet<String>,
    ) -> Self {
        let mut names = Self {
            machines: HashMap::new(),
            machine_names: Vec::new(),
            presets: Vec::new(),
            preset_markers: Vec::new(),
            materials: Vec::new(),
            tools: Vec::new(),
            steps: Vec::new(),
            system_presets,
            redactor,
        };
        // Own presets the machines use first, then the others.
        for c in machines.iter().filter(|c| c.own_preset) {
            if let Some(p) = &c.preset {
                names.own_preset(&p.id, &p.name);
            }
        }
        for p in own_presets {
            let n = names.own_preset(&p.id, &p.name);
            if let Some(text) = &p.marker {
                names
                    .preset_markers
                    .push((text.clone(), format!("own preset {n}")));
            }
            names
                .preset_markers
                .push((p.name.clone(), format!("own preset {n}")));
            names.preset_markers.push((
                format!("Simulator ({})", p.name),
                format!("Simulator (own preset {n})"),
            ));
        }
        for (i, c) in machines.iter().enumerate() {
            let m = &c.machine;
            let label = names.machine_label(i, c);
            if label != m.name {
                names.redactor.replace(&m.name, &label);
            }
            names.machines.insert(m.id.clone(), label.clone());
            names.machine_names.push((m.name.clone(), label));
        }
        for c in machines {
            for (tool, given) in c.machine.tools.iter().zip(&c.given_tool_names) {
                names.tool(&tool.name, *given);
            }
        }
        names
    }

    /// The label of machine `i` (0-based) of the list: its name when
    /// FlatCraft gave it, with an own preset's name in it swapped for that
    /// preset's placeholder, else "machine <n>".
    fn machine_label(&mut self, i: usize, c: &MachineCopy) -> String {
        let m = &c.machine;
        let preset = c.preset.as_ref().map(|p| p.name.as_str());
        if !default_name(&m.name, preset) {
            return format!("machine {}", i + 1);
        }
        match (&c.preset, c.own_preset) {
            (Some(p), true) => {
                let n = self.own_preset(&p.id, &p.name);
                m.name.replacen(&p.name, &format!("own preset {n}"), 1)
            }
            _ => m.name.clone(),
        }
    }

    /// The number of the own preset `id` (from 1), with its id and name as
    /// needles.
    pub fn own_preset(&mut self, id: &str, name: &str) -> usize {
        let n = match self.presets.iter().position(|p| p == id) {
            Some(i) => i + 1,
            None => {
                self.presets.push(id.to_string());
                self.presets.len()
            }
        };
        self.redactor.replace(id, &format!("own-preset-{n}"));
        self.redactor.replace(name, &format!("own preset {n}"));
        n
    }

    /// The number of the own material `id` (from 1), with its id and
    /// `name` as needles.
    pub fn own_material(&mut self, id: &str, name: &str) -> usize {
        let n = match self.materials.iter().position(|m| m == id) {
            Some(i) => i + 1,
            None => {
                self.materials.push(id.to_string());
                self.materials.len()
            }
        };
        self.redactor.replace(id, &format!("own-material-{n}"));
        self.redactor.replace(name, &format!("own material {n}"));
        n
    }

    /// The name of a tool as the report writes it: as it is when FlatCraft
    /// gave it, else "own tool <n>". The name is a needle for other texts
    /// only when it has more than one word: "speed" or "pen" are also keys
    /// and words of the report itself, so each field that holds the name of
    /// a tool is written through here.
    pub fn tool(&mut self, name: &str, given: bool) -> String {
        if given || name.is_empty() {
            self.redactor.given_tool(name);
            return name.to_string();
        }
        let n = match self.tools.iter().position(|t| t == name) {
            Some(i) => i + 1,
            None => {
                self.tools.push(name.to_string());
                self.tools.len()
            }
        };
        let label = format!("own tool {n}");
        self.redactor.typed_tool(name, &label);
        if name.trim().contains(char::is_whitespace) {
            self.redactor.replace(name, &label);
        }
        label
    }

    /// The name of a step as the report writes it: "Step n" and the force
    /// ladder's are FlatCraft's and stay, any other is "own step <n>". As
    /// with a tool, only a name of more than one word is a needle for other
    /// texts.
    pub fn step(&mut self, name: &str) -> String {
        let numbered = name
            .strip_prefix("Step ")
            .is_some_and(|n| n.parse::<u32>().is_ok());
        if name.is_empty() || numbered || name == crate::materials::LADDER_STEP {
            return name.to_string();
        }
        let n = match self.steps.iter().position(|s| s == name) {
            Some(i) => i + 1,
            None => {
                self.steps.push(name.to_string());
                self.steps.len()
            }
        };
        let label = format!("own step {n}");
        if name.trim().contains(char::is_whitespace) {
            self.redactor.replace(name, &label);
        }
        label
    }

    /// A serial left out of the report.
    pub fn serial(&mut self, serial: &str) {
        self.redactor.replace(serial, SERIAL_MARK);
    }

    /// The label of the machine `id`, or [`REMOVED_MACHINE`].
    pub fn machine(&self, id: &MachineId) -> String {
        self.machines
            .get(id)
            .cloned()
            .unwrap_or_else(|| REMOVED_MACHINE.to_string())
    }

    /// The label of the machine `id` that was called `name` then: a
    /// machine of the list by its label; a simulator (`simulator:<preset
    /// id>`, never in the list) by its name, "Simulator (own preset <n>)"
    /// for an own preset's; else [`REMOVED_MACHINE`].
    pub fn machine_of(&mut self, id: &MachineId, name: &str) -> String {
        if let Some(label) = self.machines.get(id) {
            return label.clone();
        }
        match id.0.strip_prefix("simulator:") {
            Some(base) if self.is_own_preset_id(base) => {
                let n = self.own_preset(base, "");
                format!("Simulator (own preset {n})")
            }
            Some(_) => name.to_string(),
            None => REMOVED_MACHINE.to_string(),
        }
    }

    /// A preset id as the report writes it: an own one (or one that was
    /// deleted) as "own-preset-<n>", its simulator as
    /// "simulator:own-preset-<n>", a system one as it is.
    pub fn preset_id(&mut self, id: &str) -> String {
        if !self.is_own_preset_id(id) {
            return id.to_string();
        }
        match id.strip_prefix("simulator:") {
            Some(base) => format!("simulator:own-preset-{}", self.own_preset(base, "")),
            None => format!("own-preset-{}", self.own_preset(id, "")),
        }
    }

    /// True if `id` (a simulator id counts as its plotter's) is no system
    /// preset: an own one, or one that was deleted.
    fn is_own_preset_id(&self, id: &str) -> bool {
        let base = id.strip_prefix("simulator:").unwrap_or(id);
        !self.system_presets.contains(base) && !self.system_presets.contains(id)
    }

    /// A job marker's plotter text with an own preset's swapped.
    fn marker_plotter(&self, text: &str) -> String {
        self.preset_markers
            .iter()
            .find(|(t, _)| t == text)
            .map_or_else(|| text.to_string(), |(_, with)| with.clone())
    }
}

/// `v` without the keys in `drop`.
fn without(mut v: Value, drop: &[&str]) -> Value {
    if let Some(map) = v.as_object_mut() {
        for k in drop {
            map.remove(*k);
        }
    }
    v
}

fn kind_word(kind: MachineKind) -> &'static str {
    match kind {
        MachineKind::Usb => "usb",
        MachineKind::File => "file",
        MachineKind::Export => "export",
        MachineKind::Test => "test",
    }
}

/// One machine of `machines[]`: `{label, id, kind, name, default_name,
/// profile_id, preset, modified_fields, serial, blade, new_blade_at,
/// tool_in, tools, folder, marks, current}`. Of a tool, the fields that were
/// not read (of a newer FlatCraft, or damaged) are named without their
/// values: a person may have typed them.
pub(crate) fn machine(
    names: &mut Names,
    c: &MachineCopy,
    focus: Option<&MachineId>,
    serials: bool,
) -> Value {
    let m = &c.machine;
    let name = names.machine(&m.id);
    let preset_name = c.preset.as_ref().map(|p| p.name.as_str());
    let profile_id = names.preset_id(&m.profile_id);
    let own = profile_id != m.profile_id;
    let preset = c.preset.as_ref().map(|p| {
        let mut v = without(serde_json::to_value(p).unwrap_or(Value::Null), &["notes"]);
        if let (true, Some(map)) = (own, v.as_object_mut()) {
            let n = profile_id.trim_start_matches("own-preset-");
            map.insert("id".into(), json!(profile_id));
            map.insert("name".into(), json!(format!("own preset {n}")));
        }
        v
    });
    let folder = match &m.save_to {
        Some(SaveTo::Remember(Some(p))) => json!(p.to_string_lossy()),
        Some(SaveTo::Ask) => json!("(asks at every send)"),
        Some(SaveTo::Remember(None)) | None => Value::Null,
    };
    let tools: Vec<Value> = (m.tools.iter().zip(&c.given_tool_names))
        .map(|(t, given)| {
            json!({
                "id": t.id,
                "kind": t.kind,
                "name": names.tool(&t.name, *given),
                "default_name": given,
                "angle_deg": t.angle_deg,
                "offset_mm": t.offset_mm,
                "numbered_cap": t.numbered_cap,
                "new_blade_at": t.new_blade_at,
                "speed": t.speed,
                "force": t.force,
                "not_read": t.rest.keys().collect::<Vec<_>>(),
            })
        })
        .collect();
    json!({
        "label": name,
        "id": m.id.0,
        "kind": c.preset.as_ref().map(|p| kind_word(machines::kind(p))),
        "name": name,
        "default_name": default_name(&m.name, preset_name),
        "profile_id": profile_id,
        "preset": preset,
        "modified_fields": c.modified_fields,
        "serial": m.serial.as_ref().filter(|_| serials),
        "blade": m.blade,
        "new_blade_at": m.new_blade_mark(),
        "tool_in": m.tool_in().map(|t| &t.id),
        "tools": tools,
        "folder": folder,
        "marks": {
            "needs_reset": m.needs_reset,
            "eject": m.eject,
        },
        "current": focus == Some(&m.id),
    })
}

/// A resolved material of a step, `notes` dropped, an own one by its
/// placeholder.
pub(crate) fn material(names: &mut Names, mut v: Value) -> Value {
    v = without(v, &["notes"]);
    let id = v["id"].as_str().unwrap_or_default().to_string();
    if id.starts_with(flatcraft_materials::own::OWN_PREFIX) {
        let name = v["name"].as_str().unwrap_or_default().to_string();
        let n = names.own_material(&id, &name);
        v["id"] = json!(format!("own-material-{n}"));
        v["name"] = json!(format!("own material {n}"));
    }
    v
}

/// The jobs, each with its machine's label.
pub(crate) fn jobs(names: &mut Names, jobs: &[JobView]) -> Vec<Value> {
    jobs.iter()
        .map(|j| {
            let mut v = serde_json::to_value(j).unwrap_or(Value::Null);
            v["machine_name"] = json!(names.machine_of(&j.machine, &j.machine_name));
            if let Some(steps) = v.get_mut("steps").and_then(Value::as_array_mut) {
                for (sv, (name, _)) in steps.iter_mut().zip(&j.steps) {
                    sv[0] = json!(names.step(name));
                }
            }
            if j.machine.0.starts_with("simulator:") {
                v["machine"] = json!(names.preset_id(&j.machine.0));
            }
            v
        })
        .collect()
}

/// The session log rows with each marker's machine as its label, an own
/// preset's plotter text as its placeholder, and the serial only when
/// asked for.
pub(crate) fn markers_rewritten(names: &mut Names, rows: &[LogRow], serials: bool) -> Vec<LogRow> {
    rows.iter()
        .map(|row| match row {
            LogRow::Marker(m) => {
                let mut m = m.clone();
                m.machine = names.machine_of(&m.machine_id, &m.machine);
                m.plotter = names.marker_plotter(&m.plotter);
                if !serials {
                    m.serial = None;
                }
                LogRow::Marker(m)
            }
            other => other.clone(),
        })
        .collect()
}

/// Registers the own presets and materials a cut log line names, so their
/// names are needles before any text is redacted.
pub(crate) fn note_cut_entry(names: &mut Names, e: &CutEntry) {
    if names.is_own_preset_id(&e.plotter_id) {
        let base = e
            .plotter_id
            .strip_prefix("simulator:")
            .unwrap_or(&e.plotter_id);
        let name = e
            .plotter
            .strip_prefix("Simulator (")
            .and_then(|n| n.strip_suffix(')'))
            .unwrap_or(&e.plotter);
        names.own_preset(base, name);
    }
    let own = |id: &str| id.starts_with(flatcraft_materials::own::OWN_PREFIX);
    if own(&e.material_id) {
        names.own_material(&e.material_id, &e.material);
    }
    for s in e.steps.iter().filter(|s| own(&s.material_id)) {
        names.own_material(&s.material_id, &s.material);
    }
}

/// A cut log line as JSON: its machine by label (through its id), its own
/// preset and own materials by placeholder.
pub(crate) fn cut_entry(names: &mut Names, e: &CutEntry) -> Value {
    let mut v = serde_json::to_value(e).unwrap_or(Value::Null);
    let machine = match (&e.machine_id, &e.machine) {
        (Some(id), name) => {
            if id.0.starts_with("simulator:") {
                v["machine_id"] = json!(names.preset_id(&id.0));
            }
            Some(names.machine_of(id, name.as_deref().unwrap_or_default()))
        }
        (None, Some(name)) => Some(
            names
                .machine_names
                .iter()
                .find(|(n, _)| n == name)
                .map_or_else(|| UNKNOWN_MACHINE.to_string(), |(_, l)| l.clone()),
        ),
        (None, None) => None,
    };
    if let Some(m) = machine {
        v["machine"] = json!(m);
    }
    if names.is_own_preset_id(&e.plotter_id) {
        let base = e
            .plotter_id
            .strip_prefix("simulator:")
            .unwrap_or(&e.plotter_id);
        let n = names.own_preset(base, &e.plotter);
        let sim = e.plotter_id.starts_with("simulator:");
        v["plotter_id"] = json!(if sim {
            format!("simulator:own-preset-{n}")
        } else {
            format!("own-preset-{n}")
        });
        v["plotter"] = json!(if sim {
            format!("Simulator (own preset {n})")
        } else {
            format!("own preset {n}")
        });
    }
    let own = |id: &str| id.starts_with(flatcraft_materials::own::OWN_PREFIX);
    if own(&e.material_id) {
        let n = names.own_material(&e.material_id, &e.material);
        v["material_id"] = json!(format!("own-material-{n}"));
        v["material"] = json!(format!("own material {n}"));
    }
    // The names of saved files hold the machine, the material, the tool
    // and the step: each becomes its number with its ending.
    if let Target::Saved { files } = &e.target {
        let neutral = |(i, file): (usize, &std::path::PathBuf)| {
            let ending = file
                .extension()
                .map_or_else(String::new, |e| format!(".{}", e.to_string_lossy()));
            format!("saved file {}{ending}", i + 1)
        };
        let files: Vec<String> = files.iter().enumerate().map(neutral).collect();
        v["target"]["files"] = json!(files);
    }
    if let Some(steps) = v.get_mut("steps").and_then(Value::as_array_mut) {
        for (sv, s) in steps.iter_mut().zip(&e.steps) {
            sv["name"] = json!(names.step(&s.name));
            if own(&s.material_id) {
                let n = names.own_material(&s.material_id, &s.material);
                sv["material_id"] = json!(format!("own-material-{n}"));
                sv["material"] = json!(format!("own material {n}"));
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_names_are_the_seed_the_preset_and_the_preset_with_a_number() {
        assert!(default_name("File Output", None));
        assert!(default_name("Cameo 2", Some("Cameo 2")));
        assert!(default_name("Cameo 2 3", Some("Cameo 2")));
        assert!(!default_name("Cameo 2 x", Some("Cameo 2")));
        assert!(!default_name("Cameo 2 ", Some("Cameo 2")));
        assert!(!default_name("Cameo 23", Some("Cameo 2")));
        assert!(!default_name("Bob", Some("Cameo 2")));
        assert!(!default_name("Bob", None));
    }
}
