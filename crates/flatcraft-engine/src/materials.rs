//! Material data glue: which material machine a plotter profile uses, the
//! material database the session holds, and what a job step cuts with.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use flatcraft_core::document::{Document, Step, StepId, Tool};
use flatcraft_device::profile::{GpglDialect, PlotterProfile, Protocol, imitated_or_self};
use flatcraft_device::store::ProfileStore;
use flatcraft_materials::layers::{IdResolution, Kind, MaterialRef};
use flatcraft_materials::mapping::Mapping;
use flatcraft_materials::model::MachineFile;
use flatcraft_materials::observe::PoolKey;
use flatcraft_materials::record::{CutResult, OwnRecord};
use flatcraft_materials::resolved::{
    FitInput, NO_DATA, Ranges, Values, join_notes, pool_weights, start_is_of_another_blade,
    start_key, start_of, suggestion_for, suggestion_from_start,
};
use flatcraft_materials::setting::{SettingQuery, SettingState, choose_pool, other_pool_note};
use flatcraft_materials::suggest::Suggestion;
use flatcraft_materials::{
    Database, MaterialProfile, Materials, OwnLayer, Timestamp, ValueSource, mapping,
};

use crate::commands::steps::{PEN_FORCE, PEN_SPEED};
use crate::cutlog::{CutEntry, CutLog, WorkedBlade};
use crate::machine_tools::MachineTool;
use crate::machines::{Machine, MachineId, blade_id};
use crate::session::{CommandError, CutLogKey, Session};
use crate::step_tools::has_several_blades;
use crate::step_tools::same_angle;

mod own_materials;
mod panel;
mod records;
mod view;
pub use own_materials::*;
pub use panel::*;
pub use records::*;
pub use view::*;

/// The material machine of the plotter `plotter_id` (`material_machine`,
/// inherited), or `None` for an export-only profile, an unknown id or a
/// profile that does not load. A simulator gives its plotter's machine.
pub fn material_machine_of(profiles: &ProfileStore, plotter_id: &str) -> Option<String> {
    profiles
        .plotter(imitated_or_self(plotter_id))
        .ok()?
        .material_machine
}

/// The own records "Your setting" reads: all but those that named no machine
/// model when they were written ([`CutLog::named_later`]), and those of an
/// HPGL cut (ruling X2). The setting is the 1-10 speed and force, which an
/// HPGL job never sends (force not at all, speed only as the preset's VS), so
/// such a record neither makes nor ends it; its passes alone make no setting.
/// It still counts everywhere else (the fit, the results list). The reader
/// sees only the log: an HPGL entry rated through `record_rating_loaded`
/// after it was archived still counts. A compaction keeps rated HPGL cuts
/// in the log, so no other one does.
pub(crate) fn setting_records(log: &CutLog) -> Cow<'_, [OwnRecord]> {
    setting_records_of(log, Cow::Borrowed(log.records()))
}

/// [`setting_records`] of `records`, which come from `log`.
fn setting_records_of<'a>(log: &CutLog, records: Cow<'a, [OwnRecord]>) -> Cow<'a, [OwnRecord]> {
    let hpgl: std::collections::HashSet<&str> = log
        .entries
        .iter()
        .filter(|e| e.language == crate::cutlog::CutLanguage::Hpgl)
        .map(|e| e.id.as_str())
        .collect();
    if hpgl.is_empty() && log.named_later.is_empty() {
        return records;
    }
    Cow::Owned(
        records
            .iter()
            .filter(|r| r.local.entry.as_deref().is_none_or(|e| !hpgl.contains(e)))
            .filter(|r| !log.named_later.contains(&r.local.id))
            .cloned()
            .collect(),
    )
}

/// Why Steady feed stays off on a plotter whose preset has no such
/// capability (export presets included).
pub const STEADY_NO_CAPABILITY: &str = "This plotter has no Steady feed, so it stays off here. If yours does have it, turn on Steady feed in its preset (Machines, Presets).";

/// Why Steady feed stays off on a plotter that is no Cameo12 one.
pub const STEADY_NOT_CAMEO12: &str = "Steady feed works on the Cameo 1, Cameo 2 and Portrait 1 for now. Newer plotters cannot be told to turn it off again, so FlatCraft leaves it off there.";

/// Why a job on `plotter` never asks for Steady feed (track enhancing),
/// whatever its material says, or `None` when it may. `docs/protocol/gpgl.md`:
/// a job asks for it (`FY0`) only on a Cameo12 plotter; on Cameo3+ and
/// Cameo4+ FlatCraft leaves it off. The material's own setting is never
/// changed by this.
pub fn steady_feed_why(plotter: &PlotterProfile) -> Option<&'static str> {
    if !plotter.capabilities.track_enhancing {
        Some(STEADY_NO_CAPABILITY)
    } else if plotter.protocol
        != (Protocol::Gpgl {
            dialect: GpglDialect::Cameo12,
        })
    {
        Some(STEADY_NOT_CAMEO12)
    } else {
        None
    }
}

/// The material `step` names on this computer, for its facts and its
/// name: the material itself, else its type, else `default` (see
/// [`Materials::resolve_id`]). `None` only when even `default` is unknown.
pub fn step_material(materials: &Materials, step: &Step, default: &str) -> Option<MaterialRef> {
    materials.material_ref(&find_material(materials, step, default).id)
}

/// The id [`step_material`] goes by, and the line that says so when it is
/// not the step's own material.
pub(crate) fn find_material(materials: &Materials, step: &Step, default: &str) -> IdResolution {
    materials.resolve_id(
        &step.material_id,
        Some(step.material_type.as_str()).filter(|t| !t.is_empty()),
        &step.material_name,
        default,
    )
}

/// The speed `step` runs with: its own, else that of `m`, the material
/// resolved for it. A pen has nothing to do with the material: without a
/// number of its own it draws like a new pen step ([`PEN_SPEED`]).
pub fn speed_of(step: &Step, m: &MaterialProfile) -> u8 {
    step.speed.unwrap_or(match step.tool {
        Tool::Pen => PEN_SPEED,
        Tool::Blade => m.speed,
    })
}

/// The force `step` presses with: as [`speed_of`], with [`PEN_FORCE`].
pub fn force_of(step: &Step, m: &MaterialProfile) -> u8 {
    step.force.unwrap_or(match step.tool {
        Tool::Pen => PEN_FORCE,
        Tool::Blade => m.force,
    })
}

