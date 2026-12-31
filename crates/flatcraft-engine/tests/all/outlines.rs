//! The outline every cut job leaves in a file of its own (`outlines`): what
//! is in it, which jobs leave one, how long it stays, and that it never gets
//! in the way of a job.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use flatcraft_device::TransportError;
use flatcraft_engine::calibrate;
use flatcraft_engine::cutlog::{self, JobEnd};
use flatcraft_engine::jobs::freeze::freeze_built;
use flatcraft_engine::jobs::stored::{self, Unusable};
use flatcraft_engine::jobs::{FrozenJob, JobState};
use flatcraft_engine::outlines::{self, Outline, OutlineMedia, OutlineStep};
use flatcraft_engine::prefs::JobsListLimit;
use flatcraft_engine::save_file::Taken;
use flatcraft_engine::session::Session;
use flatcraft_path::{Toolpath, ToolpathKind};
use kurbo::{ParamCurveNearest, Point};
use serde_json::{Value, json};

use crate::common::kept;
use crate::common::{Dirs, dirs, import_svg, rate_all, run, session};
use crate::cut_list_jobs::{Busy, cameo};
use crate::cut_list_sheet::Shop;
use crate::save_file::shop;
use crate::stored_jobs::{finished, frozen_for, frozen_on, set_limit, until, workshop};

const ID: &str = "18c2f-0";
const CAMEO: &str = "silhouette-cameo-2";
const MAT: &str = "mat-12x12";
const ROLL: &str = "no-mat";
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;

/// The lines `job` was planned with, each with the number of its step.
fn lines_of(job: &FrozenJob) -> Vec<(usize, &Toolpath)> {
    let steps = job.steps.iter().enumerate();
    steps
        .flat_map(|(i, s)| s.toolpaths().unwrap().0.iter().map(move |t| (i, t)))
        .collect()
}

fn from_line(p: Point, line: &[Point]) -> f64 {
    let parts = line.windows(2).map(|w| kurbo::Line::new(w[0], w[1]));
    let to_parts = parts.map(|l| l.nearest(p, 1e-9).distance_sq.sqrt());
    to_parts.fold(p.distance(line[0]), f64::min)
}

/// Every line of `job` is in `outline`, within 0.05 mm and with what it is.
#[track_caller]
fn assert_holds(outline: &Outline, job: &FrozenJob) {
    let lines = lines_of(job);
    assert!(!lines.is_empty());
    assert_eq!(outline.paths.len(), lines.len());
    for (kept, (step, was)) in outline.paths.iter().zip(lines) {
        assert_eq!(
            (kept.closed, kept.object, kept.kind, kept.step),
            (was.closed, was.source.object.0, was.kind, step)
        );
        for p in &was.points {
            let off = from_line(*p, &kept.points_mm);
            assert!(off <= outlines::THINNED_MM, "{p:?} is {off} mm off");
        }
        // Only points of the line, from its first to its last.
        let near = |a: &Point, b: &Point| a.distance(*b) < 0.001;
        let ends = [(0, 0), (kept.points_mm.len() - 1, was.points.len() - 1)];
        assert!(
            ends.iter()
                .all(|(k, w)| near(&kept.points_mm[*k], &was.points[*w]))
        );
        let of_it = |p: &Point| was.points.iter().any(|w| near(p, w));
        assert!(kept.points_mm.iter().all(of_it));
    }
    assert_eq!(outline.machine_id, job.machine);
    assert_eq!(outline.mat_id, job.mat_id);
    assert_eq!(outline.material_id, job.steps[0].step.material_id);
}

fn folder(d: &Dirs) -> PathBuf {
    d.config.path().join(outlines::DIR)
}

fn read(d: &Dirs, id: &str) -> Result<Outline, Unusable> {
    outlines::read(d.config.path(), id)
}

/// Whether the cut log says that something of the job reached its plotter.
fn reached(d: &Dirs, id: &str) -> Option<bool> {
    let log = cutlog::read(d.config.path());
    log.get(id).unwrap().reached_plotter()
}

