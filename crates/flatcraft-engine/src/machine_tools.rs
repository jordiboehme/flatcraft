//! The tools of a machine: its blades, each with its offset, and its pens,
//! each with its speed and force. A machine without a list has one blade
//! without a name, as before 0.5.0. Only the person changes the list, in
//! the window; none of this is a registry command.

use flatcraft_core::limits::MAX_HOST_OFFSET_MM;
use flatcraft_device::PlotterProfile;
use flatcraft_device::profile::imitated_or_self;
use serde::{Deserialize, Serialize};

use crate::cutlog;
use crate::machines::{self, Machine, MachineId, MachineKind, Machines};
use crate::materials::material_machine_of;
use crate::session::Session;

/// The id of the blade that is there on a plotter without a material
/// machine file, where cuts have no blade id.
pub const FIRST_BLADE: &str = "first-blade";

/// The kinds of tools this FlatCraft knows.
const BLADE: &str = "blade";
const PEN: &str = "pen";

const MACHINE_GONE: &str = "That machine is gone.";
const TOOL_GONE: &str = "That tool is gone.";
const NEEDS_NEWER: &str = "This tool needs a newer FlatCraft.";

/// One tool. The fields of another kind stay `None`. A kind or a field this
/// FlatCraft does not know is kept in `rest` and written back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "toml::Table")]
pub struct MachineTool {
    pub id: String,
    /// "blade", "pen", or a kind of a newer FlatCraft.
    pub kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    /// The offset of a blade; `None` follows the preset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset_mm: Option<f64>,
    /// When this blade was new, RFC 3339 (UTC).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_blade_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force: Option<u8>,
    #[serde(flatten)]
    pub rest: toml::Table,
}

/// Takes the field `key` out of `t`.
fn take<T: serde::de::DeserializeOwned>(
    t: &mut toml::Table,
    key: &str,
) -> Result<Option<T>, toml::de::Error> {
    t.remove(key).map(toml::Value::try_into).transpose()
}

impl TryFrom<toml::Table> for MachineTool {
    type Error = toml::de::Error;

    /// Of an unknown kind only id, kind and name are read: its other fields
    /// may share a name with ours and hold something else.
    fn try_from(mut t: toml::Table) -> Result<Self, Self::Error> {
        let mut tool = Self {
            id: take(&mut t, "id")?.unwrap_or_default(),
            kind: take(&mut t, "kind")?.unwrap_or_default(),
            name: take(&mut t, "name")?.unwrap_or_default(),
            ..Self::default()
        };
        if tool.is_known() {
            tool.angle_deg = take(&mut t, "angle_deg")?;
            tool.offset_mm = take(&mut t, "offset_mm")?;
            tool.new_blade_at = take(&mut t, "new_blade_at")?;
            tool.speed = take(&mut t, "speed")?;
            tool.force = take(&mut t, "force")?;
        }
        tool.rest = t;
        Ok(tool)
    }
}

impl MachineTool {
    pub fn is_blade(&self) -> bool {
        self.kind == BLADE
    }

    pub fn is_pen(&self) -> bool {
        self.kind == PEN
    }

    /// False for a kind of a newer FlatCraft: it is kept, never used.
    pub fn is_known(&self) -> bool {
        self.is_blade() || self.is_pen()
    }
}

/// A tool to add ([`Session::add_tool`]).
#[derive(Debug, Clone, PartialEq)]
pub enum NewTool {
    Blade {
        angle_deg: f64,
        offset_mm: f64,
        name: String,
    },
    Pen {
        name: String,
        speed: u8,
        force: u8,
    },
}

/// One change of a tool ([`Session::change_tool`]).
#[derive(Debug, Clone, PartialEq)]
pub enum ToolChange {
    Name(String),
    Offset(f64),
    Speed(u8),
    Force(u8),
}

/// An offset a manual names, and the line that says which one.
#[derive(Debug, Clone, PartialEq)]
pub struct NamedOffset {
    pub offset_mm: f64,
    pub source: String,
}

/// What a machine says about the tool in it: `Machine.blade` and `pen_in`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ToolIn {
    blade: Option<String>,
    pen: Option<String>,
}

impl ToolIn {
    fn of(m: &Machine) -> Self {
        Self {
            blade: m.blade.clone(),
            pen: m.pen_in.clone(),
        }
    }
}

/// A removed tool, for the Undo of "Remove tool"
/// ([`Session::put_tool_back`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RemovedTool {
    pub tool: MachineTool,
    /// Its place in the list.
    place: usize,
    /// What was in the machine before and after it was removed.
    before: ToolIn,
    after: ToolIn,
}

