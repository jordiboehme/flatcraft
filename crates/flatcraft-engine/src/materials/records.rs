//! What only the person does with the material data, in the window: rate a
//! cut, rate a force ladder, save a setting, add a result made elsewhere,
//! remove one and leave points out of the fit (spec Parts 4, 5 and 5b).
//! Which blade is in a machine and when it was new is in
//! [`crate::machine_tools`]. None of these is a registry command: agents
//! read the data, they never write it.

use flatcraft_core::document::{StepId, Tool};
use flatcraft_core::test_pattern::Ladder;
use flatcraft_device::profile::PlotterProfile;
use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::layers::{Kind, MaterialRef};
use flatcraft_materials::mapping::Mapping;
use flatcraft_materials::record::{
    BladeAge, CutResult, Local, OwnRecord, RecordCut, RecordOrigin, ResultRecord,
};
use flatcraft_materials::{Materials, own};

use super::{ladder_in_range, material_machine_of, plotter_for, worked_here};
use crate::cutlog::{self, BladeAngle, CutEntry, LoggedStep};
use crate::machine_tools::MachineTool;
use crate::machines::{self, MachineId, blade_id};
use crate::session::Session;

/// Did the cut go through the material?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Through {
    /// Yes, all the way.
    Yes,
    /// Only in places.
    Places,
    No,
}

/// Is the backing sheet (or, for a through cut, the mat) cut or marked?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Backing {
    /// No, or a faint line.
    No,
    /// Yes, cut or deeply scored.
    Yes,
}

impl Through {
    /// The answer as a record keeps it.
    pub fn answer(self) -> &'static str {
        match self {
            Through::Yes => "yes",
            Through::Places => "places",
            Through::No => "no",
        }
    }
}

/// The second answer as a record keeps it: "" when it was not asked (the
/// cut did not go through at all).
fn backing_answer(through: Through, backing: Option<Backing>) -> &'static str {
    match (through, backing) {
        (Through::No, _) | (_, None) => "",
        (_, Some(Backing::No)) => "no",
        (_, Some(Backing::Yes)) => "yes",
    }
}

/// What the two questions (and the "Something else went wrong" tick) say
/// about a cut (spec Part 5b): not through is too shallow; through only in
/// places with a clean backing is too shallow, with a cut backing it is
/// uneven pressure ("other"); through with a clean backing worked, with a
/// cut backing it was too deep. Something else going wrong is always
/// "other", which never enters the fit.
pub fn classify(through: Through, backing: Option<Backing>, something_else: bool) -> CutResult {
    if something_else {
        return CutResult::Other;
    }
    match (through, backing) {
        (Through::No, _) => CutResult::TooShallow,
        (Through::Places, Some(Backing::Yes)) => CutResult::Other,
        (Through::Places, _) => CutResult::TooShallow,
        (Through::Yes, Some(Backing::Yes)) => CutResult::TooDeep,
        (Through::Yes, _) => CutResult::Worked,
    }
}

/// The answers a ladder grid gives for a square: not through; through with
/// the backing fine; backing cut. "Other" is no column of the grid.
fn ladder_answers(result: CutResult) -> (&'static str, &'static str) {
    match result {
        CutResult::TooShallow => ("no", ""),
        CutResult::Worked => ("yes", "no"),
        CutResult::TooDeep => ("yes", "yes"),
        CutResult::Other => ("", ""),
    }
}

/// A rated step that worked: its document step, material, blade and
/// values, as logged.
struct Rated {
    step_id: Option<u32>,
    material: String,
    blade: Option<String>,
    speed: u8,
    force: u8,
    passes: u32,
}

/// Raw values a machine cuts with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CutValues {
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub blade_depth: Option<u8>,
}

/// The answers for one blade step of a rated cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StepAnswer {
    /// The step's index in the cut log entry's `steps`.
    pub step: u32,
    pub through: Through,
    /// `None` when not asked.
    pub backing: Option<Backing>,
    pub something_else: bool,
    /// The blade depth the person says they used; `None`: the logged one.
    pub blade_depth: Option<u8>,
}

/// What a saved rating came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RatingSaved {
    /// At least one rated step worked: its values are the person's setting
    /// now ("Saved. This is your setting now.").
    pub worked: bool,
    /// The rating was saved, but the new blade could not be noted: why,
    /// for the window to say next to "Saved".
    pub warning: Option<String>,
}

/// Where the values of "Save as my setting" come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveFrom {
    /// The values a job's step cuts with; `force_typed`: the person typed
    /// the step's force (a step override), so they are theirs even when
    /// FlatCraft knows nothing about the material.
    Job { force_typed: bool },
    /// A rated cut of the cut log, like a force ladder square: the id of
    /// the own record that holds it.
    Cut { record: String },
}

/// A cut made outside FlatCraft on one of the person's machines ("Add a
/// result").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AddedResult {
    pub material: String,
    pub machine: MachineId,
    /// The blade it was cut with, by the id its cuts have; `None`: the one the
    /// numbers of the material are for ([`Session::blade_of_material`]).
    pub blade: Option<String>,
    pub blade_depth: Option<u8>,
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub through: Through,
    pub backing: Option<Backing>,
    /// "YYYY-MM".
    pub month: String,
    /// Also save these values as the person's setting.
    pub also_my_setting: bool,
}

/// A point of the graph the person leaves out of the fit, or shows again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HiddenPoint {
    /// A cut of a shipped report, by its file id and cut index.
    Report { file_id: String, cut: usize },
    /// A cut of an own record, by its record id and cut index.
    Own { record_id: String, cut: usize },
}

