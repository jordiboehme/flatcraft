//! Material data glue: which material machine a plotter profile uses, the
//! material database the session holds, and what a job step cuts with.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, PoisonError};

use flatcraft_core::document::Step;
use flatcraft_device::profile::{PlotterProfile, imitated_or_self};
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

/// The material machine of the plotter `plotter_id` (`material_machine`,
/// inherited), or `None` for an export-only profile, an unknown id or a
/// profile that does not load. A simulator gives its plotter's machine.
pub fn material_machine_of(profiles: &ProfileStore, plotter_id: &str) -> Option<String> {
    profiles
        .plotter(imitated_or_self(plotter_id))
        .ok()?
        .material_machine
}

/// What a cached suggestion was computed from: the cut log as read, the
/// materials revision, the material, the machine (the person's machine id
/// and the material machine) and the pool.
pub(crate) type FitKey = (CutLogKey, u64, String, String, PoolKey);

/// The material database of a session.
#[derive(Debug)]
pub struct MaterialsState {
    pub data: Materials,
    /// Goes up whenever `data` or the own layer changes.
    pub revision: u64,
    cache: Mutex<HashMap<FitKey, Option<Suggestion>>>,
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

    /// Uses `m` from now on (tests, and later a downloaded layer).
    pub fn replace_materials(&mut self, m: Materials) {
        self.materials.data = m;
        self.materials.revision += 1;
    }

    /// The person's machine: `machine`, else the machine of the active
    /// document's plotter.
    fn own_machine(&self, machine: Option<&MachineId>) -> Option<MachineId> {
        machine.cloned().or_else(|| {
            self.machines
                .for_profile(&self.doc().document.job.plotter_id)
                .map(|m| m.id.clone())
        })
    }

    fn target(&self, plotter: &PlotterProfile, machine: Option<&MachineId>) -> Option<Target<'_>> {
        let model = material_machine_of(&self.profiles, &plotter.id)
            .or_else(|| plotter.material_machine.clone())?;
        let file = self.materials.data.machine(&model)?;
        let own = self.own_machine(machine);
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

    /// "Your setting" for `material` on the person's `machine`, limited to
    /// the pool of `step` when it sets its blade or passes.
    pub fn your_setting(
        &self,
        material: &str,
        machine: &MachineId,
        step: Option<&Step>,
    ) -> SettingState {
        let log = self.cut_log();
        let q = SettingQuery {
            material,
            machine_id: &machine.0,
            step_depth: step.and_then(|s| s.blade_setting),
            step_passes: step.and_then(|s| s.passes),
        };
        flatcraft_materials::setting::your_setting(&self.materials.data, log.records(), &q)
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
            step_depth,
            step_passes,
        };
        let setting = if t.own.is_some() {
            flatcraft_materials::setting::your_setting(&self.materials.data, log.records(), &q)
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