fn names(d: &Dirs) -> Vec<String> {
    let Ok(files) = std::fs::read_dir(folder(d)) else {
        return Vec::new();
    };
    let mut names: Vec<String> = files
        .map(|f| f.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// One small square on the Cameo 2, written.
fn written(d: &Dirs) -> FrozenJob {
    let mut s = session(d);
    import_svg(&mut s, "square", SQUARE);
    let job = frozen_on(&s, CAMEO, None);
    outlines::write(d.config.path(), &job, ID, &JobEnd::Done).unwrap();
    job
}

/// A preset like the Cameo 2 where FlatCraft turns the blade itself, with a
/// warm-up cut before the first shape.
fn host_preset(d: &Dirs) {
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let text = "id = \"host\"\nname = \"host\"\ninherits = \"silhouette-cameo-2\"\nknife_compensation = { Host = { offset_mm = 0.25, pivot_threshold_deg = 0.0 } }\n";
    std::fs::write(plotters.join("host.toml"), text).unwrap();
}

// ------------------------------------------------------------- who leaves one

#[test]
fn a_cut_job_leaves_its_outline() {
    let d = dirs();
    let (s, _) = workshop(&d);
    let job = frozen_for(&s, "Cameo");
    let view = finished(&s, s.jobs.submit(job.clone()));
    assert_eq!(view.state, JobState::Done);
    let outline = read(&d, &view.entry_id).unwrap();
    assert_holds(&outline, &job);
    assert_eq!(outline.end, JobEnd::Done);
    assert_eq!(outline.media, OutlineMedia::Mat);
    // The blade step and the pen step.
    let steps: Vec<OutlineStep> = (job.steps.iter())
        .map(|s| OutlineStep {
            material_id: s.step.material_id.clone(),
            mat_stays_loaded: s.step.mat_stays_loaded,
        })
        .collect();
    assert_eq!(steps.len(), 2);
    assert_eq!(outline.steps, steps);
    // The curves got fewer points.
    let was: usize = lines_of(&job).iter().map(|(_, t)| t.points.len()).sum();
    let is: usize = outline.paths.iter().map(|p| p.points_mm.len()).sum();
    assert!(is < was, "{is} of {was} points");
}

#[test]
fn stopped_and_failed_jobs_leave_it_too() {
    let d = dirs();
    let (s, ends) = workshop(&d);
    let failed = |e: &TransportError| JobEnd::Failed {
        reason: e.to_string(),
    };
    let reset = TransportError::NeedsReset("It is gone.".into());
    let eject = TransportError::NeedsEject("It is gone.".into());
    let refused = || TransportError::Refused("Load the material.".into());
    for (script, end) in [
        (vec![Err(reset.clone())], failed(&reset)),
        (vec![Err(eject.clone())], failed(&eject)),
        (vec![Err(TransportError::Stopped)], JobEnd::Stopped),
        (
            vec![Err(TransportError::StoppedBeforeHome)],
            JobEnd::Stopped,
        ),
        (
            vec![Err(TransportError::CancelledAtPlotter)],
            JobEnd::CancelledAtPlotter,
        ),
        // The first step was cut, and nothing of the second one was sent.
        (vec![Ok(()), Err(refused())], failed(&refused())),
        (
            vec![Ok(()), Err(TransportError::StoppedNothingSent)],
            JobEnd::Stopped,
        ),
    ] {
        ends.next(script);
        let job = frozen_for(&s, "Cameo");
        let view = finished(&s, s.jobs.submit(job.clone()));
        let outline = read(&d, &view.entry_id).unwrap();
        // Whole, with the step that never ran.
        assert_holds(&outline, &job);
        assert_eq!(outline.end, end);
        assert_eq!(reached(&d, &view.entry_id), Some(true));
    }
}

/// FlatCraft can close the moment a job shows as ended: its outline is there
/// by then.
#[test]
fn the_outline_is_there_when_the_job_shows_as_ended() {
    let d = dirs();
    let (s, ends) = workshop(&d);
    // What the thread that ends a job finds when it says so.
    let seen: Arc<Mutex<BTreeMap<String, bool>>> = Arc::default();
    let (jobs, config) = (Arc::downgrade(&s.jobs), d.config.path().to_path_buf());
    let found = Arc::clone(&seen);
    s.jobs.on_change(Box::new(move || {
        let Some(jobs) = jobs.upgrade() else { return };
        for j in jobs.jobs().iter().filter(|j| !j.state.is_active()) {
            let there = outlines::read(&config, &j.entry_id).is_ok();
            let mut seen = found.lock().unwrap();
            seen.entry(j.entry_id.clone()).or_insert(there);
        }
    }));
    let gone = TransportError::NeedsReset("It is gone.".into());
    for script in [vec![], vec![Err(TransportError::Stopped)], vec![Err(gone)]] {
        ends.next(script);
        let id = s.jobs.submit(frozen_for(&s, "Cameo"));
        finished(&s, id);
        let view = s.jobs.wait_finished(id).unwrap();
        assert!(read(&d, &view.entry_id).is_ok(), "{:?}", view.state);
        // The state can be seen a moment before the listeners are told.
        until("nobody was told", || {
            seen.lock().unwrap().contains_key(&view.entry_id)
        });
        let there = seen.lock().unwrap()[&view.entry_id];
        assert!(there, "{:?}", view.state);
    }
}

/// Runs a job on "Cameo" to its end.
fn one_more(d: &Dirs, s: &Session) -> String {
    let view = finished(s, s.jobs.submit(frozen_for(s, "Cameo")));
    assert!(read(d, &view.entry_id).is_ok());
    view.entry_id
}

#[test]
fn a_job_that_never_reached_the_plotter_leaves_none() {
    let d = dirs();
    let (s, ends) = workshop(&d);
    for e in [
        TransportError::Refused("Load the material.".into()),
        TransportError::NotAvailable("It is not there.".into()),
        TransportError::StoppedNothingSent,
    ] {
        ends.next([Err(e)]);
        let view = finished(&s, s.jobs.submit(frozen_for(&s, "Cameo")));
        assert_ne!(view.state, JobState::Done);
        assert!(!folder(&d).exists());
        assert_eq!(reached(&d, &view.entry_id), Some(false));
    }
    let last = one_more(&d, &s);
    assert_eq!(names(&d), [format!("{last}.fcoutline")]);
}

#[test]
fn files_simulator_and_unrated_saved_jobs_leave_none() {
    let d = dirs();
    let (s, _) = workshop(&d);
    let simulator = s.profiles.plotters().into_iter().find(|p| p.simulator);
    let simulator = simulator.unwrap().id;
    let mut jobs: Vec<FrozenJob> = ["File Output", "Cricut", "Bench"]
        .map(|m| frozen_for(&s, m))
        .into();
    jobs.push(frozen_on(&s, &simulator, None));
    for job in jobs {
        let refused = outlines::write(d.config.path(), &job, ID, &JobEnd::Done);
        assert!(refused.is_err(), "{}", job.profile.id);
        let view = finished(&s, s.jobs.submit(job));
        assert_eq!(view.state, JobState::Done);
        // The outline of a cut job would be there by now.
        assert!(!folder(&d).exists());
    }
    // The mark is only for plotters.
    let log = cutlog::read(d.config.path());
    assert_eq!(log.entries.len(), 3);
    assert!(log.entries.iter().all(|e| e.reached.is_none()));

    let b = shop(CAMEO);
    let job = b.job();
    let to = b.d.out.path().join("fox.gpgl");
    let (b, saved) = b.save(&job, &to, Taken::NextFree);
    assert!(saved.unwrap().entry_id.is_some());
    assert!(!folder(&b.d).exists());
}

#[test]
fn a_saved_job_leaves_it_once_it_is_rated() {
    let b = shop(CAMEO);
    let job = b.job();
    let to = b.d.out.path().join("fox.gpgl");
    let (mut b, saved) = b.save(&job, &to, Taken::NextFree);
    let id = saved.unwrap().entry_id.unwrap();
    assert_eq!(read(&b.d, &id), Err(Unusable::Missing));
    assert_eq!(reached(&b.d, &id), None);
    rate_all(&mut b.s, &id, true, "").unwrap();
    // A thread of its own writes it.
    until("the job left no outline", || read(&b.d, &id).is_ok());
    let outline = read(&b.d, &id).unwrap();
    assert_eq!(reached(&b.d, &id), Some(true));
    assert_eq!(outline.end, JobEnd::Done);
    // Read back from Recent, in whole micrometres.
    let kept = stored::read(b.d.config.path(), &id).unwrap();
    assert_holds(&outline, &kept.frozen);
}

#[test]
fn a_job_of_the_cut_list_leaves_the_whole_sheet() {
    let (b, sheet) = cameo(2);
    let (job, _) = b.cut(&sheet);
    let entry = b.last_entry();
    assert_eq!(entry.designs.len(), 2);
    let outline = read(&b.d, &entry.id).unwrap();
    assert_holds(&outline, &job);
    for (_, ids) in &sheet.pieces {
        let of = |object: u64| ids.iter().any(|id| id.0 == object);
        assert!(outline.paths.iter().any(|p| of(p.object)));
    }
}

#[test]
fn test_patterns_ladders_and_calibration_cuts_leave_it_too() {
    let d = dirs();
    let (mut s, _) = workshop(&d);
    let id = run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "force_ladder"] }),
    )["id"]
        .as_u64()
        .unwrap();
    let ladder = frozen_on(&s, CAMEO, Some(&[id]));
    assert!(stored::not_kept(&ladder).is_some());
    // `session` writes the machines of its folder anew.
    let other = dirs();
    host_preset(&other);
    let mut h = session(&other);
    run(&mut h, "job.set_plotter", json!({ "id": "host" }));
    let series = calibrate::offset_series(&h, &[0.2, 0.25, 0.3]).unwrap();
    let mut m = h.machines.list[0].clone();
    m.profile_id = "host".into();
    let series = freeze_built(&h, h.doc().id(), &m, series.into(), None).unwrap();
    let on_cameo = frozen_for(&s, "Cameo").machine;
    for mut job in [ladder, series] {
        job.machine = on_cameo.clone();
        let view = finished(&s, s.jobs.submit(job.clone()));
        assert_eq!(view.state, JobState::Done);
        assert_holds(&read(&d, &view.entry_id).unwrap(), &job);
    }
}