/// Why a result cannot be added for a machine.
pub const ADD_NEEDS_MACHINE: &str = "FlatCraft does not know the force of this machine, so a result for it would not count. Pick a machine FlatCraft cuts with.";

/// Why "Narrow it down" has no ladder to add ([`narrow_ladder`]), for the
/// card of the dimmed button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NarrowWhy {
    /// FlatCraft does not know the force of this machine: it cuts from its
    /// own app, or has no force mapping.
    NoMachine,
    /// There is no suggestion for this material yet.
    NoData,
    /// No force ladder of this material was rated in its pool here yet.
    NoRatedLadder,
    /// The working range is already narrow (or the force range too small
    /// for a ladder).
    RangeNarrow,
    /// A rated ladder with step 1 already covers the less certain edge.
    EdgeNarrowed,
}

/// Why "Narrow it down" has nothing to add.
pub const NOTHING_TO_NARROW: &str = "There is nothing to narrow down yet. That needs a rated force ladder, a range that is still wide, and no ladder with step 1 at that edge yet.";

/// Why a step of a force ladder (a run, or the rest of the step that cut
/// it) does not take the two questions.
pub const LADDER_STEP_NOT_RATED: &str =
    "This step is part of a force ladder. Rate it square by square in the ladder's grid.";

/// Why only a worked cut can be the person's setting.
pub const SETTING_NEEDS_WORKED: &str =
    "Only a cut that worked can be your setting. Leave the tick off for this one.";

/// The material a record names: (product id, type id, intent), from the
/// material as it is here (a linked own product as its shipped one), else
/// from the type the step named when the material is gone.
fn record_material(
    data: &Materials,
    material_id: &str,
    fallback_type: &str,
) -> (String, String, Option<CutIntent>) {
    let m = data
        .material_ref(data.canonical(material_id))
        .or_else(|| data.material_ref(material_id));
    match m {
        Some(m) if m.kind == Kind::Product => (m.id, m.type_id, Some(m.facts.cut_intent)),
        Some(m) => (String::new(), m.id, Some(m.facts.cut_intent)),
        None => (
            String::new(),
            fallback_type.to_string(),
            data.material_ref(fallback_type).map(|t| t.facts.cut_intent),
        ),
    }
}

/// The month of an RFC 3339 time, "YYYY-MM".
fn month_of(at: &str) -> String {
    at.get(..7).unwrap_or_default().to_string()
}

/// True for "YYYY-MM" with a month from 01 to 12.
fn is_month(m: &str) -> bool {
    let b = m.as_bytes();
    b.len() == 7
        && b[4] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || c.is_ascii_digit())
        && m[5..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n))
}

/// Checks raw values against the plotter's ranges.
fn check_values(p: &PlotterProfile, speed: u8, force: u8, passes: u32) -> Result<(), String> {
    let within = |v: u32, [lo, hi]: [u32; 2], what: &str| {
        if (lo..=hi).contains(&v) {
            Ok(())
        } else {
            Err(format!(
                "The {what} must be from {lo} to {hi} on {}.",
                p.name
            ))
        }
    };
    within(u32::from(speed), p.speed_range.map(u32::from), "speed")?;
    within(u32::from(force), p.force_range.map(u32::from), "force")?;
    within(passes, p.passes_range, "number of passes")
}

/// What a machine gives a record: its plotter, the material machine id, the
/// mapping id and the blade a result is of. Refused for a machine FlatCraft does
/// not drive.
struct MachineFacts {
    machine: MachineId,
    plotter: PlotterProfile,
    model: String,
    mapping: String,
    blade: String,
}

impl Session {
    /// The facts of `machine` for a result of `material` with `blade`, else
    /// with the blade its numbers are for ([`Session::blade_of_material`]).
    fn machine_facts(
        &self,
        machine: &MachineId,
        material: &str,
        blade: Option<&str>,
    ) -> Result<MachineFacts, String> {
        let m = self
            .machines
            .get(machine)
            .ok_or_else(|| "That machine is gone.".to_string())?;
        let plotter = plotter_for(self, Some(machine)).map_err(|e| e.to_string())?;
        let model = material_machine_of(&self.profiles, &m.profile_id)
            .ok_or_else(|| ADD_NEEDS_MACHINE.to_string())?;
        let file = self
            .materials
            .data
            .machine(&model)
            .ok_or_else(|| ADD_NEEDS_MACHINE.to_string())?;
        let blade = blade.map(str::to_string).or_else(|| {
            let t = self.material_target(material, &plotter, Some(machine))?;
            Some(t.blade)
        });
        Ok(MachineFacts {
            machine: machine.clone(),
            plotter,
            mapping: file.mapping.clone(),
            blade: blade.unwrap_or_else(|| m.blade_of(file)),
            model,
        })
    }

    /// Checks a blade depth against the cap of `blade` (of `machine`): a
    /// blade with a numbered cap takes a number on it, one without a cap
    /// none. A blade not known here is not checked.
    fn check_depth(
        &self,
        machine: Option<&MachineId>,
        blade: &str,
        depth: Option<u8>,
    ) -> Result<(), String> {
        let m = machine.and_then(|id| self.machines.get(id));
        let listed = m.is_some_and(|m| self.blade_tool_of(m, blade).is_some());
        let known = listed || self.materials.data.blade(blade).is_some();
        let Some(d) = depth.filter(|_| known) else {
            return Ok(());
        };
        let name = self.blade_name(machine, blade);
        match self.cap_range(machine, blade) {
            Some([lo, hi]) if !(lo..=hi).contains(&d) => Err(format!(
                "The blade depth must be from {lo} to {hi} on the {name}."
            )),
            Some(_) => Ok(()),
            None => Err(format!(
                "The {name} has no numbered cap: leave the blade depth out."
            )),
        }
    }

