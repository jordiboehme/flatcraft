//! The material database for agents: materials.list, materials.get,
//! materials.status and materials.force_ladder, and what job.set_material,
//! job.history and job.troubleshoot add from it.

use crate::common;

use std::collections::BTreeSet;

use common::{Dirs, dirs, import_svg, own_type, run, session};
use flatcraft_core::document::Tool;
use flatcraft_core::test_pattern::{Ladder, PatternTest};
use flatcraft_engine::materials::{self, LADDER_NEEDS_MACHINE, LADDER_OTHER_MACHINE, LADDER_STEP};
use flatcraft_engine::registry;
use flatcraft_engine::session::{CommandError, Origin, Session};
use serde_json::{Value, json};

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="50" height="50"/></svg>"#;

fn agent(s: &mut Session, id: &str, params: Value) -> Result<Value, CommandError> {
    s.execute(id, params, Origin::Agent)
}

/// The File Output machine every test session has.
fn machine_id(s: &Session) -> String {
    s.machines
        .for_profile("file-output-gpgl-cameo2")
        .unwrap()
        .id
        .0
        .clone()
}

/// A square cut on adhesive vinyl at force 12 and rated worked: "Your
/// setting" is force 12 from then on.
fn cut_and_rate(d: &Dirs) -> Session {
    let mut s = session(d);
    import_svg(&mut s, "square", SQUARE);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    run(&mut s, "job.set_overrides", json!({ "force": 12 }));
    run(&mut s, "job.send", json!({}));
    let entry = s.cut_log().entries.last().unwrap().id.clone();
    common::rate_all(&mut s, &entry, true, "crisp").unwrap();
    s
}