// ------------------------------------------------------------- what is in it

#[test]
fn weeding_and_warm_up_lines_are_in_it() {
    let d = dirs();
    host_preset(&d);
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": "host" }));
    let square = import_svg(&mut s, "square", SQUARE);
    let to = json!({ "ids": [square], "x_mm": 60, "y_mm": 60 });
    run(&mut s, "object.move", to);
    let weed = json!({ "box": true, "margin_mm": 4.0, "lines": "both", "spacing_mm": 10.0 });
    run(&mut s, "job.set_weeding", weed);
    let job = frozen_on(&s, "host", None);
    outlines::write(d.config.path(), &job, ID, &JobEnd::Done).unwrap();
    let outline = read(&d, ID).unwrap();
    assert_holds(&outline, &job);
    for kind in [
        ToolpathKind::Cut,
        ToolpathKind::Weed,
        ToolpathKind::Alignment,
    ] {
        assert!(outline.paths.iter().any(|p| p.kind == kind), "{kind:?}");
    }
}

/// The lines are where the plotter cut them, not where Layout has them.
#[test]
fn a_mirrored_job_is_kept_as_it_was_cut() {
    let left_and_right = |mirror: &str| {
        let mut shop = Shop::new(MAT);
        let wide = shop.rect("wide", [30.0, 40.0, 20.0, 10.0]);
        shop.rect("small", [60.0, 40.0, 10.0, 10.0]);
        shop.run("job.set_mirror", json!({ "mirror": mirror }));
        let job = frozen_on(&shop.s, CAMEO, None);
        outlines::write(shop.d.config.path(), &job, ID, &JobEnd::Done).unwrap();
        let outline = read(&shop.d, ID).unwrap();
        assert_holds(&outline, &job);
        let of_it = outline.paths.iter().filter(|p| p.object == wide);
        let x = of_it.flat_map(|p| &p.points_mm).map(|p| p.x.round());
        (
            x.clone().fold(f64::MAX, f64::min),
            x.fold(f64::MIN, f64::max),
        )
    };
    assert_eq!(left_and_right("off"), (30.0, 50.0));
    // Across the middle of both, which is at 50.
    assert_eq!(left_and_right("layout"), (50.0, 70.0));
}