    fn material_here(&self, id: &str) -> Result<MaterialRef, String> {
        self.materials
            .data
            .material_ref(id)
            .ok_or_else(|| format!("There is no material \"{id}\" on this computer."))
    }

    /// Appends `lines` to the cut log in one write: all of them or none.
    /// The next read sees them: "Your setting" and the fit follow, and
    /// the job plans again. The angle of a blade goes in front of its cuts,
    /// once: when the log has none for it, or another one.
    fn append_results(&mut self, lines: &[OwnRecord]) -> Result<(), String> {
        let log = self.cut_log();
        let mut angles: Vec<BladeAngle> = Vec::new();
        for r in lines {
            let (machine_id, blade) = (&r.local.machine_id, &r.record.blade);
            let machine = self.machines.get(&MachineId(machine_id.clone()));
            let Some(angle_deg) = machine.and_then(|m| self.angle_of(m, blade)) else {
                continue;
            };
            let a = BladeAngle {
                machine_id: machine_id.clone(),
                blade: blade.clone(),
                angle_deg,
            };
            if log.blade_angle(machine_id, blade) != Some(angle_deg) && !angles.contains(&a) {
                angles.push(a);
            }
        }
        let result = cutlog::append_results(&self.config_dir, angles, lines);
        self.note_result_lines();
        result.map_err(|e| format!("The cut log could not be written: {e}"))
    }

    /// Writes the angle of the blade `tool` that was just removed from
    /// `machine`, when it is known and the log does not have it: its cuts can
    /// still be lent then, also one that is rated only later. Best effort: the
    /// blade is gone already.
    pub(crate) fn keep_blade_angle(&mut self, machine: &MachineId, tool: &MachineTool) {
        let file = (self.machines.get(machine))
            .and_then(|m| material_machine_of(&self.profiles, &m.profile_id))
            .and_then(|model| self.materials.data.machine(&model));
        let (Some(angle_deg), true) = (tool.angle_deg, tool.is_blade()) else {
            return;
        };
        let a = BladeAngle {
            machine_id: machine.0.clone(),
            blade: file
                .map_or(tool.id.as_str(), |f| blade_id(&tool.id, f))
                .to_string(),
            angle_deg,
        };
        if self.cut_log().blade_angle(&a.machine_id, &a.blade) != Some(angle_deg) {
            let _ = cutlog::append_results(&self.config_dir, vec![a], &[]);
            self.note_result_lines();
        }
    }

    /// The record of a saved or added result: the material, the machine's
    /// model, mapping and blade, no blade age, one cut.
    fn standalone_record(
        &self,
        m: &MaterialRef,
        f: &MachineFacts,
        blade_depth: Option<u8>,
        month: String,
        origin: RecordOrigin,
        cut: RecordCut,
    ) -> OwnRecord {
        let (product, type_id, _) = record_material(&self.materials.data, &m.id, &m.type_id);
        OwnRecord {
            record: ResultRecord {
                schema: flatcraft_materials::SCHEMA,
                app: env!("CARGO_PKG_VERSION").to_string(),
                product,
                type_id,
                reported_as: m.display_name(),
                machine: f.model.clone(),
                mapping: f.mapping.clone(),
                blade: f.blade.clone(),
                blade_depth,
                blade_age: BladeAge::Unknown,
                cut_intent: m.facts.cut_intent,
                date: month,
                origin,
                cut: vec![cut],
            },
            local: Local {
                id: cutlog::new_id(),
                machine_id: f.machine.0.clone(),
                material: m.id.clone(),
                entry: None,
                step: None,
                at: cutlog::now(),
                note: String::new(),
                same_cut_as: None,
            },
        }
    }

    /// "Save as my setting": stores `v` as an own record with one worked
    /// cut (`origin = "saved"`) for `material` on the person's `machine`,
    /// with the blade the numbers of the material are for
    /// ([`Session::blade_of_material`]). From now on it is "Your setting" there.
    /// `from` says where the values come from: a job's values, or a rated
    /// cut of the log (a ladder square), which the new record names
    /// (`same_cut_as`) so the fit counts that cut once. Returns the record
    /// id. Refused for a machine FlatCraft does not drive, for values
    /// outside the plotter's ranges, and for a job's values FlatCraft made
    /// up: nothing is known about the material on this machine and the
    /// person did not type the force ([`super::NOTHING_TO_SAVE`]).
    pub fn save_as_my_setting(
        &mut self,
        material: &str,
        machine: &MachineId,
        v: CutValues,
        from: SaveFrom,
    ) -> Result<String, String> {
        self.save_step_setting(material, machine, None, v, from)
    }

