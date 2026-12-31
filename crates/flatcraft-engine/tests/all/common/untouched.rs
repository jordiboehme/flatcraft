//! The job of somebody who touches no setting of where a cut lies: one
//! design on each shipped preset, with the mat or roll a new project gets.
//!
//! `tests/fixtures/untouched-0.6.0.json` has what the release 0.6.0 makes of
//! it. It was recorded from the source of the tag v0.6.0 (`git archive`),
//! with this very file and a test that writes [`all`] beside it. Record it
//! that way only, never with a later FlatCraft.

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{
    PlotterProfile, PresetInfo, ProfileStore, RunControl, SendReport, Transport, TransportError,
};
use flatcraft_engine::job::JobInput;
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::state::{JobState, Payload};
use flatcraft_engine::jobs::{TransportFactory, freeze};
use flatcraft_engine::machines::{Machine, MachineId, Machines};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::Session;
use serde_json::{Map, Value, json};

use super::{import_svg, run};

/// A preset of the person's own with a start of the grid set by hand.
pub const MINE: &str = "mine";
/// Where that start is, from the one of the shipped preset, in mm.
pub const BY_HAND: [f64; 2] = [1.5, 2.5];

/// Transports that open nothing and keep what they are given.
#[derive(Clone, Default)]
pub struct Nothing(pub Arc<Mutex<Vec<Vec<u8>>>>);

impl Transport for Nothing {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        _name: &str,
        _log: &mut ByteLog,
        _ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        self.0.lock().unwrap().push(job.bytes.clone());
        Ok(SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl TransportFactory for Nothing {
    fn open(
        &self,
        _machine: &Machine,
        _profile: &PlotterProfile,
        _folder: Option<OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        Ok(Box::new(self.clone()))
    }

    fn profile_now(&self, _machine: &MachineId) -> Option<PlotterProfile> {
        None
    }
}

/// The shipped presets but the simulators, which cut nothing.
pub fn shipped() -> Vec<PresetInfo> {
    let mut all = ProfileStore::system().plotters();
    all.retain(|p| !p.simulator);
    all
}

/// The settings of a person with one machine of `preset`, new or with the
/// preset [`MINE`] of their own; written by the FlatCraft that runs it.
pub fn settings(config: &Path, preset: &PresetInfo, mine: bool) {
    let mut profiles = ProfileStore::load(config).unwrap();
    let mut used = preset.clone();
    if mine {
        let mut p = profiles.plotter(&preset.id).unwrap();
        p.id = MINE.into();
        p.name = "Mine".into();
        for m in p.media.iter_mut().filter(|m| !m.is_roll()) {
            m.grid.origin_x_mm += BY_HAND[0];
            m.grid.origin_y_mm += BY_HAND[1];
            // The grid still ends on the mat.
            m.width_mm += BY_HAND[0];
            m.height_mm += BY_HAND[1];
        }
        profiles.save_user_plotter(&p, &preset.id).unwrap();
        used.id = MINE.into();
        used.name = "Mine".into();
        used.system = false;
        used.inherits = Some(preset.id.clone());
    }
    let mut machines = Machines::default();
    machines.add(&used, false);
    machines.save(config).unwrap();
}

/// A session on the settings in `config`, with a star of 40 mm for its one
/// machine, cut or drawn.
pub fn star(config: &Path, profiles: ProfileStore, tool: &str) -> (Session, MachineId) {
    let mut s = Session::new(profiles, Preferences::default(), false, config.into());
    s.use_transports(Box::new(Nothing::default()));
    let m = s.machines.list[0].clone();
    run(&mut s, "job.set_plotter", json!({ "id": m.profile_id }));
    let svg = include_str!("../../fixtures/star.svg");
    let svg = svg.replace(
        "width=\"6mm\" height=\"6mm\"",
        "width=\"40mm\" height=\"40mm\"",
    );
    let id = import_svg(&mut s, "star", &svg);
    let to = json!({ "ids": [id], "x_mm": 20.0, "y_mm": 20.0 });
    run(&mut s, "object.move", to);
    let what = json!({ "id": 1, "tool": tool, "speed": 5, "force": 10, "passes": 1 });
    run(&mut s, "steps.set", what);
    (s, m.id)
}

/// What the job of the open design is: the mat, the hash of its bytes, the
/// cutting area, the warnings, and all the start check says and asks.
pub fn job(s: &Session, machine: &MachineId) -> Value {
    let input = JobInput::of(s).unwrap();
    let mat = input.job.media_id.clone();
    let area = input
        .plotter
        .cutting_area_for(&mat, input.job.roll_width_mm)
        .unwrap();
    let m = s.machines.get(machine).unwrap().clone();
    let frozen = freeze(s, s.doc().id(), &m, None, None).unwrap();
    let warnings = frozen.warnings();
    let sent: Vec<String> = (frozen.steps.iter())
        .map(|step| match &step.payload {
            Payload::Commands(c) => sha(&c.bytes),
            Payload::Export(bytes) => sha(bytes),
            Payload::Simulate(_) => unreachable!("no simulators here"),
        })
        .collect();
    let id = s.jobs.submit(frozen);
    let until = Instant::now() + Duration::from_secs(10);
    let check = loop {
        match s.jobs.get(id).unwrap().state {
            JobState::Waiting(check) => {
                let mut check = serde_json::to_value(check).unwrap();
                check.as_object_mut().unwrap().remove("number");
                s.jobs.cancel(id);
                break check;
            }
            JobState::Done => break Value::Null,
            JobState::Failed(why) => panic!("{why}"),
            state => assert!(Instant::now() < until, "{state:?}"),
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    json!({
        "mat": mat,
        "area": [area.x0, area.y0, area.x1, area.y1],
        "sha256": sent,
        "warnings": warnings,
        "check": check,
    })
}

pub fn sha(bytes: &[u8]) -> String {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(bytes);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

/// [`job`] with a blade and with a pen, on the settings in `config`.
pub fn blade_and_pen(config: &Path, profiles: impl Fn() -> ProfileStore) -> Value {
    let one = |tool| {
        let (s, m) = star(config, profiles(), tool);
        job(&s, &m)
    };
    json!({ "blade": one("blade"), "pen": one("pen") })
}

/// The files of the settings in `config`, by their path in it.
#[allow(dead_code)] // For `all`.
fn files(config: &Path) -> Value {
    let mut all = Map::new();
    for name in ["machines.toml", "plotters/mine.toml"] {
        let text = std::fs::read_to_string(config.join(name)).unwrap();
        all.insert(name.into(), text.into());
    }
    all.into()
}

/// What the fixture has, for every shipped preset: `fresh` and, on a preset
/// with a mat, `mine` with the files of its settings.
#[allow(dead_code)] // Only a FlatCraft 0.6.0 calls it, to make the fixture.
pub fn all() -> Value {
    let mut all = Map::new();
    for p in shipped() {
        let new = tempfile::tempdir().unwrap();
        settings(new.path(), &p, false);
        let store = |d: &Path| ProfileStore::load(d).unwrap();
        let mut one = json!({ "fresh": blade_and_pen(new.path(), || store(new.path())) });
        let plain = ProfileStore::system().plotter(&p.id).unwrap();
        if plain.media.iter().any(|m| !m.is_roll()) {
            let own = tempfile::tempdir().unwrap();
            settings(own.path(), &p, true);
            let mut mine = blade_and_pen(own.path(), || store(own.path()));
            mine["files"] = files(own.path());
            one["mine"] = mine;
        }
        all.insert(p.id, one);
    }
    all.into()
}
