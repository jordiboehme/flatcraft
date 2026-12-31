//! The zero of a plotter, kept with its machine, and where the mat lies with
//! it: every reader of a job sees the same place, and without a value all is
//! as it was in 0.6.0. Every number is made up.

use std::sync::{Arc, Mutex};

use crate::common;
use crate::stored_jobs::until;

use common::untouched::{self, BY_HAND, MINE, Nothing, shipped, star};
use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_device::lining_up::Check as Fitted;
use flatcraft_device::{
    MatField, Media, OwnValue, PlotterProfile, PlotterZero, PresetInfo, ProfileStore, Protocol,
    TransportSpec, ValueFrom,
};
use flatcraft_engine::cut_list::{EntryId, take};
use flatcraft_engine::job::{self, JobInput};
use flatcraft_engine::jobs::runner::TransportFactory as _;
use flatcraft_engine::jobs::send::click;
use flatcraft_engine::jobs::state::{Check, JobState, Payload};
use flatcraft_engine::jobs::usb::PlotterTransports;
use flatcraft_engine::jobs::{FrozenJob, freeze};
use flatcraft_engine::machines::{FILE_NAME, MachineId, MachineKind, Machines, kind};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::simulate;
use kurbo::Rect;
use serde_json::{Value, json};

const CAMEO: &str = "silhouette-cameo-2";
const SIMULATOR: &str = "simulator:silhouette-cameo-2";
const MAT: &str = "mat-12x12";
const BRAND: &str = "mat:own-green-12x12";

/// Mat 12.0 and 14.5, plotter 11.4 and 14.8: 0.6 to the right, 0.3 up.
const MAT_AT: [f64; 2] = [12.0, 14.5];
const PLOTTER_AT: [f64; 2] = [11.4, 14.8];
const MOVE: [f64; 2] = [0.6, -0.3];

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;

fn typed(at: [f64; 2]) -> OwnValue {
    OwnValue {
        at: Some(at),
        from: ValueFrom::Typed,
        on: "2026-02-03".into(),
    }
}

fn zero(at: [f64; 2]) -> PlotterZero {
    PlotterZero {
        own: Some(typed(at)),
        check: None,
    }
}

fn info(s: &Session, id: &str) -> PresetInfo {
    let all = s.profiles.plotters();
    all.into_iter().find(|p| p.id == id).unwrap()
}

/// A session with a machine of the preset `id` that the design is for.
/// Nothing reaches a plotter.
fn on(d: &Dirs, id: &str) -> (Session, MachineId) {
    let mut s = session(d);
    s.use_transports(Box::new(Nothing::default()));
    let m = s.machines.add(&info(&s, id), false);
    s.machines.save(d.config.path()).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": id }));
    (s, m)
}

/// The square with its top left corner at `x`, `y`, cut with speed 5 and
/// force 10.
fn square(s: &mut Session, x: f64, y: f64) -> u64 {
    let id = import_svg(s, "square", SQUARE);
    place(s, id, x, y);
    let what = json!({ "id": 1, "speed": 5, "force": 10, "passes": 1 });
    run(s, "steps.set", what);
    id
}

fn place(s: &mut Session, id: u64, x: f64, y: f64) {
    let to = json!({ "ids": [id], "x_mm": x, "y_mm": y });
    run(s, "object.move", to);
}

fn mat_of<'a>(p: &'a PlotterProfile, id: &str) -> &'a Media {
    let m = p.media.iter().find(|m| m.id == id);
    m.unwrap_or_else(|| panic!("{} has no {id}", p.id))
}

/// The person types the printed zero of the plain mat.
fn mat_value(s: &mut Session, at: [f64; 2]) {
    let id = s.doc().document.job.plotter_id.clone();
    let mat = mat_of(&s.profiles.plotter(&id).unwrap(), MAT).clone();
    s.profiles
        .set_mat_value(&mat, MatField::Zero, Some(typed(at)))
        .unwrap();
}

fn both_values(s: &mut Session, m: &MachineId) {
    mat_value(s, MAT_AT);
    s.set_plotter_zero(m, zero(PLOTTER_AT)).unwrap();
}

#[track_caller]
fn moved(who: &str, p: &PlotterProfile, by: [f64; 2]) {
    let grid = &mat_of(p, MAT).grid;
    let at = [grid.origin_x_mm, grid.origin_y_mm];
    let near = (0..2).all(|i| (at[i] - by[i]).abs() < 1e-9);
    assert!(near, "{who}: {at:?} is not {by:?}");
}

fn frozen(s: &Session, m: &MachineId) -> FrozenJob {
    let m = s.machines.get(m).unwrap().clone();
    freeze(s, s.doc().id(), &m, None, None).unwrap_or_else(|e| panic!("{e}"))
}

fn bytes(job: &FrozenJob) -> Vec<u8> {
    let Payload::Commands(c) = &job.steps[0].payload else {
        panic!("no commands")
    };
    c.bytes.clone()
}

/// The points of a Cameo 2 job in mm on the plotter: x across, y in the
/// feed.
pub(crate) fn points(bytes: &[u8]) -> Vec<[f64; 2]> {
    let text = String::from_utf8_lossy(bytes);
    let mut all = Vec::new();
    for c in text.split('\u{3}') {
        let Some(to) = c.strip_prefix(['M', 'D']) else {
            continue;
        };
        let mm = to.split(',').map(|n| n.parse::<f64>().ok());
        let mm: Option<Vec<f64>> = mm.map(|n| n.map(|n| n / 20.0)).collect();
        let Some(mm) = mm else { continue };
        all.extend(mm.as_chunks::<2>().0.iter().map(|[y, x]| [*x, *y]));
    }
    all
}