    /// [`Session::save_as_my_setting`] for the blade a step cuts with, by
    /// the id its cuts have ([`Session::blade_of_step`]), or for any
    /// other. `None` is the one of [`Session::save_as_my_setting`].
    pub fn save_step_setting(
        &mut self,
        material: &str,
        machine: &MachineId,
        blade: Option<&str>,
        v: CutValues,
        from: SaveFrom,
    ) -> Result<String, String> {
        let m = self.material_here(material)?;
        let f = self.machine_facts(machine, material, blade)?;
        check_values(&f.plotter, v.speed, v.force, v.passes)?;
        self.check_depth(Some(&f.machine), &f.blade, v.blade_depth)?;
        if from == (SaveFrom::Job { force_typed: false }) && self.nothing_known(material, &f) {
            return Err(super::NOTHING_TO_SAVE.to_string());
        }
        let mut line = self.standalone_record(
            &m,
            &f,
            v.blade_depth,
            month_of(&cutlog::now()),
            RecordOrigin::Saved,
            RecordCut {
                speed: v.speed,
                force: v.force,
                passes: v.passes,
                result: CutResult::Worked,
                through: String::new(),
                backing: String::new(),
            },
        );
        if let SaveFrom::Cut { record } = from {
            line.local.same_cut_as = Some(record);
        }
        let id = line.local.id.clone();
        self.append_results(&[line])?;
        Ok(id)
    }

    /// True when FlatCraft knows nothing about `material` on the machine
    /// `f`: no setting and no suggestion, so a job there cuts with the
    /// plotter's lowest values.
    fn nothing_known(&self, material: &str, f: &MachineFacts) -> bool {
        let Some(mut t) = self.target(&f.plotter, Some(&f.machine)) else {
            return true;
        };
        t.blade.clone_from(&f.blade);
        let machine = self.machines.get(&f.machine);
        t.angle_deg = machine.and_then(|m| self.angle_of(m, &f.blade));
        let setting = self.setting_with(material, &f.machine, &f.blade, None);
        let suggestion = self.fit_material(material).and_then(|m| {
            let key = self.pool_of(&m, &t, None, None);
            self.suggestion_in(&m, &t, &key)
        });
        suggestion.is_none()
            && !matches!(
                setting,
                flatcraft_materials::setting::SettingState::Active(_)
            )
    }

    /// "Add a result": a cut made outside FlatCraft on one of the person's
    /// machines, as an own record with `origin = "added"`, which feeds the
    /// fit only. With `also_my_setting` (only for a cut that worked) a
    /// second record with `origin = "saved"` makes the values the setting;
    /// it names the first (`same_cut_as`), so the fit counts the cut once.
    /// Refused for a machine FlatCraft does not drive (no material
    /// machine), values outside the plotter's ranges and a month that is
    /// not "YYYY-MM".
    pub fn add_result(&mut self, r: AddedResult) -> Result<(), String> {
        let m = self.material_here(&r.material)?;
        let f = self.machine_facts(&r.machine, &r.material, r.blade.as_deref())?;
        check_values(&f.plotter, r.speed, r.force, r.passes)?;
        self.check_depth(Some(&f.machine), &f.blade, r.blade_depth)?;
        if !is_month(&r.month) {
            return Err(format!(
                "\"{}\" is no month. Write it like 2026-12.",
                r.month
            ));
        }
        let result = classify(r.through, r.backing, false);
        if r.also_my_setting && result != CutResult::Worked {
            return Err(SETTING_NEEDS_WORKED.to_string());
        }
        let cut = |result, through: &str, backing: &str| RecordCut {
            speed: r.speed,
            force: r.force,
            passes: r.passes,
            result,
            through: through.to_string(),
            backing: backing.to_string(),
        };
        let mut lines = vec![self.standalone_record(
            &m,
            &f,
            r.blade_depth,
            r.month.clone(),
            RecordOrigin::Added,
            cut(
                result,
                r.through.answer(),
                backing_answer(r.through, r.backing),
            ),
        )];
        if r.also_my_setting {
            // The same cut as the result: the fit counts it once.
            let mut saved = self.standalone_record(
                &m,
                &f,
                r.blade_depth,
                r.month.clone(),
                RecordOrigin::Saved,
                cut(CutResult::Worked, "", ""),
            );
            saved.local.same_cut_as = Some(lines[0].local.id.clone());
            lines.push(saved);
        }
        self.append_results(&lines)
    }

    /// Deletes a saved or added result (`result_removed` in the cut log).
    /// Deleting the record of the current setting ends it. Ratings of cuts
    /// are not deleted: rate the cut again instead.
    pub fn remove_result(&mut self, id: &str) -> Result<(), String> {
        let log = self.cut_log();
        let r = log
            .records()
            .iter()
            .find(|r| r.local.id == id)
            .ok_or_else(|| "That result is gone.".to_string())?;
        if !matches!(r.record.origin, RecordOrigin::Added | RecordOrigin::Saved) {
            return Err(
                "Only results you added or saved can be deleted. Rate the cut again to change it."
                    .into(),
            );
        }
        let written = cutlog::append_result_removed(&self.config_dir, id);
        self.note_result_lines();
        written.map_err(|e| format!("The cut log could not be written: {e}"))
    }