/// The speed ([`speed_of`]), the force ([`force_of`]) and the passes `step`
/// is cut with. A pen draws each line once, whatever the passes say.
pub(crate) fn values_of_cut(step: &Step, m: &MaterialProfile) -> (u8, u8, u32) {
    let passes = match step.tool {
        Tool::Pen => 1,
        Tool::Blade => step.passes.unwrap_or(m.passes),
    };
    (speed_of(step, m), force_of(step, m), passes)
}

/// Where the values `step` cuts with come from: [`ValueSource::Override`]
/// when its speed, its force or its passes override differs from the
/// resolved value in `m`, else `m`'s source. A pen draws each line once:
/// its passes count for nothing. An export stays
/// [`ValueSource::NoMachine`]: the other app sets the values.
pub fn source_with(step: &Step, m: &MaterialProfile) -> ValueSource {
    if m.source == ValueSource::NoMachine {
        return ValueSource::NoMachine;
    }
    let differs = speed_of(step, m) != m.speed
        || force_of(step, m) != m.force
        || (step.tool == Tool::Blade && step.passes.is_some_and(|v| v != m.passes));
    if differs {
        ValueSource::Override
    } else {
        m.source
    }
}

/// `step` with neither its own passes nor its own blade setting: what the
/// material gives on its own, the base the Job card and the start check
/// compare the step's values with.
pub fn plain_step(step: &Step) -> Step {
    let mut plain = step.clone();
    plain.passes = None;
    plain.blade_setting = None;
    plain
}

/// True when the values `step` cuts with differ from what its material
/// gives without the step's own settings (`plain`, resolved from
/// [`plain_step`]): its speed, force, passes and blade depth, where `m` is
/// the material resolved for the step itself (its own pool). The Job card
/// says "set by hand" then, and so does the start check: the card compares
/// values, not where they come from. A pen draws each line once with no
/// blade, so only its speed and force count.
pub fn set_by_hand(step: &Step, m: &MaterialProfile, plain: &MaterialProfile) -> bool {
    if speed_of(step, m) != plain.speed || force_of(step, m) != plain.force {
        return true;
    }
    if step.tool == Tool::Pen {
        return false;
    }
    step.passes.unwrap_or(m.passes) != plain.passes || step_depth(step, m) != plain.blade_depth
}

/// [`source_with`] for a step that may set its own passes or blade:
/// [`ValueSource::Override`] when [`set_by_hand`], else where the
/// material's own values come from (`plain`'s source). An export stays
/// [`ValueSource::NoMachine`].
pub fn source_against(step: &Step, m: &MaterialProfile, plain: &MaterialProfile) -> ValueSource {
    if m.source == ValueSource::NoMachine {
        ValueSource::NoMachine
    } else if set_by_hand(step, m, plain) {
        ValueSource::Override
    } else {
        plain.source
    }
}

/// Refuses a blade step whose force nothing gives with the no-data line:
/// nothing is known about its material ([`ValueSource::NoData`]) and the
/// step sets no force of its own. FlatCraft never cuts with an invented
/// force: a speed or passes override alone is refused too, while a force
/// set by hand or a force ladder run (which sets its force) cuts. A pen
/// draws whatever the material.
pub fn refuse_no_data(step: &Step, m: &MaterialProfile) -> Result<(), CommandError> {
    if invented_values(step, m) {
        return Err(CommandError::Refused(NO_DATA.into()));
    }
    Ok(())
}

/// True when the blade step would cut with values nobody knows: its
/// material has no data on this machine (the plotter's lowest values
/// stand in) and no force was typed by hand. Such values are never cut
/// and never saved as a setting.
pub fn invented_values(step: &Step, m: &MaterialProfile) -> bool {
    step.tool == Tool::Blade && m.source == ValueSource::NoData && step.force.is_none()
}

/// Whether a blade of `plotter` has a cap with numbers only when the person
/// says so: the numbers of the materials are those of Silhouette caps, and an
/// HPGL cutter has none of them.
pub(crate) fn caps_only_if_said(plotter: &PlotterProfile) -> bool {
    matches!(plotter.protocol, Protocol::Hpgl { .. })
}

/// The numbers of a cap nobody knows more about.
const CAP_NUMBERS: [u8; 2] = [1, 10];

/// Why "Save as my setting" is dimmed while [`invented_values`] holds.
pub const NOTHING_TO_SAVE: &str = "FlatCraft knows nothing about this material on this machine yet, so there are no values to save. Cut a force ladder first, or type the force that works in the cut values.";

/// Why a step takes no cap setting while FlatCraft knows of no numbered cap
/// on its blade ([`Session::numbered_cap`]).
pub const NO_NUMBERED_CAP: &str = "This blade has no numbered cap. If yours has one, turn on Has a numbered cap for it in Machines. If not, set the blade by hand and write it in the step's note.";

/// Why "Save as my setting" is dimmed while the values of a step name no
/// blade and the machine has several.
pub fn save_unknown_blade_why(now: &str) -> String {
    format!(
        "FlatCraft does not know which blade the values of this step are for. Press \"These are for the {now}\" on the Job card in Prepare, or type them again."
    )
}

/// Why "Save as my setting" is dimmed while the values of a step were typed
/// for another blade ([`Session::values_of_other_blade`]).
pub fn save_other_blade_why(was: &str, now: &str) -> String {
    format!(
        "The values of this step were typed for {was}, and it cuts with {now}. Saved, they would count as a setting of the wrong blade. Type the force that works with {now}, then save it."
    )
}

/// The line of a suggestion for a blade without cuts that is only the start
/// value the material has for another blade.
pub const OTHER_BLADE_GUESS: &str = "A first guess, made for another blade. Try a small test cut.";

/// The line of a suggestion for a blade without cuts that comes from the
/// person's cuts with another blade of the angle `deg`.
pub fn same_angle_guess(deg: f64) -> String {
    let blade = crate::machine_tools::blade_name(deg);
    format!("From your cuts with another {blade}. Try a small test cut.")
}

/// A blade FlatCraft has no name for.
pub(crate) const ANOTHER_BLADE: &str = "another blade";
/// The name of a blade the person added and removed since.
pub(crate) const REMOVED_BLADE: &str = "a blade you removed";

/// The name of a blade of another machine that is called like the one here.
const OTHER_MACHINES_BLADE: &str = "a blade of another machine";

/// The depth a step cuts at: its own blade setting, else the resolved
/// depth of its material. A pen has none.
pub fn step_depth(step: &Step, m: &MaterialProfile) -> Option<u8> {
    match step.tool {
        Tool::Pen => None,
        Tool::Blade if m.no_cap => None,
        Tool::Blade => step.blade_setting.or(m.blade_depth),
    }
}

