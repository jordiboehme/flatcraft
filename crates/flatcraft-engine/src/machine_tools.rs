//! The tools of a machine: its blades, each with its offset, and its pens,
//! each with its speed and force. A machine without a list has one blade
//! without a name, as before 0.5.0. Only the person changes the list, in
//! the window; none of this is a registry command.

use flatcraft_core::document::{StepId, Tool};
use flatcraft_core::limits::MAX_HOST_OFFSET_MM;
use flatcraft_device::profile::imitated_or_self;
use flatcraft_device::{KnifeCompensation, PlotterProfile, PlotterZero, Protocol};
use serde::{Deserialize, Serialize};

use crate::cutlog;
use crate::jobs::{JobView, Setup, StepState};
use crate::machines::{self, GoneTool, Machine, MachineId, MachineKind, Machines};
use crate::materials::material_machine_of;
use crate::session::Session;

mod blade_question;

pub use blade_question::{ANSWERED, BLADE_TIP, BladeOfJob, BladeQuestion, BladeSet, PickedBlade};

/// The id of the blade that is there on a plotter without a material
/// machine file, where cuts have no blade id.
pub const FIRST_BLADE: &str = "first-blade";
const FIRST_BLADE_NAME: &str = "First blade";

/// The kinds of tools this FlatCraft knows.
const BLADE: &str = "blade";
const PEN: &str = "pen";

pub const MACHINE_GONE: &str = "That machine is gone.";
/// Refusal of a zero for a file, an export or the test machine.
pub const NO_ZERO: &str = "Only a plotter that FlatCraft drives over USB has a zero of its own.";
/// Refusal of a change of the list while a job cuts. The window dims the
/// tools with it.
pub const JOB_RUNS: &str = "A job is running on this machine. Change its tools when it is done.";
const TOOL_GONE: &str = "That tool is gone.";
const NEEDS_NEWER: &str = "This tool needs a newer FlatCraft.";
const DAMAGED: &str = "This tool is damaged in the machines file.";

// The fields a right value takes from the raw ones, see `MachineTool::rest`.
const OFFSET: &str = "offset_mm";
const NEW_AT: &str = "new_blade_at";
const SPEED: &str = "speed";
const FORCE: &str = "force";
const CAP: &str = "numbered_cap";

/// One tool. The fields of another kind stay `None`. Reading one never
/// fails: a kind or a field this FlatCraft does not know, and a value that
/// is no right one, is kept in `rest` and written back. A tool without a
/// right id, kind or name has that field empty here.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(from = "toml::Table")]
pub struct MachineTool {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub id: String,
    /// "blade", "pen", or a kind of a newer FlatCraft.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle_deg: Option<f64>,
    /// The offset of a blade; `None` follows the preset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset_mm: Option<f64>,
    /// Whether the person turns a cap with numbers to set the depth of this
    /// blade. `None` goes by the machine ([`Session::cap_unless_said`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub numbered_cap: Option<bool>,
    /// When this blade was new, RFC 3339 (UTC).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_blade_at: Option<String>,
    /// The speed of a pen. The file does not know the limits of the preset:
    /// read [`MachineTool::pen_values`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub force: Option<u8>,
    #[serde(flatten)]
    pub rest: toml::Table,
}

/// Takes the field `key` out of `t` when it is a right one; else it stays.
fn take<T: serde::de::DeserializeOwned>(
    t: &mut toml::Table,
    key: &str,
    right: impl Fn(&T) -> bool,
) -> Option<T> {
    let value: T = t.get(key)?.clone().try_into().ok()?;
    right(&value).then(|| {
        t.remove(key);
        value
    })
}

impl From<toml::Table> for MachineTool {
    /// Of a tool this FlatCraft cannot use only id, kind and name are read:
    /// the other fields of another kind may share a name with ours and hold
    /// something else.
    fn from(mut t: toml::Table) -> Self {
        let mut text = |key| take(&mut t, key, |s: &String| !s.trim().is_empty());
        let mut tool = Self {
            id: text("id").unwrap_or_default(),
            kind: text("kind").unwrap_or_default(),
            name: text("name").unwrap_or_default(),
            ..Self::default()
        };
        if tool.is_known() {
            tool.angle_deg = take(&mut t, "angle_deg", |v| checked_angle(*v).is_ok());
            tool.offset_mm = take(&mut t, OFFSET, |v| checked_offset(*v).is_ok());
            tool.new_blade_at = take(&mut t, NEW_AT, |v: &String| {
                v.parse::<flatcraft_materials::Timestamp>().is_ok()
            });
            tool.speed = take(&mut t, SPEED, |v| *v > 0);
            tool.force = take(&mut t, FORCE, |v| *v > 0);
            if tool.is_blade() {
                tool.numbered_cap = take(&mut t, CAP, |_| true);
            }
        }
        tool.rest = t;
        tool
    }
}