/// The name of a blade by its angle: "60° blade".
pub fn blade_name(angle_deg: f64) -> String {
    format!("{angle_deg}° blade")
}

fn checked_angle(deg: f64) -> Result<f64, String> {
    if deg > 0.0 && deg <= 90.0 {
        Ok(deg)
    } else {
        Err("The angle goes above 0 and up to 90 degrees.".into())
    }
}

fn checked_offset(mm: f64) -> Result<f64, String> {
    if mm > 0.0 && mm <= MAX_HOST_OFFSET_MM {
        Ok(mm)
    } else {
        Err(format!(
            "The offset goes above 0 and up to {MAX_HOST_OFFSET_MM} mm."
        ))
    }
}

/// `value` inside `range`, the preset's speed or force (`what`).
fn checked_range(what: &str, value: u8, range: [u8; 2]) -> Result<u8, String> {
    let [lo, hi] = range;
    if (lo..=hi).contains(&value) {
        Ok(value)
    } else {
        Err(format!("The {what} goes from {lo} to {hi} here."))
    }
}

/// `name` for a tool of the list `tools`: not empty, and not the name of
/// another tool than `except` in any case.
fn checked_name(tools: &[MachineTool], name: &str, except: Option<&str>) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("A tool needs a name.".into());
    }
    let taken = tools.iter().any(|t| {
        Some(t.id.as_str()) != except && t.name.trim().to_lowercase() == name.to_lowercase()
    });
    if taken {
        return Err(format!("Another tool is already called {name}."));
    }
    Ok(name.to_string())
}

/// The id of a new blade: by its angle, with a number behind a second one.
fn blade_id(tools: &[MachineTool], angle_deg: f64) -> String {
    let base = format!("blade-{angle_deg}");
    let mut id = base.clone();
    let mut n = 2;
    while tools.iter().any(|t| t.id == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

/// The tool `id` of `tools`, if this FlatCraft can use it.
fn usable<'a>(tools: &'a mut [MachineTool], id: &str) -> Result<&'a mut MachineTool, String> {
    match tools.iter_mut().find(|t| t.id == id) {
        None => Err(TOOL_GONE.into()),
        Some(t) if !t.is_known() => Err(NEEDS_NEWER.into()),
        Some(t) => Ok(t),
    }
}

/// The preset of the machine `m`.
fn preset_of(s: &Session, m: &Machine) -> Result<PlotterProfile, String> {
    s.profiles
        .plotter(&m.profile_id)
        .map_err(|e| format!("The preset of this machine does not load: {e}"))
}

/// The id of the blade in a machine without a list.
fn blade_there_id(s: &Session, m: &Machine) -> String {
    material_machine_of(&s.profiles, &m.profile_id)
        .and_then(|model| s.materials.data.machine(&model))
        .map_or_else(|| FIRST_BLADE.to_string(), |file| m.blade_of(file))
}

/// The blade that is there in a machine without a list, as the first tool
/// of one: with the id its cuts have, and the offset of the preset. With
/// its angle, when the person knows it.
fn blade_there(s: &Session, m: &Machine, angle_deg: Option<f64>) -> MachineTool {
    let id = blade_there_id(s, m);
    let name = match (angle_deg, s.materials.data.blade(&id)) {
        (Some(deg), _) => blade_name(deg),
        (None, Some(b)) => b.name.clone(),
        (None, None) if id == FIRST_BLADE => "First blade".to_string(),
        (None, None) => id.clone(),
    };
    MachineTool {
        id,
        kind: BLADE.into(),
        name,
        angle_deg,
        new_blade_at: m.new_blade_at.clone(),
        ..MachineTool::default()
    }
}

/// The tool `new` without its name, and for a blade without its id, checked
/// against the preset of its machine; and the name it asks for.
fn checked_new(new: NewTool, preset: &PlotterProfile) -> Result<(MachineTool, String), String> {
    Ok(match new {
        NewTool::Blade {
            angle_deg,
            offset_mm,
            name,
        } => {
            let tool = MachineTool {
                kind: BLADE.into(),
                angle_deg: Some(checked_angle(angle_deg)?),
                offset_mm: Some(checked_offset(offset_mm)?),
                ..MachineTool::default()
            };
            (tool, name)
        }
        NewTool::Pen { name, speed, force } => {
            let tool = MachineTool {
                // Never the same twice, on any computer: a project must not
                // take another pen for the one it was drawn with.
                id: format!("pen-{}", cutlog::new_id()),
                kind: PEN.into(),
                speed: Some(checked_range("speed", speed, preset.speed_range)?),
                force: Some(checked_range("force", force, preset.force_range)?),
                ..MachineTool::default()
            };
            (tool, name)
        }
    })
}