/// What a cached suggestion was computed from: the cut log as read, the
/// materials revision, the material, the machine (the person's machine id
/// and the material machine) and the pool.
pub(crate) type FitKey = (CutLogKey, u64, String, String, PoolKey);

/// What a resolved step was computed from: the materials revision
/// ([`Session::materials_revision`]), the profiles revision, the default
/// material, the step's material id, type, name, blade setting and passes,
/// the plotter, and the person's machine with the blade of the step.
type ResolveKey = (
    u64,
    u64,
    String,
    [String; 3],
    Option<u8>,
    Option<u32>,
    String,
    Option<(Option<MachineId>, String)>,
    bool,
);

/// What the blade a material worked with was looked up for: the cut log as
/// read, the materials and the profiles revision, the person's machines with
/// their presets, the material, and the preset and the machine it is cut on.
type WorkedKey = (
    CutLogKey,
    u64,
    u64,
    Vec<(MachineId, String)>,
    String,
    String,
    MachineId,
);

/// The blade the numbers of a material are for
/// ([`Session::blade_of_material`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterialBlade {
    /// The id its cuts have.
    pub id: String,
    /// Its name, on a machine with several blades.
    pub name: Option<String>,
    /// When the person put in a new one.
    pub new_at: Option<String>,
}

/// The material database of a session.
#[derive(Debug)]
pub struct MaterialsState {
    pub data: Materials,
    /// Goes up whenever `data` or the own layer changes.
    pub revision: u64,
    cache: Mutex<HashMap<FitKey, Option<Suggestion>>>,
    /// Resolved steps: the window asks for the same ones every frame.
    resolved: Mutex<HashMap<ResolveKey, Result<MaterialProfile, CommandError>>>,
    /// The blades the materials worked with: asked for every frame, too.
    worked: Mutex<HashMap<WorkedKey, Option<WorkedBlade>>>,
}

impl MaterialsState {
    /// The shipped tree with the own layer of `config_dir`.
    pub fn load(config_dir: &Path) -> Self {
        Self::of(Materials::new(
            vec![Database::shipped()],
            OwnLayer::load(config_dir),
        ))
    }

    fn of(data: Materials) -> Self {
        Self {
            data,
            revision: 0,
            cache: Mutex::default(),
            resolved: Mutex::default(),
            worked: Mutex::default(),
        }
    }
}

impl Clone for MaterialsState {
    /// The same data and revision with an empty cache.
    fn clone(&self) -> Self {
        Self {
            data: self.data.clone(),
            revision: self.revision,
            cache: Mutex::default(),
            resolved: Mutex::default(),
            worked: Mutex::default(),
        }
    }
}

/// The person's machine a fit is for, the material machine, and the blade
/// with its angle, when it is known.
struct Target<'a> {
    own: Option<MachineId>,
    file: &'a MachineFile,
    blade: String,
    angle_deg: Option<f64>,
    /// The blades of the material data whose cap numbers hold for this one
    /// ([`Session::same_caps`]).
    same_caps: Vec<String>,
}

/// The own records a fit of one material with one blade reads.
struct Known<'a> {
    records: Cow<'a, [OwnRecord]>,
    /// The blade has no cuts of its own: `records` has these ones (their
    /// `local.id`) of blades with the same angle as if they were its own.
    lent: HashSet<String>,
}

impl Session {
    /// Reads the own layer again, after something outside this session
    /// changed it.
    pub fn reload_materials(&mut self) {
        let read_only = std::mem::take(&mut self.materials.data.read_only);
        self.replace_materials(Materials::new(read_only, OwnLayer::load(&self.config_dir)));
    }

    /// A number that changes whenever what a step resolves to may change:
    /// the database or the own layer ([`MaterialsState::revision`]), or
    /// the cut log (a result line written here or by another FlatCraft).
    /// Caches of values a job cuts with key on it next to the profiles
    /// revision.
    pub fn materials_revision(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let (key, _) = self.cut_log_keyed();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (self.materials.revision, key).hash(&mut h);
        h.finish()
    }

    /// The material `step` names on this computer, for its facts and its
    /// name ([`step_material`] with the default material).
    pub fn step_material(&self, step: &Step) -> Option<MaterialRef> {
        step_material(&self.materials.data, step, &self.prefs.default_material)
    }

    /// What `step` of the open design `doc` cuts with where its job goes
    /// ([`Session::destination`]): on that preset, with the blade in that
    /// machine and the person's setting for it, without the step's
    /// overrides ([`Session::resolve_material`]).
    pub fn resolve_step(
        &self,
        doc: &Document,
        step: &Step,
    ) -> Result<MaterialProfile, CommandError> {
        let to = self.destination_for(doc)?;
        self.resolve_material(step, &to.plotter, to.machine_id())
    }