impl MachineTool {
    pub fn is_blade(&self) -> bool {
        !self.is_damaged() && self.kind == BLADE
    }

    pub fn is_pen(&self) -> bool {
        !self.is_damaged() && self.kind == PEN
    }

    /// False for a kind of a newer FlatCraft ([`Self::needs_newer`]) and for
    /// a damaged tool ([`Self::is_damaged`]): it is kept, never used.
    pub fn is_known(&self) -> bool {
        self.is_blade() || self.is_pen()
    }

    /// True for a tool that lost its id, its kind or its name in the
    /// machines file (a hand edit).
    pub fn is_damaged(&self) -> bool {
        self.id.is_empty() || self.kind.is_empty() || self.name.is_empty()
    }

    /// True for a whole tool of a kind only a newer FlatCraft knows.
    pub fn needs_newer(&self) -> bool {
        !self.is_damaged() && !self.is_known()
    }

    /// Speed and force of a pen, each only when `preset` allows it.
    pub fn pen_values(&self, preset: &PlotterProfile) -> (Option<u8>, Option<u8>) {
        let within = |v: Option<u8>, [lo, hi]: [u8; 2]| v.filter(|v| (lo..=hi).contains(v));
        (
            within(self.speed, preset.speed_range),
            within(self.force, preset.force_range),
        )
    }

    /// Whether the list itself says that this blade has no numbered cap: the
    /// person said so, or said nothing about a blade that was added or that
    /// has one `only_if_said`.
    pub(crate) fn has_no_cap(&self, only_if_said: bool) -> bool {
        let unless_said = !only_if_said && !is_added_blade(&self.id);
        self.is_blade() && !self.numbered_cap.unwrap_or(unless_said)
    }

    // A right value takes the place of a damaged one: never both.

    fn set_offset(&mut self, mm: f64) {
        self.rest.remove(OFFSET);
        self.offset_mm = Some(mm);
    }

    fn set_speed(&mut self, v: u8) {
        self.rest.remove(SPEED);
        self.speed = Some(v);
    }

    fn set_force(&mut self, v: u8) {
        self.rest.remove(FORCE);
        self.force = Some(v);
    }

    /// `unless_said` is what a blade that says nothing has: that is not
    /// written.
    fn set_cap(&mut self, on: bool, unless_said: bool) {
        self.rest.remove(CAP);
        self.numbered_cap = (on != unless_said).then_some(on);
    }

    fn set_new_at(&mut self, at: String) {
        self.rest.remove(NEW_AT);
        self.new_blade_at = Some(at);
    }

    /// Whether FlatCraft gave the tool its name, not the person: the name
    /// of a blade of the material tree, or one by its angle.
    pub(crate) fn has_given_name(&self, data: &flatcraft_materials::Materials) -> bool {
        self.is_blade()
            && (self.name == FIRST_BLADE_NAME
                || self.angle_deg.is_some_and(|a| self.name == blade_name(a))
                || data.blade(&self.id).is_some_and(|b| b.name == self.name))
    }
}

/// A tool to add ([`Session::add_tool`]).
#[derive(Debug, Clone, PartialEq)]
pub enum NewTool {
    Blade {
        angle_deg: f64,
        offset_mm: f64,
        /// See [`MachineTool::numbered_cap`].
        numbered_cap: bool,
        name: String,
    },
    /// A blade picked by name: `blade` is its id in the blade files, which
    /// know its angle, or that nobody can say it. The tool keeps the name,
    /// the angle and the offset, and no link to the file.
    Named {
        blade: String,
        offset_mm: f64,
        numbered_cap: bool,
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
    NumberedCap(bool),
    Speed(u8),
    Force(u8),
}

/// The value of a new tool that is not right ([`Session::new_tool_problem`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolField {
    /// The angle of the blade that is there.
    FirstAngle,
    Angle,
    Offset,
    Name,
    Speed,
    Force,
}

