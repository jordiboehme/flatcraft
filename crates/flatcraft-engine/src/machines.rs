//! Machines: the saved things a person sends jobs to (a plotter, File
//! Output, an export target, the test machine), stored as `machines.toml`
//! in the config dir. A machine points at a profile, which decides the
//! mats and limits, and carries its own name and, for file kinds, where
//! to save.

use std::io;
use std::path::{Path, PathBuf};

use flatcraft_core::document::Tool;
use flatcraft_device::profile::imitated_or_self;
use flatcraft_device::{
    PlotterProfile, PlotterZero, PresetInfo, ProfileError, ProfileStore, Protocol, TransportSpec,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::machine_tools::MachineTool;
use crate::machines_problem::{ProblemKind, ReadError};

/// File name of the machines inside the config dir.
pub const FILE_NAME: &str = "machines.toml";

/// The profile and name of the machine a new install starts with.
pub const SEED_PROFILE: &str = "file-output-gpgl-cameo2";
pub const SEED_NAME: &str = "File Output";

/// A machine's stable id, `m-<16 hex>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct MachineId(pub String);

impl MachineId {
    /// A fresh id that no machine of `taken` has.
    fn generate(taken: &[Machine]) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        loop {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let mut h = Sha256::new();
            h.update(nanos.to_le_bytes());
            h.update(std::process::id().to_le_bytes());
            h.update(COUNTER.fetch_add(1, Ordering::Relaxed).to_le_bytes());
            let digest = h.finalize();
            let hex: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
            let id = Self(format!("m-{hex}"));
            if !taken.iter().any(|m| m.id == id) {
                return id;
            }
        }
    }
}

/// Where a file machine saves.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "SaveToFile", into = "SaveToFile")]
pub enum SaveTo {
    /// The person picks a file at every send.
    Ask,
    /// Into the folder used last: `None` until the first send picks one.
    /// FlatCraft never makes this folder on its own.
    Remember(Option<PathBuf>),
}

/// How [`SaveTo`] is written in `machines.toml`: `mode = "ask"` or
/// `mode = "remember"`, with `folder` once one was picked.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SaveToFile {
    mode: SaveMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum SaveMode {
    Ask,
    Remember,
}

impl From<SaveToFile> for SaveTo {
    fn from(f: SaveToFile) -> Self {
        match f.mode {
            SaveMode::Ask => SaveTo::Ask,
            SaveMode::Remember => SaveTo::Remember(f.folder),
        }
    }
}

impl From<SaveTo> for SaveToFile {
    fn from(s: SaveTo) -> Self {
        match s {
            SaveTo::Ask => SaveToFile {
                mode: SaveMode::Ask,
                folder: None,
            },
            SaveTo::Remember(folder) => SaveToFile {
                mode: SaveMode::Remember,
                folder,
            },
        }
    }
}

/// What FlatCraft remembers about a machine, never as settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Remembered {
    /// When the machine was last used, RFC 3339.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_used: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mat_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub material_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<Tool>,
    /// The setting of the cap of the blade.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blade: Option<String>,
    /// When a job or the person put in the tool, on a machine with a list of
    /// tools. New in 0.5.0, as `gone`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_at: Option<String>,
    /// The tool in the machine, when it is not in its list any more: an old
    /// job ran again with it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gone: Option<GoneTool>,
    /// The pen of the list that was last in the machine, also while a blade
    /// is in: a new pen step takes it. New in 0.5.0.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pen: Option<String>,
    /// Whether new jobs keep away from earlier cuts, and what the person said
    /// is already cut on each sheet ([`crate::earlier`]). New in 0.6.0.
    #[serde(skip_serializing_if = "crate::earlier::Earlier::is_blank")]
    pub earlier: crate::earlier::Earlier,
    /// The question which blade is in was answered, put away, or passed by
    /// with a job: it is not asked again
    /// ([`crate::session::Session::blade_question`]). New in 0.6.0.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub blade_answered: bool,
}

/// A tool that is not in the list of its machine any more.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoneTool {
    /// `None` for a pen of another computer, known by its name only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// `None` for a job from before the list: it names no blade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// What is in a machine with a list of tools ([`Machine::holds`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub tool: Tool,
    /// `None`: a pen of no name, which is in no list.
    pub id: Option<String>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Machine {
    pub id: MachineId,
    pub name: String,
    /// The plotter profile the machine uses.
    pub profile_id: String,
    /// Where a file or export machine saves; `None` for a machine that
    /// saves no files (USB, the test machine), and then not written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_to: Option<SaveTo>,
    #[serde(default)]
    pub remembered: Remembered,
    /// Where the last job of the machine was saved as a file
    /// ([`crate::save_file`]): the next one starts there. New in 0.5.0;
    /// `None` (and then not written) for a machine that never saved one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_files: Option<PathBuf>,
    /// The blade that was last in the machine, by blade id; `None` means
    /// the first blade of [`Machine::tools`], or without a list the machine
    /// file's first blade.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blade: Option<String>,
    /// When the person put in a new blade, RFC 3339 (UTC, as the cut log
    /// writes its dates, so the two compare as text). A machine with a list
    /// of tools keeps it with each blade, so read
    /// [`Machine::new_blade_mark`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_blade_at: Option<String>,
    /// The tools of the machine, in the order they were added. Empty (and
    /// then not written) for a machine with one blade without a name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<MachineTool>,
    /// The id of the pen in the machine; `None` when a blade is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pen_in: Option<String>,
    /// The serial number of the USB plotter this machine belongs to. Once
    /// saved it is binding: FlatCraft never cuts on another plotter. `None`
    /// for a machine that is not USB, or one added before it was set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// True after a failed send that left the plotter in an unknown state:
    /// it needs to be switched off and on before the next job.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_reset: bool,
    /// Set after a job whose end FlatCraft did not see as done: the mat
    /// may still be in the plotter, so it is unloaded before the next job.
    /// `None` means no such mark, and then not written. A set
    /// `needs_reset` wins over it ([`Machine::mark`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eject: Option<EjectReason>,
    /// The person's zero of this plotter and the check with a cross
    /// ([`ProfileStore::lined_up`]). New in 0.7.0; not written while empty.
    #[serde(default, skip_serializing_if = "PlotterZero::is_empty")]
    pub zero: PlotterZero,
}

