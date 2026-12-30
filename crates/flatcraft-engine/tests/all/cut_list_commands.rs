//! The commands with which an agent uses the cut list.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use flatcraft_engine::cut_list::send::NOTHING_FITS;
use flatcraft_engine::cut_list::{CutList, Entry, EntryId, fits, take};
use flatcraft_engine::cutlog;
use flatcraft_engine::gate::{HEADLESS_REFUSAL, PREFS_UNREADABLE};
use flatcraft_engine::jobs::{JobId, JobState};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::registry;
use flatcraft_engine::session::{CommandError, Origin, Session, UnlockedHook};
use flatcraft_engine::unlocked;
use flatcraft_materials::resolved::NO_DATA;
use serde_json::{Value, json};

use crate::common::{own_type, run};
use crate::cut_list_sheet::Shop;
use crate::save_file::Fake;

const CAMEO: &str = "silhouette-cameo-2";
const VINYL: &str = "adhesive-vinyl-permanent";
const IRON_ON: &str = "heat-transfer-vinyl";
const MAT: &str = "mat-12x12";
const ROLL: &str = "no-mat";

/// A session that is shared with an agent, on a Cameo 2 "Kitchen" that
/// writes into [`Fake`].
struct Desk {
    d: crate::common::Dirs,
    s: Mutex<Session>,
    kitchen: MachineId,
}

impl Desk {
    fn new(media: &str) -> Self {
        Self::with(media, |s| {
            let fake = Fake(Arc::default(), s.profiles.plotter(CAMEO).ok());
            s.use_transports(Box::new(fake));
        })
    }

    /// With the machines as they are but for `change`.
    fn with(media: &str, change: impl FnOnce(&mut Session)) -> Self {
        let Shop {
            d, mut s, kitchen, ..
        } = Shop::new(media);
        change(&mut s);
        let desk = Self {
            d,
            s: Mutex::new(s),
            kitchen,
        };
        desk.values();
        desk
    }

    fn lock(&self) -> MutexGuard<'_, Session> {
        self.s.lock().unwrap()
    }

    /// Runs `id` as an agent, as the MCP server does.
    fn try_agent(&self, id: &str, params: Value) -> Result<Value, CommandError> {
        unlocked::execute(&self.s, id, params, Origin::Agent)
    }

    #[track_caller]
    fn agent(&self, id: &str, params: Value) -> Value {
        self.try_agent(id, params)
            .unwrap_or_else(|e| panic!("{id}: {e}"))
    }

    /// The words of the error.
    #[track_caller]
    fn fails(&self, id: &str, params: Value) -> String {
        match self.try_agent(id, params.clone()) {
            Err(e) => e.to_string(),
            Ok(v) => panic!("{id} {params} worked: {v}"),
        }
    }

    /// Values that every plotter has something to send for.
    fn values(&self) {
        let what = json!({ "id": 1, "speed": 5, "force": 10, "passes": 1 });
        run(&mut self.lock(), "steps.set", what);
    }

    /// A rectangle in the open project, instead of what was there.
    fn draw(&self, w: f64, h: f64) -> u64 {
        let mut s = self.lock();
        let old: Vec<u64> = s.doc().document.objects.iter().map(|o| o.id.0).collect();
        if !old.is_empty() {
            run(&mut s, "object.delete", json!({ "ids": old }));
        }
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="{h}mm" viewBox="0 0 {w} {h}"><path d="M0 0H{w}V{h}H0Z"/></svg>"#
        );
        let id = crate::common::import_svg(&mut s, "r", &svg);
        run(
            &mut s,
            "object.move",
            json!({ "ids": [id], "x_mm": 20.0, "y_mm": 20.0 }),
        );
        id
    }

    /// Puts a rectangle on the list as an agent; its id there.
    fn put(&self, name: &str, w: f64, h: f64) -> String {
        self.draw(w, h);
        let added = self.agent("cut_list.add", json!({ "name": name }));
        added["id"].as_str().unwrap().to_string()
    }

    fn entry(&self, id: &str) -> Entry {
        let s = self.lock();
        let all = s.cut_list.entries();
        all.iter().find(|e| e.id.0 == id).unwrap().clone()
    }

    fn jobs(&self) -> usize {
        self.lock().jobs.jobs().len()
    }

    fn state(&self, job: &Value) -> JobState {
        let jobs = Arc::clone(&self.lock().jobs);
        let id = JobId(job["job_id"].as_u64().unwrap());
        jobs.get(id).unwrap().state
    }

    fn preferences(&self, text: &str) {
        std::fs::write(self.d.config.path().join("preferences.toml"), text).unwrap();
    }
}

