//! Agents and the earlier cuts of a sheet: `earlier.get` reads them, and
//! `around` goes around some of them in one call. The ticks are the person's.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use flatcraft_engine::earlier::around::UNREAD;
use flatcraft_engine::earlier::{self, Look, ON_A_ROLL};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::outlines;
use flatcraft_engine::session::{CommandError, Origin, UnlockedHook};
use flatcraft_engine::unlocked;
use flatcraft_path::ToolpathKind;
use kurbo::Rect;
use serde_json::{Value, json};

use crate::cut_list_sheet::Shop;
use crate::earlier::{MAT, ROLL, cut, key, now, on, pick, set_material, values};
use crate::earlier_bridges::steered;
use crate::earlier_place::{SLACK, agent, at, bounds, fresh, near_ids, nearest, off_lock};

const PAPER: &str = "copy-paper";
const PLACING: [&str; 2] = ["arrange.auto", "object.place_beside"];

/// An empty design where each of `boxes` was cut by a job of its own; their
/// ids. It is off, and nothing is ticked.
fn after<const N: usize>(boxes: [[f64; 4]; N]) -> (Shop, [String; N]) {
    let mut shop = Shop::new(MAT);
    let ends = crate::stored_jobs::Ends::default();
    shop.s.use_transports(Box::new(ends));
    values(&mut shop, 1);
    let ids = boxes.map(|b| job(&mut shop, b));
    fresh(&mut shop);
    shop.s.has_ui = true;
    (shop, ids)
}

/// Cuts a job with the rectangle `b` alone.
fn job(shop: &mut Shop, b: [f64; 4]) -> String {
    let r = shop.rect("earlier", b);
    let id = cut(&mut shop.s);
    shop.run("object.delete", json!({ "ids": [r] }));
    id
}

fn try_agent(shop: &mut Shop, id: &str, params: Value) -> Result<Value, CommandError> {
    off_lock(shop, |s| unlocked::execute(s, id, params, Origin::Agent))
}

#[track_caller]
fn refusal(shop: &mut Shop, id: &str, params: Value) -> String {
    match try_agent(shop, id, params) {
        Err(e) => e.to_string(),
        Ok(done) => panic!("{id} was not refused: {done}"),
    }
}

/// Where the jobs `ids` cut, ticked or not.
fn cuts(shop: &Shop, ids: &[&String]) -> Vec<Rect> {
    let ids: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
    Look::of(&shop.s).unwrap().ghosts_of(&ids).boxes
}

/// The file with all that is remembered of the machines.
fn remembered(shop: &Shop) -> Vec<u8> {
    std::fs::read(shop.d.config.path().join("machines.toml")).unwrap()
}

fn ids_of(list: &Value) -> Vec<&str> {
    let list = list.as_array().unwrap().iter();
    list.map(|j| j["id"].as_str().unwrap()).collect()
}

// ------------------------------------------------------------------ earlier.get