/// What the start check of `job` says. It is cancelled after that.
fn check(s: &Session, job: FrozenJob) -> Check {
    let id = s.jobs.submit(job);
    let state = || s.jobs.get(id).unwrap().state;
    until("no start check", || matches!(state(), JobState::Waiting(_)));
    let JobState::Waiting(check) = state() else {
        unreachable!()
    };
    s.jobs.cancel(id);
    check
}

/// The transports of a session in the window, which read the files.
fn window(s: &Session) -> PlotterTransports {
    PlotterTransports::new(
        Arc::clone(&s.devices),
        s.config_dir.clone(),
        s.profiles.user_dir().to_path_buf(),
        Arc::new(Mutex::new(Arc::new(|_| {}))),
    )
}

#[test]
fn every_reader_sees_the_same_origin() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    square(&mut s, 50.0, 60.0);
    let plain = bytes(&frozen(&s, &m));
    let doc = s.doc().id();
    // Built once before, so an answer kept from then would show.
    run(&mut s, "job.preview", json!({}));
    let before = simulate::current(&mut s, None).unwrap();
    both_values(&mut s, &m);

    let to = s.destination(doc).unwrap();
    moved("the destination", &to.plotter, MOVE);
    assert_eq!(s.plan_plotter().unwrap(), to.plotter);
    let machine = s.machines.get(&m).unwrap().clone();
    assert_eq!(s.plotter_on(CAMEO, Some(&machine)).unwrap(), to.plotter);
    let area = to.plotter.cutting_area(MAT).unwrap();
    assert_eq!(area, Rect::new(5.0, 5.0, 299.8, 299.8));

    // The plan, its step, and the design in Layout.
    let whole = JobInput::of(&s).unwrap();
    moved("the plan", &whole.plotter, MOVE);
    let step = JobInput::of_step(&s, s.doc().document.job.primary().id).unwrap();
    moved("the step", &step.plotter, MOVE);
    let layout = JobInput::of_the_design(&s).unwrap();
    moved("Layout", &layout.plotter, MOVE);
    assert_eq!(layout.plotter.media, to.plotter.media);

    // The click, its draft, the frozen job and its bytes.
    let sent = click(&s, doc, None, None, None, Origin::User).unwrap();
    assert_eq!(*sent.profile(), to.plotter);
    let draft = sent.draft().unwrap();
    assert_eq!(draft.profile, to.plotter);
    let job = frozen(&s, &m);
    assert_eq!(job.profile, to.plotter);
    let now = bytes(&job);
    assert_ne!(now, plain);
    let (was, is) = (points(&plain), points(&now));
    assert_eq!(was.len(), is.len());
    // The square itself; the warm-up cut lies at the edge of the area.
    let cut = was
        .iter()
        .zip(&is)
        .filter(|(w, _)| w[0] > 45.0 && w[1] > 45.0);
    let mut seen = 0;
    for (w, i) in cut {
        assert!((i[0] - w[0] - 0.6).abs() < 1e-6 && (i[1] - w[1] + 0.3).abs() < 1e-6);
        seen += 1;
    }
    assert!(seen >= 4, "{seen}");
    assert_eq!(job::build_input(&step).unwrap().job.bytes, now);

    // The simulation is not the one of before, and it is kept.
    let sim = simulate::snapshot(&s, None, simulate::SimGrid::Device).unwrap();
    moved("the simulation", &sim.input.plotter, MOVE);
    let played = simulate::current(&mut s, None).unwrap();
    assert!(!Arc::ptr_eq(&before, &played), "an old simulation");
    assert_eq!(played.job.job.bytes, now);
    assert!(simulate::store(&mut s, Arc::clone(&played)));
    let built = click(&s, doc, None, None, None, Origin::User).unwrap();
    built.freeze_built(Arc::new(played.job.clone())).unwrap();

    // What an agent reads, and what the window saves.
    let state = run(&mut s, "document.state", json!({}));
    let grid = &state["mat"]["grid"];
    let near = |v: &Value, want: f64| (v.as_f64().unwrap() - want).abs() < 1e-9;
    assert!(near(&grid["origin_x_mm"], 0.6), "{grid}");
    assert!(near(&grid["origin_y_mm"], -0.3), "{grid}");

    // The preset a repeat is compared with, read from the files.
    let now = window(&s).profile_now(&m).unwrap();
    assert_eq!(now, to.plotter);
}

/// Where the plotter cannot go anywhere near the edge, a wrong area shows in
/// every reader that gives one.
#[test]
fn the_cut_list_and_the_commands_know_the_area() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    let id = square(&mut s, 50.0, 60.0);
    mat_value(&mut s, MAT_AT);
    // 8 mm on the left are out of reach.
    s.set_plotter_zero(&m, zero([20.0, 14.5])).unwrap();
    let set = run(&mut s, "job.set_media", json!({ "id": MAT }));
    assert_eq!(set["cutting_area_mm"]["x0"], json!(8.0), "{set}");
    place(&mut s, id, 8.0, 60.0);
    let added = run(&mut s, "cut_list.add", json!({}));
    let entry = EntryId(added["id"].as_str().unwrap().into());
    let list = run(&mut s, "cut_list.get", json!({}));
    assert!(list.to_string().contains(&entry.0), "{list}");
    let made = run(
        &mut s,
        "cut_list.cut_together",
        json!({ "entries": [{ "id": entry.0, "count": 2 }] }),
    );
    let job = flatcraft_engine::jobs::JobId(made["job_id"].as_u64().unwrap());
    let state = || s.jobs.get(job).unwrap().state;
    until("no start check", || matches!(state(), JobState::Waiting(_)));
    let joined = s.jobs.frozen(job).unwrap();
    let origin = mat_of(&joined.profile, MAT).grid.origin_x_mm;
    assert!((origin + 8.0).abs() < 1e-9, "{origin}");
    s.jobs.cancel(job);
}