fn ids(list: &Value) -> Vec<String> {
    list["materials"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn materials_list_returns_what_the_window_shows() {
    let d = dirs();
    let mut s = session(&d);
    let list = agent(&mut s, "materials.list", json!({})).unwrap();
    let rows = list["materials"].as_array().unwrap();
    assert_eq!(list["count"], 20);
    let kinds = |k: &str| rows.iter().filter(|r| r["kind"] == k).count();
    assert_eq!((kinds("type"), kinds("product")), (14, 6));
    let paper = rows.iter().find(|r| r["id"] == "copy-paper").unwrap();
    let sug = &paper["suggestion"];
    assert_eq!(
        (&sug["speed"], &sug["force"], &sug["passes"]),
        (&json!(10), &json!(15), &json!(1)),
        "{paper}"
    );
    assert!(
        (sug["grams"].as_f64().unwrap() - 105.0).abs() < 0.5,
        "{sug}"
    );
    assert_eq!(sug["confidence"], "starting_guess");
    assert_eq!(paper["setting"], Value::Null);
    assert_eq!(paper["brand"], Value::Null);
    assert_eq!(paper["mat_tack"], "light");
    assert_eq!(paper["backing"], false);
    assert_eq!(paper["clipped"], false);
    // Groups, tips' cousins and the mat tack, as agents read them.
    let htv = rows
        .iter()
        .find(|r| r["id"] == "heat-transfer-vinyl")
        .unwrap();
    assert_eq!(htv["group"], "iron_on");
    assert_eq!(htv["mat_tack"], "standard");
    assert_eq!(htv["backing"], true);
    let eu = rows
        .iter()
        .find(|r| r["id"] == "orafol-oracal-651-eu")
        .unwrap();
    assert_eq!(eu["brand"], "ORAFOL");
    assert_eq!(eu["product"], "ORACAL 651 (EU)");
    assert_eq!(eu["type_name"], "Adhesive vinyl (permanent)");
    // A type comes before its products, a group stays together.
    let order = ids(&list);
    let at = |id: &str| order.iter().position(|x| x == id).unwrap();
    assert!(at("adhesive-vinyl-permanent") < at("orafol-oracal-651-eu"));
    let groups: Vec<&Value> = rows.iter().map(|r| &r["group"]).collect();
    let mut seen = Vec::new();
    for g in groups {
        if seen.last() != Some(&g) {
            assert!(!seen.contains(&g), "group {g} split: {order:?}");
            seen.push(g);
        }
    }
    // Filters.
    let vinyl = agent(
        &mut s,
        "materials.list",
        json!({ "type": "adhesive-vinyl-permanent" }),
    )
    .unwrap();
    assert!(ids(&vinyl).contains(&"orafol-oracal-651-us".to_string()));
    assert!(
        vinyl["materials"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["type_id"] == "adhesive-vinyl-permanent"),
        "{vinyl}"
    );
    let orafol = agent(&mut s, "materials.list", json!({ "brand": "orafol" })).unwrap();
    assert_eq!(orafol["count"], 6);
    let guesses = agent(
        &mut s,
        "materials.list",
        json!({ "shown": "starting_guesses_only" }),
    )
    .unwrap();
    assert!(ids(&guesses).contains(&"copy-paper".to_string()));
    let mine = agent(
        &mut s,
        "materials.list",
        json!({ "shown": "has_my_setting" }),
    )
    .unwrap();
    assert_eq!(mine["count"], 0);
    // An unknown machine is named.
    let e = agent(&mut s, "materials.list", json!({ "machine": "m-nope" })).unwrap_err();
    assert!(matches!(e, CommandError::NotFound(_)), "{e}");
    assert!(e.to_string().contains("machines.list"), "{e}");
}

#[test]
fn materials_list_search_matches_aliases_ignoring_case_and_accents() {
    let d = dirs();
    let mut s = session(&d);
    let both = vec![
        "orafol-oracal-651-eu".to_string(),
        "orafol-oracal-651-us".to_string(),
    ];
    for q in ["oracal 651", "or\u{e1}cal 651", "ORACAL-651", "651 oracal"] {
        let list = agent(&mut s, "materials.list", json!({ "query": q })).unwrap();
        let mut found = ids(&list);
        found.sort();
        assert_eq!(found, both, "{q}");
    }
    // The datasheet id and the region.
    let list = agent(&mut s, "materials.list", json!({ "query": "id3534" })).unwrap();
    assert_eq!(ids(&list), ["orafol-oracal-651-eu"]);
    // A type's alias finds the type and its products.
    let list = agent(&mut s, "materials.list", json!({ "query": "sign vinyl" })).unwrap();
    assert!(ids(&list).contains(&"adhesive-vinyl-permanent".to_string()));
    let rows = materials::rows(
        &s,
        &materials::RowQuery {
            query: "nothing like this".into(),
            ..Default::default()
        },
    );
    assert!(rows.is_empty());
}

#[test]
fn materials_get_hides_the_machine_id_and_paths() {
    let d = dirs();
    let mut s = cut_and_rate(&d);
    let got = agent(
        &mut s,
        "materials.get",
        json!({ "id": "adhesive-vinyl-permanent" }),
    )
    .unwrap();
    // R1: your setting and FlatCraft's suggestion, both.
    assert_eq!(got["setting"]["active"]["force"], 12, "{got}");
    let main = &got["pools"][0];
    assert!(main["pool"]["blade"].is_string(), "{main}");
    assert!(main["suggestion"]["force"].is_u64(), "{main}");
    let cuts = got["cuts"].as_array().unwrap();
    assert_eq!(cuts.len(), 1, "{got}");
    let cut = &cuts[0];
    assert_eq!(cut["own"], true);
    assert_eq!(cut["raw"]["force"], 12);
    assert_eq!(cut["raw"]["result"], "worked");
    assert_eq!(cut["machine_name"], "File Output");
    assert_eq!(cut["machine_model"], "Cameo 2");
    assert_eq!(cut["origin"], "send");
    assert_eq!(cut["in_pool"], true);
    assert!(cut.get("at").is_none(), "{cut}");
    assert!(cut["source"]["own"]["record_id"].is_string(), "{cut}");
    assert!(cut["source"]["own"].get("machine_id").is_none(), "{cut}");
    assert_eq!(got["hidden"], 0);
    let text = got.to_string();
    assert!(!text.contains(&machine_id(&s)), "{text}");
    for dir in [d.config.path(), d.out.path()] {
        assert!(!text.contains(dir.to_str().unwrap()), "{text}");
    }
    // The facts, the tips and the notes, as the window shows them.
    let htv = agent(
        &mut s,
        "materials.get",
        json!({ "id": "heat-transfer-vinyl" }),
    )
    .unwrap();
    assert_eq!(htv["material"]["facts"]["cut_from_back"], true);
    assert_eq!(htv["material"]["group"], "iron_on");
    assert_eq!(htv["material"]["facts"]["mat_tack"], "standard");
    assert_eq!(htv["material"]["facts"]["backing"], true);
    assert!(
        htv["tips"]
            .as_str()
            .unwrap()
            .starts_with("Cut with the shiny carrier side down"),
        "{htv}"
    );
    assert_eq!(htv["notes"], "");
    assert_eq!(htv["setting"], "none");
    // A product with no setting whose type has one says so.
    let eu = agent(
        &mut s,
        "materials.get",
        json!({ "id": "orafol-oracal-651-eu" }),
    )
    .unwrap();
    assert_eq!(
        eu["type_hint"],
        "You have a setting for Adhesive vinyl (permanent): speed 5, force 12."
    );
    let e = agent(&mut s, "materials.get", json!({ "id": "nope" })).unwrap_err();
    assert!(matches!(e, CommandError::NotFound(_)), "{e}");
    assert!(e.to_string().contains("materials.list"), "{e}");
}

#[test]
fn own_cuts_that_contradict_each_other_say_so() {
    let d = dirs();
    let mut s = cut_and_rate(&d);
    // The same force again, too shallow this time.
    run(&mut s, "job.send", json!({}));
    let entry = s.cut_log().entries.last().unwrap().id.clone();
    // It did not cut through.
    let block = flatcraft_engine::materials::StepAnswer {
        step: 0,
        through: flatcraft_engine::materials::Through::No,
        backing: None,
        something_else: false,
        blade_depth: None,
    };
    s.record_rating(&entry, &[block], "", false).unwrap();
    let got = agent(
        &mut s,
        "materials.get",
        json!({ "id": "adhesive-vinyl-permanent" }),
    )
    .unwrap();
    assert_eq!(
        got["disagree"],
        "Your cuts disagree: force 12 worked once and was too shallow once. A new blade, a different roll?",
        "{got}"
    );
}

#[test]
fn materials_status_counts() {
    let d = dirs();
    // A broken own file is skipped and named, never by its full path.
    let products = d
        .config
        .path()
        .join(flatcraft_materials::own::OWN_DIR)
        .join("products");
    std::fs::create_dir_all(&products).unwrap();
    std::fs::write(products.join("own-broken-0001.toml"), "nonsense").unwrap();
    let mut s = cut_and_rate(&d);
    let st = agent(&mut s, "materials.status", json!({})).unwrap();
    assert_eq!(st["types"], 14);
    assert_eq!(st["products"], 6);
    let reports: usize = s
        .materials
        .data
        .read_only
        .iter()
        .map(|db| db.reports.len())
        .sum();
    assert_eq!(st["reports"], reports);
    assert_eq!(st["own_records"], 1);
    assert_eq!(st["app_version"], env!("CARGO_PKG_VERSION"));
    let diags = st["diagnostics"].as_array().unwrap();
    assert_eq!(diags.len(), 1, "{st}");
    assert!(diags[0].as_str().unwrap().contains("own-broken-0001.toml"));
    assert!(!st.to_string().contains(d.config.path().to_str().unwrap()));
}

#[test]
fn materials_force_ladder_adds_a_step_and_a_ladder() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let before = s.doc().document.clone();
    let active = s.doc().document.active_step();
    let r = agent(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "copy-paper" }),
    )
    .unwrap();
    // 105 g: 73 g is force 10, 148 g force 21, so step 2 around 15.
    assert_eq!(
        r["ladder"],
        json!({ "start_force": 9, "step": 2, "count": 7 })
    );
    assert_eq!(r["forces"], json!([9, 11, 13, 15, 17, 19, 21]));
    let doc = &s.doc().document;
    let step = doc.job.steps.last().unwrap();
    assert_eq!(step.name, LADDER_STEP);
    assert_eq!(step.material_id, "copy-paper");
    assert_eq!(step.material_name, "Copy paper");
    assert_eq!(step.tool, Tool::Blade);
    assert_eq!(
        (step.speed, step.force, step.passes, step.blade_setting),
        (None, None, None, None)
    );
    assert_eq!(r["step"], step.id.0);
    let o = doc.objects.iter().find(|o| o.id.0 == r["id"]).unwrap();
    assert_eq!(o.step, step.id);
    let p = o.test_pattern.as_ref().unwrap();
    assert_eq!(p.tests, BTreeSet::from([PatternTest::ForceLadder]));
    assert_eq!(
        p.ladder,
        Ladder {
            start_force: 9,
            step: 2,
            count: 7
        }
    );
    assert_eq!(doc.active_step(), active, "the active step stays");
    // At a free spot: away from the square.
    let square = doc.objects.iter().find(|o| o.name == "square").unwrap();
    assert_ne!(o.transform, square.transform);
    // One undo step takes both back.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.job.steps, before.job.steps);
    assert_eq!(s.doc().document.objects.len(), before.objects.len());
}