/// Why a machine carries an Eject mark: how the last job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EjectReason {
    /// The plotter took the whole job, but FlatCraft never saw it finish.
    EndNotSeen,
    /// The person cancelled the job on the plotter's own panel.
    CancelledAtPlotter,
    /// The job was stopped before the head went home.
    StoppedBeforeHome,
}

/// The mark a machine carries before its next job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkKind {
    /// Switch the plotter off and on (`needs_reset`).
    PowerCycle,
    /// Unload the mat, for this reason.
    Eject(EjectReason),
}

/// True if a machine of `profile` saves files (File Output, an export).
pub fn saves_files(profile: &PlotterProfile) -> bool {
    matches!(kind(profile), MachineKind::File | MachineKind::Export)
}

impl Machine {
    /// The tool of the list with this id.
    pub fn tool(&self, id: &str) -> Option<&MachineTool> {
        self.tools.iter().find(|t| t.id == id && !id.is_empty())
    }

    /// The blade of the list that was last in the machine: the one set,
    /// else the first one. `None` without a list.
    pub fn blade_tool(&self) -> Option<&MachineTool> {
        let mut blades = self.tools.iter().filter(|t| t.is_blade());
        let set = |t: &&MachineTool| Some(&t.id) == self.blade.as_ref();
        blades.clone().find(set).or_else(|| blades.next())
    }

    /// What is in the machine, as far as FlatCraft knows: the start check
    /// asks to take it out. Unlike [`Machine::tool_in`] it knows a pen of no
    /// name and a tool that is gone from the list. `None` without a list.
    pub fn holds(&self) -> Option<Held> {
        let last_blade = self.blade_tool()?;
        let listed = |t: &MachineTool| Held {
            tool: if t.is_pen() { Tool::Pen } else { Tool::Blade },
            id: Some(t.id.clone()),
            name: Some(t.name.clone()),
        };
        if let Some(gone) = &self.remembered.gone {
            let back = match &gone.id {
                Some(id) => self.tool(id),
                None => (self.tools.iter()).find(|t| {
                    let plain = crate::step_tools::plain;
                    let name = gone.name.as_deref().map(plain);
                    t.is_pen() && name == Some(plain(&t.name))
                }),
            };
            return Some(match back {
                Some(back) => listed(back),
                None => Held {
                    tool: self.remembered.tool.unwrap_or(Tool::Blade),
                    id: gone.id.clone(),
                    name: gone.name.clone(),
                },
            });
        }
        let is_in = self.tool_in().unwrap_or(last_blade);
        if is_in.is_blade() && self.remembered.tool == Some(Tool::Pen) {
            return Some(Held {
                tool: Tool::Pen,
                id: None,
                name: None,
            });
        }
        Some(listed(is_in))
    }

    /// The tool of the list that is in the machine: the pen, else the
    /// blade. `None` without a list.
    pub fn tool_in(&self) -> Option<&MachineTool> {
        let pen = self.pen_in.as_deref().and_then(|id| self.tool(id));
        pen.filter(|t| t.is_pen()).or_else(|| self.blade_tool())
    }

    /// When the blade that was last in the machine was new.
    pub fn new_blade_mark(&self) -> Option<&str> {
        match self.blade_tool() {
            Some(t) => t.new_blade_at.as_deref(),
            None => self.new_blade_at.as_deref(),
        }
    }

    /// The blade id in the machine: that of the list, else the one set,
    /// else the machine file's first blade. Without a list the one set
    /// counts only when the machine file has it: FlatCraft 0.4.0 drops the
    /// list and keeps the id of a blade that was in it. The first blade of
    /// a machine without a machine file is the first one of the file when
    /// its preset has one now ([`blade_id`]).
    pub fn blade_of(&self, machine_file: &flatcraft_materials::model::MachineFile) -> String {
        self.blade_tool()
            .map(|t| blade_id(&t.id, machine_file).to_string())
            .or_else(|| {
                self.blade
                    .clone()
                    .filter(|b| machine_file.blades.contains(b))
            })
            .or_else(|| machine_file.blades.first().cloned())
            .unwrap_or_default()
    }

    /// Where the machine saves: a file machine whose file holds nothing
    /// (or a machine that saves no files) remembers, with no folder yet.
    pub fn saving(&self) -> SaveTo {
        self.save_to.clone().unwrap_or(SaveTo::Remember(None))
    }

    /// The mark the machine carries: a power cycle wins, because it also
    /// homes the head; else the Eject mark, if any.
    pub fn mark(&self) -> Option<MarkKind> {
        if self.needs_reset {
            Some(MarkKind::PowerCycle)
        } else {
            self.eject.map(MarkKind::Eject)
        }
    }

    /// True if the machine carries any mark, the "end not seen" Eject
    /// mark included.
    pub fn has_mark(&self) -> bool {
        self.mark().is_some()
    }
}