#[test]
fn an_agent_reads_what_was_cut() {
    let (mut shop, [a, b, c]) = after([
        [6.0, 6.0, 60.0, 40.0],
        [100.0, 6.0, 20.0, 20.0],
        [150.0, 6.0, 20.0, 20.0],
    ]);
    let config = shop.d.config.path().to_path_buf();
    std::fs::remove_file(outlines::path(&config, &b).unwrap()).unwrap();
    let before = remembered(&shop);

    // Off, and the jobs are there to name.
    let told = agent(&mut shop, "earlier.get", json!({}));
    assert_eq!(told["on"], false, "{told}");
    assert_eq!(told["sheets"][0]["ticked"], json!([]), "{told}");
    assert_eq!(ids_of(&told["sheets"][0]["jobs"]), [&c, &b, &a]);
    assert_eq!(remembered(&shop), before);

    on(&mut shop.s);
    let sheet = key(&shop.s);
    earlier::set_distance(&mut shop.s, &sheet, 7.5).unwrap();
    pick(&mut shop.s, &sheet, std::slice::from_ref(&a));
    let before = remembered(&shop);
    let told = agent(&mut shop, "earlier.get", json!({}));
    assert_eq!(told["machine"], "Kitchen", "{told}");
    assert_eq!(told["machine_id"], json!(shop.kitchen), "{told}");
    assert_eq!(told["mat_id"], MAT, "{told}");
    assert!(told["mat"].as_str().unwrap().contains("12"), "{told}");
    assert_eq!(told["on"], true, "{told}");
    assert_eq!(told["distance_mm"], 7.5, "{told}");
    assert_eq!(told["cannot"], Value::Null, "{told}");
    assert_eq!(told["sheets"].as_array().unwrap().len(), 1, "{told}");
    let of = &told["sheets"][0];
    assert_eq!(of["material_id"], "adhesive-vinyl-permanent", "{told}");
    assert!(of["material"].as_str().unwrap().contains("inyl"), "{told}");
    assert_eq!(of["material_colour"], Value::Null, "{told}");
    assert_eq!(of["ticked"], json!([a]), "{told}");
    let first = &of["jobs"][2];
    let entry = shop.s.cut_log().get(&a).unwrap().clone();
    assert_eq!(first["name"], json!(entry.document), "{told}");
    assert_eq!(first["date"], json!(entry.date), "{told}");
    assert_eq!(first["ended"], "done", "{told}");
    assert_eq!(first["outline"], true, "{told}");
    assert_eq!(first["why"], Value::Null, "{told}");
    let size: [f64; 2] = serde_json::from_value(first["size_mm"].clone()).unwrap();
    assert!((size[0] - 60.0).abs() < 1.0 && (size[1] - 40.0).abs() < 1.0);
    let lost = &of["jobs"][1];
    assert_eq!(lost["outline"], false, "{told}");
    assert!(lost["why"].as_str().unwrap().contains("no outline"));
    assert_eq!(lost["size_mm"], Value::Null, "{told}");
    // Nothing of where files are.
    let folder = config.display().to_string();
    assert!(!told.to_string().contains(&folder), "{told}");
    assert!(!told.to_string().contains(".fcoutline"), "{told}");
    assert_eq!(remembered(&shop), before);

    // A design of the cut list may be for another sheet.
    fresh(&mut shop);
    set_material(&mut shop, PAPER);
    shop.rect("card", [10.0, 10.0, 20.0, 20.0]);
    let card = shop.pick("Card", 1).entry.id.0;
    fresh(&mut shop);
    let told = agent(&mut shop, "earlier.get", json!({ "cut_list_id": card }));
    assert_eq!(told["sheets"][0]["material_id"], PAPER, "{told}");
    assert_eq!(told["sheets"][0]["jobs"], json!([]), "{told}");
    let why = refusal(&mut shop, "earlier.get", json!({ "cut_list_id": "x" }));
    assert!(why.contains("cut_list.get names them"), "{why}");

    // No sheet to ask about.
    shop.run("job.set_media", json!({ "id": ROLL }));
    let told = agent(&mut shop, "earlier.get", json!({}));
    assert_eq!(told["cannot"], ON_A_ROLL, "{told}");
    assert_eq!(told["sheets"], json!([]), "{told}");
}

// ----------------------------------------------------------------------- around