impl Session {
    /// Changes the person's `machine` in the machines file. `change` works
    /// on the machine as the file has it now, so two windows lose nothing.
    /// It checks first: when it refuses, it must have changed nothing.
    fn update_machine<T>(
        &mut self,
        machine: &MachineId,
        change: impl FnOnce(&Self, &mut Machine) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.machines.get(machine).is_none() {
            return Err(MACHINE_GONE.into());
        }
        self.note_in_use();
        let mut done = Err(MACHINE_GONE.to_string());
        let (fresh, written) = Machines::update(&self.config_dir, &self.machines, |ms| {
            if let Some(m) = ms.list.iter_mut().find(|m| &m.id == machine) {
                done = change(self, m);
            }
        });
        self.machines = fresh;
        self.materials.revision += 1;
        let done = done?;
        written.map_err(|e| format!("The machines could not be saved: {e}"))?;
        Ok(done)
    }

    /// Adds a tool to the person's `machine` and returns its id. It is not
    /// in the machine yet. The first tool brings the blade that is there
    /// into the list; `first_angle_deg` is the angle of that blade, when
    /// the person knows it.
    pub fn add_tool(
        &mut self,
        machine: &MachineId,
        new: NewTool,
        first_angle_deg: Option<f64>,
    ) -> Result<String, String> {
        let first_angle = first_angle_deg.map(checked_angle).transpose()?;
        self.update_machine(machine, |s, m| {
            let preset = preset_of(s, m)?;
            if machines::kind(&preset) == MachineKind::Export {
                return Err("FlatCraft does not drive this machine, so it has no tools.".into());
            }
            let (mut tool, name) = checked_new(new, &preset)?;
            let mut tools = m.tools.clone();
            let first = !tools.iter().any(MachineTool::is_blade);
            if first {
                tools.insert(0, blade_there(s, m, first_angle));
            }
            tool.name = checked_name(&tools, &name, None)?;
            if let (true, Some(deg)) = (tool.is_blade(), tool.angle_deg) {
                tool.id = blade_id(&tools, deg);
            }
            let id = tool.id.clone();
            tools.push(tool);
            m.tools = tools;
            if first {
                // From now on each blade has its own.
                m.new_blade_at = None;
            }
            Ok(id)
        })
    }

    /// Changes one value of a tool. A value its kind does not have is
    /// refused, and so is one out of its limits.
    pub fn change_tool(
        &mut self,
        machine: &MachineId,
        tool: &str,
        change: ToolChange,
    ) -> Result<(), String> {
        self.update_machine(machine, |s, m| {
            let kind = usable(&mut m.tools, tool)?.kind.clone();
            let only = |wanted: &str, value: &str| {
                if kind == wanted {
                    Ok(())
                } else {
                    Err(format!("Only a {wanted} has {value} of its own."))
                }
            };
            match change {
                ToolChange::Name(name) => {
                    let name = checked_name(&m.tools, &name, Some(tool))?;
                    usable(&mut m.tools, tool)?.name = name;
                }
                ToolChange::Offset(mm) => {
                    only(BLADE, "an offset")?;
                    let mm = checked_offset(mm)?;
                    usable(&mut m.tools, tool)?.offset_mm = Some(mm);
                }
                ToolChange::Speed(v) => {
                    only(PEN, "a speed")?;
                    let v = checked_range("speed", v, preset_of(s, m)?.speed_range)?;
                    usable(&mut m.tools, tool)?.speed = Some(v);
                }
                ToolChange::Force(v) => {
                    only(PEN, "a force")?;
                    let v = checked_range("force", v, preset_of(s, m)?.force_range)?;
                    usable(&mut m.tools, tool)?.force = Some(v);
                }
            }
            Ok(())
        })
    }