    /// Leaves a point out of the fit (`hidden`) or shows it again, in the
    /// own layer's `hidden.toml`. The point stays in the data and in the
    /// count. Leaving out the record of the current setting does not end
    /// the setting.
    pub fn set_hidden(&mut self, point: HiddenPoint, hidden: bool) -> Result<(), String> {
        // As the file has it now: never written over while it does not read.
        let mut set = self.own_on_disk("hidden.toml", "hidden points")?.hidden;
        let data = &self.materials.data;
        let gone = || "That point is gone.".to_string();
        match &point {
            HiddenPoint::Report { file_id, cut } => {
                let report = data
                    .read_only
                    .iter()
                    .flat_map(|d| d.reports.iter())
                    .find(|r| r.file_id == *file_id)
                    .ok_or_else(gone)?;
                if *cut >= report.record.cut.len() {
                    return Err(gone());
                }
                let key = (file_id.clone(), *cut);
                if hidden {
                    set.reports.insert(key);
                } else {
                    set.reports.remove(&key);
                }
            }
            HiddenPoint::Own { record_id, cut } => {
                let log = self.cut_log();
                let r = log
                    .records()
                    .iter()
                    .find(|r| r.local.id == *record_id)
                    .ok_or_else(gone)?;
                if *cut >= r.record.cut.len() {
                    return Err(gone());
                }
                let key = (record_id.clone(), *cut);
                if hidden {
                    set.own.insert(key);
                } else {
                    set.own.remove(&key);
                }
            }
        }
        own::save_hidden(&self.config_dir, &set)
            .map_err(|e| format!("Your hidden points could not be saved: {e}"))?;
        self.reload_materials();
        Ok(())
    }

    /// The entry `entry`, if the person can rate it
    /// ([`CutEntry::rateable`]): a cut of a design (no calibration, no
    /// test machine job) that ended done, with a blade step. The log's
    /// copy when the log has it, else `loaded` (an archived entry the
    /// caller read with [`cutlog::read_all`]) when it is `entry` and not
    /// removed from the journal. The journal is never read here: this
    /// runs on the UI thread, under the session lock.
    fn rateable_entry(&self, entry: &str, loaded: Option<&CutEntry>) -> Result<CutEntry, String> {
        let log = self.cut_log();
        let e = match (log.get(entry), loaded) {
            (Some(e), _) => e.clone(),
            (None, Some(l)) if l.id == entry => {
                if log.removed.contains(entry) {
                    return Err("That job was removed from the journal.".into());
                }
                l.clone()
            }
            (None, _) => return Err(format!("The cut log has no cut {entry}.")),
        };
        e.rateable().map_err(str::to_string)?;
        Ok(e)
    }

    /// The record of the step `step` (at `index`) of the entry `e`:
    /// everything but the cuts and the note. A rating that replaces an
    /// earlier one of the same step keeps that one's id, so what names
    /// it (a setting saved from one of its cuts) still finds it.
    fn entry_record(
        &self,
        e: &CutEntry,
        step: &LoggedStep,
        index: u32,
        blade_depth: Option<u8>,
        origin: RecordOrigin,
        at: &str,
    ) -> OwnRecord {
        let data = &self.materials.data;
        // The machine model, never the person's machine: "" for an export
        // or a plotter not known here (kept, but no pool takes it).
        let machine = material_machine_of(&self.profiles, &e.plotter_id).unwrap_or_default();
        let mapping = data
            .machine(&machine)
            .map(|m| m.mapping.clone())
            .unwrap_or_default();
        let (product, type_id, intent) =
            record_material(data, &step.material_id, &step.material_type);
        let log = self.cut_log();
        let before = log.records().iter().find(|r| {
            r.local.entry.as_deref() == Some(e.id.as_str()) && r.local.step == Some(index)
        });
        let id = before.map_or_else(cutlog::new_id, |r| r.local.id.clone());
        OwnRecord {
            record: ResultRecord {
                schema: flatcraft_materials::SCHEMA,
                app: env!("CARGO_PKG_VERSION").to_string(),
                product,
                type_id,
                reported_as: step.material.clone(),
                machine,
                mapping,
                blade: step.blade.clone().unwrap_or_default(),
                blade_depth,
                blade_age: BladeAge::from_metres(step.age_of_blade(e)),
                cut_intent: step.cut_intent.or(intent).unwrap_or(CutIntent::Kiss),
                date: month_of(&e.date),
                origin,
                cut: Vec::new(),
            },
            local: Local {
                id,
                machine_id: e
                    .machine_id
                    .as_ref()
                    .map(|m| m.0.clone())
                    .unwrap_or_default(),
                material: step.material_id.clone(),
                entry: Some(e.id.clone()),
                step: Some(index),
                at: at.to_string(),
                note: String::new(),
                same_cut_as: None,
            },
        }
    }

    /// The person answered the two questions for blade steps of the cut
    /// `entry` (`blocks`, one per step): one own record per answered step
    /// (`origin = "send"`) with the step's logged values, the result from
    /// [`classify`] and the answers. A later rating of the same step replaces this one. For every step
    /// that worked, its speed, force and passes overrides that still hold
    /// the rated values are cleared in the entry's document when it is
    /// open (found by its file), all in one undo step: the values are the
    /// setting now. An HPGL entry clears no override and is no setting: it
    /// never sent its force, and its speed only as the preset's VS (ruling
    /// X2). `new_blade` marks the blade of the rated step as new
    /// ([`Session::mark_new_blade_of`]).
    ///
    /// Refused: an entry that is not in the log, a calibration cut, a test
    /// machine job, a job that did not finish, no answers, a step that is
    /// not in the entry, a pen step and a force ladder run (rated with
    /// [`Session::record_ladder`]).
    pub fn record_rating(
        &mut self,
        entry: &str,
        blocks: &[StepAnswer],
        note: &str,
        new_blade: bool,
    ) -> Result<RatingSaved, String> {
        self.rate(entry, None, blocks, note, new_blade)
    }