/// It works while it is off, and the next call does not know of it.
#[test]
fn around_counts_for_one_call() {
    for id in PLACING {
        let (mut shop, [a, b]) = after([[6.0, 6.0, 60.0, 60.0], [100.0, 6.0, 60.0, 60.0]]);
        let before = remembered(&shop);
        let r = shop.rect("r", [20.0, 20.0, 20.0, 20.0]);
        let put_back = json!({ "ids": [r], "x_mm": 20.0, "y_mm": 20.0 });

        let done = agent(&mut shop, id, json!({ "ids": [r], "around": [a, b] }));
        assert!(nearest(&cuts(&shop, &[&a, &b]), at(&shop.s, r)) >= 5.0 - SLACK);
        // It says what it went around.
        let around = &done["around"];
        assert_eq!(ids_of(&around["jobs"]), [&a, &b], "{id}: {done}");
        assert!(around["jobs"][0]["name"].is_string(), "{id}: {done}");
        assert_eq!(around["distance_mm"], 5.0, "{id}: {done}");
        assert_eq!(around["too_near"], json!([]), "{id}: {done}");
        assert_eq!(around["warnings"], json!([]), "{id}: {done}");
        assert_eq!(done["earlier_cuts"], Value::Null, "{id}: {done}");

        // One of them alone.
        shop.run("object.move", put_back.clone());
        agent(&mut shop, id, json!({ "ids": [r], "around": [a] }));
        assert!(nearest(&cuts(&shop, &[&a]), at(&shop.s, r)) >= 5.0 - SLACK);

        // Nothing is left of it, in the session as in the file.
        shop.run("object.move", put_back);
        let done = agent(&mut shop, id, json!({ "ids": [r] }));
        assert_eq!(done["around"], Value::Null, "{id}: {done}");
        assert!(nearest(&cuts(&shop, &[&a]), at(&shop.s, r)) < 0.0, "{id}");
        assert!(!now(&shop.s).on && now(&shop.s).jobs.is_empty());
        assert_eq!(remembered(&shop), before, "{id}");
    }
}

/// The distance is the one the person set.
#[test]
fn around_keeps_the_distance_of_the_machine() {
    let (mut shop, [a]) = after([[6.0, 6.0, 60.0, 60.0]]);
    let sheet = key(&shop.s);
    earlier::set_distance(&mut shop.s, &sheet, 12.0).unwrap();
    let r = shop.rect("r", [20.0, 20.0, 20.0, 20.0]);
    let done = agent(
        &mut shop,
        "arrange.auto",
        json!({ "ids": [r], "around": [a] }),
    );
    assert_eq!(done["around"]["distance_mm"], 12.0, "{done}");
    let gap = nearest(&cuts(&shop, &[&a]), at(&shop.s, r));
    assert!((gap - 12.0).abs() < SLACK, "{gap}");
}

/// What does not fit beside them is named, and stays.
#[test]
fn what_does_not_fit_around_is_named() {
    let (mut shop, [a]) = after([[6.0, 6.0, 285.0, 270.0]]);
    let r = shop.rect("r", [20.0, 20.0, 40.0, 40.0]);
    let all = json!({ "ids": [r], "around": [a] });
    let done = agent(&mut shop, "arrange.auto", all.clone());
    assert_eq!(done["did_not_fit"], json!([r]), "{done}");
    assert_eq!(done["around"]["too_near"], json!([r]), "{done}");
    let said = done["around"]["warnings"].to_string();
    assert!(said.contains("too_near lie on an earlier cut"), "{done}");
    let why = refusal(&mut shop, "object.place_beside", all);
    assert!(why.contains("no free spot"), "{why}");
}

/// Weeding lines reach further than the object that is arranged.
#[test]
fn weeding_over_a_named_cut_is_said() {
    let (mut shop, [a]) = after([[60.0, 6.0, 10.0, 10.0]]);
    shop.rect("left", [6.0, 6.0, 10.0, 10.0]);
    let r = shop.rect("r", [200.0, 6.0, 10.0, 10.0]);
    shop.weed(json!({ "box": true, "margin_mm": 4.0, "lines": "horizontal", "spacing_mm": 5.0 }));
    let done = agent(
        &mut shop,
        "object.place_beside",
        json!({ "ids": [r], "around": [a] }),
    );
    let said = done["around"]["warnings"].to_string();
    assert!(said.contains("weeding lines"), "{done}");
}