#[test]
fn a_job_on_a_roll_says_so() {
    let mut shop = Shop::new(ROLL);
    shop.rect("r", [30.0, 40.0, 20.0, 10.0]);
    let job = frozen_on(&shop.s, CAMEO, None);
    outlines::write(shop.d.config.path(), &job, ID, &JobEnd::Done).unwrap();
    let outline = read(&shop.d, ID).unwrap();
    assert_holds(&outline, &job);
    assert_eq!(outline.media, OutlineMedia::Roll);
}

// ------------------------------------------------------------- how long it stays

#[test]
fn it_outlives_recent() {
    let d = dirs();
    let (s, _) = workshop(&d);
    set_limit(&d, JobsListLimit::Last(7));
    let ids: Vec<String> = (0..8).map(|_| one_more(&d, &s)).collect();
    until("Recent still has the first job", || {
        stored::look(d.config.path(), &ids[0]) == Err(Unusable::Missing)
    });
    for id in &ids {
        assert!(read(&d, id).is_ok());
    }
}

#[test]
fn deleting_in_the_journal_deletes_it() {
    let d = dirs();
    let (mut s, _) = workshop(&d);
    let (first, second) = (one_more(&d, &s), one_more(&d, &s));
    std::fs::write(d.config.path().join("mine.fcoutline"), b"mine").unwrap();
    let ids = [first.clone(), "../mine".into(), "never-kept".into()];
    s.remove_cut_entries(&ids).unwrap();
    assert_eq!(read(&d, &first), Err(Unusable::Missing));
    assert!(read(&d, &second).is_ok());
    assert!(d.config.path().join("mine.fcoutline").exists());
    // One that could not be deleted then goes with the next sweep, also when
    // its job is ticked.
    std::fs::write(outlines::path(d.config.path(), &first).unwrap(), b"x").unwrap();
    outlines::sweep(d.config.path(), std::slice::from_ref(&first));
    assert_eq!(names(&d), [format!("{second}.fcoutline")]);
}

