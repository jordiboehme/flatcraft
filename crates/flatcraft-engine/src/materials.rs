//! Material data glue: which material machine a plotter profile uses, the
//! material database the session holds, and what a job step cuts with.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use flatcraft_core::document::{Document, Step, Tool};
use flatcraft_device::profile::{GpglDialect, PlotterProfile, Protocol, imitated_or_self};
use flatcraft_device::store::ProfileStore;
use flatcraft_materials::layers::MaterialRef;
use flatcraft_materials::model::MachineFile;
use flatcraft_materials::observe::PoolKey;
use flatcraft_materials::resolved::{
    FitInput, NO_DATA, Ranges, Values, join_notes, pool_weights, start_key, start_of,
    suggestion_for, suggestion_from_start,
};
use flatcraft_materials::setting::{SettingQuery, SettingState, choose_pool, other_pool_note};
use flatcraft_materials::suggest::Suggestion;
use flatcraft_materials::{
    Database, MaterialProfile, Materials, OwnLayer, Timestamp, ValueSource, mapping,
};

use crate::machines::MachineId;
use crate::session::{CommandError, CutLogKey, Session};

mod own_materials;
mod records;
mod view;
pub use own_materials::*;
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

/// The own records "Your setting" reads: all but those of an HPGL cut
/// (ruling X2). The setting is the 1-10 speed and force, which an HPGL job
/// never sends (force not at all, speed only as the preset's VS), so such
/// a record neither makes nor ends it; its passes alone make no setting.
/// It still counts everywhere else (the fit, the results list). The reader
/// sees only the log: an HPGL entry rated through `record_rating_loaded`
/// after it was archived still counts. A compaction keeps rated HPGL cuts
/// in the log, so no other one does.
pub(crate) fn setting_records(
    log: &crate::cutlog::CutLog,
) -> std::borrow::Cow<'_, [flatcraft_materials::record::OwnRecord]> {
    let hpgl: std::collections::HashSet<&str> = log
        .entries
        .iter()
        .filter(|e| e.language == crate::cutlog::CutLanguage::Hpgl)
        .map(|e| e.id.as_str())
        .collect();
    if hpgl.is_empty() {
        return std::borrow::Cow::Borrowed(log.records());
    }
    std::borrow::Cow::Owned(
        log.records()
            .iter()
            .filter(|r| r.local.entry.as_deref().is_none_or(|e| !hpgl.contains(e)))
            .cloned()
            .collect(),
    )
}

/// Why Steady feed stays off on a plotter whose preset has no such
/// capability (export presets included).
pub const STEADY_NO_CAPABILITY: &str = "This plotter has no Steady feed, so it stays off here. If yours does have it, turn on Steady feed in its preset (Settings, Plotters).";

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
    let found = materials.resolve_id(
        &step.material_id,
        Some(step.material_type.as_str()).filter(|t| !t.is_empty()),
        &step.material_name,
        default,
    );
    materials.material_ref(&found.id)
}

