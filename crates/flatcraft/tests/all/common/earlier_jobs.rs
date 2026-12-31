//! Jobs that are already cut on a sheet: a Cameo 2 whose transport takes
//! every job and drops it, so nothing reaches a plotter.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{
    MatField, OwnValue, PlotterProfile, PlotterZero, PresetInfo, RunControl, SendReport, Transport,
    TransportError, ValueFrom,
};
use flatcraft_engine::earlier::{self, Look, SheetKey};
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::{JobState, TransportFactory, freeze};
use flatcraft_engine::machines::{Machine, MachineId, Machines};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

pub const CAMEO: &str = "silhouette-cameo-2";
pub const MAT: &str = "mat-12x12";
pub const VINYL: &str = "adhesive-vinyl-permanent";

type End = Result<(), TransportError>;

/// Ends each job as told, in order, and well when nothing is told.
#[derive(Clone, Default)]
pub struct Ends(Arc<Mutex<Vec<End>>>, Option<PathBuf>);

impl Ends {
    pub fn next(&self, end: End) {
        self.0.lock().unwrap().push(end);
    }

    /// Breaks the file `path` while it cuts.
    pub fn breaking(path: PathBuf) -> Self {
        Self(Arc::default(), Some(path))
    }
}

impl Transport for Ends {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        _name: &str,
        _log: &mut ByteLog,
        _ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        if let Some(path) = &self.1 {
            std::fs::write(path, "machine = 3").unwrap();
        }
        let mut ends = self.0.lock().unwrap();
        if !ends.is_empty() {
            ends.remove(0)?;
        }
        Ok(SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl TransportFactory for Ends {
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

/// 28 December 2026, noon in UTC: what the window takes for now.
pub fn noon() -> SystemTime {
    let at: jiff::Timestamp = "2026-12-28T12:00:00Z".parse().unwrap();
    SystemTime::UNIX_EPOCH + Duration::from_secs(at.as_second() as u64)
}

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    let done = s.lock().unwrap().execute(cmd, params, Origin::User);
    done.unwrap_or_else(|e| panic!("{cmd}: {e}"))
}

/// Puts a Cameo 2 first in the list of `s` and an empty design on it.
pub fn bench(s: &SharedSession) -> Ends {
    bench_with(s, CAMEO)
}

/// [`bench`] with the plotter preset `id`.
pub fn bench_with(s: &SharedSession, id: &str) -> Ends {
    let ends = Ends::default();
    {
        let mut g = s.lock().unwrap();
        g.use_transports(Box::new(ends.clone()));
        let info = PresetInfo {
            id: id.into(),
            name: "Cameo 2".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let dir = g.config_dir.clone();
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
            m.add(&info, false);
        });
        written.unwrap();
        g.take_machines(fresh);
    }
    empty_for(s, id);
    ends
}

/// A new design for the sheet, without a file.
pub fn empty(s: &SharedSession) {
    empty_for(s, CAMEO);
}

/// [`empty`] for the plotter preset `id`.
pub fn empty_for(s: &SharedSession, id: &str) {
    {
        let mut g = s.lock().unwrap();
        let fresh = g.new_doc_state();
        *g.doc_mut() = fresh;
    }
    run(s, "job.set_plotter", json!({ "id": id }));
    run(s, "job.set_media", json!({ "id": MAT }));
    material(s, VINYL, None);
}

/// The active step cuts `id` of the colour `colour`.
pub fn material(s: &SharedSession, id: &str, colour: Option<&str>) {
    run(s, "job.set_material", json!({ "id": id }));
    let step = s.lock().unwrap().doc().document.active_step().0;
    let mut values = json!({ "id": step, "speed": 5, "force": 10, "passes": 1 });
    if let Some(colour) = colour {
        values["material_colour"] = colour.into();
    }
    run(s, "steps.set", values);
}

/// A shape of the size of `at` ([x, y, w, h] in mm) from the path `d` in a
/// box of 100 by 100.
pub fn shape(s: &SharedSession, name: &str, [x, y, w, h]: [f64; 4], d: &str) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 100 100" preserveAspectRatio="none">{d}</svg>"#
    );
    let made = run(s, "object.import_svg", json!({ "svg": svg, "name": name }));
    let id = made["id"].as_u64().unwrap();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