#[test]
fn add_get_set_remove() {
    let desk = Desk::new(MAT);
    let empty = desk.agent("cut_list.get", json!({}));
    assert_eq!(empty, json!({ "entries": [], "not_read": 0 }));

    desk.draw(80.0, 50.0);
    let added = desk.agent("cut_list.add", json!({ "name": " Rocket ", "count": 8 }));
    let id = added["id"].as_str().unwrap().to_string();
    assert_eq!(added["size_mm"], json!([80.0, 50.0]), "{added}");
    let expected = json!({
        "name": "Rocket", "count": 8, "left": null,
        "machine_id": desk.kitchen, "machine": "Kitchen",
        "roll": false, "roll_width_mm": null, "cannot_cut": null,
        "mirror": null,
    });
    for (key, value) in expected.as_object().unwrap() {
        assert_eq!(&added[key], value, "{key}: {added}");
    }
    assert!(added["mat"].as_str().unwrap().contains("12"), "{added}");
    let step = &added["steps"][0];
    assert_eq!(step["tool"], "blade");
    assert_eq!(step["material_id"], VINYL);
    assert!(!step["material"].as_str().unwrap().is_empty(), "{step}");
    assert_eq!(desk.jobs(), 0, "nothing is queued");

    // Without a name and a number: the project's name, once, on top.
    let second = desk.agent("cut_list.add", json!({}));
    assert_eq!(second["count"], 1);
    assert_eq!(second["name"], "Untitled project");
    let got = desk.agent("cut_list.get", json!({}));
    assert_eq!(got["entries"], json!([second, added]), "newest first");

    let set = desk.agent(
        "cut_list.set",
        json!({ "id": id, "name": "Fox", "count": 3 }),
    );
    assert_eq!((&set["name"], &set["count"]), (&json!("Fox"), &json!(3)));
    let set = desk.agent("cut_list.set", json!({ "id": id, "count": 500 }));
    assert_eq!((&set["name"], &set["count"]), (&json!("Fox"), &json!(500)));
    // It is on the disk, too.
    let list = CutList::load(desk.d.config.path());
    let saved = list.entries().iter().find(|e| e.id.0 == id).unwrap();
    assert_eq!((saved.name.as_str(), saved.count), ("Fox", 500));

    // Nothing of the computer's folders gets out.
    let got = desk.agent("cut_list.get", json!({})).to_string();
    for dir in [desk.d.config.path(), desk.d.out.path()] {
        let dir = dir.file_name().unwrap().to_str().unwrap();
        assert!(!got.contains(dir), "{got}");
    }

    let gone = desk.agent("cut_list.remove", json!({ "id": id }));
    assert_eq!(gone, json!({ "removed": id, "name": "Fox" }));
    let list = CutList::load(desk.d.config.path());
    assert_eq!(list.entries().len(), 1);

    for (command, params) in [
        ("cut_list.set", json!({ "id": id, "count": 2 })),
        ("cut_list.remove", json!({ "id": id })),
        (
            "cut_list.cut_together",
            json!({ "entries": [{ "id": id, "count": 1 }] }),
        ),
    ] {
        let e = desk.try_agent(command, params).unwrap_err();
        assert!(matches!(e, CommandError::NotFound(_)), "{command}: {e:?}");
        let text = e.to_string();
        assert!(
            text.contains(&id) && text.contains("cut_list.get"),
            "{text}"
        );
    }
}

/// A new number ends the count of what a job of the person left; a new name
/// alone does not.
#[test]
fn a_new_number_ends_what_is_left() {
    let desk = Desk::new(MAT);
    let id = desk.put("Rocket", 20.0, 20.0);
    let of = EntryId(id.clone());
    flatcraft_engine::cut_list::change(&desk.s, &of, |e| (e.count, e.left) = (8, Some(2))).unwrap();
    let got = desk.agent("cut_list.get", json!({}));
    assert_eq!(got["entries"][0]["left"], 2);
    let set = desk.agent("cut_list.set", json!({ "id": id, "name": "Fox" }));
    assert_eq!((&set["count"], &set["left"]), (&json!(8), &json!(2)));
    let set = desk.agent("cut_list.set", json!({ "id": id, "count": 8 }));
    assert_eq!((&set["count"], &set["left"]), (&json!(8), &Value::Null));
}