    /// The blade id the cuts of `step` have in a job on `plotter`: that of
    /// the blade the step uses ([`Session::tool_of`]), else as
    /// [`Session::blade_for`] gives it.
    pub fn blade_of_step(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<String> {
        self.target_of(step, plotter, machine).map(|t| t.blade)
    }

    /// The blade id the log gives the cuts of `step`: that of
    /// [`Session::blade_of_step`]. On a plotter without a material machine
    /// file it is the id of the tool, on a machine with a list, so that its
    /// blades are told apart. `None` for an export.
    pub fn blade_of_cut(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<String> {
        self.blade_of_step(step, plotter, machine).or_else(|| {
            let drives = crate::machines::kind(plotter) != crate::machines::MachineKind::Export;
            (drives && step.tool == Tool::Blade)
                .then(|| self.tool_of(step, plotter, machine).id)
                .flatten()
        })
    }

    /// The blade a job on `plotter` cuts with (the person's `machine`, else
    /// the machine of the active document's plotter): the machine's blade,
    /// else the first blade of its material machine. `None` for a plotter
    /// without a material machine (an export).
    pub fn blade_for(
        &self,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<String> {
        self.target(plotter, machine).map(|t| t.blade)
    }

    /// Uses `m` from now on (tests, and later a downloaded layer).
    pub fn replace_materials(&mut self, m: Materials) {
        self.materials.data = m;
        self.materials.revision += 1;
    }

    /// The machine model of a result whose line names none, and the first
    /// blade of that model: that of the plotter the cut `e` went to. `None`
    /// while that plotter has no material machine, and for a result without
    /// its cut (archived): the machine it names may have another preset by
    /// now, so nobody knows the model.
    pub(crate) fn model_of_result(&self, e: Option<&CutEntry>) -> Option<(String, String)> {
        let e = e.filter(|e| e.language != crate::cutlog::CutLanguage::Hpgl)?;
        let model = material_machine_of(&self.profiles, &e.plotter_id)?;
        let file = self.materials.data.machine(&model)?;
        Some((model, file.blades.first()?.clone()))
    }

    /// `blade` (a blade id of a cut or of a tool) of `machine` as cuts have it
    /// now: a plotter that got a material machine since calls its first blade
    /// by the id it has there.
    pub(crate) fn blade_id_now(&self, machine: Option<&MachineId>, blade: &str) -> String {
        let m = machine.and_then(|id| self.machines.get(id));
        let file = m
            .and_then(|m| material_machine_of(&self.profiles, &m.profile_id))
            .and_then(|model| self.materials.data.machine(&model));
        file.map_or(blade, |f| blade_id(blade, f)).to_string()
    }

    /// The person's machine: `machine` when it is one of theirs, else the
    /// machine of `plotter`. A simulator plays on a machine of its own
    /// that is never saved: it learns from the machine of its plotter.
    pub(crate) fn own_machine(
        &self,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<MachineId> {
        machine
            .filter(|id| self.machines.get(id).is_some())
            .cloned()
            .or_else(|| self.machine_of(&plotter.id))
    }

    /// The person's machine a job on the plotter preset `plotter_id` cuts
    /// on ([`crate::machines::Machines::for_plotter`], so a copy of the preset
    /// counts): a simulator plays as its plotter would cut, so
    /// `simulator:<plotter>` uses the machine of `<plotter>`.
    fn machine_of(&self, plotter_id: &str) -> Option<MachineId> {
        self.machines
            .for_plotter(
                &self.profiles,
                flatcraft_device::imitated_or_self(plotter_id),
            )
            .map(|m| m.id.clone())
    }

    fn target(&self, plotter: &PlotterProfile, machine: Option<&MachineId>) -> Option<Target<'_>> {
        let model = material_machine_of(&self.profiles, &plotter.id)
            .or_else(|| plotter.material_machine.clone())?;
        let file = self.materials.data.machine(&model)?;
        let own = self.own_machine(plotter, machine);
        let m = own.as_ref().and_then(|id| self.machines.get(id));
        let blade = m.map_or_else(
            || file.blades.first().cloned().unwrap_or_default(),
            |m| m.blade_of(file),
        );
        let angle_deg = m.and_then(|m| m.blade_tool()?.angle_deg);
        let mut t = Target {
            own,
            file,
            blade,
            angle_deg,
            same_caps: Vec::new(),
        };
        t.same_caps = self.same_caps(&t);
        Some(t)
    }

    /// [`Session::target`] with the blade of `step`. A pen step has the one
    /// of the machine.
    fn target_of(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<Target<'_>> {
        let mut t = self.target(plotter, machine)?;
        if step.tool == Tool::Blade
            && let Some(id) = self.tool_of(step, plotter, machine).id
            && let Some(m) = t.own.as_ref().and_then(|own| self.machines.get(own))
        {
            t.blade = blade_id(&id, t.file).to_string();
            t.angle_deg = m.tool(&id).and_then(|tool| tool.angle_deg);
            t.same_caps = self.same_caps(&t);
        }
        Some(t)
    }

    /// [`Session::target`] with the blade the numbers of the material `id` are
    /// for: the one a step of it without a picked blade cuts with
    /// ([`Session::tool_of`]). The window, the commands and what is saved for a
    /// material all go by it.
    fn material_target(
        &self,
        id: &str,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<Target<'_>> {
        let unpicked = Step::new(StepId(0), "", id);
        self.target_of(&unpicked, plotter, machine)
    }

    /// The blade of [`Session::material_target`].
    pub fn blade_of_material(
        &self,
        id: &str,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Option<MaterialBlade> {
        let t = self.material_target(id, plotter, machine)?;
        let m = t.own.as_ref().and_then(|own| self.machines.get(own));
        let tool = m.and_then(|m| self.blade_tool_of(m, &t.blade));
        let mark = match tool {
            Some(tool) => tool.new_blade_at.as_deref(),
            None => m.and_then(Machine::new_blade_mark),
        };
        Some(MaterialBlade {
            name: self.name_among_several(&t),
            new_at: mark.map(str::to_string),
            id: t.blade,
        })
    }

    /// The name of the blade of `t`, when its machine has several to tell
    /// apart.
    fn name_among_several(&self, t: &Target) -> Option<String> {
        let own = t.own.as_ref();
        let m = own.and_then(|id| self.machines.get(id))?;
        has_several_blades(m).then(|| self.blade_name(own, &t.blade))
    }

    /// Whether the blade `blade` of `machine` has no cap to turn: then the
    /// cap setting a step has is left alone, and nothing of a job uses it.
    /// Only on a machine with a list of tools, where a step can change its
    /// blade.
    fn without_cap(&self, machine: Option<&MachineId>, blade: &str) -> bool {
        let listed = machine.and_then(|id| self.machines.get(id));
        listed.is_some_and(|m| !m.tools.is_empty()) && self.cap_range(machine, blade).is_none()
    }

    /// The numbers on the cap of the blade `blade` (a blade id of a cut) of
    /// `machine`; `None` for one without a numbered cap, and for one that is
    /// not known here. The person says it per blade
    /// ([`MachineTool::numbered_cap`]), else the material data does.
    pub fn cap_range(&self, machine: Option<&MachineId>, blade: &str) -> Option<[u8; 2]> {
        let range = |id: &str| self.materials.data.blade(id).and_then(|b| b.depth_range);
        let m = machine.and_then(|id| self.machines.get(id));
        if m.is_some_and(|m| self.sets_depth_itself(m)) {
            return None;
        }
        let said = m.and_then(|m| self.blade_tool_of(m, blade)?.numbered_cap);
        match said {
            Some(false) => None,
            Some(true) => range(blade).or(Some(CAP_NUMBERS)),
            None if m.is_some_and(|m| self.no_cap_unless_said(m)) => None,
            None => range(blade),
        }
    }

    /// Whether the blade `tool` of the list of `m` has a numbered cap while
    /// the person says nothing about it: the blade that was there goes by the
    /// material data, and keeps its cap on a machine without any. An added
    /// one has none, and no blade of an HPGL cutter ([`caps_only_if_said`]).
    pub(crate) fn cap_unless_said(&self, m: &Machine, tool: &str) -> bool {
        if self.no_cap_unless_said(m) {
            return false;
        }
        let file = material_machine_of(&self.profiles, &m.profile_id)
            .and_then(|model| self.materials.data.machine(&model));
        match file {
            Some(f) => {
                let blade = self.materials.data.blade(blade_id(tool, f));
                blade.is_some_and(|b| b.depth_range.is_some())
            }
            None => !crate::machine_tools::is_added_blade(tool),
        }
    }

    /// [`caps_only_if_said`] for the preset of `m`.
    fn no_cap_unless_said(&self, m: &Machine) -> bool {
        let preset = self.profiles.plotter(&m.profile_id);
        preset.is_ok_and(|p| caps_only_if_said(&p))
    }

    /// Whether the plotter of `m` sets the depth of its blade itself: then no
    /// cap counts, whatever the list says.
    fn sets_depth_itself(&self, m: &Machine) -> bool {
        let preset = self.profiles.plotter(&m.profile_id);
        preset.is_ok_and(|p| p.capabilities.auto_blade)
    }

    /// Whether the blade `tool` of the list of `m` has a numbered cap.
    pub fn has_numbered_cap(&self, m: &Machine, tool: &MachineTool) -> bool {
        !self.sets_depth_itself(m)
            && (tool.numbered_cap).unwrap_or_else(|| self.cap_unless_said(m, &tool.id))
    }

    /// The blades of the material data whose cap numbers hold for the blade
    /// of `t` too: it has a numbered cap, and they have the same angle.
    fn same_caps(&self, t: &Target) -> Vec<String> {
        let m = t.own.as_ref().and_then(|id| self.machines.get(id));
        let Some((m, angle)) = m.zip(t.angle_deg) else {
            return Vec::new();
        };
        let same = |b: &&String| {
            **b != t.blade && self.angle_of(m, b).is_some_and(|a| same_angle(a, angle))
        };
        let of_file = t.file.blades.iter().filter(same);
        // Asked last: most blades have no other one of their angle.
        let found: Vec<String> = of_file.cloned().collect();
        if found.is_empty() || self.cap_range(t.own.as_ref(), &t.blade).is_none() {
            return Vec::new();
        }
        found
    }

    /// Whether a cap setting of `step` counts in a job on `plotter` (the
    /// person's `machine`): false for a blade FlatCraft knows no numbered cap
    /// of. It goes by the blade the step uses, also on a plotter without
    /// material data. A machine without a list of tools stays as it was, but
    /// for an HPGL cutter: its blades have none until the person says so.
    pub fn numbered_cap(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> bool {
        if step.tool != Tool::Blade {
            return true;
        }
        let unless_said = !caps_only_if_said(plotter);
        let own = self.own_machine(plotter, machine);
        let Some(m) = own.as_ref().and_then(|id| self.machines.get(id)) else {
            return unless_said;
        };
        let Some(tool) = self.tool_of(step, plotter, machine).id else {
            return unless_said;
        };
        match m.tool(&tool) {
            Some(tool) => self.has_numbered_cap(m, tool),
            None if !unless_said => false,
            None => m.tools.is_empty() || self.cap_unless_said(m, &tool),
        }
    }

    /// The name of the blade `blade` (a blade id of a cut) for people: that
    /// of the tool of `machine`, else the shipped one. The id of a blade that
    /// was added says nothing to anybody.
    pub fn blade_name(&self, machine: Option<&MachineId>, blade: &str) -> String {
        let m = machine.and_then(|id| self.machines.get(id));
        if let Some(tool) = m.and_then(|m| self.blade_tool_of(m, blade)) {
            return tool.name.clone();
        }
        match self.materials.data.blade(blade) {
            Some(b) => b.name.clone(),
            None if crate::machine_tools::is_added_blade(blade) => REMOVED_BLADE.into(),
            None => ANOTHER_BLADE.into(),
        }
    }

    /// The names of the blade `was` of a logged cut and of the blade `now` of
    /// a step, each with its machine, when they are two blades: the values of
    /// one do not carry over to the other.
    pub fn two_blades(
        &self,
        was: (Option<&MachineId>, &str),
        now: (Option<&MachineId>, &str),
    ) -> Option<(String, String)> {
        let [id, id_now] = [was, now].map(|(machine, blade)| self.blade_id_now(machine, blade));
        if id == id_now {
            return None;
        }
        let (was, now) = ((was.0, &*id), (now.0, &*id_now));
        let [then, today] = [was, now].map(|(machine, blade)| self.blade_name(machine, blade));
        let then = match then == today {
            false => then,
            // Two blades of one machine never have one name: this one is gone.
            true if was.0 == now.0 => REMOVED_BLADE.into(),
            true => OTHER_MACHINES_BLADE.into(),
        };
        Some((then, today))
    }

    /// The angle of the blade `blade` (a blade id of a cut) of `m`.
    fn angle_of(&self, m: &Machine, blade: &str) -> Option<f64> {
        self.blade_tool_of(m, blade)?.angle_deg
    }

    /// The tool of `m` whose cuts have the blade id `blade`.
    pub(crate) fn blade_tool_of<'m>(&self, m: &'m Machine, blade: &str) -> Option<&'m MachineTool> {
        let file = material_machine_of(&self.profiles, &m.profile_id)
            .and_then(|model| self.materials.data.machine(&model));
        let id = |t: &MachineTool| {
            file.map_or(t.id.as_str(), |f| blade_id(&t.id, f))
                .to_string()
        };
        let mut blades = m.tools.iter().filter(|t| t.is_blade());
        blades.find(|t| id(t) == blade)
    }

    /// The blade the material `id` was last cut well with on `machine` in a
    /// job on `plotter` ([`CutLog::blade_that_worked`]), as the log names it.
    /// Cached until the cut log, the materials, the presets or the machines
    /// change.
    pub(crate) fn blade_that_worked(
        &self,
        id: &str,
        plotter: &PlotterProfile,
        machine: &MachineId,
    ) -> Option<WorkedBlade> {
        let (log_key, log) = self.cut_log_keyed();
        let machines = self.machines.list.iter();
        let key: WorkedKey = (
            log_key,
            self.materials.revision,
            self.profiles.revision(),
            machines
                .map(|m| (m.id.clone(), m.profile_id.clone()))
                .collect(),
            id.to_string(),
            plotter.id.clone(),
            machine.clone(),
        );
        let lock = || {
            self.materials
                .worked
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        {
            let mut g = lock();
            // Only the newest state is kept.
            g.retain(|k, _| (&k.0, k.1, k.2, &k.3) == (&key.0, key.1, key.2, &key.3));
            if let Some(hit) = g.get(&key) {
                return hit.clone();
            }
        }
        let here = self.cuts_of(plotter, Some(machine));
        let got = here.and_then(|here| log.blade_that_worked(&self.materials.data, id, &here));
        lock().insert(key, got.clone());
        got
    }

    /// The name of the material of `step` for people: that of now, else the
    /// one the step was made with, when the material is gone.
    pub(crate) fn material_said(&self, step: &Step) -> String {
        let data = &self.materials.data;
        let here = data.material_ref(data.canonical(&step.material_id));
        match here {
            Some(m) => m.display_name(),
            None if step.material_name.is_empty() => "This material".into(),
            None => step.material_name.clone(),
        }
    }

    /// The own records for a fit of `m` on `t`. The person's cuts of `m` with
    /// this very blade come first. While it has none, those of the blades
    /// with the same angle on this machine count for it, also of one that was
    /// removed. A blade with another angle, or with none that is known, never
    /// lends any, and a blade with a cap takes none without a cap setting.
    ///
    /// The first blade has the same id on every machine of a model: its cuts
    /// on another machine do not count when its angle there is another one.
    fn known<'l>(&self, log: &'l CutLog, m: &MaterialRef, t: &Target) -> Known<'l> {
        let own = Known {
            records: Cow::Borrowed(log.records()),
            lent: HashSet::new(),
        };
        let machine = t.own.as_ref().and_then(|id| self.machines.get(id));
        let Some((machine, angle)) = machine.zip(t.angle_deg) else {
            return own;
        };
        let says = |r: &OwnRecord| r.record.cut.iter().any(|c| c.result != CutResult::Other);
        let here = |r: &OwnRecord| r.local.machine_id == machine.id.0;
        let has_own = (log.records().iter())
            .any(|r| here(r) && r.record.blade == t.blade && says(r) && self.is_about(r, m));
        let mut angles: HashMap<(&str, &str), Option<f64>> = HashMap::new();
        let mut same = |r: &'l OwnRecord| {
            let of = (r.local.machine_id.as_str(), r.record.blade.as_str());
            // The list knows it best: the log has it for a blade that is gone.
            let known = *angles.entry(of).or_insert_with(|| {
                let machine = self.machines.get(&MachineId(of.0.into()));
                (machine.and_then(|m| self.angle_of(m, of.1)))
                    .or_else(|| log.blade_angle(of.0, of.1))
            });
            known.map(|a| same_angle(a, angle))
        };
        // A cap setting says nothing about a blade without that cap, and a
        // blade with one needs it.
        let capped = self.cap_range(t.own.as_ref(), &t.blade).is_some();
        // The blade a record gets here, when that is another one.
        let mut lent = HashSet::new();
        let mut blade_here = |r: &'l OwnRecord| {
            if r.record.blade == t.blade {
                // No blade has an empty id: the cut stays among those of the
                // material, and counts for none.
                return (!here(r) && same(r) == Some(false)).then(String::new);
            }
            let lends = !has_own
                && here(r)
                && (!capped || r.record.blade_depth.is_some())
                && same(r) == Some(true);
            lends.then(|| {
                lent.insert(r.local.id.clone());
                t.blade.clone()
            })
        };
        let blades: Vec<Option<String>> = log.records().iter().map(&mut blade_here).collect();
        if blades.iter().all(Option::is_none) {
            return own;
        }
        let records = log.records().iter().zip(blades).map(|(r, blade)| {
            let mut r = r.clone();
            if let Some(blade) = blade {
                if !capped {
                    r.record.blade_depth = None;
                }
                r.record.blade = blade;
            }
            r
        });
        Known {
            records: Cow::Owned(records.collect()),
            lent,
        }
    }