#[test]
fn materials_force_ladder_is_refused_for_an_export_machine() {
    let d = dirs();
    let mut s = session(&d);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    let before = s.doc().document.clone();
    let e = agent(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "copy-paper" }),
    )
    .unwrap_err();
    assert_eq!(e, CommandError::Refused(LADDER_NEEDS_MACHINE.into()));
    assert_eq!(s.doc().document.job, before.job);
    assert_eq!(s.doc().document.objects.len(), before.objects.len());
    let e = agent(&mut s, "materials.force_ladder", json!({ "id": "nope" })).unwrap_err();
    assert!(matches!(e, CommandError::NotFound(_)), "{e}");
}

#[test]
fn a_force_ladder_without_a_suggestion_uses_the_middle_of_the_range() {
    let d = dirs();
    // An own type without any start value: nothing is known.
    own_type(
        d.config.path(),
        "copy-paper",
        "own-mystery-0001",
        "Mystery foil",
        |t| t.split("[[start]]").next().unwrap().to_string(),
    );
    let mut s = session(&d);
    assert!(s.materials.data.own.diagnostics.is_empty());
    let (_, ladder) = materials::add_force_ladder(
        &mut s,
        "own-mystery-0001",
        None,
        flatcraft_engine::commands::tools::PlaceParam::FreeSpot,
        false,
    )
    .unwrap();
    assert_eq!(ladder, Ladder::default_for(17, [1, 33]));
    // Cut at the lowest speed.
    let step = s.doc().document.job.steps.last().unwrap();
    assert_eq!(step.speed, Some(1));
}