#[test]
fn add_takes_the_objects_that_are_named() {
    let desk = Desk::new(MAT);
    let (a, g) = {
        let mut s = desk.lock();
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z"/></svg>"#;
        let ids = [20.0, 60.0, 100.0].map(|x| {
            let id = crate::common::import_svg(&mut s, "part", svg);
            run(
                &mut s,
                "object.move",
                json!({ "ids": [id], "x_mm": x, "y_mm": 20.0 }),
            );
            id
        });
        let g = run(
            &mut s,
            "object.group",
            json!({ "ids": [ids[1], ids[2]], "name": "Pair" }),
        );
        (ids[0], g["group_id"].as_u64().unwrap())
    };
    let first = desk.lock().doc().id();
    // Another project is the active one.
    run(&mut desk.lock(), "document.new", json!({}));
    let one = desk.agent("cut_list.add", json!({ "doc_id": first, "ids": [a] }));
    assert_eq!(one["name"], "part");
    assert_eq!(one["size_mm"], json!([10.0, 10.0]));
    let pair = desk.agent("cut_list.add", json!({ "doc_id": first, "ids": [g] }));
    assert_eq!(pair["name"], "Pair");
    assert_eq!(pair["size_mm"], json!([50.0, 10.0]));

    let mut wrong = Vec::new();
    for (params, says) in [
        (json!({ "doc_id": first, "ids": [] }), "ids is empty"),
        (json!({ "doc_id": first, "ids": [a, 999] }), "999"),
        (json!({ "doc_id": 987_654 }), "no longer open"),
        (json!({ "doc_id": first, "name": "  " }), "name"),
        (json!({}), take::NOTHING_CUT),
    ] {
        let text = desk.fails("cut_list.add", params.clone());
        if !text.contains(says) {
            wrong.push(format!("{params}: {text}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!(desk.lock().cut_list.entries().len(), 2);
}

/// The machine is the one Prepare shows, also when nobody picked it.
#[test]
fn an_entry_gets_the_machine_prepare_shows() {
    let desk = Desk::new(MAT);
    let shown = {
        let s = desk.lock();
        s.goes_to(s.doc().id()).machine
    };
    assert_eq!(shown, Some(desk.kitchen.clone()));
    let id = desk.put("Rocket", 20.0, 20.0);
    assert_eq!(desk.entry(&id).machine, shown);
}

/// The limits are named, and nothing is brought within them quietly.
#[test]
fn values_out_of_range_are_refused() {
    let desk = Desk::new(MAT);
    let id = desk.put("Rocket", 20.0, 20.0);
    let fox = desk.put("Fox", 20.0, 20.0);
    let cut = |entries: Value| json!({ "entries": entries });
    let one = json!({ "id": id, "count": 1 });
    let mut wrong = Vec::new();
    for (command, params, says) in [
        ("cut_list.add", json!({ "count": 0 }), "from 1 to 500"),
        ("cut_list.add", json!({ "count": 501 }), "from 1 to 500"),
        ("cut_list.add", json!({ "count": 2.5 }), "from 1 to 500"),
        (
            "cut_list.set",
            json!({ "id": id, "count": 0 }),
            "from 1 to 500",
        ),
        (
            "cut_list.set",
            json!({ "id": id, "count": 501 }),
            "from 1 to 500",
        ),
        (
            "cut_list.set",
            json!({ "id": id, "count": 1.5 }),
            "from 1 to 500",
        ),
        ("cut_list.set", json!({ "id": id }), "name or count"),
        ("cut_list.set", json!({ "id": id, "name": "\n" }), "name"),
        ("cut_list.cut_together", json!({}), "entries"),
        ("cut_list.cut_together", cut(json!([])), "entries is empty"),
        (
            "cut_list.cut_together",
            cut(json!([{ "id": id, "count": 0 }])),
            "from 1 to 500",
        ),
        (
            "cut_list.cut_together",
            cut(json!([{ "id": id, "count": 501 }])),
            "from 1 to 500",
        ),
        (
            "cut_list.cut_together",
            cut(json!([{ "id": id, "count": f64::NAN }])),
            "from 1 to 500",
        ),
        (
            "cut_list.cut_together",
            cut(json!([{ "id": id, "count": 300 }, { "id": fox, "count": 201 }])),
            "501 pieces. At most 500",
        ),
        ("cut_list.cut_together", cut(json!([one, one])), "twice"),
        (
            "cut_list.cut_together",
            json!({ "entries": [one], "gap_mm": -1 }),
            "from 0 to 100",
        ),
        (
            "cut_list.cut_together",
            json!({ "entries": [one], "gap_mm": 100.5 }),
            "from 0 to 100",
        ),
        (
            "cut_list.cut_together",
            json!({ "entries": [one], "gap_mm": "5" }),
            "from 0 to 100",
        ),
    ] {
        // The same under the session lock, as tests and scripts call it.
        for locked in [false, true] {
            let r = match locked {
                false => desk.try_agent(command, params.clone()),
                true => desk.lock().execute(command, params.clone(), Origin::Agent),
            };
            match r {
                Err(CommandError::InvalidParams(why)) if why.contains(says) => {}
                other => wrong.push(format!("{command} {params} ({locked}): {other:?}")),
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert_eq!((desk.entry(&id).count, desk.jobs()), (1, 0));
}

#[test]
fn cut_together_cuts_one_job() {
    let desk = Desk::new(MAT);
    let rocket = desk.put("Rocket", 40.0, 30.0);
    let fox = desk.put("Fox", 20.0, 20.0);
    desk.lock().has_ui = true;
    let before = [desk.entry(&rocket), desk.entry(&fox)];
    let made = desk.agent(
        "cut_list.cut_together",
        json!({ "entries": [{ "id": rocket, "count": 3 }, { "id": fox, "count": 2 }] }),
    );
    assert_eq!(made["name"], "Rocket + 1 more", "{made}");
    let expected = json!([
        { "id": rocket, "name": "Rocket", "count": 3 },
        { "id": fox, "name": "Fox", "count": 2 },
    ]);
    assert_eq!(made["placed"], expected, "{made}");
    assert_eq!(made["left"], json!([]), "{made}");
    assert_eq!(made["machine_id"], json!(desk.kitchen), "{made}");
    assert_eq!(made["machine"], "Kitchen");
    assert_eq!(made["plotter_id"], CAMEO);

    // One job, with its designs; it waits for the person.
    assert_eq!(desk.jobs(), 1);
    let until = Instant::now() + Duration::from_secs(10);
    while !matches!(desk.state(&made), JobState::Waiting(_)) {
        assert!(Instant::now() < until, "{:?}", desk.state(&made));
        std::thread::sleep(Duration::from_millis(2));
    }
    let job = desk.agent("jobs.get", json!({ "id": made["job_id"] }));
    assert_eq!(job["designs"][0]["name"], "Rocket", "{job}");
    // The list stays as the person has it.
    assert_eq!([desk.entry(&rocket), desk.entry(&fox)], before);
}

/// A machine that writes files answers with them, as job.send does.
#[test]
fn cut_together_on_a_file_machine_gives_the_files() {
    let desk = Desk::with(MAT, |_| {});
    let file = {
        let s = desk.lock();
        s.machines.file_output(&s.profiles).unwrap().id.clone()
    };
    let preset = desk.lock().machines.get(&file).unwrap().profile_id.clone();
    run(&mut desk.lock(), "job.set_plotter", json!({ "id": preset }));
    let on_file = desk.put("File", 20.0, 20.0);
    let made = desk.agent(
        "cut_list.cut_together",
        json!({ "entries": [{ "id": on_file, "count": 2 }] }),
    );
    assert_eq!(made["state"], "done", "{made}");
    assert!(!made["files"].as_array().unwrap().is_empty(), "{made}");
    assert!(made["bytes_sent"].as_u64().unwrap() > 0, "{made}");
    let log = cutlog::read(desk.d.config.path());
    let entry = log.entries.last().unwrap();
    assert_eq!(made["cut_log_entry"], json!(entry.id));
}

#[test]
fn cut_together_follows_the_gate() {
    let desk = Desk::new(MAT);
    let id = desk.put("Rocket", 20.0, 20.0);
    let entries = json!({ "entries": [{ "id": id, "count": 2 }] });
    // What each says: refused, or the job's state and whether the agent may
    // start it.
    let tries = |command: &str, params: &Value| -> Result<bool, String> {
        let made = desk
            .try_agent(command, params.clone())
            .map_err(|e| e.to_string())?;
        let until = Instant::now() + Duration::from_secs(10);
        while !matches!(desk.state(&made), JobState::Waiting(_)) {
            assert!(Instant::now() < until, "{:?}", desk.state(&made));
            std::thread::sleep(Duration::from_millis(2));
        }
        let job = json!({ "id": made["job_id"] });
        let started = desk.try_agent("jobs.start", job.clone()).is_ok();
        let _ = desk.try_agent("jobs.cancel", job);
        let id = JobId(made["job_id"].as_u64().unwrap());
        let jobs = Arc::clone(&desk.lock().jobs);
        jobs.wait_finished(id).unwrap();
        Ok(started)
    };
    let headless = Err(format!("Refused: {HEADLESS_REFUSAL}"));
    let unreadable = Err(format!("Refused: {PREFS_UNREADABLE}"));
    for (window, prefs, want) in [
        (false, "allow_agent_cuts = false\n", headless.clone()),
        (false, "allow_agent_cuts = true\n", Ok(true)),
        (false, "allow_agent_cuts = [", unreadable),
        (true, "allow_agent_cuts = false\n", Ok(false)),
        (true, "allow_agent_cuts = true\n", Ok(true)),
    ] {
        desk.preferences(prefs);
        desk.lock().has_ui = window;
        let before = desk.jobs();
        let ours = tries("cut_list.cut_together", &entries);
        assert_eq!(ours.is_ok(), desk.jobs() > before, "{window} {prefs}");
        assert_eq!(ours, tries("job.send", &json!({})), "{window} {prefs}");
        let same = match (&ours, &want) {
            (Err(a), Err(b)) => a.contains(b.trim_start_matches("Refused: ")),
            (a, b) => a == b,
        };
        assert!(same, "{window} {prefs}: {ours:?}");
    }
}

#[test]
fn different_settings_are_refused() {
    let desk = Desk::new(MAT);
    let rocket = desk.put("Rocket", 20.0, 20.0);
    run(
        &mut desk.lock(),
        "job.set_material",
        json!({ "id": "cardstock-light" }),
    );
    desk.values();
    let fox = desk.put("Fox", 20.0, 20.0);
    let why = {
        let s = desk.lock();
        let all = s.cut_list.entries();
        let facts = |id: &str| fits::facts(&s, all.iter().find(|e| e.id.0 == id).unwrap()).unwrap();
        fits::differs(&facts(&rocket), &facts(&fox)).unwrap()
    };
    let text = desk.fails(
        "cut_list.cut_together",
        json!({ "entries": [{ "id": rocket, "count": 1 }, { "id": fox, "count": 1 }] }),
    );
    assert!(text.contains(&why), "{text}");
    assert!(text.contains("Fox") && text.contains(&fox), "{text}");

    // A design that cannot be cut at all says so in the list, too.
    {
        let mut s = desk.lock();
        s.machines.list.retain(|m| m.id != desk.kitchen);
        s.machines.save(desk.d.config.path()).unwrap();
    }
    let got = desk.agent("cut_list.get", json!({}));
    let why = got["entries"][0]["cannot_cut"].as_str().unwrap();
    assert!(why.contains("The machine Kitchen is gone."), "{got}");
    let text = desk.fails(
        "cut_list.cut_together",
        json!({ "entries": [{ "id": fox, "count": 1 }] }),
    );
    assert!(text.contains(why), "{text}");
    assert_eq!(desk.jobs(), 0);
}

#[test]
fn another_machine_is_refused() {
    let desk = Desk::new(MAT);
    let id = desk.put("Rocket", 20.0, 20.0);
    let file = {
        let s = desk.lock();
        s.machines.file_output(&s.profiles).unwrap().clone()
    };
    desk.lock().has_ui = true;
    let to =
        |machine: &str| json!({ "entries": [{ "id": id, "count": 1 }], "machine_id": machine });
    let text = desk.fails("cut_list.cut_together", to(&file.id.0));
    assert!(
        text.contains("Kitchen") && text.contains(&file.name),
        "{text}"
    );
    let text = desk.fails("cut_list.cut_together", to("nobody"));
    assert!(text.contains("machines.list"), "{text}");
    assert_eq!(desk.jobs(), 0);
    desk.agent("cut_list.cut_together", to(&desk.kitchen.0));
}

/// The advice of the refusal works: an entry is a copy, so the answer has to
/// go into the project, and the design on the list again.
#[test]
fn an_open_mirror_question_is_refused() {
    let desk = Desk::new(MAT);
    desk.lock().has_ui = true;
    run(
        &mut desk.lock(),
        "job.set_material",
        json!({ "id": IRON_ON }),
    );
    desk.values();
    let id = desk.put("Rocket", 20.0, 20.0);
    let cut = |id: &str| json!({ "entries": [{ "id": id, "count": 2 }] });
    let text = desk.fails("cut_list.cut_together", cut(&id));
    for part in ["Rocket", &id, "job.set_mirror", "cut_list.add"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let got = desk.agent("cut_list.get", json!({}));
    let why = got["entries"][0]["cannot_cut"].as_str().unwrap();
    assert!(why.contains("job.set_mirror"), "{got}");
    assert_eq!(desk.jobs(), 0);

    desk.agent("job.set_mirror", json!({ "mirror": "layout" }));
    let still = desk.fails("cut_list.cut_together", cut(&id));
    assert_eq!(still, text, "the project alone changes nothing");
    let again = desk.agent("cut_list.add", json!({ "name": "Rocket" }));
    assert_eq!(again["mirror"], "layout");
    assert_eq!(again["cannot_cut"], Value::Null, "{again}");
    desk.agent("cut_list.remove", json!({ "id": id }));
    desk.agent("cut_list.cut_together", cut(again["id"].as_str().unwrap()));
    assert_eq!(desk.jobs(), 1);
}

#[test]
fn what_does_not_fit_is_said() {
    let desk = Desk::new(MAT);
    desk.lock().has_ui = true;
    // Six fit on the mat.
    let rocket = desk.put("Rocket", 140.0, 90.0);
    let huge = desk.put("Huge", 400.0, 400.0);
    let made = desk.agent(
        "cut_list.cut_together",
        json!({ "entries": [{ "id": rocket, "count": 8 }, { "id": huge, "count": 2 }] }),
    );
    assert_eq!(
        made["placed"],
        json!([{ "id": rocket, "name": "Rocket", "count": 6 }]),
        "{made}"
    );
    let left = made["left"].as_array().unwrap();
    assert_eq!(left.len(), 2, "{made}");
    assert_eq!(
        left[0],
        json!({ "id": rocket, "name": "Rocket", "count": 2, "too_large": null })
    );
    assert_eq!(
        (&left[1]["id"], &left[1]["count"]),
        (&json!(huge), &json!(2))
    );
    let why = left[1]["too_large"].as_str().unwrap();
    assert!(why.starts_with("Huge is too large: 400 x 400 mm"), "{why}");
    assert_eq!(desk.entry(&rocket).left, None, "the person's row stays");

    let jobs = desk.jobs();
    let text = desk.fails(
        "cut_list.cut_together",
        json!({ "entries": [{ "id": huge, "count": 2 }] }),
    );
    assert!(text.contains(NOTHING_FITS) && text.contains(why), "{text}");
    assert_eq!(desk.jobs(), jobs);
}

#[test]
fn turning_is_as_the_call_says() {
    let desk = Desk::new("mat-12x24");
    desk.lock().has_ui = true;
    // Room for it only when it is turned.
    let long = desk.put("Long", 500.0, 40.0);
    let cut = |more: Value| {
        let mut p = json!({ "entries": [{ "id": long, "count": 1 }] });
        let all = p.as_object_mut().unwrap();
        all.extend(more.as_object().unwrap().clone());
        p
    };
    let made = desk.agent("cut_list.cut_together", cut(json!({})));
    assert_eq!(made["placed"][0]["count"], 1, "turning is on");
    let text = desk.fails(
        "cut_list.cut_together",
        cut(json!({ "allow_turning": false })),
    );
    assert!(
        text.contains(NOTHING_FITS) && text.contains("allow_turning"),
        "{text}"
    );
}

/// A job that cannot be planned is an error with its reason, not a job.
#[test]
fn a_job_that_cannot_be_planned_is_an_error() {
    let desk = Desk::new(MAT);
    desk.lock().has_ui = true;
    let own = "own-sparkle-0001";
    let no_start = |t: String| t.split("[[start]]").next().unwrap().to_string();
    own_type(desk.d.config.path(), VINYL, own, "Sparkle", no_start);
    desk.lock().reload_materials();
    run(&mut desk.lock(), "job.set_material", json!({ "id": own }));
    run(
        &mut desk.lock(),
        "job.set_overrides",
        json!({ "clear": true }),
    );
    let id = desk.put("Rocket", 20.0, 20.0);
    let text = desk.fails(
        "cut_list.cut_together",
        json!({ "entries": [{ "id": id, "count": 2 }] }),
    );
    assert!(text.contains(NO_DATA), "{text}");
    assert_eq!(desk.jobs(), 0);
}

#[test]
fn the_warnings_of_the_sheet_are_in_the_answer() {
    let desk = Desk::new(MAT);
    desk.lock().has_ui = true;
    desk.draw(20.0, 20.0);
    let taken = {
        let s = desk.lock();
        take::snapshot(&s, s.doc().id(), None, Some(&desk.kitchen.0)).unwrap()
    };
    let (mut entry, mut design, picture) = taken.finish().unwrap();
    entry.name = "Rocket".into();
    design.objects[0].local_bounds.x1 += 3.0;
    let id = entry.id.0.clone();
    desk.lock().cut_list.add(entry, &design, &picture).unwrap();
    let made = desk.agent(
        "cut_list.cut_together",
        json!({ "entries": [{ "id": id, "count": 2 }] }),
    );
    let says = "Rocket: r looks different on this computer (missing fonts?)";
    assert_eq!(made["warnings"], json!([says]), "{made}");
}

#[test]
fn the_preferences_stay() {
    let desk = Desk::new(ROLL);
    let text = "allow_agent_cuts = true\ncut_list_gap_mm = 7.0\ncut_list_turn = true\n";
    desk.preferences(text);
    let loaded = Preferences::load(desk.d.config.path());
    assert_eq!(loaded.cut_list_gap(), 7.0);
    desk.lock().prefs = loaded.clone();
    let id = desk.put("Rocket", 40.0, 20.0);
    // The gap of the call is the one that counts: two pieces side by side.
    let width = |gap: Value| {
        let mut p = json!({ "entries": [{ "id": id, "count": 2 }], "allow_turning": false });
        if gap != "none" {
            p["gap_mm"] = gap;
        }
        let made = desk.agent("cut_list.cut_together", p);
        let size = made["used_mm"].clone();
        let job = json!({ "id": made["job_id"] });
        desk.agent("jobs.cancel", job);
        size
    };
    assert_eq!(width(json!("none")), json!([85.0, 20.0]), "5 mm");
    assert_eq!(width(Value::Null), json!([85.0, 20.0]), "null is none");
    assert_eq!(width(json!(30)), json!([110.0, 20.0]));
    assert_eq!(width(json!(0)), json!([80.0, 20.0]));
    assert_eq!(desk.lock().prefs, loaded);
    let path = desk.d.config.path().join("preferences.toml");
    assert_eq!(std::fs::read_to_string(path).unwrap(), text);
    // Without one it is the distance between objects of the settings.
    desk.lock().prefs.object_distance_mm = 20.0;
    assert_eq!(width(Value::Null), json!([100.0, 20.0]), "20 mm");
    assert_eq!(width(json!(0)), json!([80.0, 20.0]));
}

/// The slow part of each command runs without the session lock.
#[test]
fn nothing_slow_runs_under_the_session_lock() {
    let desk = Arc::new(Desk::new(MAT));
    desk.lock().has_ui = true;
    let id = desk.put("Rocket", 20.0, 20.0);
    let free = Arc::new(AtomicUsize::new(0));
    let (at, seen) = (Arc::downgrade(&desk), Arc::clone(&free));
    desk.lock().unlocked_hook = Some(UnlockedHook(Arc::new(move |id: &str| {
        let desk = at.upgrade().unwrap();
        if id.starts_with("cut_list.") && desk.s.try_lock().is_ok() {
            seen.fetch_add(1, Ordering::SeqCst);
        }
    })));
    for (i, (command, params)) in [
        ("cut_list.get", json!({})),
        ("cut_list.add", json!({})),
        ("cut_list.set", json!({ "id": id, "count": 2 })),
        (
            "cut_list.cut_together",
            json!({ "entries": [{ "id": id, "count": 2 }] }),
        ),
        ("cut_list.remove", json!({ "id": id })),
    ]
    .into_iter()
    .enumerate()
    {
        assert!(unlocked::may_run_unlocked(command), "{command}");
        desk.agent(command, params);
        assert_eq!(free.load(Ordering::SeqCst), i + 1, "{command}");
    }
    desk.lock().unlocked_hook = None;
}

/// [`Session::execute`] does the same, and leaves the session whole.
#[test]
fn the_commands_work_under_the_session_lock_too() {
    let desk = Desk::new(MAT);
    desk.draw(20.0, 20.0);
    let mut s = desk.lock();
    s.has_ui = true;
    let doc = s.doc().id();
    let mut agent = |id: &str, params: Value| s.execute(id, params, Origin::Agent).unwrap();
    let id = agent("cut_list.add", json!({ "name": "Rocket" }))["id"].clone();
    agent("cut_list.set", json!({ "id": id, "count": 4 }));
    let got = agent("cut_list.get", json!({}));
    assert_eq!(got["entries"][0]["count"], 4);
    let made = agent(
        "cut_list.cut_together",
        json!({ "entries": [{ "id": id, "count": 4 }] }),
    );
    assert_eq!(made["placed"][0]["count"], 4);
    agent("cut_list.remove", json!({ "id": id }));
    assert_eq!((s.doc().id(), s.jobs.jobs().len()), (doc, 1));
    assert!(s.cut_list.entries().is_empty());
    drop(s);
    // The gate of the list is the same one as before and is free.
    desk.put("Fox", 20.0, 20.0);
}

#[test]
fn the_descriptions_say_what_matters() {
    let of = |id: &str| registry::get(id).unwrap().description();
    for (id, parts) in [
        ("cut_list.get", &["cannot_cut", "left"][..]),
        ("cut_list.add", &["copy", "Nothing is cut", "200"]),
        ("cut_list.set", &["cut_list.get"]),
        ("cut_list.remove", &["for good"]),
        (
            "cut_list.cut_together",
            &[
                "Allow agents to start jobs",
                "placed",
                "too_large",
                "job.set_mirror",
                "never change",
            ],
        ),
    ] {
        for part in parts {
            assert!(of(id).contains(part), "{id}: {part}");
        }
        let schema = registry::get(id).unwrap().params_schema();
        let schema = serde_json::to_value(schema).unwrap().to_string();
        for text in [of(id), &schema] {
            assert!(!text.contains('\u{2014}'), "{id}: an em-dash");
            assert!(!text.contains("null, expected"), "{id}");
        }
    }
}

// ------------------------------------------------- while a call packs

impl Desk {
    /// Runs `then` once, when an agent's cut is at `step`: "cut_list.cut_together"
    /// before the designs are read, "job.send" before the job is planned.
    fn when(self: &Arc<Self>, step: &'static str, then: impl Fn(&Desk) + Send + Sync + 'static) {
        let (at, times) = (Arc::downgrade(self), AtomicUsize::new(0));
        self.lock().unlocked_hook = Some(UnlockedHook(Arc::new(move |id: &str| {
            if id == step && times.fetch_add(1, Ordering::SeqCst) == 0 {
                then(&at.upgrade().unwrap());
            }
        })));
    }

    fn cut(&self, id: &str, count: u32) -> Value {
        json!({ "entries": [{ "id": id, "count": count }] })
    }
}

const STEPS: [&str; 2] = ["cut_list.cut_together", "job.send"];

/// The person takes a design off the list while an agent's call packs it.
#[test]
fn a_design_removed_meanwhile_is_not_cut() {
    for step in STEPS {
        let desk = Arc::new(Desk::new(MAT));
        desk.lock().has_ui = true;
        let rocket = desk.put("Rocket", 20.0, 20.0);
        let fox = desk.put("Fox", 20.0, 20.0);
        let gone = EntryId(fox.clone());
        desk.when(step, move |desk| {
            flatcraft_engine::cut_list::remove(&desk.s, &gone).unwrap();
        });
        let both = json!({ "entries": [{ "id": rocket, "count": 1 }, { "id": fox, "count": 1 }] });
        let made = desk.try_agent("cut_list.cut_together", both);
        assert_eq!(desk.jobs(), 0, "{step}: {made:?}");
        let text = made.unwrap_err().to_string();
        for part in ["Fox", &fox, "changed", "try again"] {
            assert!(text.contains(part), "{step}, {part}: {text}");
        }
        assert!(!text.contains("Rocket"), "{step}: {text}");
    }
}

/// The person cuts the same design from the window while an agent's call
/// packs it: once is enough.
#[test]
fn a_design_the_person_cuts_meanwhile_is_not_cut_again() {
    for step in STEPS {
        let desk = Arc::new(Desk::new(MAT));
        desk.lock().has_ui = true;
        let id = desk.put("Rocket", 20.0, 20.0);
        // An older job of the person does not count.
        let cut = desk.cut(&id, 1);
        let by_person = move |desk: &Desk| {
            let r = unlocked::execute(&desk.s, STEPS[0], cut.clone(), Origin::User);
            r.unwrap()
        };
        by_person(&desk);
        desk.agent("cut_list.cut_together", desk.cut(&id, 1));
        assert_eq!(desk.jobs(), 2, "{step}");

        let again = by_person.clone();
        desk.when(step, move |desk| drop(again(desk)));
        let made = desk.try_agent("cut_list.cut_together", desk.cut(&id, 1));
        assert_eq!(desk.jobs(), 3, "{step}: {made:?}");
        let text = made.unwrap_err().to_string();
        for part in ["Rocket", &id, "was just sent from the window", "jobs.list"] {
            assert!(text.contains(part), "{step}, {part}: {text}");
        }

        // One the person cancelled again cuts nothing.
        let again = by_person.clone();
        desk.when(step, move |desk| {
            let job = JobId(again(desk)["job_id"].as_u64().unwrap());
            let jobs = Arc::clone(&desk.lock().jobs);
            jobs.cancel(job);
            jobs.wait_finished(job).unwrap();
        });
        desk.agent("cut_list.cut_together", desk.cut(&id, 1));
        assert_eq!(desk.jobs(), 5, "{step}");
    }
}

/// The listeners of the runner may take the session lock, so the thread that
/// queues the job does not hold it when it calls them.
#[test]
fn the_listeners_are_told_without_the_session_lock() {
    let desk = Arc::new(Desk::new(MAT));
    desk.lock().has_ui = true;
    let id = desk.put("Rocket", 20.0, 20.0);
    let me = std::thread::current().id();
    let free: Arc<Mutex<Vec<bool>>> = Arc::default();
    let (at, seen) = (Arc::downgrade(&desk), Arc::clone(&free));
    let jobs = Arc::clone(&desk.lock().jobs);
    jobs.on_change(Box::new(move || {
        // Other threads may meet the lock while someone else has it.
        if std::thread::current().id() == me {
            let desk = at.upgrade().unwrap();
            seen.lock().unwrap().push(desk.s.try_lock().is_ok());
        }
    }));
    desk.agent("cut_list.cut_together", desk.cut(&id, 1));
    assert_eq!(*free.lock().unwrap(), [true]);
}

/// The reply of a machine that writes files says when the cut log could not
/// be written, but not where FlatCraft keeps it.
#[test]
fn a_cut_log_that_cannot_be_written_names_no_folder() {
    let desk = Desk::with(MAT, |_| {});
    let config = desk.d.config.path().to_path_buf();
    {
        let mut s = desk.lock();
        let out = desk.d.out.path().to_path_buf();
        s.machines = flatcraft_engine::machines::Machines::seeded(Some(out));
        s.machines.save(&config).unwrap();
        let file = s.machines.file_output(&s.profiles).unwrap().clone();
        run(&mut s, "job.set_plotter", json!({ "id": file.profile_id }));
    }
    let id = desk.put("Rocket", 20.0, 20.0);
    let log = config.join(cutlog::FILE);
    let _ = std::fs::remove_file(&log);
    std::fs::create_dir(&log).unwrap();
    for (command, params) in [
        ("cut_list.cut_together", desk.cut(&id, 1)),
        ("job.send", json!({})),
    ] {
        let reply = desk.agent(command, params);
        assert_eq!(reply["state"], "done", "{command}: {reply}");
        let text = reply["cut_log_error"].as_str().unwrap();
        assert!(text.contains("cut log"), "{command}: {text}");
        for folder in [&config, &config.canonicalize().unwrap()] {
            let folder = folder.to_str().unwrap();
            assert!(!reply.to_string().contains(folder), "{command}: {reply}");
        }
    }
}

/// The machine or a value changes after the call looked at them.
#[test]
fn settings_that_change_meanwhile_are_refused() {
    let desk = Arc::new(Desk::new(MAT));
    desk.lock().has_ui = true;
    let config = desk.d.config.path().to_path_buf();
    let plotters = config.join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let preset = format!(
        "id = \"stretched\"\nname = \"stretched\"\ninherits = \"{CAMEO}\"\nscale_y = 1.05\n"
    );
    std::fs::write(plotters.join("stretched.toml"), preset).unwrap();
    let own = "own-sparkle-0001";
    own_type(&config, VINYL, own, "Sparkle", |t| t);
    {
        let mut s = desk.lock();
        s.profiles.reload().unwrap();
        s.reload_materials();
        run(&mut s, "job.set_material", json!({ "id": own }));
        run(&mut s, "job.set_overrides", json!({ "clear": true }));
    }
    let id = desk.put("Rocket", 20.0, 20.0);
    let refused = |what: &str| {
        let made = desk.try_agent("cut_list.cut_together", desk.cut(&id, 1));
        assert_eq!(desk.jobs(), 0, "{what}: {made:?}");
        let text = made.unwrap_err().to_string();
        assert!(text.contains("changed while"), "{what}: {text}");
    };

    let force = |more: u32| {
        move |t: String| {
            let lines = t.lines().map(|l| match l.strip_prefix("force = ") {
                Some(n) => format!("force = {}", n.trim().parse::<u32>().unwrap() + more),
                None => l.to_string(),
            });
            lines.collect::<Vec<_>>().join("\n")
        }
    };
    desk.when(STEPS[0], move |desk| {
        own_type(desk.d.config.path(), VINYL, own, "Sparkle", force(3));
        desk.lock().reload_materials();
    });
    refused("a value");

    desk.when(STEPS[0], |desk| {
        let mut s = desk.lock();
        s.machines.put_profile(&desk.kitchen, "stretched");
        s.machines.save(desk.d.config.path()).unwrap();
    });
    refused("the preset of the machine");

    desk.when(STEPS[0], |desk| {
        let mut s = desk.lock();
        s.machines.list.retain(|m| m.id != desk.kitchen);
        s.machines.save(desk.d.config.path()).unwrap();
    });
    let made = desk.try_agent("cut_list.cut_together", desk.cut(&id, 1));
    assert_eq!(desk.jobs(), 0, "{made:?}");
    let text = made.unwrap_err().to_string();
    assert!(text.contains("machines.list"), "the machine: {text}");
}

/// The texts an agent gets name no folder of FlatCraft's own.
#[test]
fn no_error_names_the_config_folder() {
    let desk = Desk::with(MAT, |_| {});
    let id = desk.put("Rocket", 20.0, 20.0);
    let config = desk.d.config.path().to_path_buf();
    let whole = config.canonicalize().unwrap();
    let mut wrong = Vec::new();
    let mut check = |what: &str, desk: &Desk, calls: &[(&str, Value)]| {
        for (command, params) in calls {
            for locked in [false, true] {
                let r = match locked {
                    false => desk.try_agent(command, params.clone()),
                    true => desk.lock().execute(command, params.clone(), Origin::Agent),
                };
                let text = match r {
                    Ok(v) => format!("worked: {v}"),
                    Err(e) => e.to_string(),
                };
                let named = [&config, &whole].map(|p| text.contains(p.to_str().unwrap()));
                if named.contains(&true) || text.starts_with("worked") {
                    wrong.push(format!("{what}, {command} ({locked}): {text}"));
                }
            }
        }
    };

    // An agent may not write into this folder.
    let inside = config.join("out");
    std::fs::create_dir_all(&inside).unwrap();
    let file = {
        let mut s = desk.lock();
        s.machines = flatcraft_engine::machines::Machines::seeded(Some(inside.clone()));
        s.machines.save(&config).unwrap();
        let file = s.machines.file_output(&s.profiles).unwrap().clone();
        run(&mut s, "job.set_plotter", json!({ "id": file.profile_id }));
        file.id
    };
    let on_file = desk.put("File", 20.0, 20.0);
    assert_eq!(desk.entry(&on_file).machine, Some(file));
    let cut = desk.cut(&on_file, 1);
    let calls = [("cut_list.cut_together", cut.clone())];
    check("a machine's folder", &desk, &calls);
    let text = desk.fails("cut_list.cut_together", cut);
    assert!(text.contains("agents may not write"), "{text}");
    assert_eq!(desk.jobs(), 0);
    assert_eq!(std::fs::read_dir(&inside).unwrap().count(), 0);

    // The folder of the list is something else.
    let list = config.join("cut-list");
    let away = config.join("away");
    std::fs::rename(&list, &away).unwrap();
    let calls = [
        ("cut_list.add", json!({})),
        ("cut_list.set", json!({ "id": id, "count": 2 })),
        ("cut_list.remove", json!({ "id": id })),
        ("cut_list.cut_together", desk.cut(&id, 1)),
    ];
    std::fs::write(&list, "no folder").unwrap();
    check("a file", &desk, &calls);
    #[cfg(unix)]
    {
        std::fs::remove_file(&list).unwrap();
        std::os::unix::fs::symlink(&away, &list).unwrap();
        check("a link", &desk, &calls[..2]);
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // What went wrong is still said.
    #[cfg(unix)]
    {
        let text = desk.fails("cut_list.add", json!({}));
        let says = "the folder cut-list is a link to another place";
        assert!(text.contains(says), "{text}");
    }
}

#[test]
fn a_call_without_an_answer_is_looked_up_first() {
    let text = registry::get("cut_list.cut_together")
        .unwrap()
        .description();
    let says =
        "When you got no answer, look at jobs.list before you call again: the job may be there.";
    assert!(text.contains(says), "{text}");
}

/// Another FlatCraft process on the same folder changes the list: the next
/// command knows it.
#[test]
fn a_change_of_another_process_counts_at_once() {
    let desk = Desk::new(MAT);
    desk.lock().has_ui = true;
    let (rocket, fox) = (desk.put("Rocket", 20.0, 20.0), desk.put("Fox", 20.0, 20.0));
    // The helper writes machines of its own.
    let machines = desk.d.config.path().join("machines.toml");
    let kept = std::fs::read(&machines).unwrap();
    let other = Mutex::new(crate::common::session(&desk.d));
    std::fs::write(&machines, kept).unwrap();
    let id = EntryId(rocket.clone());
    flatcraft_engine::cut_list::set(&other, &id, Some("Comet".into()), Some(6)).unwrap();
    let got = desk.agent("cut_list.get", json!({}));
    let entries = got["entries"].as_array().unwrap();
    let entry = entries.iter().find(|e| e["id"] == json!(rocket)).unwrap();
    assert_eq!(
        (&entry["name"], &entry["count"]),
        (&json!("Comet"), &json!(6))
    );
    assert_eq!(entry["warning"], Value::Null);

    flatcraft_engine::cut_list::remove(&other, &id).unwrap();
    let text = desk.fails("cut_list.cut_together", desk.cut(&rocket, 1));
    assert!(text.contains(&rocket), "{text}");
    assert_eq!(desk.jobs(), 0);
    desk.agent("cut_list.cut_together", desk.cut(&fox, 1));
    assert_eq!(desk.jobs(), 1);
}

/// A file that goes while the sheet is packed: the session still has the
/// design, and it is not cut.
#[test]
fn a_file_that_goes_meanwhile_is_not_cut() {
    for step in STEPS {
        let desk = Arc::new(Desk::new(MAT));
        desk.lock().has_ui = true;
        let id = desk.put("Rocket", 20.0, 20.0);
        let file = format!("cut-list/{id}.fccut");
        desk.when(step, move |desk| {
            std::fs::remove_file(desk.d.config.path().join(&file)).unwrap();
        });
        let text = desk.fails("cut_list.cut_together", desk.cut(&id, 1));
        assert!(text.contains("Rocket"), "{step}: {text}");
        assert_eq!(desk.jobs(), 0, "{step}");
    }
}

/// An agent without a window hears of a crash too, and changes nothing.
#[test]
fn an_agent_is_told_of_a_crash() {
    let desk = Desk::new(MAT);
    let id = desk.put("Rocket", 20.0, 20.0);
    let change = |e: &mut Entry| {
        (e.count, e.left) = (8, Some(2));
        let run = "gone".to_string();
        e.out = vec![flatcraft_engine::cut_list::out::Out { run, pieces: 6 }];
    };
    flatcraft_engine::cut_list::change(&desk.s, &EntryId(id.clone()), change).unwrap();
    let got = desk.agent("cut_list.get", json!({}));
    let entry = &got["entries"][0];
    assert_eq!(
        entry["warning"],
        json!(flatcraft_engine::cut_list::out::CLOSED)
    );
    assert_eq!(entry["left"], Value::Null);
    assert_eq!(desk.entry(&id).left, Some(2));
}