/// Files of `len` bytes, the first one the oldest.
fn put(d: &Dirs, count: usize, len: u64) -> Vec<String> {
    std::fs::create_dir_all(folder(d)).unwrap();
    let start = SystemTime::now() - Duration::from_secs(100_000);
    (0..count)
        .map(|i| {
            // The names sort the other way round.
            let id = format!("{:04}-0", count - i);
            let f = File::create(outlines::path(d.config.path(), &id).unwrap()).unwrap();
            f.set_len(len).unwrap();
            f.set_modified(start + Duration::from_secs(i as u64))
                .unwrap();
            id
        })
        .collect()
}

fn there(d: &Dirs, id: &str) -> bool {
    outlines::path(d.config.path(), id).unwrap().exists()
}

#[test]
fn the_oldest_go_first() {
    // Too many files.
    let d = dirs();
    let ids = put(&d, outlines::MAX_FILES + 3, 1);
    std::fs::write(folder(&d).join("notes.txt"), b"mine").unwrap();
    outlines::sweep(d.config.path(), std::slice::from_ref(&ids[1]));
    assert_eq!(names(&d).len(), outlines::MAX_FILES + 1);
    assert!(folder(&d).join("notes.txt").exists());
    // The ticked one stays, and counts.
    let gone: Vec<usize> = (0..ids.len()).filter(|i| !there(&d, &ids[*i])).collect();
    assert_eq!(gone, [0, 2, 3]);

    // Too many bytes.
    let d = dirs();
    let ids = put(&d, 4, outlines::MAX_BYTES * 2 / 5);
    outlines::sweep(d.config.path(), std::slice::from_ref(&ids[0]));
    let left = ids.iter().map(|id| there(&d, id)).collect::<Vec<_>>();
    assert_eq!(left, [true, false, false, true]);
    // Those that are ticked stay even when they alone are too much.
    let ids = put(&d, 4, outlines::MAX_BYTES * 2 / 5);
    outlines::sweep(d.config.path(), &ids);
    assert!(ids.iter().all(|id| there(&d, id)));
}