impl Machine {
    /// Whether nothing says yet which blade is there: no blade of the list
    /// has an angle or was picked by its name, and the person added none. The
    /// first blade that is added asks for it.
    pub fn asks_first_blade(&self, data: &flatcraft_materials::Materials) -> bool {
        // One picked by name can have no angle: then it has an offset, and a
        // name that is not one FlatCraft gives a blade it does not know.
        let by_name = |t: &MachineTool| t.offset_mm.is_some() && !t.has_given_name(data);
        (self.tools.iter().filter(|t| t.is_blade()))
            .all(|t| t.angle_deg.is_none() && !is_added_blade(&t.id) && !by_name(t))
    }

    /// Takes `tools` as the list. FlatCraft 0.4.0 drops the list and keeps
    /// `blade`: one that names no tool says nothing about the tools of now.
    fn take_list(&mut self, tools: Vec<MachineTool>) {
        self.tools = tools;
        self.blade = self.blade.take().filter(|id| self.tool(id).is_some());
        self.pen_in = self.pen_in.take().filter(|id| self.tool(id).is_some());
    }
}

/// All a machine says about the tool in it: `Machine.blade` and `pen_in`,
/// and what is remembered of it. It differs after every job step and every
/// "It is in the machine" ([`crate::machines::Remembered::tool_at`]), also
/// with the same tool.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolIn {
    blade: Option<String>,
    pen: Option<String>,
    kind: Option<Tool>,
    cap: Option<String>,
    at: Option<String>,
    gone: Option<GoneTool>,
}