#[test]
fn envelopes_cover_every_type() {
    let d = dirs();
    let s = session(&d);
    let env = materials::envelopes(&s, None);
    assert_eq!(env.len(), 14);
    let types: Vec<String> = s.materials.data.types().into_iter().map(|t| t.id).collect();
    assert_eq!(
        env.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>(),
        types
    );
    for (id, hull) in &env {
        assert!(hull.len() >= 2, "{id}: {hull:?}");
        assert!(hull.iter().all(|(v, x)| v.is_finite() && x.is_finite()));
    }
}

#[test]
fn short_name_drops_the_brand() {
    let d = dirs();
    let s = session(&d);
    let cameo = s.materials.data.machine("silhouette-cameo-2").unwrap();
    assert_eq!(cameo.short_name(), "Cameo 2");
}

#[test]
fn gui_only_actions_have_no_command() {
    let ids: BTreeSet<&str> = registry::all()
        .iter()
        .map(|c| c.id())
        .filter(|id| id.starts_with("materials."))
        .collect();
    assert_eq!(
        ids,
        BTreeSet::from([
            "materials.list",
            "materials.get",
            "materials.status",
            "materials.force_ladder",
        ])
    );
    // Rating, own results, hiding points, blades and own materials stay
    // with the person (`Session::record_rating` and its kin).
    for id in [
        "job.rate",
        "job.rate_ladder",
        "materials.save_setting",
        "materials.set_notes",
        "materials.hide",
        "materials.add_result",
        "materials.remove_result",
        "materials.link",
        "materials.unlink",
        "materials.new_material",
        "materials.copy",
        "materials.edit",
        "materials.delete",
        "machines.new_blade",
        "machines.set_blade",
    ] {
        assert!(registry::get(id).is_none(), "{id}");
    }
    // Only the ladder changes anything, and only the document.
    for id in &ids {
        let c = registry::get(id).unwrap();
        assert_eq!(
            c.mutates_document(),
            *id == "materials.force_ladder",
            "{id}"
        );
        assert!(!c.changes_session(), "{id}");
    }
}