#[test]
fn cut_together_goes_around_what_is_named() {
    let (mut shop, [a, b]) = after([[6.0, 6.0, 285.0, 180.0], [6.0, 200.0, 20.0, 20.0]]);
    shop.rect("p", [120.0, 220.0, 80.0, 70.0]);
    let rocket = shop.pick("Rocket", 9).entry.id.0;
    let before = remembered(&shop);
    let cut = |shop: &mut Shop, around: Value| {
        let mut params = json!({ "entries": [{ "id": rocket, "count": 9 }] });
        if !around.is_null() {
            params["around"] = around;
        }
        let made = agent(shop, "cut_list.cut_together", params);
        let id = JobId(made["job_id"].as_u64().unwrap());
        shop.s.jobs.cancel(id);
        let job = shop.s.jobs.frozen(id).unwrap();
        let lines = job.steps[0].toolpaths().unwrap().0;
        (made, lines.iter().map(bounds).collect::<Vec<_>>())
    };
    let (made, lines) = cut(&mut shop, json!([a]));
    let named = cuts(&shop, &[&a]);
    for line in lines {
        assert!(nearest(&named, line) >= 5.0 - SLACK, "{line:?}");
    }
    assert_eq!(made["placed"][0]["count"], 3, "{made}");
    assert_eq!(made["left"][0]["count"], 6, "{made}");
    assert_eq!(ids_of(&made["around"]["jobs"]), [&a], "{made}");
    assert_eq!(made["around"]["distance_mm"], 5.0, "{made}");

    // Nothing is named, so nothing is in the way.
    for nothing in [json!([]), Value::Null] {
        let (made, _) = cut(&mut shop, nothing);
        assert_eq!(made["placed"][0]["count"], 9, "{made}");
    }
    assert_eq!(remembered(&shop), before);

    // Nothing fits.
    let big = shop.rect("big", [6.0, 6.0, 200.0, 200.0]);
    let tree = shop.pick("Tree", 1).entry.id.0;
    shop.run("object.delete", json!({ "ids": [big] }));
    let params = json!({ "entries": [{ "id": tree, "count": 1 }], "around": [a, b] });
    let why = refusal(&mut shop, "cut_list.cut_together", params);
    assert!(why.contains("no room next to the earlier cuts"), "{why}");
}

/// The warm-up cut of the job is part of the call.
#[test]
fn the_warm_up_cut_goes_around_what_is_named() {
    let mut shop = steered(&[[6.0, 280.0, 10.0, 10.0]]);
    shop.s.has_ui = true;
    let sheet = key(&shop.s);
    earlier::set(&mut shop.s, &sheet, false).unwrap();
    earlier::new_sheet(&mut shop.s, &sheet).unwrap();
    earlier::set_distance(&mut shop.s, &sheet, 0.5).unwrap();
    let r = shop.rect("r", [100.0, 100.0, 10.0, 10.0]);
    let rocket = shop.pick("Rocket", 2).entry.id.0;
    shop.run("object.delete", json!({ "ids": [r] }));
    let warm_up = |shop: &mut Shop, around: Value| {
        let params = json!({
            "entries": [{ "id": rocket, "count": 2 }], "gap_mm": 15.0, "around": around,
        });
        let made = agent(shop, "cut_list.cut_together", params);
        let id = JobId(made["job_id"].as_u64().unwrap());
        shop.s.jobs.cancel(id);
        let job = shop.s.jobs.frozen(id).unwrap();
        let lines = job.steps[0].toolpaths().unwrap().0;
        let own = lines.iter().find(|t| t.kind == ToolpathKind::Alignment);
        bounds(own.expect("no warm-up cut"))
    };
    let free = warm_up(&mut shop, json!([]));
    let c = free.center();
    let dot = job(&mut shop, [c.x - 0.25, c.y - 0.25, 0.5, 0.5]);
    assert_eq!(warm_up(&mut shop, json!([])), free);
    let now = warm_up(&mut shop, json!([dot]));
    assert!(
        nearest(&cuts(&shop, &[&dot]), now) >= 0.5 - SLACK,
        "{now:?}"
    );
}