impl ToolIn {
    pub(crate) fn of(m: &Machine) -> Self {
        Self {
            blade: m.blade.clone(),
            pen: m.pen_in.clone(),
            kind: m.remembered.tool,
            cap: m.remembered.blade.clone(),
            at: m.remembered.tool_at.clone(),
            gone: m.remembered.gone.clone(),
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
    // A typed 100/3 makes no long name.
    let short = (angle_deg * 10.0).round() / 10.0;
    format!("{short}° blade")
}

fn checked_angle(deg: f64) -> Result<f64, String> {
    if deg > 0.0 && deg <= 90.0 {
        Ok(deg)
    } else {
        Err("The angle goes above 0 and up to 90 degrees.".into())
    }
}

/// The offset `mm` of a blade when it can be one, else why not.
pub fn checked_offset(mm: f64) -> Result<f64, String> {
    if mm > 0.0 && mm <= MAX_HOST_OFFSET_MM {
        Ok(mm)
    } else {
        Err(format!(
            "The offset goes above 0 and up to {MAX_HOST_OFFSET_MM} mm."
        ))
    }
}

/// Half of `offset_mm` when that is 0.9 or 1.5 on a Silhouette that
/// FlatCraft steers: that is how thick such a blade is, and its offset is
/// half of it. `None` on every other plotter, where a blade can
/// really have 0.9.
pub fn half_of_blade_size(preset: &PlotterProfile, offset_mm: f64) -> Option<f64> {
    if !is_silhouette(preset)
        || !matches!(preset.knife_compensation, KnifeCompensation::Host { .. })
    {
        return None;
    }
    let mut sizes = [0.9, 1.5].into_iter();
    sizes
        .find(|s| (s - offset_mm).abs() < 1e-6)
        .map(|s| s / 2.0)
}

/// A Silhouette, or an own copy of one: they are the plotters that speak GPGL.
fn is_silhouette(preset: &PlotterProfile) -> bool {
    matches!(preset.protocol, Protocol::Gpgl { .. })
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

/// The id of a new tool of this kind. Never the same twice, on any
/// computer: a project or a cut must not take another tool for its own.
fn tool_id(kind: &str) -> String {
    format!("{kind}-{}", cutlog::new_id())
}

/// Whether `id` is that of a blade the person added ([`tool_id`]).
pub(crate) fn is_added_blade(id: &str) -> bool {
    id.strip_prefix(BLADE)
        .and_then(|rest| rest.strip_prefix('-'))
        .is_some_and(|rest| rest.contains('-'))
}

/// The tool `id` of `tools`, if this FlatCraft can use it.
fn usable<'a>(tools: &'a mut [MachineTool], id: &str) -> Result<&'a mut MachineTool, String> {
    match tools.iter_mut().find(|t| t.id == id && !id.is_empty()) {
        None => Err(TOOL_GONE.into()),
        Some(t) if t.is_damaged() => Err(DAMAGED.into()),
        Some(t) if t.needs_newer() => Err(NEEDS_NEWER.into()),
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
        (None, None) if id == FIRST_BLADE => FIRST_BLADE_NAME.to_string(),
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

/// The list of `m` as a new tool finds it: with the blade that is there when
/// the list has none. `first_angle` is the angle of that blade, when the
/// person knows it; `for_blade` says that the new tool is a blade, which
/// also names a blade that a pen brought into the list.
fn list_before(
    s: &Session,
    m: &Machine,
    first_angle: Option<f64>,
    for_blade: bool,
) -> Vec<MachineTool> {
    let mut tools = m.tools.clone();
    if !tools.iter().any(MachineTool::is_blade) {
        tools.insert(0, blade_there(s, m, first_angle));
    } else if let Some(deg) = first_angle
        && for_blade
        && m.asks_first_blade(&s.materials.data)
        && let Some(at) = tools.iter().position(MachineTool::is_blade)
    {
        let name = blade_name(deg);
        let there = &tools[at];
        if there.has_given_name(&s.materials.data)
            && checked_name(&tools, &name, Some(&there.id)).is_ok()
        {
            tools[at].name = name;
        }
        tools[at].angle_deg = Some(deg);
    }
    tools
}

/// The tool `new` without its name, checked against the preset of its
/// machine; and the name it asks for.
fn checked_new(
    s: &Session,
    new: NewTool,
    preset: &PlotterProfile,
) -> Result<(MachineTool, String), String> {
    let blade = |angle_deg, offset_mm, numbered_cap: bool| {
        Ok::<_, String>(MachineTool {
            id: tool_id(BLADE),
            kind: BLADE.into(),
            angle_deg,
            offset_mm: Some(checked_offset(offset_mm)?),
            // An added blade has none unless the person says so.
            numbered_cap: numbered_cap.then_some(true),
            ..MachineTool::default()
        })
    };
    Ok(match new {
        NewTool::Blade {
            numbered_cap,
            angle_deg,
            offset_mm,
            name,
        } => {
            let angle = checked_angle(angle_deg)?;
            (blade(Some(angle), offset_mm, numbered_cap)?, name)
        }
        NewTool::Named {
            blade: id,
            offset_mm,
            numbered_cap,
            name,
        } => {
            let angle = s.named_blade(&id)?.angle_deg;
            (blade(angle, offset_mm, numbered_cap)?, name)
        }
        NewTool::Pen { name, speed, force } => {
            let tool = MachineTool {
                id: tool_id(PEN),
                kind: PEN.into(),
                speed: Some(checked_range("speed", speed, preset.speed_range)?),
                force: Some(checked_range("force", force, preset.force_range)?),
                ..MachineTool::default()
            };
            (tool, name)
        }
    })
}

/// The part of [`Session::remove_tool`] in the machine `m`, without a file.
pub fn take_off_the_list(m: &mut Machine, tool: &str) -> Result<RemovedTool, String> {
    let blade = usable(&mut m.tools, tool)?.is_blade();
    if blade && m.tools.iter().filter(|t| t.is_blade()).count() == 1 {
        return Err("A machine needs a blade, so its last one stays.".into());
    }
    // A pen of no name or a tool gone from the list may be in.
    let was_in = m.holds().is_some_and(|t| t.id.as_deref() == Some(tool));
    let was_blade = m.blade_tool().is_some_and(|t| t.id == tool);
    let before = ToolIn::of(m);
    let place = m.tools.iter().position(|t| t.id == tool);
    let place = place.ok_or(TOOL_GONE)?;
    let tool = m.tools.remove(place);
    if was_in {
        m.pen_in = None;
        m.remembered.tool = Some(Tool::Blade);
        // A pen known only by the name of this one.
        m.remembered.gone = None;
    }
    if was_blade && m.remembered.gone.is_none() {
        // The setting of its cap.
        m.remembered.blade = None;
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
}

/// The part of [`Session::put_tool_back`] in the machine `m`, without a file.
pub fn back_on_the_list(m: &mut Machine, was: RemovedTool) -> Result<(), String> {
    let name = &was.tool.name;
    if m.tool(&was.tool.id).is_some() {
        return Err(format!("Another tool took the place of {name}."));
    }
    checked_name(&m.tools, name, None)?;
    let still = ToolIn::of(m) == was.after;
    let back = was.tool.id.clone();
    m.tools.insert(was.place.min(m.tools.len()), was.tool);
    if m.remembered
        .gone
        .as_ref()
        .is_some_and(|t| t.id.as_deref() == Some(back.as_str()))
    {
        // An old job put it in meanwhile.
        m.remembered.gone = None;
        if m.tool(&back).is_some_and(MachineTool::is_pen) {
            m.pen_in = Some(back);
        } else {
            m.blade = Some(back);
        }
        return Ok(());
    }
    // Another window may have removed the tool that was in.
    let ToolIn {
        blade,
        pen,
        kind,
        cap,
        at,
        gone,
    } = was.before;
    let there = |id: &Option<String>| id.as_ref().is_none_or(|id| m.tool(id).is_some());
    let (blade_there, pen_there) = (there(&blade), there(&pen));
    if still && blade_there && pen_there {
        (m.remembered.tool, m.remembered.blade) = (kind, cap);
        (m.remembered.tool_at, m.remembered.gone) = (at, gone);
    }
    if still && blade_there {
        m.blade = blade;
    }
    if still && pen_there {
        m.pen_in = pen;
    }
    Ok(())
}

/// The person says that `tool` of its list is in the machine `m`: the part of
/// [`Session::put_tool_in`] without a file.
pub fn is_in_now(m: &mut Machine, tool: &str) -> Result<(), String> {
    let is_pen = usable(&mut m.tools, tool)?.is_pen();
    m.remembered.tool_at = Some(cutlog::now());
    if m.remembered.gone.take().is_some() {
        // The setting of its cap.
        m.remembered.blade = None;
    }
    if is_pen {
        m.pen_in = Some(tool.to_string());
        m.remembered.pen = Some(tool.to_string());
        m.remembered.tool = Some(Tool::Pen);
        return Ok(());
    }
    if m.blade_tool().is_some_and(|t| t.id != tool) {
        // The setting of the cap of the blade before.
        m.remembered.blade = None;
    }
    m.blade = Some(tool.to_string());
    m.pen_in = None;
    m.remembered.tool = Some(Tool::Blade);
    Ok(())
}

/// Notes in `m`, which has a list of tools, that the tool of `setup` is in it
/// now. One that is not in the list any more is remembered apart.
pub fn setup_is_in(m: &mut Machine, setup: &Setup) {
    let id = setup.tool_id.clone();
    let listed = id.as_deref().and_then(|id| m.tool(id));
    let listed = listed.map(|t| t.id.clone());
    // A pen of another computer has no id here, only its name.
    let by_name = setup.tool == Some(Tool::Pen) && setup.tool_name.is_some();
    let apart = listed.is_none() && (id.is_some() || by_name);
    m.remembered.gone = apart.then(|| GoneTool {
        id,
        name: setup.tool_name.clone(),
    });
    m.remembered.tool = setup.tool;
    m.remembered.blade.clone_from(&setup.blade);
    m.remembered.tool_at = Some(cutlog::now());
    if setup.tool == Some(Tool::Pen) {
        if listed.is_some() {
            m.remembered.pen.clone_from(&listed);
        }
        m.pen_in = listed;
    } else {
        m.pen_in = None;
        m.blade = listed.or_else(|| m.blade.take());
    }
}

impl Session {
    /// Changes the person's `machine` in the machines file. `change` works
    /// on the machine as the file has it now, so two windows lose nothing.
    /// When it refuses, nothing is written, and the session takes what the
    /// file has: another window may have changed it, which is often why. A
    /// change that cannot be written is not made: the session stays with the
    /// machines as they were.
    fn update_machine<T>(
        &mut self,
        machine: &MachineId,
        change: impl FnOnce(&Self, &mut Machine) -> Result<T, String>,
    ) -> Result<T, String> {
        if self.machines.get(machine).is_none() {
            return Err(MACHINE_GONE.into());
        }
        self.note_in_use();
        let mut before = None;
        let changed = Machines::try_update(&self.config_dir, &self.machines, |ms| {
            before = Some(ms.clone());
            let m = ms.list.iter_mut().find(|m| &m.id == machine);
            change(self, m.ok_or(MACHINE_GONE)?)
        });
        let (done, fresh, written) = match changed {
            Ok(changed) => changed,
            Err((reason, fresh)) => {
                if fresh != self.machines {
                    self.take_machines(fresh);
                    self.materials.revision += 1;
                }
                return Err(reason);
            }
        };
        self.take_machines(match &written {
            Ok(()) => fresh,
            Err(_) => before.unwrap_or(fresh),
        });
        self.materials.revision += 1;
        written.map_err(|e| format!("The machines could not be saved: {e}"))?;
        Ok(done)
    }

    /// The person's zero of the plotter of `machine`, saved at once; an empty
    /// one goes back to the value FlatCraft ships. Refused with the reason
    /// when it cannot be, and for a machine that is no plotter over USB. Gives
    /// how many jobs of the machine that have not started keep the place they
    /// were made for: a job is frozen when it is sent, so this is allowed while
    /// one runs, too.
    pub fn set_plotter_zero(
        &mut self,
        machine: &MachineId,
        zero: PlotterZero,
    ) -> Result<usize, String> {
        self.update_machine(machine, |s, m| {
            let preset = preset_of(s, m)?;
            if machines::kind(&preset) != MachineKind::Usb {
                return Err(NO_ZERO.into());
            }
            zero.validate(&preset)?;
            m.zero = zero;
            Ok(())
        })?;
        let waits = |j: &JobView| {
            let not_begun = j.steps.iter().all(|(_, s)| *s == StepState::Pending);
            j.machine == *machine && j.state.is_active() && not_begun
        };
        Ok(self.jobs.jobs().iter().filter(|j| waits(j)).count())
    }

    /// Refuses while a job cuts on `machine`, here or over USB in another
    /// window: the tool it cuts with stays in the list. A job that only
    /// waits at its check is frozen and does not count here.
    fn no_job_cuts(&self, machine: &MachineId) -> Result<(), String> {
        let cuts = self.jobs.cutting_on(machine)
            || crate::locks::sending_elsewhere(&self.config_dir, machine);
        if cuts { Err(JOB_RUNS.into()) } else { Ok(()) }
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
            let (mut tool, name) = checked_new(s, new, &preset)?;
            let first = !m.tools.iter().any(MachineTool::is_blade);
            if first {
                s.no_job_cuts(machine)?;
            }
            let tools = list_before(s, m, first_angle, tool.kind == BLADE);
            tool.name = checked_name(&tools, &name, None)?;
            if tool.is_blade() {
                // Its metres count from here.
                tool.set_new_at(cutlog::now());
            }
            let id = tool.id.clone();
            m.take_list(tools);
            m.tools.push(tool);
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
                    usable(&mut m.tools, tool)?.set_offset(mm);
                }
                ToolChange::NumberedCap(on) => {
                    only(BLADE, "a numbered cap")?;
                    let unless_said = s.cap_unless_said(m, tool);
                    usable(&mut m.tools, tool)?.set_cap(on, unless_said);
                }
                ToolChange::Speed(v) => {
                    only(PEN, "a speed")?;
                    let v = checked_range("speed", v, preset_of(s, m)?.speed_range)?;
                    usable(&mut m.tools, tool)?.set_speed(v);
                }
                ToolChange::Force(v) => {
                    only(PEN, "a force")?;
                    let v = checked_range("force", v, preset_of(s, m)?.force_range)?;
                    usable(&mut m.tools, tool)?.set_force(v);
                }
            }
            Ok(())
        })
    }