    /// Whether `r` is a cut of `m`: of the product, or of any material of
    /// the type.
    fn is_about(&self, r: &OwnRecord, m: &MaterialRef) -> bool {
        let data = &self.materials.data;
        let picked = data.canonical(&r.local.material);
        picked == m.id
            || m.kind == Kind::Type
                && (r.record.type_id == m.id
                    || data.material_ref(picked).is_some_and(|x| x.type_id == m.id))
    }

    /// Says in the suggestion `s` of `m` on `t` whose values it has while the
    /// blade has no cuts of its own: a quiet line, and the cuts of another
    /// blade named as such in what it is based on. `taken`: the values are the
    /// setting of the other blade ([`Session::take_lent_setting`]).
    fn name_other_blade(
        &self,
        s: &mut Suggestion,
        m: &MaterialRef,
        t: &Target,
        key: &PoolKey,
        known: &Known,
        taken: bool,
    ) {
        if !taken
            && s.counts.total == 0
            && start_is_of_another_blade(&self.materials.data, m, t.file, &t.blade)
        {
            s.note = Some(OTHER_BLADE_GUESS.into());
            return;
        }
        let Some(deg) = t.angle_deg.filter(|_| !known.lent.is_empty()) else {
            return;
        };
        let counts = |r: &OwnRecord| {
            known.lent.contains(&r.local.id)
                && r.record.blade_depth == key.depth
                && (r.record.cut.iter())
                    .any(|c| c.passes == key.passes && c.result != CutResult::Other)
                && self.is_about(r, m)
        };
        let blade = crate::machine_tools::blade_name(deg);
        if s.counts.own == 0 && taken {
            // The person left the cut out of the fit: the setting stays.
            s.based_on = format!("From your setting with another {blade}.");
            s.note = Some(same_angle_guess(deg));
        } else if s.counts.own > 0 && known.records.iter().any(counts) {
            let theirs = format!("of yours with another {blade}");
            s.based_on = s.based_on.replacen("of yours", &theirs, 1);
            s.note = Some(same_angle_guess(deg));
        } else if s.counts.total == 0
            && start_of(&self.materials.data, m, t.file, &t.blade, &t.same_caps).is_none()
        {
            // Nothing but cuts of other materials, and those are lent.
            s.note = Some(same_angle_guess(deg));
        }
    }