/// The design is on the built-in preset, its machine on a copy: Layout shows
/// the mat of the copy, as Prepare does.
#[test]
fn layout_and_prepare_show_the_mat_of_the_machine() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    let mut p = s.profiles.plotter(CAMEO).unwrap();
    p.id = "own".into();
    p.name = "Own".into();
    p.media[0].grid.origin_x_mm = 3.0;
    p.media[0].grid.width_mm = 290.0;
    s.profiles.save_user_plotter(&p, CAMEO).unwrap();
    s.machines.put_profile(&m, "own");
    square(&mut s, 50.0, 60.0);
    let layout = JobInput::of_the_design(&s).unwrap();
    let plan = JobInput::of(&s).unwrap();
    assert_eq!(plan.plotter.id, "own");
    assert_eq!(layout.plotter.id, CAMEO, "the design keeps its preset");
    assert_eq!(layout.plotter.media, plan.plotter.media);
    moved("Layout", &layout.plotter, [3.0, 0.0]);
}

fn recorded() -> Value {
    let text = include_str!("../fixtures/untouched-0.6.0.json");
    serde_json::from_str(text).unwrap()
}

/// `text` with made-up values: every plotter model over USB with its zero
/// and, with `mats`, a measured mat of its maker for every size.
pub(crate) fn values(mats: bool) -> String {
    let measured = "measured = { by = \"Test\", on = \"2026-01-02\", times = 3 }";
    let store = ProfileStore::system();
    let mut text = String::new();
    if mats {
        // One measured size gives the zero of all.
        for (n, size) in ["[12, 12]", "[12, 24]", "[8, 12]", "[15, 15]", "[24, 24]"]
            .iter()
            .enumerate()
        {
            let value = format!("zero = {{ at = [12.0, 14.5], {measured} }}\n");
            let value = if n == 0 { value.as_str() } else { "" };
            text += &format!(
                "[[mat]]\nid = \"acme-{n}\"\nmaker = \"Acme\"\nname = \"Acme {n}\"\nsize_in = {size}\n{value}"
            );
        }
    }
    for p in shipped() {
        let plotter = store.plotter(&p.id).unwrap();
        if !matches!(plotter.transport, TransportSpec::Usb { .. }) {
            continue;
        }
        let maker = if mats { "mats = \"Acme\"\n" } else { "" };
        text += &format!(
            "[plotter.{}]\n{maker}zero = {{ at = [11.4, 14.8], {measured} }}\n",
            p.id
        );
    }
    let problems = flatcraft_device::lining_up::shipped_problems(&text);
    assert_eq!(problems, Vec::<String>::new());
    text
}

/// The settings 0.6.0 wrote, put back.
fn put_files(d: &Dirs, files: &Value) {
    for (name, text) in files.as_object().unwrap() {
        let path = d.config.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text.as_str().unwrap()).unwrap();
    }
}

/// Every shipped preset, with new settings and with those of 0.6.0, has the
/// job, the area, the warnings and the start check that 0.6.0 gave it.
fn as_in_0_6_0(shipped_values: &str) {
    let recorded = recorded();
    let all = shipped();
    assert_eq!(all.len(), recorded.as_object().unwrap().len());
    for p in all {
        let was = &recorded[&p.id];
        let d = dirs();
        untouched::settings(d.config.path(), &p, false);
        let store = || ProfileStore::load_with(d.config.path(), shipped_values).unwrap();
        let now = untouched::blade_and_pen(d.config.path(), store);
        assert_eq!(now, was["fresh"], "{}", p.id);

        let mut mine = was["mine"].clone();
        if let Some(mine) = mine.as_object_mut() {
            let d = dirs();
            put_files(&d, &mine.remove("files").unwrap());
            let store = || ProfileStore::load_with(d.config.path(), shipped_values).unwrap();
            let now = untouched::blade_and_pen(d.config.path(), store);
            assert_eq!(now, json!(mine), "{} set by hand", p.id);
        }
    }
}

#[test]
fn without_a_value_the_bytes_are_those_of_0_6_0() {
    as_in_0_6_0("");
}

/// The zero of a plotter alone moves nothing: both have to be measured.
#[test]
fn someone_who_touches_nothing_with_values_of_the_plotters_only() {
    as_in_0_6_0(&values(false));
}