/// The blade id the cuts of the tool `id` have on a machine with
/// `machine_file`: its own, but [`FIRST_BLADE`] is the first blade of the
/// file. File Output keeps it from a format without a machine file.
///
/// [`FIRST_BLADE`]: crate::machine_tools::FIRST_BLADE
pub(crate) fn blade_id<'a>(
    id: &'a str,
    machine_file: &'a flatcraft_materials::model::MachineFile,
) -> &'a str {
    match machine_file.blades.first() {
        Some(first) if id == crate::machine_tools::FIRST_BLADE => first,
        _ => id,
    }
}

/// The blade of the list of `machine` whose cuts have the blade id `blade` in
/// the log. Every blade the person added has an id of its own. The one that
/// was there before the list has that of the machine file, or none on a
/// plotter without one, so cuts without an id are of it.
pub(crate) fn blade_of_cuts<'m>(
    machine: &'m Machine,
    blade: Option<&str>,
) -> Option<&'m MachineTool> {
    use crate::machine_tools::{FIRST_BLADE, is_added_blade};
    let mut blades = machine.tools.iter().filter(|t| t.is_blade());
    if let Some(id) = blade
        && let Some(same) = blades.clone().find(|t| t.id == id)
    {
        return Some(same);
    }
    let first = blades.find(|t| !is_added_blade(&t.id))?;
    let of_it = match blade {
        None | Some(FIRST_BLADE) => true,
        // The preset got a machine file since: its blades have ids there.
        Some(id) => first.id == FIRST_BLADE && !is_added_blade(id),
    };
    of_it.then_some(first)
}

/// Metres the blade `blade` of `machine` (its id in the list, or the one its
/// cuts have; `None` is the blade that was last in) has cut since it was new.
/// Counted are the sends of the machine that are not test runs and not older
/// than the mark (never a job saved as a file, rated or not: nobody knows on
/// which blade it was cut, or how often), and jobs removed from the journal too
/// ([`crate::cutlog::CutLog::removed_entries`]): the knife cut them.
///
/// Each step counts for its own blade with the length the log has of it. A
/// step that was stopped or failed counts in full, since nobody knows how far
/// it came; one that never began counts nothing. An entry of FlatCraft 0.4.0
/// or older has no length of its steps and counts in full for the one blade
/// it had. A machine without a list has one blade, and all it cut is that
/// one's.
///
/// `None` without a mark, for a mark that is not a time (a hand edit) and for
/// a blade the machine does not have: its age is then not known. Times are
/// compared as times, never as text.
pub fn blade_cut_m(
    log: &crate::cutlog::CutLog,
    machine: &Machine,
    blade: Option<&str>,
) -> Option<f64> {
    use flatcraft_materials::Timestamp;
    let last_in = machine.blade_tool();
    let own = match blade {
        Some(id) if last_in.is_some() => Some(blade_of_cuts(machine, Some(id))?),
        _ => last_in,
    };
    let mark = match own {
        Some(t) => t.new_blade_at.as_deref(),
        None => machine.new_blade_at.as_deref(),
    };
    let since: Timestamp = mark?.parse().ok()?;
    let of_it = |blade: Option<&str>| {
        own.is_none_or(|own| blade_of_cuts(machine, blade).is_some_and(|t| t.id == own.id))
    };
    Some(
        log.entries
            .iter()
            .chain(&log.removed_entries)
            .filter(|e| {
                e.machine_id.as_ref() == Some(&machine.id)
                    && !e.is_test()
                    && !e.is_saved_file()
                    && e.date.parse::<Timestamp>().is_ok_and(|at| at >= since)
            })
            .map(|e| cut_mm_of(e, own.is_some(), &of_it) / 1000.0)
            // The sum of nothing would be -0.0, and the log would say so.
            .fold(0.0, |all, m| all + m),
    )
}

/// What the entry `e` cut with the blade `of_it` says yes to, mm. `by_step`
/// is false for a machine with one blade: it takes the whole job.
fn cut_mm_of(
    e: &crate::cutlog::CutEntry,
    by_step: bool,
    of_it: &impl Fn(Option<&str>) -> bool,
) -> f64 {
    use crate::jobs::StepState;
    if by_step && e.steps.iter().any(|s| s.cut_mm.is_some()) {
        return e
            .steps
            .iter()
            .filter(|s| s.tool == Tool::Blade && s.state != StepState::Pending)
            .filter(|s| of_it(s.blade.as_deref()))
            .filter_map(|s| s.cut_mm)
            .sum();
    }
    if by_step && !e.steps.is_empty() && e.steps.iter().all(|s| s.tool == Tool::Pen) {
        return 0.0;
    }
    let of_a_step = e.steps.iter().find_map(|s| s.blade.as_deref());
    if of_it(e.blade.as_deref().or(of_a_step)) {
        e.size.cut_mm
    } else {
        0.0
    }
}

/// What a machine is, by the profile it points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MachineKind {
    /// A plotter over USB.
    Usb,
    /// The plotter's own commands written to a file.
    File,
    /// A file for another program's cutting software.
    Export,
    /// The developer's test machine.
    Test,
}

impl MachineKind {
    /// True if a job on this kind moves a knife (or pretends to), so it
    /// shows the start check.
    pub fn moves_a_knife(self) -> bool {
        matches!(self, Self::Usb | Self::Test)
    }
}