pub fn rect(s: &SharedSession, name: &str, at: [f64; 4]) -> u64 {
    shape(s, name, at, r#"<path d="M0 0H100V100H0Z"/>"#)
}

/// Cuts the active design as `name`; the id of the job in the journal.
pub fn cut(s: &SharedSession, name: &str) -> String {
    let mut g = s.lock().unwrap();
    g.doc_mut().path = Some(format!("/made-up/{name}.flatcraft").into());
    let doc = g.doc().id();
    let machine = g.destination(doc).unwrap().machine.unwrap();
    let job = freeze(&g, doc, &machine, None, None).unwrap();
    let id = g.jobs.submit(job);
    let jobs = Arc::clone(&g.jobs);
    drop(g);
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let view = jobs.get(id).unwrap();
        if matches!(view.state, JobState::Waiting(_)) {
            let _ = jobs.start(id, Origin::User, false);
        }
        if !view.state.is_active() {
            s.lock().unwrap().follow_tools();
            return view.entry_id;
        }
        assert!(Instant::now() < deadline, "the job never ended");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// One job with a rectangle at `at`, then an empty design again.
pub fn job(s: &SharedSession, name: &str, at: [f64; 4]) -> String {
    rect(s, name, at);
    let id = cut(s, name);
    empty(s);
    id
}

/// Says that the job `id` ended at `date` (RFC 3339, UTC).
pub fn dated(dir: &Path, id: &str, date: &str) {
    let path = flatcraft_engine::cutlog::path(dir);
    let text = std::fs::read_to_string(&path).unwrap();
    let line = |line: &str| {
        let mut v: Value = serde_json::from_str(line).unwrap();
        if v["kind"] == "cut" && v["id"] == *id {
            v["date"] = date.into();
        }
        format!("{v}\n")
    };
    std::fs::write(&path, text.lines().map(line).collect::<String>()).unwrap();
}

/// Loses the outline of the job `id`.
pub fn lose_outline(dir: &Path, id: &str) {
    std::fs::remove_file(flatcraft_engine::outlines::path(dir, id).unwrap()).unwrap();
}

pub fn key(s: &SharedSession) -> SheetKey {
    earlier::key(&s.lock().unwrap()).unwrap()
}

/// The ticked jobs of the sheet of the active design.
pub fn ticked(s: &SharedSession) -> Vec<String> {
    let s = s.lock().unwrap();
    earlier::sheet(&s, &earlier::key(&s).unwrap()).jobs
}

pub fn switch(s: &SharedSession, on: bool) {
    let key = key(s);
    earlier::set(&mut s.lock().unwrap(), &key, on).unwrap();
}

pub fn tick(s: &SharedSession, ids: &[&str]) {
    let mut s = s.lock().unwrap();
    let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    let picked = Look::of(&s).unwrap().pick(&ids);
    earlier::set_jobs(&mut s, picked).unwrap();
}

fn typed(at: [f64; 2]) -> OwnValue {
    OwnValue {
        at: Some(at),
        from: ValueFrom::Typed,
        on: "2026-02-03".into(),
    }
}

/// Types a made-up zero for the machine of the design.
pub fn plotter_at(s: &SharedSession, at: [f64; 2]) {
    let machine = key(s).machine;
    let zero = PlotterZero {
        own: Some(typed(at)),
        check: None,
    };
    s.lock().unwrap().set_plotter_zero(&machine, zero).unwrap();
}

/// [`plotter_at`], and one for [`MAT`].
pub fn line_up(s: &SharedSession, mat: [f64; 2], plotter: [f64; 2]) {
    {
        let mut s = s.lock().unwrap();
        let preset = s.profiles.plotter(CAMEO).unwrap();
        let media = preset.media.iter().find(|m| m.id == MAT).unwrap();
        let zero = Some(typed(mat));
        s.profiles
            .set_mat_value(media, MatField::Zero, zero)
            .unwrap();
    }
    plotter_at(s, plotter);
}