#[test]
fn job_set_material_returns_setting_and_suggestion() {
    let d = dirs();
    let mut s = cut_and_rate(&d);
    let r = run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    assert_eq!(r["your_setting"], Value::Null);
    assert_eq!(r["suggestion"]["force"], 15);
    assert_eq!(r["cleared_overrides"], json!(["force"]));
    let r = run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    assert_eq!(r["your_setting"]["force"], 12, "{r}");
    assert!(r["suggestion"]["force"].is_u64(), "{r}");
    // An export: neither.
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    let r = run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    assert_eq!(
        (&r["your_setting"], &r["suggestion"]),
        (&Value::Null, &Value::Null)
    );
}

#[test]
fn job_history_shows_result_lines_without_the_machine_id() {
    let d = dirs();
    let mut s = cut_and_rate(&d);
    let h = agent(&mut s, "job.history", json!({})).unwrap();
    let e = &h["entries"][0];
    assert_eq!(
        e["rating"]["steps"],
        json!([{ "step": 0, "result": "worked" }])
    );
    assert_eq!(e["rating"]["note"], "crisp");
    assert_eq!(e["cut_intent"], "kiss");
    assert!(e["blade"].is_string(), "{e}");
    assert!(e["steps"][0]["blade"].is_string(), "{e}");
    let results = e["results"].as_array().unwrap();
    assert_eq!(results.len(), 1, "{e}");
    let line = &results[0];
    assert_eq!(line["record"]["machine"], "silhouette-cameo-2");
    assert_eq!(line["record"]["cut"][0]["force"], 12);
    assert_eq!(line["record"]["cut"][0]["result"], "worked");
    assert_eq!(line["local"]["entry"], e["id"]);
    assert_eq!(line["local"]["note"], "crisp");
    assert!(line["local"].get("machine_id").is_none(), "{line}");
    assert!(!line.to_string().contains(&machine_id(&s)), "{line}");
    // The entry itself still names the machine it ran on.
    assert_eq!(e["machine_id"], machine_id(&s).as_str());
}