#[test]
fn someone_who_touches_nothing_gets_the_mat_of_the_maker() {
    let recorded = recorded();
    let text = values(true);
    let mut seen = 0;
    for p in shipped() {
        let was = &recorded[&p.id]["fresh"];
        let d = dirs();
        untouched::settings(d.config.path(), &p, false);
        let store = || ProfileStore::load_with(d.config.path(), &text).unwrap();
        let (s, _) = star(d.config.path(), store(), "blade");
        let plotter = s.plan_plotter().unwrap();
        let media = mat_of(&plotter, &s.doc().document.job.media_id).clone();
        assert!(!media.id.starts_with("mat:"), "{} {}", p.id, media.id);
        let now = untouched::blade_and_pen(d.config.path(), store);
        // A file for the Cameo 2 is of that model.
        let model = s.profiles.shipped_plotter_value(&p.id).is_some();
        let export = matches!(plotter.protocol, Protocol::Export { .. });
        if media.is_roll() || export || !model {
            assert_eq!(now, *was, "{}", p.id);
            continue;
        }
        seen += 1;
        assert!(media.lies.unwrap().is_lined_up(), "{}", p.id);
        moved_media(&p.id, &media, MOVE);
        for tool in ["blade", "pen"] {
            let (now, was) = (&now[tool], &was[tool]);
            assert_ne!(now["sha256"], was["sha256"], "{} {tool}", p.id);
            for same in ["mat", "area", "warnings", "check"] {
                assert_eq!(now[same], was[same], "{} {tool} {same}", p.id);
            }
        }
        // A start set by hand stays where it is.
        let mut mine = recorded[&p.id]["mine"].clone();
        let d = dirs();
        put_files(&d, &mine["files"]);
        mine.as_object_mut().unwrap().remove("files");
        let store = || ProfileStore::load_with(d.config.path(), &text).unwrap();
        let now = untouched::blade_and_pen(d.config.path(), store);
        assert_eq!(now, mine, "{} set by hand", p.id);
        let by_hand = store().plotter(MINE).unwrap();
        // Some presets are shipped with a start of their own.
        let grid = mat_of(&s.profiles.plotter(&p.id).unwrap(), &media.id).grid;
        let want = [grid.origin_x_mm + BY_HAND[0], grid.origin_y_mm + BY_HAND[1]];
        moved_media(&p.id, mat_of(&by_hand, &media.id), want);
    }
    assert!(seen >= 5, "only {seen}");
}

#[track_caller]
fn moved_media(who: &str, m: &Media, by: [f64; 2]) {
    let at = [m.grid.origin_x_mm, m.grid.origin_y_mm];
    let near = (0..2).all(|i| (at[i] - by[i]).abs() < 1e-9);
    assert!(near, "{who} {}: {at:?} is not {by:?}", m.id);
}

/// Nothing moves on a roll, whoever measured what.
#[test]
fn a_roll_job_is_the_same_with_any_value() {
    for preset in ["silhouette-cameo-1", CAMEO, "jinka-xl-pro-1351"] {
        for at_origin in [true, false] {
            let d = dirs();
            let (mut s, m) = on(&d, preset);
            let plotter = s.profiles.plotter(preset).unwrap();
            let roll = plotter.media.iter().find(|m| m.is_roll()).unwrap();
            run(&mut s, "job.set_media", json!({ "id": roll.id }));
            run(&mut s, "job.set_roll_width", json!({ "width_mm": 200 }));
            run(
                &mut s,
                "job.set_start_at_origin",
                json!({ "on": at_origin }),
            );
            square(&mut s, 50.0, 60.0);
            let was = bytes(&frozen(&s, &m));
            let area = JobInput::of(&s).unwrap().plotter;
            let area = area.cutting_area_for(&roll.id, Some(200.0));
            if let Some(mat) = plotter.media.iter().find(|m| !m.is_roll()) {
                let v = Some(typed(MAT_AT));
                s.profiles.set_mat_value(mat, MatField::Zero, v).unwrap();
            }
            for at in [PLOTTER_AT, [14.0, -14.0]] {
                s.set_plotter_zero(&m, zero(at)).unwrap();
                let plotter = JobInput::of(&s).unwrap().plotter;
                let lies = mat_of(&plotter, &roll.id).lies;
                assert_eq!(lies.unwrap().plotter_mm, Some(at));
                assert_eq!(plotter.cutting_area_for(&roll.id, Some(200.0)), area);
                assert!(bytes(&frozen(&s, &m)) == was, "{preset} {at_origin} {at:?}");
            }
        }
    }
}

/// Auto-arrange, the check of the design and the send, all at the edge the
/// plotter cannot pass.
#[test]
fn arrange_warnings_and_start_check_use_the_same_area() {
    for tool in ["blade", "pen"] {
        // The plotter starts 8 mm further in, or ends 28 mm earlier.
        for (plotter, x, y) in [([20.0, 14.5], 8.0, 5.0), ([12.0, 14.5 - 53.4], 5.0, 276.8)] {
            let low = y > 100.0;
            let d = dirs();
            let (mut s, m) = on(&d, CAMEO);
            let id = square(&mut s, 100.0, 100.0);
            run(&mut s, "steps.set", json!({ "id": 1, "tool": tool }));
            mat_value(&mut s, MAT_AT);
            s.set_plotter_zero(&m, zero(plotter)).unwrap();
            let area = JobInput::of(&s).unwrap().plotter;
            let area = area.cutting_area(MAT).unwrap();
            let edge = if low { area.y1 } else { area.x0 };
            let want = if low { y } else { x };
            assert!((edge - want).abs() < 1e-9, "{tool} {area:?}");

            // Arranged, it lies inside.
            run(&mut s, "arrange.auto", json!({}));
            let state = run(&mut s, "document.state", json!({}));
            let b = &state["objects"][0]["bounds"];
            assert!(b["x0"].as_f64().unwrap_or(area.x0) >= area.x0 - 1e-6, "{b}");
            check(&s, frozen(&s, &m));

            // Just inside is cut, just outside is named and refused.
            let at = |over: f64| {
                if low {
                    (100.0, edge - 20.0 + over)
                } else {
                    (edge - over, 100.0)
                }
            };
            let outside = |s: &mut Session| {
                let v = run(s, "document.check", json!({}));
                v.to_string().contains("outside")
            };
            let (px, py) = at(-1.0);
            place(&mut s, id, px, py);
            assert!(!outside(&mut s), "{tool}");
            let fits = check(&s, frozen(&s, &m));
            assert_eq!(fits.changed_since, Vec::<String>::new());
            let (px, py) = at(0.5);
            place(&mut s, id, px, py);
            assert!(outside(&mut s), "{tool}");
            let machine = s.machines.get(&m).unwrap().clone();
            assert!(freeze(&s, s.doc().id(), &machine, None, None).is_err());
        }
    }
}