    /// Removes a tool, but never the last blade. When it was in the
    /// machine, the first blade counts as in. Its cuts stay in the journal,
    /// and the angle of a blade in the cut log.
    pub fn remove_tool(&mut self, machine: &MachineId, tool: &str) -> Result<RemovedTool, String> {
        let removed = self.update_machine(machine, |s, m| {
            usable(&mut m.tools, tool)?;
            s.no_job_cuts(machine)?;
            take_off_the_list(m, tool)
        })?;
        self.keep_blade_angle(machine, &removed.tool);
        Ok(removed)
    }

    /// Undoes [`Session::remove_tool`]: the tool is back in its place with
    /// its values, and in the machine when it was, unless another tool went
    /// in meanwhile. A tool that is gone by then is not named as in.
    pub fn put_tool_back(&mut self, machine: &MachineId, was: RemovedTool) -> Result<(), String> {
        self.update_machine(machine, |s, m| {
            s.no_job_cuts(machine)?;
            back_on_the_list(m, was)
        })
    }

    /// Says which tool is in the person's `machine`: one of its list, or
    /// without a list one of the blades of its machine file. A pen leaves
    /// `Machine.blade` as the blade that was last in. "Your setting" counts
    /// only for the blade in the machine, so the values a job resolves to
    /// may change.
    pub fn put_tool_in(&mut self, machine: &MachineId, tool: &str) -> Result<(), String> {
        self.update_machine(machine, |s, m| {
            if m.blade_tool().is_none() && m.tool(tool).is_none() {
                let file = material_machine_of(&s.profiles, &m.profile_id)
                    .and_then(|model| s.materials.data.machine(&model))
                    .ok_or(TOOL_GONE)?;
                if !file.blades.iter().any(|b| b == tool) {
                    return Err(format!(
                        "{} takes these blades: {}.",
                        file.short_name(),
                        file.blades.join(", ")
                    ));
                }
                m.blade = Some(tool.to_string());
                m.pen_in = None;
                // Without a list the last job knows best, as before.
                if !m.tools.is_empty() {
                    m.remembered.tool = Some(Tool::Blade);
                }
                return Ok(());
            }
            is_in_now(m, tool)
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
                blade.set_new_at(now);
            } else if tool.is_some_and(|id| id != blade_there_id(s, m)) {
                return Err(TOOL_GONE.into());
            } else {
                m.new_blade_at = Some(now);
            }
            Ok(())
        })
    }

    /// "Keep for this pen": the speed and force of the pen step `step` of
    /// the open document `doc_id` become those of the pen it draws with. A
    /// value the step does not set stays as the pen has it. The document
    /// does not change. Only the window calls it: no command changes a tool.
    pub fn keep_for_pen(&mut self, doc_id: u64, step_id: StepId) -> Result<(), String> {
        const NO_PEN: &str = "This step draws with no pen of the list of this machine.";
        let to = self.destination(doc_id).map_err(|e| e.to_string())?;
        let doc = self.docs.iter().find(|d| d.id() == doc_id);
        let step = doc.and_then(|d| d.document.job.step(step_id));
        let step = step.ok_or("That step is gone.")?;
        let machine = self.own_machine(&to.plotter, to.machine_id());
        let pen = self.tool_of(step, &to.plotter, to.machine_id()).id;
        let (Some(machine), Some(pen)) = (machine, pen.filter(|_| step.tool == Tool::Pen)) else {
            return Err(NO_PEN.into());
        };
        let (speed, force) = (step.speed, step.force);
        if speed.is_none() && force.is_none() {
            return Err("This step has no speed or force of its own to keep.".into());
        }
        self.update_machine(&machine, |s, m| {
            let preset = preset_of(s, m)?;
            let speed = speed
                .map(|v| checked_range("speed", v, preset.speed_range))
                .transpose()?;
            let force = force
                .map(|v| checked_range("force", v, preset.force_range))
                .transpose()?;
            let tool = usable(&mut m.tools, &pen)?;
            if let Some(v) = speed {
                tool.set_speed(v);
            }
            if let Some(v) = force {
                tool.set_force(v);
            }
            Ok(())
        })?;
        // What null brings back for this step is what was kept. The values
        // of the step stay, so there is nothing to undo.
        if let Some(doc) = self.docs.iter_mut().find(|d| d.id() == doc_id)
            && let Some(step) = doc.document.job.step_mut(step_id)
        {
            let like = step.tool_like.get_or_insert_default();
            like.speed = speed.or(like.speed);
            like.force = force.or(like.force);
            doc.touch();
        }
        Ok(())
    }

    /// What [`Session::add_tool`] would refuse of `new`, and which value of
    /// it: the dialog says so before anybody presses a button. Nothing is
    /// written. A job that runs is not asked about here.
    pub fn new_tool_problem(
        &self,
        machine: &MachineId,
        new: &NewTool,
        first_angle_deg: Option<f64>,
    ) -> Option<(ToolField, String)> {
        let gone = || Some((ToolField::Name, MACHINE_GONE.to_string()));
        let Some(m) = self.machines.get(machine) else {
            return gone();
        };
        let preset = match preset_of(self, m) {
            Ok(p) => p,
            Err(why) => return Some((ToolField::Name, why)),
        };
        if let Some(Err(why)) = first_angle_deg.map(checked_angle) {
            return Some((ToolField::FirstAngle, why));
        }
        let (values, name) = match new {
            NewTool::Blade {
                numbered_cap: _,
                angle_deg,
                offset_mm,
                name,
            } => (
                [
                    (ToolField::Angle, checked_angle(*angle_deg).err()),
                    (ToolField::Offset, checked_offset(*offset_mm).err()),
                ],
                name,
            ),
            NewTool::Named {
                blade,
                offset_mm,
                numbered_cap: _,
                name,
            } => (
                [
                    (ToolField::Angle, self.named_blade(blade).err()),
                    (ToolField::Offset, checked_offset(*offset_mm).err()),
                ],
                name,
            ),
            NewTool::Pen { name, speed, force } => (
                [
                    (
                        ToolField::Speed,
                        checked_range("speed", *speed, preset.speed_range).err(),
                    ),
                    (
                        ToolField::Force,
                        checked_range("force", *force, preset.force_range).err(),
                    ),
                ],
                name,
            ),
        };
        let wrong = values.into_iter().find_map(|(f, why)| Some((f, why?)));
        wrong.or_else(|| {
            let for_blade = !matches!(new, NewTool::Pen { .. });
            let tools = list_before(self, m, first_angle_deg, for_blade);
            let why = checked_name(&tools, name, None).err()?;
            Some((ToolField::Name, why))
        })
    }

    /// `base`, or "`base` 2" and on: a name no tool of `machine` has once a
    /// new one is added. The other values are those of
    /// [`Session::new_tool_problem`].
    pub fn free_tool_name(
        &self,
        machine: &MachineId,
        base: &str,
        for_blade: bool,
        first_angle_deg: Option<f64>,
    ) -> String {
        let Some(m) = self.machines.get(machine) else {
            return base.to_string();
        };
        let tools = list_before(self, m, first_angle_deg, for_blade);
        std::iter::once(base.to_string())
            .chain((2..).map(|n| format!("{base} {n}")))
            .find(|name| checked_name(&tools, name, None).is_ok())
            .unwrap_or_default()
    }

    /// Whether no blade cuts with the offset of the preset `preset` any
    /// more: machines are on it or on a copy of it, and every blade of each
    /// has an offset of its own.
    pub fn preset_offset_unused(&self, preset: &str) -> bool {
        let infos = self.profiles.plotters();
        let mut on = (self.machines.list.iter())
            .filter(|m| machines::follows(&infos, imitated_or_self(&m.profile_id), preset))
            .peekable();
        on.peek().is_some()
            && on.all(|m| {
                let mut blades = m.tools.iter().filter(|t| t.is_blade()).peekable();
                blades.peek().is_some() && blades.all(|t| t.offset_mm.is_some())
            })
    }

    /// The blade to pick by name with the id `id`.
    pub fn named_blade(&self, id: &str) -> Result<&flatcraft_materials::model::Blade, String> {
        let blade = self.materials.data.blade(id);
        blade.filter(|b| b.maker.is_some()).ok_or_else(|| {
            "This blade is not on the list of blades any more. Pick another one.".into()
        })
    }

    /// Half of the offset of `tool` when that looks like the size of the
    /// blade ([`half_of_blade_size`]). `None` for a blade picked by name
    /// that really has it.
    pub fn half_for_tool(&self, machine: &MachineId, tool: &str) -> Option<f64> {
        let m = self.machines.get(machine)?;
        let blade = m.tool(tool)?;
        let mm = blade.offset_mm?;
        let half = half_of_blade_size(&preset_of(self, m).ok()?, mm)?;
        let mut named = self.materials.data.named_blades();
        // The tool keeps no link to its entry, only the name it got from it,
        // and a second one is called "... 2": so the start of the name is
        // enough. The offset has to fit as well.
        let has_it = named.any(|b| {
            blade.name.starts_with(&b.name) && b.offset_mm.is_some_and(|o| (o - mm).abs() < 1e-6)
        });
        (!has_it).then_some(half)
    }

    /// The offset in mm the blade files name for a blade of `angle_deg` on
    /// the plotter preset `preset` (or on one it was copied from). `None`
    /// when they name none: then nothing is guessed.
    pub fn named_offset(&self, preset: &str, angle_deg: f64) -> Option<f64> {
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
            .map(|o| o.offset_mm)
    }
}