    /// Removes a tool, but never the last blade. When it was in the
    /// machine, the first blade counts as in. Its cuts stay in the journal.
    pub fn remove_tool(&mut self, machine: &MachineId, tool: &str) -> Result<RemovedTool, String> {
        self.update_machine(machine, |_, m| {
            let blade = usable(&mut m.tools, tool)?.is_blade();
            if blade && m.tools.iter().filter(|t| t.is_blade()).count() == 1 {
                return Err("A machine needs a blade, so its last one stays.".into());
            }
            let is = |t: Option<&MachineTool>| t.is_some_and(|t| t.id == tool);
            let (was_in, was_blade) = (is(m.tool_in()), is(m.blade_tool()));
            let before = ToolIn::of(m);
            let place = m.tools.iter().position(|t| t.id == tool);
            let place = place.ok_or(TOOL_GONE)?;
            let tool = m.tools.remove(place);
            if was_in {
                m.pen_in = None;
            }
            if was_in || was_blade {
                m.blade = m.tools.iter().find(|t| t.is_blade()).map(|t| t.id.clone());
            }
            Ok(RemovedTool {
                tool,
                place,
                before,
                after: ToolIn::of(m),
            })
        })
    }

    /// Undoes [`Session::remove_tool`]: the tool is back in its place with
    /// its values, and in the machine when it was, unless another tool went
    /// in meanwhile.
    pub fn put_tool_back(&mut self, machine: &MachineId, was: RemovedTool) -> Result<(), String> {
        self.update_machine(machine, |_, m| {
            let name = &was.tool.name;
            if m.tool(&was.tool.id).is_some() {
                return Err(format!("Another tool took the place of {name}."));
            }
            checked_name(&m.tools, name, None)?;
            if ToolIn::of(m) == was.after {
                m.blade = was.before.blade;
                m.pen_in = was.before.pen;
            }
            m.tools.insert(was.place.min(m.tools.len()), was.tool);
            Ok(())
        })
    }

    /// Says which tool is in the person's `machine`: one of its list, or
    /// without a list one of the blades of its machine file. A pen leaves
    /// `Machine.blade` as the blade that was last in. "Your setting" counts
    /// only for the blade in the machine, so the values a job resolves to
    /// may change.
    pub fn put_tool_in(&mut self, machine: &MachineId, tool: &str) -> Result<(), String> {
        self.update_machine(machine, |s, m| {
            if m.tools.is_empty() {
                let file = material_machine_of(&s.profiles, &m.profile_id)
                    .and_then(|model| s.materials.data.machine(&model))
                    .ok_or("This machine has one blade, so there is none to pick.")?;
                if !file.blades.iter().any(|b| b == tool) {
                    return Err(format!(
                        "{} takes these blades: {}.",
                        file.short_name(),
                        file.blades.join(", ")
                    ));
                }
            } else if usable(&mut m.tools, tool)?.is_pen() {
                m.pen_in = Some(tool.to_string());
                return Ok(());
            }
            m.blade = Some(tool.to_string());
            m.pen_in = None;
            Ok(())
        })
    }

    /// Notes that a blade of the person's `machine` is new now: its age
    /// counts again from here. `None` is the blade that was last in.
    pub fn mark_new_blade(
        &mut self,
        machine: &MachineId,
        tool: Option<&str>,
    ) -> Result<(), String> {
        let now = cutlog::now();
        self.update_machine(machine, |s, m| {
            if m.tools.iter().any(MachineTool::is_blade) {
                let last = m.blade_tool().map(|t| t.id.clone()).unwrap_or_default();
                let blade = usable(&mut m.tools, tool.unwrap_or(&last))?;
                if !blade.is_blade() {
                    return Err("Only a blade can be new.".into());
                }
                blade.new_blade_at = Some(now);
            } else if tool.is_some_and(|id| id != blade_there_id(s, m)) {
                return Err(TOOL_GONE.into());
            } else {
                m.new_blade_at = Some(now);
            }
            Ok(())
        })
    }

    /// The offset a manual names for a blade of `angle_deg` on the plotter
    /// preset `preset` (or on one it was copied from). `None` when no
    /// manual we know names one: then nothing is guessed.
    pub fn named_offset(&self, preset: &str, angle_deg: f64) -> Option<NamedOffset> {
        let infos = self.profiles.plotters();
        let preset = imitated_or_self(preset);
        self.materials
            .data
            .blades()
            .filter(|b| b.angle_deg.is_some_and(|a| (a - angle_deg).abs() < 1e-6))
            .flat_map(|b| &b.offsets)
            .find(|o| {
                let mut ids = o.profiles.iter();
                ids.any(|id| machines::follows(&infos, preset, id))
            })
            .map(|o| NamedOffset {
                offset_mm: o.offset_mm,
                source: o.source.clone(),
            })
    }
}