#[test]
fn an_unknown_id_is_refused_with_the_names() {
    let (mut shop, [a, b, lost]) = after([
        [6.0, 6.0, 60.0, 60.0],
        [100.0, 6.0, 20.0, 20.0],
        [150.0, 6.0, 20.0, 20.0],
    ]);
    let config = shop.d.config.path().to_path_buf();
    std::fs::remove_file(outlines::path(&config, &lost).unwrap()).unwrap();
    let r = shop.rect("r", [20.0, 20.0, 20.0, 20.0]);
    let rocket = shop.pick("Rocket", 1).entry.id.0;
    // On paper, and on the other mat.
    set_material(&mut shop, PAPER);
    let paper = cut(&mut shop.s);
    set_material(&mut shop, "adhesive-vinyl-permanent");
    shop.run("job.set_media", json!({ "id": "mat-12x24" }));
    let long = cut(&mut shop.s);
    shop.run("job.set_media", json!({ "id": MAT }));
    let was = at(&shop.s, r);
    let jobs = shop.s.jobs.jobs().len();

    let name = shop.s.cut_log().get(&a).unwrap().document.clone();
    let works = [format!("{b} ({name})"), format!("{a} ({name})")].join(", ");
    for id in [PLACING[0], PLACING[1], "cut_list.cut_together"] {
        let mut why = |around: &[&str]| {
            let mut params = json!({ "ids": [r], "around": around });
            if id.starts_with("cut_list") {
                params = json!({ "entries": [{ "id": rocket, "count": 1 }], "around": around });
            }
            refusal(&mut shop, id, params)
        };
        let said = why(&[&a, "nobody-0"]);
        assert!(
            said.contains("'nobody-0'") && said.contains(&works),
            "{id}: {said}"
        );
        assert!(!said.contains(&lost), "{id}: {said}");
        for odd in ["", "../machines", "#", "#1"] {
            assert!(why(&[odd]).contains("There is no earlier cut"), "{odd}");
        }
        assert!(why(&[&paper]).contains("another material"), "{id}");
        assert!(why(&[&long]).contains("another mat"), "{id}");
        let said = why(&[&lost]);
        assert!(
            said.contains("no outline") && said.contains(&lost),
            "{said}"
        );
        assert!(why(&[&format!("{a}#7")]).contains(&name), "{id}");
    }
    assert_eq!(at(&shop.s, r), was);
    assert_eq!(shop.s.jobs.jobs().len(), jobs);

    // Another machine of the same kind.
    let mut other = shop.s.machines.get(&shop.kitchen).unwrap().clone();
    other.id = flatcraft_engine::machines::MachineId("garage".into());
    other.name = "Garage".into();
    shop.s.machines.list.push(other.clone());
    shop.s.machines.save(&config).unwrap();
    let doc = shop.s.doc().id();
    shop.s.pick_machine(doc, Some(other.id));
    let params = json!({ "ids": [r], "around": [a] });
    let said = refusal(&mut shop, "arrange.auto", params);
    assert!(said.contains("another machine (Kitchen)"), "{said}");
    let said = refusal(&mut shop, "arrange.auto", json!({ "around": ["x"] }));
    assert!(said.contains("No earlier cut can be named"), "{said}");

    // On a roll there is nothing to go around, and an empty list says so.
    shop.run("job.set_media", json!({ "id": ROLL }));
    let params = json!({ "ids": [r], "around": [a] });
    let said = refusal(&mut shop, "arrange.auto", params);
    assert!(said.contains(ON_A_ROLL), "{said}");
    agent(
        &mut shop,
        "arrange.auto",
        json!({ "ids": [r], "around": [] }),
    );
}