    /// The material an id names here, for the fit: the canonical id (a
    /// linked own product counts as its shipped one), else the id itself.
    fn fit_material(&self, id: &str) -> Option<MaterialRef> {
        let data = &self.materials.data;
        data.material_ref(data.canonical(id))
            .or_else(|| data.material_ref(id))
    }

    /// The blade in the person's `machine` now (see [`Machine::blade_of`]),
    /// `None` for an unknown machine or one whose plotter has no material
    /// machine (an export).
    ///
    /// [`Machine::blade_of`]: crate::machines::Machine::blade_of
    pub fn machine_blade(&self, machine: &MachineId) -> Option<String> {
        let m = self.machines.get(machine)?;
        let model = material_machine_of(&self.profiles, &m.profile_id)?;
        Some(m.blade_of(self.materials.data.machine(&model)?))
    }

    /// "Your setting" for `material` on the person's `machine` with the
    /// blade its numbers are for ([`Session::blade_of_material`]), or with
    /// that of `step`, limited to the pool of `step`
    /// when it sets its cap or passes. None on a machine FlatCraft does not
    /// drive.
    pub fn your_setting(
        &self,
        material: &str,
        machine: &MachineId,
        step: Option<&Step>,
    ) -> SettingState {
        let preset =
            (self.machines.get(machine)).and_then(|m| self.profiles.plotter(&m.profile_id).ok());
        let blade = preset.and_then(|preset| match step {
            Some(step) => self.blade_of_step(step, &preset, Some(machine)),
            None => (self.material_target(material, &preset, Some(machine))).map(|t| t.blade),
        });
        let Some(blade) = blade.or_else(|| self.machine_blade(machine)) else {
            return SettingState::None;
        };
        self.setting_with(material, machine, &blade, step)
    }