/// The kind of machine a profile makes.
pub fn kind(profile: &PlotterProfile) -> MachineKind {
    match (&profile.transport, &profile.protocol) {
        (TransportSpec::Usb { .. }, _) => MachineKind::Usb,
        (TransportSpec::Test, _) => MachineKind::Test,
        (TransportSpec::File { .. }, Protocol::Export { .. }) => MachineKind::Export,
        // The simulator is no machine; it counts as a file kind (no knife).
        (TransportSpec::File { .. } | TransportSpec::Simulator, _) => MachineKind::File,
    }
}

/// The family of a USB plotter model: the id of the nearest system preset
/// in the inheritance chain of `id` (`id` itself when it is one), when that
/// preset is a USB plotter and `id` still talks to that model
/// ([`same_plotter_talk`]). `None` for
/// an unknown id, a simulator, a preset that does not resolve, a file,
/// export or test preset, and a copy re-aimed at another dialect or USB id.
pub fn family_root(profiles: &ProfileStore, id: &str) -> Option<String> {
    let listed = profiles.plotters();
    // A loop in the chain never resolves: the walk stops after every
    // preset was seen once.
    let steps = listed.len() + 1;
    let infos: Vec<PresetInfo> = listed
        .into_iter()
        .chain(profiles.developer_plotters())
        .collect();
    let mut at = id;
    let mut root = None;
    for _ in 0..steps {
        let info = infos.iter().find(|i| i.id == at)?;
        if info.simulator {
            return None;
        }
        if info.system {
            root = Some(info.id.clone());
            break;
        }
        at = info.inherits.as_deref()?;
    }
    let root = root?;
    let base = profiles.plotter(&root).ok()?;
    if kind(&base) != MachineKind::Usb {
        return None;
    }
    let own = profiles.plotter(id).ok()?;
    same_plotter_talk(&own, &base).then_some(root)
}

/// True if `a` and `b` talk to the same plotter in the same language. An
/// HPGL cutter is told by its USB ids alone: which form of HPGL it gets and
/// whether a speed goes with it is the person's choice for that cutter.
pub fn same_plotter_talk(a: &PlotterProfile, b: &PlotterProfile) -> bool {
    let language = match (&a.protocol, &b.protocol) {
        (Protocol::Hpgl { .. }, Protocol::Hpgl { .. }) => true,
        (x, y) => x == y,
    };
    language && a.transport == b.transport
}

/// The chain of the preset `id` in `infos`: itself, what it inherits from,
/// and so on. A loop ends once every preset was seen.
fn chain<'a>(infos: &'a [PresetInfo], id: &str) -> impl Iterator<Item = &'a PresetInfo> {
    let find = |id: &str| infos.iter().find(|i| i.id == id);
    std::iter::successors(find(id), move |i| {
        i.inherits
            .as_deref()
            .and_then(|p| infos.iter().find(|i| i.id == p))
    })
    .take(infos.len())
}

/// True if the preset `id` is `of` or inherits from it, over any number of
/// presets of `infos`.
pub fn follows(infos: &[PresetInfo], id: &str, of: &str) -> bool {
    id == of || chain(infos, id).any(|i| i.id == of)
}

/// The built-in preset at the root of the preset `id`: itself when it is
/// one. `None` for a preset that inherits from none.
pub fn built_in_root<'a>(infos: &'a [PresetInfo], id: &str) -> Option<&'a str> {
    chain(infos, id).find(|i| i.system).map(|i| i.id.as_str())
}

/// The presets of the USB plotter model `root`: the system preset `root`
/// first, then every user preset in its family ([`family_root`]), in the
/// order of [`ProfileStore::plotters`]. Empty when `root` is not a USB
/// system preset.
pub fn usb_family(profiles: &ProfileStore, root: &str) -> Vec<PresetInfo> {
    if family_root(profiles, root).as_deref() != Some(root) {
        return Vec::new();
    }
    let list = profiles.plotters();
    let Some(head) = list.iter().find(|i| i.id == root).cloned() else {
        return Vec::new();
    };
    let mut out = vec![head];
    out.extend(list.into_iter().filter(|i| {
        !i.system
            && !i.simulator
            && !i.developer
            && family_root(profiles, &i.id).as_deref() == Some(root)
    }));
    out
}

/// True if the presets `a` and `b` drive the same plotter model: the same
/// preset, or two presets of one USB family ([`family_root`]).
pub fn same_plotter(profiles: &ProfileStore, a: &str, b: &str) -> bool {
    a == b
        || matches!(
            (family_root(profiles, a), family_root(profiles, b)),
            (Some(x), Some(y)) if x == y
        )
}

/// The preset `preset_id` with every mat where it lies in the plotter of
/// `machine` ([`ProfileStore::lined_up`]): the one way from a preset to a job,
/// so its picture, its plan and its bytes cannot differ.
///
/// The machine's own zero counts for a plotter over USB and for the simulator
/// that plays it. A file and the test machine have the shipped value, as
/// everybody without a machine. Nor does it count for a `preset_id` of
/// another model than that of the machine. What keeps a zero with the plotter
/// it was measured on is
/// [`Session::set_machine_preset`](crate::session::Session::set_machine_preset),
/// which takes only presets of the same model: nothing here sees that a file
/// was changed by hand.
///
/// Never for a job that is frozen or stored: that one has its preset.
pub fn lined_up_on(
    profiles: &ProfileStore,
    preset_id: &str,
    machine: Option<&Machine>,
) -> Result<PlotterProfile, ProfileError> {
    let preset = profiles.plotter(preset_id)?;
    let lands = matches!(
        preset.transport,
        TransportSpec::Usb { .. } | TransportSpec::Simulator
    );
    let of_this_model = |m: &&Machine| {
        let (a, b) = (imitated_or_self(&m.profile_id), imitated_or_self(preset_id));
        lands && !m.zero.is_empty() && same_plotter(profiles, a, b)
    };
    let own = machine.filter(of_this_model).map(|m| &m.zero);
    Ok(profiles.lined_up(preset, own))
}