    /// [`Session::record_rating`] of an entry the caller already loaded,
    /// such as an archived one from [`cutlog::read_all`]: the log's copy
    /// still wins when the log has it. Refused when the entry is removed
    /// from the journal.
    pub fn record_rating_loaded(
        &mut self,
        loaded: &CutEntry,
        blocks: &[StepAnswer],
        note: &str,
        new_blade: bool,
    ) -> Result<RatingSaved, String> {
        self.rate(&loaded.id, Some(loaded), blocks, note, new_blade)
    }

    fn rate(
        &mut self,
        entry: &str,
        loaded: Option<&CutEntry>,
        blocks: &[StepAnswer],
        note: &str,
        new_blade: bool,
    ) -> Result<RatingSaved, String> {
        let e = self.rateable_entry(entry, loaded)?;
        if blocks.is_empty() {
            return Err("Answer the questions for at least one step.".into());
        }
        let at = cutlog::now();
        let mut lines = Vec::new();
        // (document step, rated values) of each step that worked.
        let mut worked = Vec::new();
        for b in blocks {
            let step = e
                .steps
                .get(b.step as usize)
                .ok_or_else(|| format!("This cut has no step {}.", b.step + 1))?;
            if step.tool != Tool::Blade {
                return Err(cutlog::PEN_NOT_RATED.into());
            }
            if e.of_a_ladder(b.step as usize) {
                return Err(LADDER_STEP_NOT_RATED.into());
            }
            if let Some(blade) = &step.blade {
                self.check_depth(e.machine_id.as_ref(), blade, b.blade_depth)?;
            }
            let result = classify(b.through, b.backing, b.something_else);
            let mut line = self.entry_record(
                &e,
                step,
                b.step,
                b.blade_depth.or(step.blade_depth),
                RecordOrigin::Send,
                &at,
            );
            line.local.note = note.trim().to_string();
            line.record.cut.push(RecordCut {
                speed: step.speed,
                force: step.force,
                passes: step.passes,
                result,
                through: b.through.answer().to_string(),
                backing: backing_answer(b.through, b.backing).to_string(),
            });
            // An export (machine "") was cut with the other app's values:
            // it is kept, but it is no setting and clears no override. An
            // HPGL job never sent its force, and its speed only as the
            // preset's VS (ruling X2): no setting and no override either.
            if result == CutResult::Worked
                && !line.record.machine.is_empty()
                && e.language != cutlog::CutLanguage::Hpgl
            {
                worked.push(Rated {
                    step_id: step.step_id,
                    material: step.material_id.clone(),
                    blade: step.blade.clone(),
                    speed: step.speed,
                    force: step.force,
                    passes: step.passes,
                });
            }
            lines.push(line);
        }
        self.append_results(&lines)?;
        // The rating says that the person cut the file.
        if e.is_saved_file() {
            crate::outlines::keep_rated(&self.config_dir, &e.id);
        }
        if let Some(path) = &e.path {
            self.clear_rated_overrides(path, &worked, e.machine_id.as_ref());
        }
        // The rating is saved by now: a blade mark that fails is a warning.
        let warning = match &e.machine_id {
            Some(_) if new_blade => {
                let rated: Vec<u32> = blocks.iter().map(|b| b.step).collect();
                self.mark_new_blade_of(&e, &rated)
                    .err()
                    .map(|e| format!("The new blade was not noted: {e}"))
            }
            _ => None,
        };
        Ok(RatingSaved {
            worked: !worked.is_empty(),
            warning,
        })
    }

    /// Notes that the blade the steps `rated` (0-based) of the cut `e` were
    /// cut with is new ([`Session::mark_new_blade`]). Only one blade went in,
    /// so of several it is the one in the machine now, else the last one of
    /// them. The machine of an older cut without a blade id had one blade.
    pub fn mark_new_blade_of(&mut self, e: &CutEntry, rated: &[u32]) -> Result<(), String> {
        let Some(machine) = e.machine_id.clone() else {
            return Ok(());
        };
        let Some(m) = self.machines.get(&machine) else {
            return self.mark_new_blade(&machine, None);
        };
        let Some(last_in) = m.blade_tool().map(|t| t.id.clone()) else {
            return self.mark_new_blade(&machine, None);
        };
        let blades: Vec<Option<String>> = rated
            .iter()
            .filter_map(|i| e.steps.get(*i as usize))
            .map(|step| match &step.blade {
                Some(id) => self
                    .blade_tool_of(m, id)
                    .or_else(|| machines::blade_of_cuts(m, Some(id))),
                None => machines::blade_of_cuts(m, None),
            })
            .map(|t| t.map(|t| t.id.clone()))
            .collect();
        if blades.is_empty() || blades.iter().flatten().any(|id| *id == last_in) {
            return self.mark_new_blade(&machine, Some(&last_in));
        }
        match blades.into_iter().flatten().next_back() {
            Some(id) => self.mark_new_blade(&machine, Some(&id)),
            None => Err(format!("{} does not have that blade any more.", m.name)),
        }
    }