#[test]
fn a_new_job_lets_the_oldest_outline_go() {
    let d = dirs();
    let (s, _) = workshop(&d);
    let ids = put(&d, outlines::MAX_FILES, 1);
    let new = one_more(&d, &s);
    until("the oldest one stays", || !there(&d, &ids[0]));
    assert!(there(&d, &new) && there(&d, &ids[1]));
}

// ---------------------------------------------------------- never in the way

#[test]
fn a_full_disk_changes_nothing_for_the_job() {
    let d = dirs();
    let (s, _) = workshop(&d);
    // Nothing can be written there: a file has the name of the folder.
    std::fs::write(folder(&d), b"mine").unwrap();
    let view = finished(&s, s.jobs.submit(frozen_for(&s, "Cameo")));
    assert_eq!(view.state, JobState::Done);
    assert_eq!(view.cut_log_entry.as_ref(), Some(&view.entry_id));
    assert_eq!(view.cut_log_error, None);
    assert_eq!((view.not_stored, view.design_not_kept), (None, None));
    let log = cutlog::read(d.config.path());
    assert_eq!(log.get(&view.entry_id).unwrap().end, Some(JobEnd::Done));
    // The machine takes the next job.
    let next = finished(&s, s.jobs.submit(frozen_for(&s, "Cameo")));
    assert_eq!(next.state, JobState::Done);
    assert_eq!(std::fs::read(folder(&d)).unwrap(), b"mine");
    assert!(read(&d, &view.entry_id).is_err());
}

/// Nobody reads the output any more, as with `flatcraft mcp --window` after
/// its client went away. The test runs itself once more in a process whose
/// stderr is a closed pipe.
#[test]
fn a_closed_stderr_never_spoils_the_end_of_a_job() {
    const CHILD: &str = "FLATCRAFT_TEST_CLOSED_STDERR";
    const NAME: &str = "outlines::a_closed_stderr_never_spoils_the_end_of_a_job";
    if std::env::var_os(CHILD).is_none() {
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([NAME, "--exact", "--nocapture"])
            .env(CHILD, "1")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        drop(child.stderr.take());
        let out = child.wait_with_output().unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success(), "{said}");
        assert!(said.contains("1 passed"), "{said}");
        return;
    }
    // Wait until the pipe is closed.
    until("stderr stays open", || {
        writeln!(std::io::stderr(), "still open").is_err()
    });
    let d = dirs();
    let (s, _) = workshop(&d);
    // The outline cannot be written, then the cut log neither.
    std::fs::write(folder(&d), b"mine").unwrap();
    let view = finished(&s, s.jobs.submit(frozen_for(&s, "Cameo")));
    assert_eq!(view.state, JobState::Done);
    let log = d.config.path().join(cutlog::FILE);
    std::fs::remove_file(&log).unwrap();
    std::fs::create_dir(&log).unwrap();
    let view = finished(&s, s.jobs.submit(frozen_for(&s, "Cameo")));
    assert_eq!(view.state, JobState::Done);
    assert!(view.cut_log_error.is_some());
}

/// Its note names the file until the next start takes it into the log.
#[test]
fn a_job_that_is_not_in_the_log_keeps_its_note() {
    let d = dirs();
    let (s, _) = workshop(&d);
    let log = d.config.path().join(cutlog::FILE);
    std::fs::create_dir(&log).unwrap();
    let view = finished(&s, s.jobs.submit(frozen_for(&s, "Cameo")));
    assert!(view.cut_log_error.is_some());
    std::fs::remove_dir(&log).unwrap();
    let last = one_more(&d, &s);
    let noted = view.entry_id;
    let note = flatcraft_engine::begun::path(d.config.path(), &noted).unwrap();
    assert!(note.exists());
    let both = [noted, last].map(|id| format!("{id}.fcoutline"));
    assert_eq!(names(&d), both);
}