#[test]
fn a_cut_left_of_the_zero_is_refused_not_clamped() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    // 6 mm is clear of the free edge of 5 mm, so only the zero of the
    // plotter is in the way.
    let id = square(&mut s, 6.0, 60.0);
    mat_value(&mut s, MAT_AT);
    s.set_plotter_zero(&m, zero([20.0, 14.5])).unwrap();
    let machine = s.machines.get(&m).unwrap().clone();
    let doc = s.doc().id();
    let e = freeze(&s, doc, &machine, None, None).unwrap_err();
    assert!(e.to_string().contains("outside"), "{e}");
    assert_eq!(run(&mut s, "job.preview", json!({}))["ready"], false);
    // At the zero nothing is moved in from outside.
    place(&mut s, id, 8.5, 60.0);
    let sent = points(&bytes(&frozen(&s, &m)));
    let left = sent.iter().map(|p| p[0]).filter(|x| *x > 0.0);
    let left = left.fold(f64::MAX, f64::min);
    assert!(sent.iter().all(|p| p[0] >= 0.0));
    assert!(left < 1.0, "{left}");
}

/// Both values leave nothing of the mat: the reason names them.
#[test]
fn a_mat_without_room_says_why() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    square(&mut s, 50.0, 60.0);
    mat_value(&mut s, [0.0, 14.5]);
    s.set_plotter_zero(&m, zero([304.8, 14.5])).unwrap();
    let machine = s.machines.get(&m).unwrap().clone();
    let e = freeze(&s, s.doc().id(), &machine, None, None).unwrap_err();
    assert!(e.to_string().contains("nothing is left to cut"), "{e}");
    let e = s.execute("arrange.auto", json!({}), Origin::User);
    let e = e.unwrap_err().to_string();
    assert!(e.contains("nothing is left to cut"), "{e}");
    // Another mat of the plotter is not to blame, and it can be cut.
    let other = run(&mut s, "job.set_media", json!({ "id": "mat-12x24" }));
    assert_eq!(other["cannot"], Value::Null, "{other}");
    assert!(other["cutting_area_mm"].is_object(), "{other}");
    frozen(&s, &m);
    // It can be picked all the same, and the answer says why nothing is cut.
    let back = run(&mut s, "job.set_media", json!({ "id": MAT }));
    assert_eq!(back["media_id"], MAT);
    assert_eq!(back["cutting_area_mm"], Value::Null, "{back}");
    let why = back["cannot"].as_str().unwrap();
    assert!(why.contains("nothing is left to cut"), "{why}");
}

/// Every place is outside a mat without room, so what is made on it says so.
#[test]
fn on_a_mat_without_room_everything_is_outside() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    let id = square(&mut s, 50.0, 60.0);
    let copies = json!({ "id": id, "count": 1, "gap_mm": 5.0 });
    let good = run(&mut s, "object.copies", copies.clone());
    assert_eq!(good["outside_area"], json!([]), "{good}");
    mat_value(&mut s, [0.0, 14.5]);
    s.set_plotter_zero(&m, zero([304.8, 14.5])).unwrap();
    let bad = run(&mut s, "object.copies", copies);
    assert_eq!(bad["outside_area"], bad["ids"], "{bad}");
}

#[test]
fn the_simulator_plays_the_move_of_its_machine() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    square(&mut s, 50.0, 60.0);
    both_values(&mut s, &m);
    let sent = bytes(&frozen(&s, &m));
    run(&mut s, "job.set_plotter", json!({ "id": SIMULATOR }));
    moved("the simulator", &s.plan_plotter().unwrap(), MOVE);
    moved("alone", &s.plotter_on(SIMULATOR, None).unwrap(), MOVE);
    let doc = s.doc().id();
    let to = click(&s, doc, None, None, None, Origin::User).unwrap();
    assert!(to.simulates());
    let zero_of = s.machines.get(&m).unwrap().zero.clone();
    assert_eq!(to.machine().zero, zero_of);
    let job = to.freeze(None).unwrap().into_job();
    moved("its job", &job.profile, MOVE);
    let Payload::Simulate(r) = &job.steps[0].payload else {
        panic!("not played")
    };
    assert_eq!(r.job.bytes, sent);
    // The way of a job of one step through the command.
    let reply = run(&mut s, "job.send", json!({}));
    assert_eq!(reply["simulated"], true, "{reply}");
    assert_eq!(s.last_sim().unwrap().job.job.bytes, sent);
}