/// True if `profile` writes the plotter's own commands to a file (kind
/// [`MachineKind::File`] with a File transport): not an export, not the
/// simulator.
fn writes_plotter_file(profile: &PlotterProfile) -> bool {
    matches!(profile.transport, TransportSpec::File { .. }) && kind(profile) == MachineKind::File
}

/// True if `id` is one of the shipped File Output presets (GPGL or an
/// HPGL form), not a user preset derived from one.
pub fn shipped_file_output(profiles: &ProfileStore, id: &str) -> bool {
    flatcraft_device::presets::is_system(id)
        && profiles.plotter(id).is_ok_and(|p| writes_plotter_file(&p))
}

/// True if a job of a document on the preset `doc` plans with the
/// preset `machine` of the machine it goes to: the two drive the same
/// plotter model ([`same_plotter`]), or the document is on a shipped File
/// Output preset ([`shipped_file_output`]) and the machine is a File
/// Output machine. Its Format is what the person sees and sets in Manage
/// machines, so it decides what is written, both ways. A user preset
/// derived from File Output keeps its own format.
pub fn plans_with_machine(profiles: &ProfileStore, machine: &str, doc: &str) -> bool {
    same_plotter(profiles, machine, doc)
        || (shipped_file_output(profiles, doc)
            && profiles
                .plotter(machine)
                .is_ok_and(|p| writes_plotter_file(&p)))
}

/// Why a machine cannot save without asking the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NeedsAsk {
    /// The machine is set to "Always ask".
    AlwaysAsk,
    /// The machine remembers a folder, but none was picked yet (a new
    /// machine before its first send).
    NoFolderYet,
    /// The remembered folder is gone (an unplugged drive, a renamed
    /// folder; see [`folder_gone`]).
    Missing(PathBuf),
    /// A file sits where the remembered folder should be. Nobody is
    /// asked: a write fails with its reason.
    NotAFolder(PathBuf),
    /// The remembered folder cannot be checked (no permission, say): the
    /// reason. It is not missing, and nothing makes it.
    Unreadable(PathBuf, String),
}

