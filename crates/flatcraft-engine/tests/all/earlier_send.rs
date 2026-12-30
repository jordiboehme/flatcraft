//! What a job says of the earlier cuts before it is cut (`earlier::ahead`):
//! in the preview, in the answer of a send, in Jobs and in the start check.

use std::sync::{Arc, Mutex};

use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::cut_list::{CutDesign, send};
use flatcraft_engine::earlier;
use flatcraft_engine::job::{self, JobInput, NO_ROOM_TO_ALIGN};
use flatcraft_engine::jobs::{FrozenJob, JobId, JobState};
use flatcraft_engine::machines::{Machine, MachineId};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use flatcraft_engine::{outlines, unlocked};
use flatcraft_path::ToolpathKind;
use kurbo::Rect;
use serde_json::{Value, json};

use crate::cut_list_sheet::Shop;
use crate::earlier::{cut, frozen, key, now, pick, window};
use crate::earlier_bridges::steered;
use crate::earlier_place::{agent, beside, bounds, off_lock, on_the_sheet, read};
use crate::stored_jobs::{Ends, finished, until};

const ON_IT: &str = "'fox' lies on an earlier cut or is nearer to one than 5 mm.";
const BOX: [f64; 4] = [30.0, 40.0, 20.0, 10.0];

fn person(shop: &mut Shop, id: &str, params: Value) -> Value {
    off_lock(shop, |s| unlocked::execute(s, id, params, Origin::User))
        .unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn texts(v: &Value) -> Vec<String> {
    let all = v.as_array().into_iter().flatten();
    all.map(|w| w.as_str().unwrap().to_string()).collect()
}

/// The lines about earlier cuts among `all`.
fn earlier_ones(all: &[String]) -> Vec<&str> {
    let about = |w: &&String| w.contains("earlier cut") || w.contains("ticked jobs");
    all.iter().filter(about).map(String::as_str).collect()
}

/// The start check of the job, once it waits.
fn check_of(s: &Session, id: JobId) -> Vec<String> {
    until("no start check", || {
        matches!(s.jobs.get(id).unwrap().state, JobState::Waiting(_))
    });
    match s.jobs.get(id).unwrap().state {
        JobState::Waiting(c) => c.info,
        _ => unreachable!(),
    }
}

/// What the preview, the answer of the send, Jobs and the start check say.
fn said(shop: &mut Shop, params: Value) -> [Vec<String>; 4] {
    let preview = texts(&agent(shop, "job.preview", json!({}))["warnings"]);
    let sent = person(shop, "job.send", params);
    let id = JobId(sent["job_id"].as_u64().unwrap());
    let info = check_of(&shop.s, id);
    let row = shop.s.jobs.get(id).unwrap().warnings;
    shop.s.jobs.cancel(id);
    [preview, texts(&sent["warnings"]), row, info]
        .map(|all| earlier_ones(&all).into_iter().map(String::from).collect())
}

#[test]
fn a_job_on_an_earlier_cut_says_so_everywhere() {
    let mut shop = beside(&[BOX]);
    let fox = shop.rect("fox", [40.0, 45.0, 30.0, 30.0]);
    shop.rect("free", [150.0, 150.0, 30.0, 30.0]);
    for all in said(&mut shop, json!({})) {
        assert_eq!(all, [ON_IT]);
    }
    // Clear of it, and off: not a word.
    shop.run(
        "object.move",
        json!({ "ids": [fox], "x_mm": 100.0, "y_mm": 100.0 }),
    );
    assert!(said(&mut shop, json!({})).iter().all(Vec::is_empty));
    shop.run(
        "object.move",
        json!({ "ids": [fox], "x_mm": 40.0, "y_mm": 45.0 }),
    );
    let sheet = key(&shop.s);
    earlier::set(&mut shop.s, &sheet, false).unwrap();
    assert!(said(&mut shop, json!({})).iter().all(Vec::is_empty));
}

/// A mirrored job is looked at where the plotter cuts it, and the weeding too.
#[test]
fn as_it_is_cut() {
    let mut shop = beside(&[BOX]);
    shop.rect("fox", [150.0, 45.0, 30.0, 30.0]);
    shop.rect("free", [40.0, 150.0, 30.0, 30.0]);
    assert!(said(&mut shop, json!({})).iter().all(Vec::is_empty));
    shop.run("job.set_mirror", json!({ "mirror": "layout" }));
    for all in said(&mut shop, json!({})) {
        assert_eq!(all, [ON_IT]);
    }
}

#[test]
fn a_missing_outline_is_said() {
    let mut shop = beside(&[BOX]);
    let id = now(&shop.s).jobs[0].clone();
    std::fs::remove_file(outlines::path(shop.d.config.path(), &id).unwrap()).unwrap();
    shop.rect("fox", [150.0, 150.0, 30.0, 30.0]);
    for all in said(&mut shop, json!({})) {
        assert_eq!(all.len(), 1, "{all:?}");
        assert!(all[0].contains("I do not know where one of the ticked jobs was cut"));
    }
}

/// The design goes to one plotter, the job to another one.
#[test]
fn the_machine_of_the_job_counts() {
    let mut shop = beside(&[BOX]);
    let kitchen = key(&shop.s).machine;
    let mut all = shop.s.machines.clone();
    let mut cellar: Machine = all.get(&kitchen).unwrap().clone();
    cellar.id = MachineId("m-cellar".into());
    cellar.name = "Cellar".into();
    cellar.remembered = Default::default();
    all.list.push(cellar.clone());
    all.save(shop.d.config.path()).unwrap();
    shop.s.take_machines(all);
    shop.rect("fox", [40.0, 45.0, 30.0, 30.0]);
    let to = |id: &MachineId| json!({ "machine_id": id.0 });
    let [_, sent, row, info] = said(&mut shop, to(&cellar.id));
    assert!(sent.is_empty() && row.is_empty() && info.is_empty());
    let doc = shop.s.doc().id();
    shop.s.pick_machine(doc, Some(cellar.id));
    let [preview, sent, row, info] = said(&mut shop, to(&kitchen));
    assert!(preview.is_empty());
    assert_eq!([sent, row, info], [[ON_IT]; 3]);
}

/// The job before it is ticked when it ends, after this one was planned.
#[test]
fn a_job_behind_another_one_knows_it() {
    let mut shop = beside(&[[200.0, 200.0, 10.0, 10.0]]);
    shop.rect("fox", BOX);
    let ids = [(); 2].map(|()| shop.s.jobs.submit(frozen(&shop.s)));
    assert!(earlier_ones(&check_of(&shop.s, ids[0])).is_empty());
    assert!(shop.s.jobs.get(ids[1]).unwrap().warnings.is_empty());
    finished(&shop.s, ids[0]);
    let info = check_of(&shop.s, ids[1]);
    assert_eq!(earlier_ones(&info), [ON_IT]);
    assert_eq!(shop.s.jobs.get(ids[1]).unwrap().warnings, [ON_IT]);
    shop.s.jobs.cancel(ids[1]);
}

/// A job run again is cut where it was cut before.
#[test]
fn run_again_lies_on_itself() {
    let mut shop = beside(&[[200.0, 200.0, 10.0, 10.0]]);
    shop.rect("fox", BOX);
    let id = cut(&mut shop.s);
    let ends = Ends::default();
    ends.has(frozen(&shop.s).profile);
    shop.s.use_transports(Box::new(ends));
    let again = |shop: &mut Shop| {
        let job = off_lock(shop, |s| unlocked::run_again(s, &id, None)).unwrap();
        let info = check_of(&shop.s, job);
        shop.s.jobs.cancel(job);
        earlier_ones(&info)
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>()
    };
    let whole = "This job lies on an earlier cut or is nearer to one than 5 mm.";
    assert_eq!(again(&mut shop), [whole]);
    let sheet = key(&shop.s);
    earlier::new_sheet(&mut shop.s, &sheet).unwrap();
    assert_eq!(again(&mut shop), [] as [String; 0]);
}

/// The window planned before the outlines were read: that plan has no warm-up
/// cut, since a cut may be anywhere. It is planned anew, off the click.
#[test]
fn a_plan_from_before_the_reading_is_not_sent() {
    let mut shop = steered(&[[6.0, 280.0, 10.0, 10.0]]);
    shop.rect("r", [100.0, 100.0, 40.0, 40.0]);
    let doc = shop.s.doc().id();
    let plotter = shop.s.doc().document.job.plotter_id.clone();
    let plan = |s: &Session| {
        let input = JobInput::of(s).unwrap();
        let job = Arc::new(job::build_input(&input).unwrap());
        (input, job)
    };
    // How the job is when the click queues it: not planned yet, or as shown.
    let first = Arc::new(Mutex::new(None));
    let (seen, jobs) = (Arc::clone(&first), Arc::downgrade(&shop.s.jobs));
    shop.s.jobs.on_change(Box::new(move || {
        let state = jobs
            .upgrade()
            .and_then(|j| Some(j.jobs().last()?.state.clone()));
        seen.lock().unwrap().get_or_insert(state);
    }));
    let queued = |shop: &mut Shop, planned| {
        first.lock().unwrap().take();
        let id = off_lock(shop, |s: &Mutex<Session>| {
            unlocked::queue_window_send(s, doc, &plotter, None, Some(planned)).unwrap()
        });
        let state = first.lock().unwrap().clone().flatten().unwrap();
        check_of(&shop.s, id);
        let sent = shop.s.jobs.frozen(id).unwrap().steps[0].result.clone();
        shop.s.jobs.cancel(id);
        (state == JobState::Preparing, sent.unwrap())
    };
    let old = plan(&shop.s);
    assert!(earlier::Reading::of(&shop.s, false).read().len() == 1);
    let (prepares, sent) = queued(&mut shop, old.clone());
    assert!(prepares, "planned inside the click");
    assert!(!Arc::ptr_eq(&sent, &old.1));
    assert_ne!(sent.plan.alignment, old.1.plan.alignment);
    // Read: what is shown is what is sent.
    read(&mut shop.s);
    let shown = plan(&shop.s);
    let (prepares, sent) = queued(&mut shop, shown.clone());
    assert!(!prepares);
    assert!(Arc::ptr_eq(&sent, &shown.1));
}

#[test]
fn no_room_for_the_warm_up_cut_names_the_earlier_cuts() {
    let around = [
        [60.0, 60.0, 120.0, 34.0],
        [60.0, 146.0, 120.0, 34.0],
        [60.0, 60.0, 34.0, 120.0],
        [146.0, 60.0, 34.0, 120.0],
    ];
    let mut shop = steered(&around);
    shop.rect("r", [100.0, 100.0, 40.0, 40.0]);
    read(&mut shop.s);
    let r = job::build(&shop.s).unwrap();
    let text = r.warnings.iter().find(|w| w.contains("warm-up")).unwrap();
    assert!(text.contains("earlier cuts"), "{text}");
    assert_ne!(text, NO_ROOM_TO_ALIGN);
    let at = r.warnings.iter().position(|w| w == text).unwrap();
    assert!(r.is_quiet(at));
    // Without room on an empty mat they are not to blame.
    let mut shop = steered(&[[200.0, 200.0, 1.0, 1.0]]);
    shop.rect("all of it", [7.0, 7.0, 290.0, 290.0]);
    read(&mut shop.s);
    let r = job::build(&shop.s).unwrap();
    assert!(r.warnings.iter().any(|w| w == NO_ROOM_TO_ALIGN));
}

/// The start check that waits now.
fn waits(s: &Session, id: JobId) -> (u64, Vec<String>) {
    let info = check_of(s, id);
    match s.jobs.get(id).unwrap().state {
        JobState::Waiting(c) => (c.number, info),
        _ => unreachable!(),
    }
}

/// Another check than `number` comes, and nothing was sent.
fn asks_again(s: &Session, id: JobId, number: u64) -> (u64, Vec<String>) {
    until("no other start check", || {
        match s.jobs.get(id).unwrap().state {
            JobState::Waiting(c) => c.number != number,
            JobState::Queued | JobState::Preparing => false,
            other => panic!("the job went on: {other:?}"),
        }
    });
    waits(s, id)
}

/// A job is ticked while the start check of the next one waits: that check is
/// built again, and a go for the one before does not count.
#[test]
fn ticks_set_while_the_start_check_waits_are_said() {
    let mut shop = beside(&[BOX]);
    let sheet = key(&shop.s);
    let ticks = now(&shop.s).jobs;
    earlier::new_sheet(&mut shop.s, &sheet).unwrap();
    shop.rect("fox", [40.0, 45.0, 30.0, 30.0]);
    let id = shop.s.jobs.submit(frozen(&shop.s));
    let (number, info) = waits(&shop.s, id);
    assert!(earlier_ones(&info).is_empty());
    // In this window: at once.
    pick(&mut shop.s, &sheet, &ticks);
    let (number, info) = asks_again(&shop.s, id, number);
    assert_eq!(earlier_ones(&info), [ON_IT]);
    assert_eq!(shop.s.jobs.get(id).unwrap().warnings, [ON_IT]);
    // In another window and in the folder: when the person says go.
    let mut other = window(&shop);
    earlier::new_sheet(&mut other, &sheet).unwrap();
    shop.s.jobs.start(id, Origin::User, false).unwrap();
    let (number, info) = asks_again(&shop.s, id, number);
    assert!(earlier_ones(&info).is_empty());
    pick(&mut other, &sheet, &ticks);
    std::fs::remove_file(outlines::path(shop.d.config.path(), &ticks[0]).unwrap()).unwrap();
    shop.s.jobs.start(id, Origin::User, false).unwrap();
    let (_, info) = asks_again(&shop.s, id, number);
    assert!(
        earlier_ones(&info)[0].contains("I do not know where"),
        "{info:?}"
    );
    // Nothing changed since: it goes.
    shop.s.jobs.start(id, Origin::User, false).unwrap();
    assert_eq!(finished(&shop.s, id).state, JobState::Done);
}

/// A new distance between objects in Settings while the start check waits.
#[test]
fn a_new_distance_in_settings_while_the_start_check_waits_counts() {
    // Changed in this window, then in another one.
    for here in [true, false] {
        new_distance(here);
    }
}

fn new_distance(here: bool) {
    let mut shop = steered(&[[200.0, 200.0, 10.0, 10.0]]);
    shop.s.watch_prefs_file();
    // 12 mm beside it.
    shop.rect("fox", [222.0, 200.0, 20.0, 10.0]);
    read(&mut shop.s);
    let id = shop.s.jobs.submit(frozen(&shop.s));
    let (number, info) = waits(&shop.s, id);
    assert_eq!(earlier_ones(&info), [] as [&str; 0]);
    let set = |p: &mut Preferences| p.set_object_distance(20.0);
    if here {
        shop.s.update_prefs(set).unwrap();
    } else {
        let (_, written) = Preferences::update(shop.d.config.path(), &shop.s.prefs, set);
        written.unwrap();
        assert!(shop.s.refresh_prefs_now());
    }
    let (_, info) = asks_again(&shop.s, id, number);
    // Its warm-up cut is as near as the design.
    let warm_up = WARM_UP.replace("0.5 mm", "20 mm");
    assert_eq!(
        earlier_ones(&info),
        [ON_IT.replace("5 mm", "20 mm"), warm_up]
    );
    shop.s.jobs.cancel(id);
}

/// Preferences that cannot be read count as the defaults, so a job that is
/// ticked later is still seen.
#[test]
fn broken_preferences_do_not_hide_an_earlier_cut() {
    let mut shop = beside(&[BOX]);
    let sheet = key(&shop.s);
    let ticks = now(&shop.s).jobs;
    earlier::new_sheet(&mut shop.s, &sheet).unwrap();
    shop.rect("fox", [40.0, 45.0, 30.0, 30.0]);
    let id = shop.s.jobs.submit(frozen(&shop.s));
    let (number, info) = waits(&shop.s, id);
    assert!(earlier_ones(&info).is_empty());
    std::fs::write(shop.d.config.path().join("preferences.toml"), "theme = [").unwrap();
    pick(&mut shop.s, &sheet, &ticks);
    let (_, info) = asks_again(&shop.s, id, number);
    assert_eq!(earlier_ones(&info), [ON_IT]);
    shop.s.jobs.cancel(id);
}

/// The lines about earlier cuts are easy to notice in the start check.
#[test]
fn the_lines_about_earlier_cuts_are_highlighted() {
    let mut shop = beside(&[BOX]);
    let notes = |shop: &mut Shop| {
        let id = shop.s.jobs.submit(frozen(&shop.s));
        check_of(&shop.s, id);
        let state = shop.s.jobs.get(id).unwrap().state;
        shop.s.jobs.cancel(id);
        let JobState::Waiting(c) = state else {
            unreachable!()
        };
        (c.info, c.tool_notes)
    };
    let fox = shop.rect("fox", [150.0, 150.0, 30.0, 30.0]);
    let (_, before) = notes(&mut shop);
    shop.run(
        "object.move",
        json!({ "ids": [fox], "x_mm": 40.0, "y_mm": 45.0 }),
    );
    let (info, now) = notes(&mut shop);
    assert_eq!(info[0], ON_IT);
    assert_eq!(now, before + 1);
}

/// The offset series blames the earlier cuts when only they are in the way of
/// its warm-up cut.
#[test]
fn an_offset_series_names_the_earlier_cuts() {
    use flatcraft_engine::calibrate;
    use flatcraft_engine::earlier::around::Around;
    let mut shop = steered(&[[200.0, 200.0, 10.0, 10.0]]);
    // Not read yet: they may be anywhere.
    let anywhere = Around::of(&shop.s, shop.s.doc()).no_go();
    read(&mut shop.s);
    let mut input = calibrate::prepare(&shop.s, &[0.2, 0.3], false, Origin::User).unwrap();
    let warm_up = |r: &calibrate::Series| {
        let all = r.job.warnings.iter();
        all.filter(|w| w.contains("warm-up"))
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        warm_up(&calibrate::build(&input).unwrap()),
        [] as [String; 0]
    );
    input.input.no_go = anywhere;
    let r = calibrate::build(&input).unwrap();
    assert_eq!(warm_up(&r), [job::NO_ROOM_BESIDE_EARLIER]);
    assert!(r.job.earlier_cuts_in_the_way());
}

/// Where the warm-up cut of `job` lies.
fn warm_up(job: &FrozenJob) -> Rect {
    let lines = job.steps[0].toolpaths().unwrap().0;
    let own = lines.iter().find(|t| t.kind == ToolpathKind::Alignment);
    bounds(own.expect("no warm-up cut"))
}

/// The sheet of `shop` with a tiny job right where the warm-up cut of the
/// next job goes, which is not ticked; its id. The distance is small,
/// so it is clear of the design.
fn under_the_warm_up(shop: &mut Shop, at: Rect) -> Vec<String> {
    let sheet = key(&shop.s);
    earlier::set_distance(&mut shop.s, &sheet, 0.5).unwrap();
    earlier::new_sheet(&mut shop.s, &sheet).unwrap();
    let c = at.center();
    let dot = shop.rect("dot", [c.x - 0.25, c.y - 0.25, 0.5, 0.5]);
    let id = cut(&mut shop.s);
    shop.run("object.delete", json!({ "ids": [dot] }));
    earlier::new_sheet(&mut shop.s, &sheet).unwrap();
    vec![id]
}

const WARM_UP: &str = "The warm-up cut of this job lies on an earlier cut or is nearer to one than 0.5 mm. Cancel the job and send it again, then FlatCraft looks for another spot.";

/// A job that is ticked after the next one was planned may lie where that one
/// begins with its warm-up cut.
#[test]
fn a_job_ticked_later_under_the_warm_up_cut_is_named() {
    let design = [100.0, 100.0, 40.0, 40.0];
    let mut shop = steered(&[[6.0, 280.0, 10.0, 10.0]]);
    let r = shop.rect("r", design);
    let at = warm_up(&frozen(&shop.s));
    shop.run("object.delete", json!({ "ids": [r] }));
    let dot = under_the_warm_up(&mut shop, at);
    shop.rect("r", design);
    let job = frozen(&shop.s);
    assert_eq!(warm_up(&job), at);
    let id = shop.s.jobs.submit(job);
    let (number, info) = waits(&shop.s, id);
    assert_eq!(earlier_ones(&info), [] as [&str; 0]);
    let sheet = key(&shop.s);
    pick(&mut shop.s, &sheet, &dot);
    let (_, info) = asks_again(&shop.s, id, number);
    assert_eq!(earlier_ones(&info), [WARM_UP]);
    assert_eq!(shop.s.jobs.get(id).unwrap().warnings, [WARM_UP]);
    shop.s.jobs.cancel(id);
    // Sent again it begins elsewhere, as near as it may, and says nothing.
    let job = frozen(&shop.s);
    assert_ne!(warm_up(&job), at);
    let id = shop.s.jobs.submit(job);
    assert_eq!(earlier_ones(&check_of(&shop.s, id)), [] as [&str; 0]);
    shop.s.jobs.cancel(id);
}

/// The same for designs of the cut list that are cut together.
#[test]
fn the_warm_up_cut_of_a_joined_job_is_named() {
    let mut shop = steered(&[[6.0, 280.0, 10.0, 10.0]]);
    let sheet = key(&shop.s);
    earlier::new_sheet(&mut shop.s, &sheet).unwrap();
    let r = shop.rect("r", [100.0, 100.0, 10.0, 10.0]);
    let picks = [shop.pick("Rocket", 2)];
    shop.run("object.delete", json!({ "ids": [r] }));
    let queue = |shop: &mut Shop| {
        let mut options = on_the_sheet(shop, &picks);
        // Room for a warm-up cut between the two.
        options.gap_mm = 15.0;
        let packed = shop.join(&picks, options);
        let design = |(row, count): &(Row, u32)| CutDesign {
            entry: match row {
                Row::Entry(id) => Some(id.0.clone()),
                Row::Recent(_) => None,
            },
            name: "Rocket".into(),
            count: *count,
        };
        let designs = packed.placed.iter().map(design).collect();
        let machine = shop.kitchen.clone();
        off_lock(shop, |s| {
            send::queue(s, &packed, designs, &machine, Origin::User, |_| Ok(())).unwrap()
        })
    };
    let id = queue(&mut shop);
    waits(&shop.s, id);
    let at = warm_up(&shop.s.jobs.frozen(id).unwrap());
    shop.s.jobs.cancel(id);
    let dot = under_the_warm_up(&mut shop, at);
    let id = queue(&mut shop);
    let (number, info) = waits(&shop.s, id);
    assert_eq!(earlier_ones(&info), [] as [&str; 0]);
    pick(&mut shop.s, &sheet, &dot);
    let (_, info) = asks_again(&shop.s, id, number);
    assert_eq!(earlier_ones(&info), [WARM_UP]);
    shop.s.jobs.cancel(id);
}