    /// "Your setting" for `material` on `machine` with `blade`.
    fn setting_with(
        &self,
        material: &str,
        machine: &MachineId,
        blade: &str,
        step: Option<&Step>,
    ) -> SettingState {
        let log = self.cut_log();
        let q = SettingQuery {
            material,
            machine_id: &machine.0,
            blade,
            step_depth: (step.and_then(|s| s.blade_setting))
                .filter(|_| !self.without_cap(Some(machine), blade)),
            step_passes: step.and_then(|s| s.passes),
        };
        flatcraft_materials::setting::your_setting(&self.materials.data, &setting_records(&log), &q)
    }

    /// FlatCraft's suggestion for `material` on `plotter` (the person's
    /// `machine`, else the active document's plotter's machine) with the blade
    /// of [`Session::blade_of_material`], in the pool `key`, else in the pool a step without its own blade or passes would
    /// use. `None` when the plotter has no material machine or nothing is
    /// known. Cached until the cut log, the database or the own layer
    /// changes.
    pub fn suggestion(
        &self,
        material: &str,
        machine: Option<&MachineId>,
        plotter: &PlotterProfile,
        key: Option<&PoolKey>,
    ) -> Option<Suggestion> {
        let m = self.fit_material(material)?;
        let t = self.material_target(material, plotter, machine)?;
        let key = match key {
            Some(k) => k.clone(),
            None => self.pool_of(&m, &t, None, None),
        };
        self.suggestion_in(&m, &t, &key)
    }

    /// The pool a step uses (spec Part 3, Which pool).
    fn pool_of(
        &self,
        m: &MaterialRef,
        t: &Target,
        step_depth: Option<u8>,
        step_passes: Option<u32>,
    ) -> PoolKey {
        let log = self.cut_log();
        let machine_id = t.own.as_ref().map_or("", |id| id.0.as_str());
        let q = SettingQuery {
            material: &m.id,
            machine_id,
            blade: &t.blade,
            step_depth,
            step_passes,
        };
        let known = self.known(&log, m, t);
        let setting = if t.own.is_some() {
            flatcraft_materials::setting::your_setting(
                &self.materials.data,
                &setting_records_of(&log, Cow::Borrowed(&known.records)),
                &q,
            )
        } else {
            SettingState::None
        };
        let intent = m.facts.cut_intent;
        let input = self.fit_input(&known, t);
        let pools = pool_weights(&input, m, &t.blade, intent);
        let start = start_key(
            &self.materials.data,
            m,
            t.file,
            &t.blade,
            &t.same_caps,
            intent,
        );
        choose_pool(&q, &setting, &pools, start.as_ref(), &t.blade, intent)
    }