/// True if the folder `p` is gone: only "not found" counts. A folder that
/// cannot be checked (no permission) or a file in its place is not gone:
/// a write there fails with its reason. The one test the Send line,
/// `machines.list`, the runner and the folder picker share.
pub fn folder_gone(p: &Path) -> bool {
    matches!(std::fs::metadata(p), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// The folder a machine saves into, or why it cannot.
pub fn save_folder(machine: &Machine) -> Result<PathBuf, NeedsAsk> {
    match &machine.saving() {
        SaveTo::Ask => Err(NeedsAsk::AlwaysAsk),
        SaveTo::Remember(None) => Err(NeedsAsk::NoFolderYet),
        SaveTo::Remember(Some(p)) if folder_gone(p) => Err(NeedsAsk::Missing(p.clone())),
        SaveTo::Remember(Some(p)) => match std::fs::metadata(p) {
            Ok(m) if m.is_dir() => Ok(p.clone()),
            Ok(_) => Err(NeedsAsk::NotAFolder(p.clone())),
            Err(e) => Err(NeedsAsk::Unreadable(p.clone(), e.to_string())),
        },
    }
}

/// True if a send to the file machine `machine` waits for the person to
/// pick a folder: it asks at every send, has no folder yet, or its folder
/// is gone.
pub fn needs_a_pick(machine: &Machine) -> bool {
    matches!(
        save_folder(machine),
        Err(NeedsAsk::AlwaysAsk | NeedsAsk::NoFolderYet | NeedsAsk::Missing(_))
    )
}

/// Held for each read-modify-write of `machines.toml` in this process
/// ([`Machines::update`]).
static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The machines of an installation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Machines {
    #[serde(rename = "machine")]
    pub list: Vec<Machine>,
}

impl Machines {
    /// The machines of a new install: File Output, remembering `folder`
    /// (`None` on a real new install: the first send picks one).
    pub fn seeded(folder: Option<PathBuf>) -> Self {
        let mut m = Self::default();
        m.list.push(Machine {
            id: MachineId::generate(&m.list),
            name: SEED_NAME.into(),
            profile_id: SEED_PROFILE.into(),
            save_to: Some(SaveTo::Remember(folder)),
            remembered: Remembered::default(),
            job_files: None,
            blade: None,
            new_blade_at: None,
            tools: Vec::new(),
            pen_in: None,
            serial: None,
            needs_reset: false,
            eject: None,
            zero: Default::default(),
        });
        m
    }

    /// Reads the file. A missing file is an error of kind `NotFound` inside
    /// the text, so callers use [`Machines::load`]; a file that cannot be
    /// read or parsed is an error that names it. An empty file is a broken
    /// one: FlatCraft writes `machine = []` for no machines.
    pub fn read(config_dir: &Path) -> Result<Self, String> {
        Self::read_checked(config_dir).map_err(|e| e.message(&config_dir.join(FILE_NAME)))
    }

    /// [`Machines::read`], saying what kind of thing is wrong.
    pub(crate) fn read_checked(config_dir: &Path) -> Result<Self, ReadError> {
        let path = config_dir.join(FILE_NAME);
        let bytes = std::fs::read(&path).map_err(|e| {
            let kind = match e.kind() {
                io::ErrorKind::NotFound => return ReadError::Missing(e.to_string()),
                _ if path.is_dir() => ProblemKind::Folder,
                _ => ProblemKind::NoAccess,
            };
            ReadError::Unopened(kind, e.to_string())
        })?;
        let damaged = |reason: String| ReadError::Damaged {
            reason,
            bytes: bytes.clone(),
        };
        if bytes.is_empty() {
            return Err(damaged("the file is empty".into()));
        }
        let text = std::str::from_utf8(&bytes).map_err(|e| damaged(e.to_string()))?;
        toml::from_str(text).map_err(|e| {
            // The first line says where, the message what.
            let shown = e.to_string();
            let at = shown.lines().next().unwrap_or_default();
            damaged(format!("{at}: {}", e.message().trim().replace('\n', ", ")))
        })
    }

    /// Writes the seeded list (File Output with no folder yet) when there
    /// is no machines file yet, so every process sees the same ids. A file
    /// another process wrote first is kept. No folder is made.
    pub fn seed_if_missing(config_dir: &Path) -> io::Result<()> {
        if config_dir.join(FILE_NAME).try_exists()? {
            return Ok(());
        }
        let (_, written) = Self::update(config_dir, &Self::seeded(None), |_| {});
        written
    }

    /// Loads the machines. A missing file is seeded first, so the ids are
    /// stable across processes. A file that cannot be read gives the seeded
    /// list in memory, with a warning on stderr.
    pub fn load(config_dir: &Path) -> Self {
        Self::load_reporting(config_dir).0
    }

    /// [`Machines::load`], with what was wrong with a file that is there.
    pub(crate) fn load_reporting(config_dir: &Path) -> (Self, Option<ReadError>) {
        if let Err(e) = Self::seed_if_missing(config_dir) {
            eprintln!("warning: cannot write {FILE_NAME}: {e}");
        }
        match Self::read_checked(config_dir) {
            Ok(machines) => (machines, None),
            Err(e) => {
                let why = e.message(&config_dir.join(FILE_NAME));
                eprintln!("warning: {why}. Using the default machines.");
                (Self::seeded(None), Some(e))
            }
        }
    }

    /// Writes the machines crash-safely, over whatever file is there. The
    /// app writes only through [`Machines::update`], which never writes
    /// over a file it cannot read; tests call this to set up a config dir.
    pub fn save(&self, config_dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(config_dir)?;
        let path = config_dir.join(FILE_NAME);
        let text = toml::to_string_pretty(self).map_err(io::Error::other)?;
        flatcraft_device::fsio::write_atomic(&path, text.as_bytes())
    }

    /// Changes only what `change` touches: re-reads the file, applies
    /// `change`, writes it and returns the fresh copy, so a change another
    /// FlatCraft process stored meanwhile is kept. `current` is the base
    /// when the file is missing. A file that is there but cannot be read is
    /// never written over (it may hold a reset mark this copy lacks): the
    /// error comes back and nothing is written. The returned copy holds the
    /// change even when writing failed or was refused.
    ///
    /// Every write of the machines in this process goes through here,
    /// one at a time ([`WRITE_LOCK`]): the window's Add and the runner's
    /// remembered folder and last use never drop each other's change.
    /// Across processes the machines file lock
    /// ([`crate::locks::MachinesFileLock`]) is held from the read to the
    /// write, so a reset mark another FlatCraft saves meanwhile is never
    /// written over. Lock order: `WRITE_LOCK`, then the file lock. A lock
    /// file that cannot be made or locked (a file system without locks)
    /// leaves only the in-process lock, with a warning.
    pub fn update(
        config_dir: &Path,
        current: &Machines,
        change: impl FnOnce(&mut Machines),
    ) -> (Machines, io::Result<()>) {
        let changed = Self::try_update(config_dir, current, |all| {
            change(all);
            Ok::<_, std::convert::Infallible>(())
        });
        match changed {
            Ok(((), fresh, written)) => (fresh, written),
            Err((never, _)) => match never {},
        }
    }

    /// Like [`Machines::update`], for a `change` that can refuse: then
    /// nothing is written, and its reason comes back with the machines as
    /// the file has them.
    pub(crate) fn try_update<T, E>(
        config_dir: &Path,
        current: &Machines,
        change: impl FnOnce(&mut Machines) -> Result<T, E>,
    ) -> Result<(T, Machines, io::Result<()>), (E, Machines)> {
        let _one_at_a_time = WRITE_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _across_processes = crate::locks::MachinesFileLock::wait(config_dir)
            .inspect_err(|e| say_on_stderr!("warning: cannot lock {FILE_NAME} for a change: {e}"))
            .ok();
        let path = config_dir.join(FILE_NAME);
        // A file whose presence cannot be checked counts as there.
        let stored = match path.try_exists().unwrap_or(true) {
            true => Some(Self::read(config_dir)),
            false => None,
        };
        let (mut fresh, broken) = match stored {
            Some(Ok(stored)) => (stored, None),
            Some(Err(e)) => (current.clone(), Some(e)),
            None => (current.clone(), None),
        };
        let before = fresh.clone();
        let done = match change(&mut fresh) {
            Ok(done) => done,
            Err(reason) => return Err((reason, before)),
        };
        let written = match broken {
            Some(e) => Err(io::Error::other(format!(
                "{}, so FlatCraft does not write over it. Fix the file, or move it away to start a new one.",
                e.lines().next().unwrap_or_default().trim_end_matches('.')
            ))),
            None => fresh.save(config_dir),
        };
        Ok((done, fresh, written))
    }

    /// True if a machine other than `except` is called `name`, ignoring case.
    fn name_taken(&self, name: &str, except: Option<&MachineId>) -> bool {
        self.list
            .iter()
            .any(|m| Some(&m.id) != except && m.name.to_lowercase() == name.to_lowercase())
    }

    /// Adds a machine of the profile `profile`, named like the preset (with
    /// " 2", " 3" and so on when that name is taken), with no folder yet.
    pub fn add(&mut self, profile: &PresetInfo, saves_files: bool) -> MachineId {
        self.add_with_serial(profile, saves_files, None)
    }

    /// Like [`Machines::add`], for a USB machine bound to the plotter with
    /// `serial` (the one the person picked in the window). A blank serial,
    /// and any serial for a machine that saves files, is dropped.
    pub fn add_with_serial(
        &mut self,
        profile: &PresetInfo,
        saves_files: bool,
        serial: Option<String>,
    ) -> MachineId {
        // A file machine has no plotter, and a blank serial is none (R30).
        let serial = serial
            .filter(|s| !s.trim().is_empty())
            .filter(|_| !saves_files);
        let mut name = profile.name.clone();
        let mut n = 2;
        while self.name_taken(&name, None) {
            name = format!("{} {n}", profile.name);
            n += 1;
        }
        let id = MachineId::generate(&self.list);
        self.list.push(Machine {
            id: id.clone(),
            name,
            profile_id: profile.id.clone(),
            save_to: saves_files.then_some(SaveTo::Remember(None)),
            remembered: Remembered::default(),
            job_files: None,
            blade: None,
            new_blade_at: None,
            tools: Vec::new(),
            pen_in: None,
            serial,
            needs_reset: false,
            eject: None,
            zero: Default::default(),
        });
        id
    }

    /// Renames a machine. An empty name and a name another machine has (any
    /// case) are refused.
    pub fn rename(&mut self, id: &MachineId, name: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() {
            return Err("A machine needs a name.".into());
        }
        if self.name_taken(name, Some(id)) {
            return Err(format!("Another machine is already called {name}."));
        }
        match self.list.iter_mut().find(|m| &m.id == id) {
            Some(m) => {
                m.name = name.to_string();
                Ok(())
            }
            None => Err("That machine is gone.".into()),
        }
    }

    pub fn remove(&mut self, id: &MachineId) {
        self.list.retain(|m| &m.id != id);
    }

    pub fn get(&self, id: &MachineId) -> Option<&Machine> {
        self.list.iter().find(|m| &m.id == id)
    }

    /// The machine of `profile_id` that was used last, else the first one.
    pub fn for_profile(&self, profile_id: &str) -> Option<&Machine> {
        let mut best: Option<&Machine> = None;
        for m in self.list.iter().filter(|m| m.profile_id == profile_id) {
            if best.is_none_or(|b| m.remembered.last_used > b.remembered.last_used) {
                best = Some(m);
            }
        }
        best
    }

    /// The File Output machine: where a file preset without a machine of
    /// its own (a user preset derived from File Output) saves. The machine
    /// on the seed preset ([`SEED_PROFILE`]) that was used last. When no
    /// machine is on the seed preset, the fallback is the first machine in
    /// list order whose preset has a File transport and is of kind
    /// [`MachineKind::File`] (a file of the plotter's commands); when it
    /// was used last does not count. So the seeded machine is still found
    /// after its Format changed (the seed has no fixed id; it is the first
    /// machine of every install). An export or simulator machine never
    /// takes one.
    pub fn file_output(&self, profiles: &ProfileStore) -> Option<&Machine> {
        self.for_profile(SEED_PROFILE).or_else(|| {
            self.list.iter().find(|m| {
                profiles.plotter(&m.profile_id).is_ok_and(|p| {
                    matches!(p.transport, TransportSpec::File { .. })
                        && kind(&p) == MachineKind::File
                })
            })
        })
    }

    /// The machine a document on the plotter preset `plotter_id` cuts on:
    /// a machine on that very preset ([`Machines::for_profile`]), else the
    /// one used last (the first on a tie) among the machines on another
    /// preset of the same USB plotter model ([`same_plotter`]), so a
    /// document on the system preset finds the machine that cuts with a
    /// copy of it, and the other way round. A file, export, test or
    /// simulator preset matches only exactly. The family of `plotter_id`
    /// is resolved once, and each machine's preset once.
    pub fn for_plotter(&self, profiles: &ProfileStore, plotter_id: &str) -> Option<&Machine> {
        if let Some(m) = self.for_profile(plotter_id) {
            return Some(m);
        }
        let root = family_root(profiles, plotter_id)?;
        let mut best: Option<&Machine> = None;
        for m in &self.list {
            if best.is_none_or(|b| m.remembered.last_used > b.remembered.last_used)
                && family_root(profiles, &m.profile_id).as_deref() == Some(root.as_str())
            {
                best = Some(m);
            }
        }
        best
    }

    /// The machine a design on the plotter preset `plotter_id` goes to:
    /// `pick`, the person's, while the design can be planned with it
    /// ([`plans_with_machine`]), else [`Machines::for_plotter`], else for a
    /// file preset without a machine of its own the File Output machine.
    pub fn for_design(
        &self,
        profiles: &ProfileStore,
        pick: Option<&MachineId>,
        plotter_id: &str,
    ) -> Option<&Machine> {
        let files = || {
            let p = profiles.plotter(plotter_id).ok()?;
            matches!(p.transport, TransportSpec::File { .. })
                .then(|| self.file_output(profiles))
                .flatten()
        };
        pick.and_then(|id| self.get(id))
            .filter(|m| plans_with_machine(profiles, &m.profile_id, plotter_id))
            .or_else(|| self.for_plotter(profiles, plotter_id))
            .or_else(files)
    }

    /// Marks the machine `id` as needing a reset (the plotter off and on)
    /// after a failed send, in the file and in this copy. Only the flag
    /// changes.
    pub fn mark_needs_reset(&mut self, config_dir: &Path, id: &MachineId) -> io::Result<()> {
        self.set_needs_reset(config_dir, id, true)
    }

    /// Clears every mark of the machine `id` (the reset mark and the Eject
    /// mark), in the file and in this copy. Only the marks change.
    pub fn clear_reset(&mut self, config_dir: &Path, id: &MachineId) -> io::Result<()> {
        self.set_marks(config_dir, id, false, None)
    }

    /// Sets both marks of the machine `id` at once, in one write of the
    /// file and in this copy. Only the marks change.
    pub fn set_marks(
        &mut self,
        config_dir: &Path,
        id: &MachineId,
        needs_reset: bool,
        eject: Option<EjectReason>,
    ) -> io::Result<()> {
        let set = |m: &mut Machines| {
            if let Some(m) = m.list.iter_mut().find(|m| &m.id == id) {
                m.needs_reset = needs_reset;
                m.eject = eject;
            }
        };
        let (fresh, written) = Self::update(config_dir, self, set);
        *self = fresh;
        written
    }

    /// Sets (`on`) or clears the reset mark of the machine `id`, in the
    /// file and in this copy. Only that flag changes: an Eject mark stays.
    pub(crate) fn set_needs_reset(
        &mut self,
        config_dir: &Path,
        id: &MachineId,
        on: bool,
    ) -> io::Result<()> {
        let set = |m: &mut Machines| {
            if let Some(m) = m.list.iter_mut().find(|m| &m.id == id) {
                m.needs_reset = on;
            }
        };
        let (fresh, written) = Self::update(config_dir, self, set);
        *self = fresh;
        written
    }

    /// Points the USB machine `id` at the plotter with `serial` (a blank
    /// serial is none), in the file and in this copy. Only the serial
    /// changes: a reset mark stays, because the plotter the machine was on
    /// may still hold part of a job.
    pub fn set_serial(
        &mut self,
        config_dir: &Path,
        id: &MachineId,
        serial: Option<String>,
    ) -> io::Result<()> {
        let (fresh, written) = Self::update(config_dir, self, |m| m.put_serial(id, serial));
        *self = fresh;
        written
    }

    /// [`Machines::set_serial`] in this copy only, for a caller that writes
    /// through [`Machines::update`] itself (to check something under its
    /// lock first).
    pub fn put_serial(&mut self, id: &MachineId, serial: Option<String>) {
        if let Some(m) = self.list.iter_mut().find(|m| &m.id == id) {
            m.serial = serial.filter(|s| !s.trim().is_empty());
        }
    }

    /// The plotter presets the machine `id` may switch to: its USB model's
    /// family ([`usb_family`]), the system preset first. Empty for a
    /// machine that is not on USB, an unknown machine, and a machine whose
    /// preset is gone or no longer talks to its model.
    pub fn presets_for(&self, profiles: &ProfileStore, id: &MachineId) -> Vec<PresetInfo> {
        self.get(id)
            .and_then(|m| family_root(profiles, &m.profile_id))
            .map(|root| usb_family(profiles, &root))
            .unwrap_or_default()
    }

    /// The machines that use the preset `id`, in list order.
    pub fn users_of(&self, id: &str) -> Vec<&Machine> {
        self.list.iter().filter(|m| m.profile_id == id).collect()
    }

    /// The machines whose values change with the preset `id`: on it, or on a
    /// preset of the person's that inherits from it ([`follows`]). `infos`:
    /// every preset.
    pub fn followers_of(&self, infos: &[PresetInfo], id: &str) -> Vec<&Machine> {
        self.list
            .iter()
            .filter(|m| follows(infos, &m.profile_id, id))
            .collect()
    }

    /// The USB machines that may use the preset `id` and do not:
    /// [`Machines::presets_for`] lists it for them. The family of `id` is
    /// resolved once, and each machine's preset once.
    pub fn could_use(&self, profiles: &ProfileStore, id: &str) -> Vec<&Machine> {
        let Some(root) = family_root(profiles, id) else {
            return Vec::new();
        };
        if !usb_family(profiles, &root).iter().any(|p| p.id == id) {
            return Vec::new();
        }
        self.list
            .iter()
            .filter(|m| {
                m.profile_id != id
                    && family_root(profiles, &m.profile_id).as_deref() == Some(root.as_str())
            })
            .collect()
    }

    /// Points the machine `id` at the plotter preset `profile_id`, in this
    /// copy only, for a caller that writes through [`Machines::update`]
    /// (`Session::set_machine_preset` checks the machine is idle there).
    pub fn put_profile(&mut self, id: &MachineId, profile_id: &str) {
        if let Some(m) = self.list.iter_mut().find(|m| &m.id == id) {
            m.profile_id = profile_id.to_string();
        }
    }

    /// Sets the folder of the machine `id`: it saves there from now on
    /// ("remember" with that folder), in the file and in this copy.
    pub fn set_folder(
        &mut self,
        config_dir: &Path,
        id: &MachineId,
        folder: &Path,
    ) -> io::Result<()> {
        let set = |m: &mut Machines| {
            if let Some(m) = m.list.iter_mut().find(|m| &m.id == id) {
                m.save_to = Some(SaveTo::Remember(Some(folder.to_path_buf())));
            }
        };
        let (fresh, written) = Self::update(config_dir, self, set);
        *self = fresh;
        written
    }
}