/// Where the values `step` cuts with come from: [`ValueSource::Override`]
/// when one of its speed, force or passes overrides differs from the
/// resolved value in `m`, else `m`'s source. A pen draws each line once:
/// its passes count for nothing. An export stays
/// [`ValueSource::NoMachine`]: the other app sets the values.
pub fn source_with(step: &Step, m: &MaterialProfile) -> ValueSource {
    if m.source == ValueSource::NoMachine {
        return ValueSource::NoMachine;
    }
    let differs = step.speed.is_some_and(|v| v != m.speed)
        || step.force.is_some_and(|v| v != m.force)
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
    let speed = step.speed.unwrap_or(m.speed);
    let force = step.force.unwrap_or(m.force);
    if speed != plain.speed || force != plain.force {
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

/// Why "Save as my setting" is dimmed while [`invented_values`] holds.
pub const NOTHING_TO_SAVE: &str = "FlatCraft knows nothing about this material on this machine yet, so there are no values to save. Cut a test or a force ladder first, or type the force that works in the cut values.";

/// The depth a step cuts at: its own blade setting, else the resolved
/// depth of its material. A pen has none.
pub fn step_depth(step: &Step, m: &MaterialProfile) -> Option<u8> {
    match step.tool {
        Tool::Pen => None,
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
/// the plotter, and the person's machine with its blade.
type ResolveKey = (
    u64,
    u64,
    String,
    [String; 3],
    Option<u8>,
    Option<u32>,
    String,
    Option<(Option<MachineId>, String)>,
);

/// The material database of a session.
#[derive(Debug)]
pub struct MaterialsState {
    pub data: Materials,
    /// Goes up whenever `data` or the own layer changes.
    pub revision: u64,
    cache: Mutex<HashMap<FitKey, Option<Suggestion>>>,
    /// Resolved steps: the window asks for the same ones every frame.
    resolved: Mutex<HashMap<ResolveKey, Result<MaterialProfile, CommandError>>>,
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
        }
    }
}

/// The person's machine a fit is for, the material machine, and the blade.
struct Target<'a> {
    own: Option<MachineId>,
    file: &'a MachineFile,
    blade: String,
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

    /// What `step` of `doc` cuts with on the plotter of `doc` and the
    /// machine of that plotter ([`Session::resolve_material`]), without
    /// the step's overrides.
    pub fn resolve_step(
        &self,
        doc: &Document,
        step: &Step,
    ) -> Result<MaterialProfile, CommandError> {
        let plotter = self
            .profiles
            .plotter(&doc.job.plotter_id)
            .map_err(crate::commands::profile_error)?;
        let machine = self.machine_of(&plotter.id);
        self.resolve_material(step, &plotter, machine.as_ref())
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

    /// The person's machine: `machine` when it is one of theirs, else the
    /// machine of `plotter`. A simulator plays on a machine of its own
    /// that is never saved: it learns from the machine of its plotter.
    fn own_machine(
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
        let blade = own
            .as_ref()
            .and_then(|id| self.machines.get(id))
            .map_or_else(
                || file.blades.first().cloned().unwrap_or_default(),
                |m| m.blade_of(file),
            );
        Some(Target { own, file, blade })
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
    /// blade in it now, limited to the pool of `step` when it sets its
    /// blade or passes. None on a machine FlatCraft does not drive.
    pub fn your_setting(
        &self,
        material: &str,
        machine: &MachineId,
        step: Option<&Step>,
    ) -> SettingState {
        let Some(blade) = self.machine_blade(machine) else {
            return SettingState::None;
        };
        let log = self.cut_log();
        let q = SettingQuery {
            material,
            machine_id: &machine.0,
            blade: &blade,
            step_depth: step.and_then(|s| s.blade_setting),
            step_passes: step.and_then(|s| s.passes),
        };
        flatcraft_materials::setting::your_setting(&self.materials.data, &setting_records(&log), &q)
    }

    /// FlatCraft's suggestion for `material` on `plotter` (the person's
    /// `machine`, else the active document's plotter's machine) in the pool
    /// `key`, else in the pool a step without its own blade or passes would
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
        let t = self.target(plotter, machine)?;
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
        let setting = if t.own.is_some() {
            flatcraft_materials::setting::your_setting(
                &self.materials.data,
                &setting_records(&log),
                &q,
            )
        } else {
            SettingState::None
        };
        let intent = m.facts.cut_intent;
        let input = self.fit_input(&log, t);
        let pools = pool_weights(&input, m, &t.blade, intent);
        let start = start_key(m, t.file, &t.blade, intent);
        choose_pool(&q, &setting, &pools, start.as_ref(), &t.blade, intent)
    }

    fn fit_input<'a>(&'a self, log: &'a crate::cutlog::CutLog, t: &'a Target) -> FitInput<'a> {
        FitInput {
            materials: &self.materials.data,
            own: log.records(),
            machine_id: t.own.as_ref().map_or("", |id| id.0.as_str()),
            machine: t.file,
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
        let got = suggestion_for(&self.fit_input(&log, t), m, key);
        self.materials
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(fit_key, got.clone());
        got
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
            self.target(plotter, machine).map(|t| (t.own, t.blade)),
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
        let got = self.resolve_uncached(step, plotter, machine);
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
        let found = data.resolve_id(
            &step.material_id,
            Some(step.material_type.as_str()).filter(|t| !t.is_empty()),
            &step.material_name,
            &self.prefs.default_material,
        );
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

        let Some(t) = self.target(plotter, machine) else {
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

        let key = self.pool_of(&m, &t, step.blade_setting, step.passes);
        if let Some(own) = &t.own
            && let SettingState::Active(s) = self.your_setting(&m.id, own, Some(step))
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

        let mut shown = self.suggestion_in(&m, &t, &key).map(|s| (s, None));
        if shown.is_none()
            && (step.blade_setting.is_some() || step.passes.is_some())
            && let Some(start) = start_of(&m, t.file, &t.blade)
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
                let note = other_pool_note(&key, &start_pool);
                shown = suggestion_from_start(&self.fit_input(&log, &t), &m, &key, start)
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