#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_linked_folder() {
    let d = dirs();
    let theirs = d.out.path().join("theirs");
    std::fs::create_dir(&theirs).unwrap();
    std::fs::write(theirs.join("old-0.fcoutline"), b"mine").unwrap();
    std::os::unix::fs::symlink(&theirs, folder(&d)).unwrap();
    let (s, _) = workshop(&d);
    let job = frozen_for(&s, "Cameo");
    assert!(outlines::write(d.config.path(), &job, ID, &JobEnd::Done).is_err());
    outlines::sweep(d.config.path(), &[]);
    assert_eq!(names(&d), ["old-0.fcoutline"]);
}

// ------------------------------------------------------------ files that are odd

fn unpacked(d: &Dirs) -> Value {
    let bytes = std::fs::read(outlines::path(d.config.path(), ID).unwrap()).unwrap();
    let entries = kept::unpack(&bytes);
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].0, "outline.json");
    serde_json::from_slice(&entries[0].1).unwrap()
}

fn packed(json: &[u8]) -> Vec<u8> {
    kept::pack(&vec![("outline.json".into(), json.to_vec())])
}

#[test]
fn a_damaged_file_is_an_error_not_a_panic() {
    let d = dirs();
    written(&d);
    let whole = read(&d, ID).unwrap();
    let file = outlines::path(d.config.path(), ID).unwrap();
    let bytes = std::fs::read(&file).unwrap();
    for n in 0..bytes.len() {
        std::fs::write(&file, &bytes[..n]).unwrap();
        assert_eq!(read(&d, ID), Err(Unusable::Damaged), "cut at {n}");
        let mut flipped = bytes.clone();
        flipped[n] ^= 0x10;
        std::fs::write(&file, &flipped).unwrap();
        // Some bytes of the zip mean nothing to a reader, like the times.
        match read(&d, ID) {
            Ok(o) => assert_eq!(o, whole, "byte {n}"),
            Err(e) => assert_eq!(e, Unusable::Damaged, "byte {n}"),
        }
    }
    std::fs::write(&file, &bytes).unwrap();
    let good = unpacked(&d);
    let with = |change: &dyn Fn(&mut Value)| {
        let mut v = good.clone();
        change(&mut v);
        std::fs::write(&file, packed(v.to_string().as_bytes())).unwrap();
        read(&d, ID)
    };
    assert_eq!(with(&|_| {}).unwrap(), whole);
    // A field a later FlatCraft may add.
    assert_eq!(with(&|v| v["later"] = json!(1)).unwrap(), whole);
    let damaged: [&dyn Fn(&mut Value); 6] = [
        &|v| v["kind"] = json!("a letter"),
        &|v| v["format_version"] = json!(0),
        &|v| v["entry_id"] = json!("18c2f-1"),
        &|v| v["paths"][0]["points"] = json!([]),
        &|v| v["paths"][0]["points"][0] = json!([1e12, 0]),
        &|v| v["paths"][0]["step"] = json!(7),
    ];
    for change in damaged {
        assert_eq!(with(change), Err(Unusable::Damaged));
    }
    // It opens to more than any job has.
    let zeros = packed(&vec![b' '; 65 * 1024 * 1024]);
    std::fs::write(&file, zeros).unwrap();
    assert_eq!(read(&d, ID), Err(Unusable::Damaged));
    File::create(&file)
        .unwrap()
        .set_len(17 * 1024 * 1024)
        .unwrap();
    assert_eq!(read(&d, ID), Err(Unusable::TooBig));
    std::fs::remove_file(&file).unwrap();
    assert_eq!(read(&d, ID), Err(Unusable::Missing));
    assert_eq!(read(&d, "../mine"), Err(Unusable::Missing));
}

#[test]
fn a_file_of_a_newer_version_says_so_and_stays() {
    let d = dirs();
    written(&d);
    let file = outlines::path(d.config.path(), ID).unwrap();
    let newer = json!({ "kind": "flatcraft-cut-outline", "format_version": 2, "lines": [] });
    std::fs::write(&file, packed(newer.to_string().as_bytes())).unwrap();
    assert_eq!(read(&d, ID), Err(Unusable::Newer));
    outlines::sweep(d.config.path(), &[]);
    assert!(file.exists());
}