/// Only a machine over USB has a zero of its own; a file has the shipped one.
#[test]
fn a_file_machine_has_no_zero_of_its_own() {
    let d = dirs();
    let (mut s, m) = on(&d, "file-output-gpgl-cameo2");
    square(&mut s, 50.0, 60.0);
    mat_value(&mut s, MAT_AT);
    let mut machine = s.machines.get(&m).unwrap().clone();
    machine.zero = zero(PLOTTER_AT);
    let p = s
        .plotter_on("file-output-gpgl-cameo2", Some(&machine))
        .unwrap();
    moved("a file", &p, [0.0, 0.0]);
    // The zero is one of a Cameo 2, not of a Portrait.
    machine.profile_id = CAMEO.into();
    let other = s.plotter_on("silhouette-portrait-1", Some(&machine));
    assert!(other.unwrap().media.iter().all(|m| m.lies.is_none()));
}

#[test]
fn a_waiting_job_keeps_its_place() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    square(&mut s, 50.0, 60.0);
    mat_value(&mut s, MAT_AT);
    let sent = Nothing::default();
    s.use_transports(Box::new(sent.clone()));
    assert_eq!(s.set_plotter_zero(&m, zero([12.0, 14.5])), Ok(0));
    let first = frozen(&s, &m);
    let was = bytes(&first);
    let first = s.jobs.submit(first);
    let second = s.jobs.submit(frozen(&s, &m));
    let state = |id| s.jobs.get(id).unwrap().state;
    until("no start check", || {
        matches!(state(first), JobState::Waiting(_))
    });
    assert_eq!(state(second), JobState::Queued);
    assert_eq!(s.set_plotter_zero(&m, zero(PLOTTER_AT)), Ok(2));
    assert_ne!(bytes(&frozen(&s, &m)), was, "a new job moves");
    for id in [first, second] {
        until("no start check", || {
            matches!(s.jobs.get(id).unwrap().state, JobState::Waiting(_))
        });
        let JobState::Waiting(c) = s.jobs.get(id).unwrap().state else {
            unreachable!()
        };
        assert_eq!(c.changed_since, Vec::<String>::new());
        s.jobs.start(id, Origin::User, false).unwrap();
        until("not done", || {
            s.jobs.get(id).unwrap().state == JobState::Done
        });
    }
    let sent = sent.0.lock().unwrap().clone();
    assert!(sent.len() == 2 && sent.iter().all(|b| *b == was));
    assert_eq!(s.set_plotter_zero(&m, PlotterZero::default()), Ok(0));
}

/// Another window or an agent's FlatCraft saved the zero: what was planned
/// before counts no more.
#[test]
fn a_zero_from_another_window_makes_the_plans_old() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    square(&mut s, 50.0, 60.0);
    mat_value(&mut s, MAT_AT);
    let before = simulate::current(&mut s, None).unwrap();
    let revision = s.materials_revision();
    let mut theirs = Machines::read(d.config.path()).unwrap();
    s.take_machines(theirs.clone());
    assert_eq!(s.materials_revision(), revision, "nothing is new");
    let machine = theirs.list.iter_mut().find(|x| x.id == m).unwrap();
    machine.zero = zero(PLOTTER_AT);
    s.take_machines(theirs);
    assert_ne!(s.materials_revision(), revision);
    let now = simulate::current(&mut s, None).unwrap();
    assert!(!Arc::ptr_eq(&before, &now));
    assert_eq!(now.job.job.bytes, bytes(&frozen(&s, &m)));
}

#[test]
fn a_zero_that_cannot_be_is_refused_with_its_reason() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    let before = std::fs::read(d.config.path().join("machines.toml")).unwrap();
    let e = s.set_plotter_zero(&m, zero([900.0, 0.0])).unwrap_err();
    assert!(e.contains("cannot lie 900.0 mm"), "{e}");
    let e = s.set_plotter_zero(&m, zero([f64::NAN, 0.0])).unwrap_err();
    assert!(e.contains("two numbers"), "{e}");
    let gone = MachineId("m-gone".into());
    assert!(s.set_plotter_zero(&gone, zero(PLOTTER_AT)).is_err());
    let after = std::fs::read(d.config.path().join("machines.toml")).unwrap();
    assert!(before == after, "nothing is written");

    s.set_plotter_zero(&m, zero(PLOTTER_AT)).unwrap();
    let saved = Machines::read(d.config.path()).unwrap();
    assert_eq!(saved.get(&m).unwrap().zero, zero(PLOTTER_AT));
}

/// Only a plotter over USB has a zero of its own.
#[test]
fn a_file_an_export_and_a_test_machine_take_no_zero() {
    let d = dirs();
    let mut s = session(&d);
    let mut all = s.profiles.plotters();
    all.extend(s.profiles.developer_plotters());
    let kinds = [MachineKind::File, MachineKind::Export, MachineKind::Test];
    for want in kinds {
        let of_kind = |p: &&PresetInfo| {
            !p.simulator && s.profiles.plotter(&p.id).is_ok_and(|p| kind(&p) == want)
        };
        let info = all.iter().find(of_kind).unwrap().clone();
        let m = s.machines.add(&info, false);
        s.machines.save(d.config.path()).unwrap();
        for zero in [zero(PLOTTER_AT), PlotterZero::default()] {
            let e = s.set_plotter_zero(&m, zero).unwrap_err();
            assert!(e.contains("drives over USB"), "{want:?}: {e}");
        }
        assert!(s.machines.get(&m).unwrap().zero.is_empty());
    }
}