    /// Clears, in the open document saved at `path`, the speed, force and
    /// passes overrides of the rated steps that still hold the rated
    /// values, as one undo step. Overrides changed since stay, and so do
    /// those of a step that cuts another material now, or with another blade
    /// of `machine` now: the rated values are no setting there.
    fn clear_rated_overrides(
        &mut self,
        path: &std::path::Path,
        rated: &[Rated],
        machine: Option<&MachineId>,
    ) {
        let Some(open) = self.docs.iter().find(|d| d.path.as_deref() == Some(path)) else {
            return;
        };
        let preset = machine
            .and_then(|id| self.machines.get(id))
            .and_then(|m| self.profiles.plotter(&m.profile_id).ok());
        let ranges = self.goes_to(open.id()).limits.map(|l| l.pen());
        let blade = |step| self.blade_of_cut(step, preset.as_ref()?, machine);
        let blades: Vec<Option<String>> = open.document.job.steps.iter().map(blade).collect();
        let data = &self.materials.data;
        let Some(state) = self
            .docs
            .iter_mut()
            .find(|d| d.path.as_deref() == Some(path))
        else {
            return;
        };
        let before = state.document.clone();
        let mut changed = false;
        for r in rated {
            let Some(id) = r.step_id else { continue };
            let mut steps = state.document.job.steps.iter_mut().zip(&blades);
            let Some((step, blade)) = steps.find(|(s, _)| s.id == StepId(id)) else {
                continue;
            };
            if r.blade != *blade {
                continue;
            }
            if data.canonical(&step.material_id) != data.canonical(&r.material) {
                continue;
            }
            if step.speed == Some(r.speed) {
                step.speed = None;
                changed = true;
            }
            if step.force == Some(r.force) {
                step.force = None;
                changed = true;
            }
            if step.passes == Some(r.passes) {
                step.passes = None;
                changed = true;
            }
            step.settle_values_for(ranges);
        }
        if changed {
            state.undo.record(before);
            state.touch();
            state.dirty = true;
        }
    }

    /// The person rated the squares of a force ladder of the cut `entry`:
    /// `run` is the index in the entry's `steps` of the ladder's first run,
    /// `squares` the force of each square with its result (`None`:
    /// skipped) and `note` the person's few words. One own record
    /// (`origin = "ladder"`, `local.step = run`, so rating the ladder again
    /// replaces it) with one cut per rated square; skipped squares are
    /// not stored. Ladder squares feed the
    /// fit; they never make or end "Your setting". A square the person
    /// left out of the fit stays left out when the ladder is rated again.
    /// Returns a warning when the rating is saved but those hides could
    /// not be moved with it.
    pub fn record_ladder(
        &mut self,
        entry: &str,
        run: u32,
        squares: &[(u8, Option<CutResult>)],
        note: &str,
    ) -> Result<Option<String>, String> {
        self.rate_ladder(entry, None, run, squares, note)
    }

    /// [`Session::record_ladder`] of an entry the caller already loaded,
    /// such as an archived one from [`cutlog::read_all`]: the log's copy
    /// still wins when the log has it. Refused when the entry is removed
    /// from the journal.
    pub fn record_ladder_loaded(
        &mut self,
        loaded: &CutEntry,
        run: u32,
        squares: &[(u8, Option<CutResult>)],
        note: &str,
    ) -> Result<Option<String>, String> {
        self.rate_ladder(&loaded.id, Some(loaded), run, squares, note)
    }

    fn rate_ladder(
        &mut self,
        entry: &str,
        loaded: Option<&CutEntry>,
        run: u32,
        squares: &[(u8, Option<CutResult>)],
        note: &str,
    ) -> Result<Option<String>, String> {
        let e = self.rateable_entry(entry, loaded)?;
        let first = e
            .steps
            .get(run as usize)
            .ok_or_else(|| format!("This cut has no step {}.", run + 1))?;
        if first.ladder.is_none() {
            return Err("This step is not a run of a force ladder.".into());
        }
        let runs = &e.steps[e.ladder_runs(run as usize)];
        if runs.is_empty() {
            return Err("Rate a force ladder from its first run.".into());
        }
        let mut line = self.entry_record(
            &e,
            first,
            run,
            first.blade_depth,
            RecordOrigin::Ladder,
            &cutlog::now(),
        );
        line.local.note = note.trim().to_string();
        for (force, result) in squares {
            let r = runs
                .iter()
                .find(|s| s.force == *force)
                .ok_or_else(|| format!("This ladder has no square at force {force}."))?;
            let Some(result) = result else { continue };
            let (through, backing) = ladder_answers(*result);
            line.record.cut.push(RecordCut {
                speed: r.speed,
                force: r.force,
                passes: r.passes,
                result: *result,
                through: through.into(),
                backing: backing.into(),
            });
        }
        if line.record.cut.is_empty() {
            return Err("Rate at least one square of the ladder.".into());
        }
        let id = line.local.id.clone();
        let forces = |cuts: &[RecordCut]| cuts.iter().map(|c| c.force).collect::<Vec<_>>();
        let before = (self.cut_log().records().iter())
            .find(|r| r.local.id == id)
            .map(|r| forces(&r.record.cut));
        let after = forces(&line.record.cut);
        self.append_results(&[line])?;
        Ok(before.and_then(|before| self.move_hidden_squares(&id, &before, &after).err()))
    }