/// People have files like this from 0.6.0 on: they read for ever.
#[test]
fn a_version_1_file_reads_for_ever() {
    let d = dirs();
    std::fs::create_dir(folder(&d)).unwrap();
    let v1 = json!({
        "kind": "flatcraft-cut-outline",
        "format_version": 1,
        "entry_id": ID,
        "machine_id": "m-1",
        "mat_id": MAT,
        "material_id": "vinyl",
        "media": "mat",
        "end": { "state": "failed", "reason": "It is gone." },
        "steps": [
            { "material_id": "vinyl", "mat_stays_loaded": true },
            { "material_id": "paper", "mat_stays_loaded": false }
        ],
        "paths": [
            { "points": [[1500, 2000], [-3, 4]], "closed": false, "object": 7, "kind": "weed", "step": 1 },
            { "points": [[0, 0]], "closed": true, "object": 8, "kind": "alignment", "step": 0 },
            { "points": [[0, 0]], "closed": true, "object": 8, "kind": "cut", "step": 0 }
        ]
    });
    let file = outlines::path(d.config.path(), ID).unwrap();
    std::fs::write(&file, packed(v1.to_string().as_bytes())).unwrap();
    let o = read(&d, ID).unwrap();
    assert_eq!((o.machine_id.0.as_str(), o.mat_id.as_str()), ("m-1", MAT));
    assert_eq!(o.material_id, "vinyl");
    let reason = "It is gone.".into();
    assert_eq!(o.end, JobEnd::Failed { reason });
    assert!(o.steps[0].mat_stays_loaded && !o.steps[1].mat_stays_loaded);
    assert_eq!(o.steps[1].material_id, "paper");
    let first = &o.paths[0];
    assert_eq!(
        first.points_mm,
        [Point::new(1.5, 2.0), Point::new(-0.003, 0.004)]
    );
    assert_eq!((first.object, first.step, first.closed), (7, 1, false));
    let kinds = [
        ToolpathKind::Weed,
        ToolpathKind::Alignment,
        ToolpathKind::Cut,
    ];
    assert!(o.paths.iter().map(|p| p.kind).eq(kinds));

    assert_eq!(o.start_mm, None);

    // What is written now has the same names, and since 0.7.0 where the grid
    // started.
    written(&d);
    let mut now = unpacked(&d);
    let start = now.as_object_mut().unwrap().remove("start_mm");
    assert_eq!(start, Some(json!([0.0, 0.0])));
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&now), keys(&v1));
    assert_eq!(keys(&now["paths"][0]), keys(&v1["paths"][0]));
    assert_eq!(keys(&now["steps"][0]), keys(&v1["steps"][0]));
}

/// An agent's reply has nothing of the mark.
#[test]
fn the_mark_is_not_in_the_history_of_an_agent() {
    let d = dirs();
    let (mut s, _) = workshop(&d);
    let id = one_more(&d, &s);
    let mut v = unpacked_line(&d);
    assert_eq!(v["reached"].take(), json!(true));
    let entry = &run(&mut s, "job.history", json!({}))["entries"][0];
    assert_eq!(entry["id"], json!(id));
    assert!(entry.get("reached").is_none(), "{entry}");
}

/// The first line of the cut log.
fn unpacked_line(d: &Dirs) -> Value {
    let text = std::fs::read_to_string(d.config.path().join(cutlog::FILE)).unwrap();
    serde_json::from_str(text.lines().next().unwrap()).unwrap()
}

/// A plotter that cannot be opened got nothing.
#[test]
fn a_plotter_that_cannot_be_opened_leaves_none() {
    let d = dirs();
    let (mut s, _) = workshop(&d);
    s.use_transports(Box::new(Busy));
    let view = finished(&s, s.jobs.submit(frozen_for(&s, "Cameo")));
    assert!(matches!(view.state, JobState::Failed(_)));
    assert!(!folder(&d).exists());
    assert_eq!(reached(&d, &view.entry_id), Some(false));
}