/// The picture of an entry has the area that the machine can cut on the mat.
#[test]
fn the_picture_of_the_cut_list_shows_the_mat_of_the_machine() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    square(&mut s, 50.0, 60.0);
    let picture = |s: &Session| {
        let taken = take::snapshot(s, s.doc().id(), None, Some(&m.0)).unwrap();
        taken.finish().unwrap().2
    };
    let plain = picture(&s);
    assert!(!plain.is_empty() && plain == picture(&s));
    mat_value(&mut s, MAT_AT);
    // The plotter starts 8 mm further in.
    s.set_plotter_zero(&m, zero([20.0, 14.5])).unwrap();
    assert!(plain != picture(&s), "the area is the same");
}

/// Only presets of the same model are offered, so its zero stays with a
/// machine, and it can never count for another plotter.
#[test]
fn the_zero_stays_with_the_plotter_when_its_preset_changes() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    let mut p = s.profiles.plotter(CAMEO).unwrap();
    p.id = "own".into();
    p.name = "Own".into();
    s.profiles.save_user_plotter(&p, CAMEO).unwrap();
    both_values(&mut s, &m);
    s.set_machine_preset(&m, "own").unwrap();
    assert_eq!(s.machines.get(&m).unwrap().zero, zero(PLOTTER_AT));
    moved("the copy", &s.plan_plotter().unwrap(), MOVE);
    assert!(s.set_machine_preset(&m, "silhouette-cameo-1").is_err());
}

/// A project on a mat of a brand this FlatCraft does not know: the first mat
/// and the warning, as for any mat that is gone.
#[test]
fn a_project_with_a_brand_mat_nobody_knows_opens_on_the_first_mat() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    square(&mut s, 50.0, 60.0);
    let mat = flatcraft_device::MatType {
        id: String::new(),
        maker: "Green".into(),
        name: "Green 12x12".into(),
        size_in: [12.0, 12.0],
        zero_mm: Some(MAT_AT),
        grid_mm: None,
        glue_mm: None,
        outline_mm: None,
    };
    let id = s.profiles.save_own_mat(mat).unwrap();
    assert_eq!(format!("mat:{id}"), BRAND);
    s.set_plotter_zero(&m, zero(PLOTTER_AT)).unwrap();
    run(&mut s, "job.set_media", json!({ "id": BRAND }));
    let job = frozen(&s, &m);
    assert_eq!(job.mat_id, BRAND);
    moved_media("the brand mat", mat_of(&job.profile, BRAND), MOVE);
    let file = d.out.path().join("green.flatcraft");
    run(&mut s, "project.save", json!({ "path": file }));

    s.profiles.delete_own_mat(&id).unwrap();
    for opened in [false, true] {
        if opened {
            run(&mut s, "project.open", json!({ "path": file }));
        }
        let state = run(&mut s, "document.state", json!({}));
        assert_eq!(state["mat"]["id"], MAT, "{state}");
        let v = run(&mut s, "job.preview", json!({}));
        assert!(v["warnings"].to_string().contains("mat"), "{v}");
        assert_eq!(v["ready"], true, "{v}");
        // A plotter over USB is not sent a job for a mat it does not have.
        let doc = s.doc().id();
        let e = click(&s, doc, None, None, None, Origin::User)
            .and_then(|c| c.freeze(None))
            .map(|_| ())
            .unwrap_err();
        let want = flatcraft_engine::jobs::send::FALLBACK_MAT;
        assert_eq!(e, CommandError::Refused(want.into()));
    }
}

/// An update that brings mats of the brands picks none of them by itself.
#[test]
fn a_new_project_never_starts_on_a_brand_mat() {
    let d = dirs();
    let text = values(true);
    let profiles = ProfileStore::load_with(d.config.path(), &text).unwrap();
    let dir = d.config.path().to_path_buf();
    let mut s = Session::new(profiles, Preferences::default(), false, dir);
    assert_eq!(s.doc().document.job.media_id, MAT);
    for p in shipped() {
        run(&mut s, "job.set_plotter", json!({ "id": p.id }));
        let media = s.doc().document.job.media_id.clone();
        assert!(!media.starts_with("mat:"), "{} {media}", p.id);
    }
}

// ------------------------------------------- the zero in the machines file

/// As FlatCraft 0.1.0 wrote it.
const OLD: &str = r#"[[machine]]
id = "m-0123456789abcdef"
name = "Cameo"
profile_id = "silhouette-cameo-2"
blade = "autoblade"
new_blade_at = "2026-12-10T10:00:00Z"

[machine.remembered]
last_used = "2026-12-10T10:00:00Z"
mat_id = "mat-12x12"
"#;

#[test]
fn a_machines_file_of_0_1_0_loads_without_a_zero() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join(FILE_NAME), OLD).unwrap();
    let mut m = Machines::read(d.path()).unwrap();
    assert_eq!(m.list[0].name, "Cameo");
    assert_eq!(m.list[0].zero, PlotterZero::default());
    let text = |m: &Machines| {
        m.save(d.path()).unwrap();
        std::fs::read_to_string(d.path().join(FILE_NAME)).unwrap()
    };
    assert!(!text(&m).contains("zero"), "an empty one is not written");

    let zero = PlotterZero {
        own: Some(OwnValue {
            at: Some([11.4, 14.8]),
            from: ValueFrom::Measured,
            on: "2026-02-03".into(),
        }),
        check: Some(Fitted {
            plotter_mm: [11.4, 14.8],
            mat_id: "mat-12x12".into(),
            mat_mm: [12.0, 14.5],
            on: "2026-02-03".into(),
        }),
    };
    // Each part alone, too, and a value that was removed.
    let removed = OwnValue {
        at: None,
        from: ValueFrom::Typed,
        on: String::new(),
    };
    for (own, check) in [
        (zero.own.clone(), zero.check.clone()),
        (zero.own.clone(), None),
        (None, zero.check.clone()),
        (Some(removed), None),
    ] {
        m.list[0].zero = PlotterZero { own, check };
        assert!(text(&m).contains("zero"));
        assert_eq!(Machines::read(d.path()).unwrap(), m);
    }
}