    fn fit_input<'a>(&'a self, known: &'a Known, t: &'a Target) -> FitInput<'a> {
        FitInput {
            materials: &self.materials.data,
            own: &known.records,
            machine_id: t.own.as_ref().map_or("", |id| id.0.as_str()),
            machine: t.file,
            same_caps: &t.same_caps,
            now: Timestamp::now(),
        }
    }

    fn suggestion_in(&self, m: &MaterialRef, t: &Target, key: &PoolKey) -> Option<Suggestion> {
        let (log_key, log) = self.cut_log_keyed();
        let machine = format!(
            "{}|{}",
            t.own.as_ref().map_or("-", |id| id.0.as_str()),
            t.file.id
        );
        let fit_key: FitKey = (
            log_key,
            self.materials.revision,
            m.id.clone(),
            machine,
            key.clone(),
        );
        let lock = |c: &Mutex<HashMap<FitKey, Option<Suggestion>>>| {
            let mut g = c.lock().unwrap_or_else(PoisonError::into_inner);
            // Only the newest state of the log and the data is kept.
            g.retain(|k, _| k.0 == fit_key.0 && k.1 == fit_key.1);
            g.get(&fit_key).cloned()
        };
        if let Some(hit) = lock(&self.materials.cache) {
            return hit;
        }
        let known = self.known(&log, m, t);
        let mut got = suggestion_for(&self.fit_input(&known, t), m, key);
        if let Some(s) = got.as_mut() {
            let lent = setting_records_of(&log, Cow::Borrowed(&known.records));
            let taken = !known.lent.is_empty() && self.take_lent_setting(s, m, t, key, &lent);
            self.name_other_blade(s, m, t, key, &known, taken);
        }
        self.materials
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(fit_key, got.clone());
        got
    }

    /// The setting the person has with a blade of the same angle, as the
    /// suggestion `s` for this one: it worked, so it is a better start than
    /// what the fit makes of the cuts. Returns whether it gave the values.
    fn take_lent_setting(
        &self,
        s: &mut Suggestion,
        m: &MaterialRef,
        t: &Target,
        key: &PoolKey,
        lent: &[OwnRecord],
    ) -> bool {
        let q = SettingQuery {
            material: &m.id,
            machine_id: t.own.as_ref().map_or("", |id| id.0.as_str()),
            blade: &t.blade,
            step_depth: key.depth,
            step_passes: Some(key.passes),
        };
        let state = flatcraft_materials::setting::your_setting(&self.materials.data, lent, &q);
        let SettingState::Active(set) = state else {
            return false;
        };
        if set.blade_depth != key.depth {
            return false;
        }
        s.speed = set.speed;
        s.force = set.force;
        s.range = (s.range.0.min(set.force), s.range.1.max(set.force));
        s.clip = None;
        let speed = t.file.speed.as_ref().and_then(|a| Mapping::speed(a).ok());
        if let Some(map) = speed {
            s.speed_mm_s = Some(map.forward(f64::from(set.speed)).value);
        }
        let force = t.file.force.as_ref().and_then(|a| Mapping::force(a).ok());
        if let Some(map) = force {
            s.grams = map.forward(f64::from(set.force)).value;
        }
        true
    }

    /// What `step` cuts with on `plotter` (the person's `machine`, else the
    /// active document's plotter's machine): "Your setting" when there is
    /// one, else the suggestion, else the start value (a plotter without a
    /// material machine) or the plotter's lowest values (no data yet).
    /// Step overrides are not applied. A material that is not here falls
    /// back to the step's type, then to the default material, with a note.
    pub fn resolve_material(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Result<MaterialProfile, CommandError> {
        let key: ResolveKey = (
            self.materials_revision(),
            self.profiles.revision(),
            self.prefs.default_material.clone(),
            [
                step.material_id.clone(),
                step.material_type.clone(),
                step.material_name.clone(),
            ],
            step.blade_setting,
            step.passes,
            plotter.id.clone(),
            self.target_of(step, plotter, machine)
                .map(|t| (t.own, t.blade)),
            !self.numbered_cap(step, plotter, machine),
        );
        let lock = || {
            self.materials
                .resolved
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        };
        {
            let mut g = lock();
            // Only the newest state of the data is kept.
            g.retain(|k, _| k.0 == key.0 && k.1 == key.1);
            if let Some(hit) = g.get(&key) {
                return hit.clone();
            }
        }
        let mut got = self.resolve_uncached(step, plotter, machine);
        if let Ok(m) = &mut got
            && key.8
        {
            (m.no_cap, m.blade_depth) = (true, None);
        }
        lock().insert(key, got.clone());
        got
    }

    fn resolve_uncached(
        &self,
        step: &Step,
        plotter: &PlotterProfile,
        machine: Option<&MachineId>,
    ) -> Result<MaterialProfile, CommandError> {
        let data = &self.materials.data;
        let found = find_material(data, step, &self.prefs.default_material);
        let m = data.material_ref(&found.id).ok_or_else(|| {
            CommandError::NotFound(format!(
                "The material \"{}\" is not on this computer, and neither is the default material \"{}\".",
                step.material_id, self.prefs.default_material
            ))
        })?;
        let ranges = Ranges {
            speed: plotter.speed_range,
            force: plotter.force_range,
            passes: plotter.passes_range,
        };
        let lows = |source, note| Values {
            speed: ranges.speed[0],
            force: ranges.force[0],
            passes: ranges.passes[0],
            blade_depth: None,
            source,
            clip: None,
            note,
        };
        let missing = found.missing;

        let Some(t) = self.target_of(step, plotter, machine) else {
            // No material machine (an export): the start value as written,
            // whatever machine it is for, else the plotter's lowest values.
            let values = match m.start.first() {
                Some(s) => Values {
                    speed: s.speed,
                    force: s.force,
                    passes: s.passes,
                    blade_depth: s.blade_depth,
                    source: ValueSource::NoMachine,
                    clip: None,
                    note: missing,
                },
                None => lows(ValueSource::NoMachine, missing),
            };
            return Ok(MaterialProfile::new(data, &m, values, ranges));
        };

        let depth = step
            .blade_setting
            .filter(|_| !self.without_cap(t.own.as_ref(), &t.blade));
        let key = self.pool_of(&m, &t, depth, step.passes);
        if let Some(own) = &t.own
            && let SettingState::Active(s) = self.setting_with(&m.id, own, &t.blade, Some(step))
        {
            let values = Values {
                speed: s.speed,
                force: s.force,
                passes: s.passes,
                blade_depth: s.blade_depth,
                source: ValueSource::Setting,
                clip: None,
                note: missing,
            };
            return Ok(MaterialProfile::new(data, &m, values, ranges));
        }

        let mut shown = self.suggestion_in(&m, &t, &key).map(|s| {
            let note = s.note.clone();
            (s, note)
        });
        if shown.is_none()
            && (depth.is_some() || step.passes.is_some())
            && let Some(start) = start_of(data, &m, t.file, &t.blade, &t.same_caps)
        {
            // The step's pool knows nothing: that pool starts from the start
            // value, never from another pool's cuts or setting.
            let start_pool = PoolKey {
                blade: start.blade.clone(),
                depth: start.blade_depth,
                passes: start.passes,
                intent: m.facts.cut_intent,
            };
            if start_pool != key {
                let log = self.cut_log();
                let note = if start_is_of_another_blade(data, &m, t.file, &t.blade) {
                    OTHER_BLADE_GUESS.to_string()
                } else {
                    other_pool_note(&key, &start_pool)
                };
                let known = self.known(&log, &m, &t);
                shown = suggestion_from_start(&self.fit_input(&known, &t), &m, &key, &start)
                    .map(|s| (s, Some(note)));
            }
        }
        let values = match shown {
            Some((s, other)) => Values {
                speed: s.speed,
                force: s.force,
                passes: s.passes,
                blade_depth: s.blade_depth,
                source: ValueSource::Suggestion,
                clip: s.clip.as_ref().zip(t.file.force.as_ref()).map(|(c, axis)| {
                    mapping::clip_text(c, t.file.short_name(), &axis.word, axis.range)
                }),
                note: join_notes(missing, other),
            },
            None => lows(
                ValueSource::NoData,
                join_notes(missing, Some(NO_DATA.to_string())),
            ),
        };
        Ok(MaterialProfile::new(data, &m, values, ranges))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steady_feed_why_says_where_a_job_may_ask_for_it() {
        let dir = tempfile::tempdir().unwrap();
        let store = ProfileStore::load(dir.path()).unwrap();
        let plotter = |id: &str| store.plotter(id).unwrap();
        // A Cameo12 plotter with the capability may be asked.
        for id in [
            "silhouette-cameo-1",
            "silhouette-cameo-2",
            "silhouette-portrait-1",
            "file-output-gpgl-cameo2",
        ] {
            assert_eq!(steady_feed_why(&plotter(id)), None, "{id}");
        }
        // The capability off, or an export preset: it has none.
        let mut off = plotter("silhouette-cameo-2");
        off.capabilities.track_enhancing = false;
        assert_eq!(steady_feed_why(&off), Some(STEADY_NO_CAPABILITY));
        assert_eq!(
            steady_feed_why(&plotter("cricut-design-space-svg")),
            Some(STEADY_NO_CAPABILITY)
        );
        // A Cameo3+ or Cameo4+ plotter with the capability: not Cameo12.
        for id in ["silhouette-cameo-3", "silhouette-cameo-4"] {
            let p = plotter(id);
            assert!(p.capabilities.track_enhancing, "{id}");
            assert_eq!(steady_feed_why(&p), Some(STEADY_NOT_CAMEO12), "{id}");
        }
    }
}