#[test]
fn the_ticks_of_the_person_stay() {
    let (mut shop, [a, b]) = after([[6.0, 6.0, 60.0, 60.0], [100.0, 6.0, 60.0, 60.0]]);
    on(&mut shop.s);
    let sheet = key(&shop.s);
    pick(&mut shop.s, &sheet, std::slice::from_ref(&a));
    let (ticks, file) = (now(&shop.s), remembered(&shop));
    let r = shop.rect("r", [200.0, 200.0, 20.0, 20.0]);
    let rocket = shop.pick("Rocket", 1).entry.id.0;

    // Around nothing: it lies on the ticked job, and that is said.
    let done = agent(
        &mut shop,
        "arrange.auto",
        json!({ "ids": [r], "around": [] }),
    );
    assert!(nearest(&cuts(&shop, &[&a]), at(&shop.s, r)) < 0.0);
    assert_eq!(done["around"]["jobs"], json!([]), "{done}");
    assert_eq!(near_ids(&done), [r], "{done}");
    // Around the other one only: the check goes by the tick.
    let done = agent(
        &mut shop,
        "arrange.auto",
        json!({ "ids": [r], "around": [b] }),
    );
    assert_eq!(done["around"]["too_near"], json!([]), "{done}");
    assert_eq!(near_ids(&done), [r], "{done}");
    let cut = json!({ "entries": [{ "id": rocket, "count": 1 }], "around": [b] });
    let made = agent(&mut shop, "cut_list.cut_together", cut);
    let said = made.to_string();
    assert!(said.contains("lies on an earlier cut"), "{made}");
    let id = JobId(made["job_id"].as_u64().unwrap());
    shop.s.jobs.cancel(id);

    assert_eq!(now(&shop.s), ticks);
    assert_eq!(remembered(&shop), file);
    // Without it the ticks count again.
    let done = agent(&mut shop, "arrange.auto", json!({ "ids": [r] }));
    assert_eq!(near_ids(&done), [] as [u64; 0], "{done}");
}

/// The files are read while others can use the session, and never under the
/// lock.
#[test]
fn no_outline_is_read_under_the_lock() {
    let (mut shop, [a]) = after([[6.0, 6.0, 60.0, 60.0]]);
    let r = shop.rect("r", [20.0, 20.0, 20.0, 20.0]);
    let params = json!({ "ids": [r], "around": [a] });
    for id in PLACING {
        match shop.s.execute(id, params.clone(), Origin::Agent) {
            Err(CommandError::Refused(why)) => assert_eq!(why, UNREAD, "{id}"),
            other => panic!("{id}: {other:?}"),
        }
    }
    let rest = crate::earlier::window(&shop);
    let s = Arc::new(Mutex::new(std::mem::replace(&mut shop.s, rest)));
    let free = Arc::new(AtomicBool::new(false));
    let (weak, seen) = (Arc::downgrade(&s), Arc::clone(&free));
    let hook = move |_: &str| {
        let s = weak.upgrade().unwrap();
        seen.store(s.try_lock().is_ok(), Ordering::SeqCst);
    };
    s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(hook)));
    for (id, params) in [
        ("earlier.get", json!({})),
        (PLACING[0], params.clone()),
        (PLACING[1], params),
    ] {
        free.store(false, Ordering::SeqCst);
        unlocked::execute(&s, id, params, Origin::Agent).unwrap();
        assert!(free.load(Ordering::SeqCst), "{id}");
    }
}

/// The design changes to a roll after the files were read: nothing is known
/// of its sheet, so nothing is taken for free.
#[test]
fn a_roll_chosen_while_the_files_are_read_is_noticed() {
    for id in PLACING {
        let (mut shop, [a]) = after([[6.0, 6.0, 60.0, 60.0]]);
        let r = shop.rect("r", [20.0, 20.0, 20.0, 20.0]);
        let was = at(&shop.s, r);
        let rest = crate::earlier::window(&shop);
        let s = Arc::new(Mutex::new(std::mem::replace(&mut shop.s, rest)));
        let weak = Arc::downgrade(&s);
        let hook = move |_: &str| {
            let s = weak.upgrade().unwrap();
            let mut s = s.lock().unwrap();
            s.execute("job.set_media", json!({ "id": ROLL }), Origin::User)
                .unwrap();
        };
        s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(hook)));
        let params = json!({ "ids": [r], "around": [a] });
        match unlocked::execute(&s, id, params, Origin::Agent) {
            Err(CommandError::Refused(why)) => assert_eq!(why, UNREAD, "{id}"),
            other => panic!("{id}: {other:?}"),
        }
        assert_eq!(at(&s.lock().unwrap(), r), was, "{id}");
    }
}