#[test]
fn troubleshoot_adds_the_database_and_offers_a_force_ladder() {
    let d = dirs();
    let mut s = cut_and_rate(&d);
    let t = agent(
        &mut s,
        "job.troubleshoot",
        json!({ "symptom": "not_through" }),
    )
    .unwrap();
    let set = &t["settings"];
    // The override of 12 is your setting now.
    assert_eq!(set["source"], "setting", "{set}");
    assert_eq!(set["your_setting"]["force"], 12);
    assert!(set["suggestion"]["force"].is_u64(), "{set}");
    assert!(
        set["range"].as_array().is_some_and(|r| r.len() == 2),
        "{set}"
    );
    let force = t["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["check"] == "force")
        .unwrap();
    let fix = force["fixes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["command"] == "materials.force_ladder")
        .unwrap();
    assert_eq!(fix["args"], json!({ "id": "adhesive-vinyl-permanent" }));
    assert!(!fix["description"].as_str().unwrap().contains('\u{2014}'));
    // The fix runs as it stands.
    let steps = s.doc().document.job.steps.len();
    agent(
        &mut s,
        fix["command"].as_str().unwrap(),
        fix["args"].clone(),
    )
    .unwrap();
    assert_eq!(s.doc().document.job.steps.len(), steps + 1);
    // A job with 9 steps has no room for the ladder: the fix waits, with
    // the reason materials.force_ladder gives.
    while s.doc().document.job.steps.len() < 9 {
        run(&mut s, "steps.add", json!({}));
    }
    let t = agent(
        &mut s,
        "job.troubleshoot",
        json!({ "symptom": "not_through" }),
    )
    .unwrap();
    let force = t["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["check"] == "force")
        .unwrap();
    assert!(
        force["blocked"].as_array().unwrap().iter().any(|b| {
            b["label"] == "Cut a force ladder" && b["reason"] == "A project has at most 9 steps."
        }),
        "{force}"
    );
    let e = agent(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "adhesive-vinyl-permanent" }),
    )
    .unwrap_err();
    assert_eq!(
        e,
        CommandError::Refused("A project has at most 9 steps.".into())
    );
    while s.doc().document.job.steps.len() > 1 {
        let id = s.doc().document.job.steps.last().unwrap().id.0;
        run(&mut s, "steps.remove", json!({ "id": id }));
    }
    // On an export the fix waits, with the reason.
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    let t = agent(
        &mut s,
        "job.troubleshoot",
        json!({ "symptom": "not_through" }),
    )
    .unwrap();
    assert_eq!(t["settings"]["source"], "no_machine");
    let force = t["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["check"] == "force")
        .unwrap();
    assert!(
        force["fixes"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["command"] != "materials.force_ladder")
    );
    assert!(
        force["blocked"]
            .as_array()
            .unwrap()
            .iter()
            .any(|b| { b["label"] == "Cut a force ladder" && b["reason"] == LADDER_NEEDS_MACHINE })
    );
}

#[test]
fn a_force_ladder_is_for_the_plotter_of_the_job() {
    let d = dirs();
    let mut s = session(&d);
    // A machine of another plotter (an export) is refused: the ladder
    // would land in a job it is not for.
    let cricut = s.machines.add(
        &flatcraft_device::PresetInfo {
            id: "cricut-design-space-svg".into(),
            name: "Cricut".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        },
        true,
    );
    let before = s.doc().document.clone();
    let e = agent(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "copy-paper", "machine": cricut.0 }),
    )
    .unwrap_err();
    assert_eq!(e, CommandError::Refused(LADDER_OTHER_MACHINE.into()));
    // The other way round: an export job with the File Output machine.
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    let file = machine_id(&s);
    let e = agent(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "copy-paper", "machine": file }),
    )
    .unwrap_err();
    assert_eq!(e, CommandError::Refused(LADDER_OTHER_MACHINE.into()));
    // An export job with its own machine: the export refusal.
    let e = agent(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "copy-paper", "machine": cricut.0 }),
    )
    .unwrap_err();
    assert_eq!(e, CommandError::Refused(LADDER_NEEDS_MACHINE.into()));
    assert_eq!(s.doc().document.job.steps, before.job.steps);
    assert_eq!(s.doc().document.objects.len(), before.objects.len());
    // The job's own machine is fine.
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    agent(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "copy-paper", "machine": file }),
    )
    .unwrap();
}

#[test]
fn a_force_ladder_stays_inside_a_narrow_range() {
    // A step of 10 on forces 1 to 5 shrinks until every square fits.
    let l = materials::ladder_in_range(3, 10, [1, 5]).unwrap();
    assert!(l.check([1, 5]).is_ok(), "{l:?}");
    assert!(l.forces().iter().all(|f| (1..=5).contains(f)), "{l:?}");
    assert_eq!(l.forces().last(), Some(&5));
    // A range of one force has room for no ladder.
    assert!(matches!(
        materials::ladder_in_range(3, 1, [3, 3]),
        Err(CommandError::Refused(_))
    ));
    // Through the command, on a plotter that takes force 1 to 5 only.
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("gentle.toml"),
        "id = \"gentle\"\nname = \"Gentle\"\ninherits = \"file-output-gpgl-cameo2\"\nforce_range = [1, 5]\n",
    )
    .unwrap();
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": "gentle" }));
    let r = agent(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "cardstock-heavy" }),
    )
    .unwrap();
    let forces: Vec<u64> = r["forces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f.as_u64().unwrap())
        .collect();
    assert!(forces.len() >= 2, "{r}");
    assert!(forces.iter().all(|f| (1..=5).contains(f)), "{r}");
}