/// A newer FlatCraft or a hand may have written it: the machines still load.
#[test]
fn the_zero_of_a_machine_never_hides_the_machines() {
    let d = tempfile::tempdir().unwrap();
    let read = |zero: &str| {
        std::fs::write(d.path().join(FILE_NAME), format!("{OLD}\n{zero}")).unwrap();
        let m = Machines::read(d.path()).unwrap_or_else(|e| panic!("{zero}: {e}"));
        assert_eq!(m.list[0].name, "Cameo");
        m.list[0].zero.clone()
    };
    let own = |from, on: &str| {
        let at = Some([11.4, 14.8]);
        let on = on.into();
        Some(OwnValue { at, from, on })
    };
    let good = r#"
[machine.zero]
new = 1
[machine.zero.own]
at = [11.4, 14.8]
from = "measured"
on = "2026-02-03"
new = { a = 1 }
[machine.zero.check]
plotter_mm = [11.4, 14.8]
mat_id = "mat-12x12"
mat_mm = [12, 14.5]
on = "2026-02-03"
new = "x"
"#;
    let zero = read(good);
    assert_eq!(zero.own, own(ValueFrom::Measured, "2026-02-03"));
    let check = zero.check.unwrap();
    assert_eq!(
        (check.mat_id.as_str(), check.mat_mm),
        ("mat-12x12", [12.0, 14.5])
    );
    for from in ["from = \"by_laser\"", "from = 3", "from = \"shipped\"", ""] {
        let zero = read(&good.replace("from = \"measured\"", from));
        assert_eq!(zero.own, own(ValueFrom::Typed, "2026-02-03"), "{from}");
        assert!(zero.check.is_some());
    }
    // Without `at` the value was removed. One that is no pair of numbers is
    // none at all, and the shipped one counts.
    let removed = read("[machine.zero.own]\nfrom = \"typed\"\n");
    assert_eq!(removed.own.unwrap().at, None);
    for at in ["\"far\"", "[1.0]", "[1.0, 2.0, 3.0]", "[1.0, \"x\"]"] {
        let zero = read(&good.replace("at = [11.4, 14.8]\nfrom", &format!("at = {at}\nfrom")));
        assert_eq!(zero.own, None, "{at}");
    }
    for zero in [
        "[machine.zero]\nown = 3\ncheck = [1]\n",
        "[machine.zero.check]\nmat_id = \"mat-12x12\"\n",
        "[machine.zero.check]\nplotter_mm = [1, 2]\nmat_id = 3\nmat_mm = [1, 2]\n",
    ] {
        assert!(read(zero).is_empty(), "{zero}");
    }
    let old = OLD.replace("name = \"Cameo\"", "name = \"Cameo\"\nzero = 7");
    std::fs::write(d.path().join(FILE_NAME), old).unwrap();
    assert!(Machines::read(d.path()).unwrap().list[0].zero.is_empty());

    // The file of the mats stays strict.
    let mats = d.path().join(flatcraft_device::MATS_FILE);
    let value = |rest: &str| {
        format!("[[value]]\nmat = \"mat:x\"\nzero = {{ at = [12.0, 14.5], {rest} }}\n")
    };
    for (rest, problems) in [
        ("from = \"typed\"", 0),
        ("from = \"typed\", new = 1", 1),
        ("from = \"by_laser\"", 1),
    ] {
        std::fs::write(&mats, value(rest)).unwrap();
        let s = ProfileStore::load_with(d.path(), "").unwrap();
        assert_eq!(s.diagnostics().len(), problems, "{rest}");
    }
}

/// What a machine holds is what the presets take.
#[test]
fn the_zero_of_a_machine_moves_the_grid_of_its_preset() {
    let d = tempfile::tempdir().unwrap();
    std::fs::write(d.path().join(FILE_NAME), OLD).unwrap();
    let mut machine = Machines::read(d.path()).unwrap().list.remove(0);
    let mut s = ProfileStore::load_with(d.path(), "").unwrap();
    let typed = |at| OwnValue {
        at: Some(at),
        from: ValueFrom::Typed,
        on: String::new(),
    };
    let plain = s.plotter(&machine.profile_id).unwrap();
    let zero = flatcraft_device::MatField::Zero;
    s.set_mat_value(&plain.media[0], zero, Some(typed([12.0, 14.5])))
        .unwrap();
    let without = s.lined_up(plain.clone(), Some(&machine.zero));
    assert_eq!(without.media[0].grid, plain.media[0].grid);
    machine.zero.own = Some(typed([11.4, 14.8]));
    let grid = s.lined_up(plain, Some(&machine.zero)).media[0].grid;
    assert!((grid.origin_x_mm - 0.6).abs() < 1e-9);
    assert!((grid.origin_y_mm + 0.3).abs() < 1e-9);
}