    /// The ladder record `record` was rated again: its cuts had the forces
    /// `before` and have `after` now. A cut left out of the fit (keyed by
    /// record id and cut index) moves to the index of its force, and one
    /// whose square is skipped now is no longer left out.
    fn move_hidden_squares(
        &mut self,
        record: &str,
        before: &[u8],
        after: &[u8],
    ) -> Result<(), String> {
        let mut set = match self.own_on_disk("hidden.toml", "hidden points") {
            Ok(own) => own.hidden,
            // None of this record is known to be hidden: nothing to move.
            Err(why) => {
                let known = &self.materials.data.own.hidden.own;
                return match known.iter().any(|(id, _)| id == record) {
                    true => Err(why),
                    false => Ok(()),
                };
            }
        };
        let stored = set.clone();
        let mine: Vec<usize> = (set.own.iter())
            .filter(|(id, _)| id == record)
            .map(|(_, cut)| *cut)
            .collect();
        if mine.is_empty() {
            return Ok(());
        }
        set.own.retain(|(id, _)| id != record);
        for cut in mine {
            let to = (before.get(cut)).and_then(|f| after.iter().position(|g| g == f));
            if let Some(to) = to {
                set.own.insert((record.to_string(), to));
            }
        }
        if set == stored {
            return Ok(());
        }
        let saved = own::save_hidden(&self.config_dir, &set);
        self.reload_materials();
        saved.map_err(|e| {
            format!(
                "The force ladder was saved, but the squares you left out of the fit could not follow it: {e}"
            )
        })
    }
}

/// The last `n` distinct materials of design cuts in the cut log, newest
/// first, on any machine, as canonical ids (a linked own product is its
/// shipped one). Materials not on this computer are left out. Nothing is
/// stored for it.
pub fn recent_materials(s: &Session, n: usize) -> Vec<String> {
    let data = &s.materials.data;
    let log = s.cut_log();
    let mut out: Vec<String> = Vec::new();
    for e in log.entries.iter().rev().filter(|e| e.is_design_cut()) {
        if out.len() >= n {
            break;
        }
        let id = data.canonical(&e.material_id).to_string();
        if !out.contains(&id) && data.material_ref(&id).is_some() {
            out.push(id);
        }
    }
    out
}

/// The materials with an own worked cut on the person's `machine`, newest
/// own record on that machine first, as canonical ids. The same test as the list's "Tried on this
/// machine".
pub fn tried_here(s: &Session, machine: &MachineId) -> Vec<String> {
    let data = &s.materials.data;
    let log = s.cut_log();
    let mut out: Vec<String> = Vec::new();
    for r in log
        .records()
        .iter()
        .rev()
        .filter(|r| r.local.machine_id == machine.0)
    {
        let id = data.canonical(&r.local.material).to_string();
        if !out.contains(&id)
            && data.material_ref(&id).is_some()
            && worked_here(data, log.records(), &id, &machine.0)
        {
            out.push(id);
        }
    }
    out
}

/// The second force ladder "Narrow it down" adds for `material` on the
/// person's `machine`: 7 squares with step 1 around the less certain edge
/// of the working range (the one with the larger spread). Only after a
/// rated ladder in the material's main pool, while the range is still
/// wide, and when no rated ladder there already used step 1 around that
/// edge; else why not, in that order.
pub fn narrow_ladder(
    s: &Session,
    material: &str,
    machine: &MachineId,
) -> Result<Ladder, NarrowWhy> {
    let no_machine = || NarrowWhy::NoMachine;
    let plotter = plotter_for(s, Some(machine)).map_err(|_| no_machine())?;
    let t =
        super::view::ladder_target(s, material, &plotter, Some(machine)).ok_or_else(no_machine)?;
    let own = t.own.clone().ok_or_else(no_machine)?;
    let force = t
        .file
        .force
        .as_ref()
        .and_then(|a| Mapping::force(a).ok())
        .ok_or_else(no_machine)?;
    let fm = s.fit_material(material).ok_or(NarrowWhy::NoData)?;
    let key = s.pool_of(&fm, &t, None, None);
    let sug = s.suggestion_in(&fm, &t, &key).ok_or(NarrowWhy::NoData)?;
    let data = &s.materials.data;
    let log = s.cut_log();
    let canonical = data.canonical(&fm.id);
    let ladders: Vec<&OwnRecord> = log
        .records()
        .iter()
        .filter(|r| {
            r.record.origin == RecordOrigin::Ladder
                && r.local.machine_id == own.0
                && data.canonical(&r.local.material) == canonical
                && r.record.blade == key.blade
                && r.record.blade_depth == key.depth
                && r.record.cut_intent == key.intent
                && r.record.cut.iter().all(|c| c.passes == key.passes)
        })
        .collect();
    if ladders.is_empty() {
        return Err(NarrowWhy::NoRatedLadder);
    }
    if !sug.wide {
        return Err(NarrowWhy::RangeNarrow);
    }
    let edges = sug.edges;
    let edge = if edges.s_l >= edges.s_u {
        edges.m_l
    } else {
        edges.m_u
    };
    let [lo, hi] = plotter.force_range;
    let unit = force.inverse(edge.exp()).unit.clamp(lo, hi);
    // A ladder is read from its entry: skipped squares leave gaps in the
    // record. Any step-1 ladder around this edge already narrowed it, so
    // the two edges are never offered in turns for ever.
    let narrowed = ladders.iter().any(|r| {
        let used = r
            .local
            .entry
            .as_deref()
            .and_then(|id| log.get(id))
            .zip(r.local.step)
            .and_then(|(e, i)| e.steps.get(i as usize))
            .and_then(|st| st.ladder);
        used.is_some_and(|l| {
            let top = l.forces().last().copied().unwrap_or(l.start_force);
            l.step == 1 && (l.start_force..=top).contains(&unit)
        })
    });
    if narrowed {
        return Err(NarrowWhy::EdgeNarrowed);
    }
    ladder_in_range(unit, 1, plotter.force_range).map_err(|_| NarrowWhy::RangeNarrow)
}
