//! What to set on the panel of a cutter that takes no force from FlatCraft:
//! which plotters and materials have a line, and what it says.

use crate::common;

use std::path::Path;

use common::{Dirs, dirs, import_svg, own_type, run, session};
use flatcraft_core::document::{Step, StepId, Tool};
use flatcraft_device::profile::simulator_id;
use flatcraft_engine::materials::{self, NO_PANEL_VALUE, NewMaterial, panel_card};
use flatcraft_engine::session::Session;
use flatcraft_materials::model::FactsOverride;
use serde_json::{Value, json};

const JINKA: &str = "jinka-xl-pro-721";
const PANELS: [&str; 5] = [
    JINKA,
    "jinka-xl-pro-1351",
    "vevor-sk-720t",
    "vevor-eh-720ts",
    "uscutter-mh-mk2",
];
const VINYL: &str = "adhesive-vinyl-permanent";
const PAPER: &str = "copy-paper";
const VINYL_LINE: &str =
    "Set on the panel: about 70 g and 200 mm/s. Let the blade stick out 0.15 mm.";
const UNKNOWN: &str = "No value known yet. Start with the test cut.";
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect width="50" height="50"/></svg>"#;

/// The table of the design: the types with a value.
const KNOWN: [(&str, &str); 5] = [
    (VINYL, VINYL_LINE),
    ("adhesive-vinyl-removable", VINYL_LINE),
    ("heat-transfer-vinyl", VINYL_LINE),
    (
        "heat-transfer-vinyl-flock",
        "Set on the panel: about 100 g and 200 mm/s. Let the blade stick out 0.3 mm.",
    ),
    (
        "sticker-paper",
        "Set on the panel: about 80 g and 200 mm/s. Let the blade stick out 0.15 mm.",
    ),
];

fn line(s: &Session, material: &str, preset: &str) -> Option<String> {
    s.panel_line(material, &s.profiles.plotter(preset).unwrap())
}

/// A preset of the person's own with `more` in it.
fn preset(d: &Dirs, id: &str, from: &str, more: &str) {
    let dir = d.config.path().join("plotters");
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!("id = \"{id}\"\nname = \"{id}\"\ninherits = \"{from}\"\n{more}\n");
    std::fs::write(dir.join(format!("{id}.toml")), text).unwrap();
}

#[test]
fn the_five_cutters_have_the_values_of_the_table() {
    let d = dirs();
    let s = session(&d);
    let types = s.materials.data.types();
    assert_eq!(types.len(), 14);
    for t in &types {
        let known = KNOWN.iter().find(|(id, _)| *id == t.id);
        let want = known.map_or(UNKNOWN, |(_, line)| line);
        for id in PANELS {
            assert_eq!(line(&s, &t.id, id).as_deref(), Some(want), "{} {id}", t.id);
            let simulator = simulator_id(id);
            assert_eq!(line(&s, &t.id, &simulator).as_deref(), Some(want));
        }
    }
    // A product has the line of its type.
    let product = line(&s, "orafol-oracal-651-eu", JINKA);
    assert_eq!(product.as_deref(), Some(VINYL_LINE));
}

/// Not a Skycut (its force is no grams), no File Output (nobody knows the
/// cutter), no Silhouette and no export.
#[test]
fn no_other_plotter_has_a_line() {
    let d = dirs();
    let s = session(&d);
    let mut others = 0;
    for (id, _) in flatcraft_device::presets::PLOTTERS {
        if !PANELS.contains(&&**id) {
            others += 1;
            for ty in [VINYL, PAPER] {
                assert_eq!(line(&s, ty, id), None, "{ty} on {id}");
            }
        }
    }
    assert!(others > 10, "{others}");
    assert_eq!(line(&s, VINYL, "skycut-makercraft"), None);
}

#[test]
fn own_presets_have_the_line_of_the_cutter_they_come_from() {
    let d = dirs();
    preset(&d, "my-jinka", JINKA, "");
    preset(&d, "my-other-jinka", "my-jinka", "");
    preset(&d, "my-skycut", "skycut-makercraft", "");
    // This one sends a speed, so the line leaves it out.
    let sends = "protocol = { Hpgl = { variant = \"LinePerCommandPadded\", swap_xy = true, vs_range = [20, 400], speed = 100 } }";
    preset(&d, "my-vevor", "vevor-eh-720ts", sends);
    let s = session(&d);
    for id in ["my-jinka", "my-other-jinka"] {
        assert_eq!(line(&s, VINYL, id).as_deref(), Some(VINYL_LINE), "{id}");
        assert_eq!(line(&s, PAPER, id).as_deref(), Some(UNKNOWN), "{id}");
    }
    assert_eq!(line(&s, VINYL, "my-skycut"), None);
    // The simulator of an own preset imitates it, line and all.
    let simulator = |of: &str| line(&s, VINYL, &simulator_id(of));
    for id in ["my-jinka", "my-other-jinka"] {
        assert_eq!(simulator(id).as_deref(), Some(VINYL_LINE), "{id}");
    }
    assert_eq!(simulator("my-skycut"), None);
    let without = "Set on the panel: about 70 g. Let the blade stick out 0.15 mm.";
    assert_eq!(line(&s, VINYL, "my-vevor").as_deref(), Some(without));
    assert_eq!(line(&s, PAPER, "my-vevor").as_deref(), Some(UNKNOWN));
}

#[test]
fn own_materials_have_the_line_of_their_type() {
    let d = dirs();
    let mut s = session(&d);
    let new = |name: &str, type_id: &str, new_kind| NewMaterial {
        name: name.into(),
        brand: None,
        type_id: type_id.into(),
        facts: FactsOverride::default(),
        new_kind,
        cleared: Default::default(),
    };
    let kind = s.new_material(new("My own kind", VINYL, true)).unwrap();
    let ids = [
        s.new_material(new("My vinyl", VINYL, false)).unwrap(),
        s.copy_material(VINYL).unwrap(),
        s.copy_material("orafol-oracal-651-eu").unwrap(),
    ];
    for id in ids {
        assert_eq!(line(&s, &id, JINKA).as_deref(), Some(VINYL_LINE), "{id}");
        assert_eq!(line(&s, &id, "silhouette-cameo-2"), None, "{id}");
    }
    // Nothing says what an own kind was made from, so it has no value.
    let unknown = |s: &Session| assert_eq!(line(s, &kind, JINKA).as_deref(), Some(UNKNOWN));
    unknown(&s);
    s.edit_material(&kind, new("My better kind", VINYL, true))
        .unwrap();
    unknown(&s);
}

/// 0.5.0 refuses a file with a word it does not know: what FlatCraft writes
/// for an own kind has only the words of then.
#[test]
fn an_own_kind_still_loads_in_0_5_0() {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Type050 {
        id: String,
        name: String,
        group: toml::Value,
        aliases: Vec<String>,
        cut_intent: String,
        thickness_um: Option<toml::Value>,
        grammage_gsm: Option<toml::Value>,
        backing: bool,
        cut_from_back: bool,
        mat_tack: toml::Value,
        overcut_mm: f64,
        corner_mode: toml::Value,
        min_radius_mm: Option<f64>,
        track_enhancing: bool,
        reverse_alternate_passes: bool,
        tips: String,
        start: Vec<Start050>,
    }
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    #[allow(dead_code)]
    struct Start050 {
        machine: String,
        blade: String,
        blade_depth: Option<u8>,
        speed: u8,
        force: u8,
        passes: u32,
        source: String,
    }
    let d = dirs();
    let mut s = session(&d);
    let new = |name: &str| NewMaterial {
        name: name.into(),
        brand: None,
        type_id: VINYL.into(),
        facts: FactsOverride::default(),
        new_kind: true,
        cleared: Default::default(),
    };
    let id = s.new_material(new("My own kind")).unwrap();
    let types = d.config.path().join(flatcraft_materials::own::OWN_DIR);
    let file = types.join(format!("types/{id}.toml"));
    let loads = || {
        let text = std::fs::read_to_string(&file).unwrap();
        let t: Type050 = toml::from_str(&text).unwrap_or_else(|e| panic!("{e}"));
        assert!(!t.start.is_empty());
    };
    loads();
    s.edit_material(&id, new("My better kind")).unwrap();
    loads();
}

/// "Start with the test cut." is true: it needs no force from FlatCraft
/// there, whatever is known about the material.
#[test]
fn the_test_cut_works_without_a_force() {
    let d = dirs();
    let file = "transport = { File = { extension = \"plt\" } }";
    preset(&d, "my-jinka", JINKA, file);
    own_type(d.config.path(), PAPER, "own-paper", "My paper", |text| {
        text.split("\n[[start]]").next().unwrap().to_string()
    });
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": "my-jinka" }));
    for material in [PAPER, "own-paper"] {
        assert_eq!(line(&s, material, "my-jinka").as_deref(), Some(UNKNOWN));
        run(&mut s, "job.set_material", json!({ "id": material }));
        let test = json!({ "preset": "peel_test", "place": "free_spot" });
        let id = run(&mut s, "tools.test_patterns", test)["id"].clone();
        assert_eq!(s.doc().document.job.primary().force, None);
        run(&mut s, "job.send", json!({ "ids": [id] }));
        run(&mut s, "object.delete", json!({ "ids": [id] }));
    }
    assert_eq!(s.cut_log().entries.len(), 2);
    let files = std::fs::read_dir(d.out.path()).unwrap();
    let paths = files.map(|f| f.unwrap().path());
    let cuts = paths.filter(|p| p.extension().is_some_and(|x| x == "plt"));
    assert_eq!(cuts.count(), 2, "a file for each");
}

#[test]
fn a_pen_has_no_line() {
    let d = dirs();
    let s = session(&d);
    let p = s.profiles.plotter(JINKA).unwrap();
    let mut step = Step::new(StepId(1), "Step 1", VINYL);
    assert_eq!(s.panel_line_of(&step, &p).as_deref(), Some(VINYL_LINE));
    step.tool = Tool::Pen;
    assert_eq!(s.panel_line_of(&step, &p), None);
}

/// Agents read the same line, and only where there is one.
#[test]
fn materials_get_has_the_line() {
    let d = dirs();
    let mut s = session(&d);
    let mut get = |plotter: &str, id: &str| {
        run(&mut s, "job.set_plotter", json!({ "id": plotter }));
        run(&mut s, "materials.get", json!({ "id": id }))["panel"].clone()
    };
    assert_eq!(get(JINKA, VINYL), json!(VINYL_LINE));
    assert_eq!(get(JINKA, PAPER), json!(UNKNOWN));
    assert_eq!(get("silhouette-cameo-2", VINYL), Value::Null);
}

/// A job that writes a file asks nothing, so its reply says what to set.
#[test]
fn a_job_that_writes_a_file_says_what_to_set() {
    let d = dirs();
    let file = "transport = { File = { extension = \"plt\" } }";
    preset(&d, "my-jinka", JINKA, file);
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": "my-jinka" }));
    for (material, says) in [(VINYL, VINYL_LINE), (PAPER, UNKNOWN)] {
        run(&mut s, "job.set_material", json!({ "id": material }));
        let sent = run(&mut s, "job.send", json!({}));
        assert_eq!(sent["state"], json!("done"), "{sent}");
        assert_eq!(sent["panel"], json!([says]), "{sent}");
    }
    // So does the reply of a job saved for a stick.
    let info = s.profiles.plotters().into_iter().find(|p| p.id == JINKA);
    let jinka = s.machines.add(&info.unwrap(), false);
    s.machines.save(d.config.path()).unwrap();
    let path = d.out.path().join("by-hand.plt");
    let params = json!({ "path": path, "machine_id": jinka.0 });
    let saved = run(&mut s, "job.save_file", params);
    assert_eq!(saved["files"][0]["panel"], json!(UNKNOWN), "{saved}");
    // Another plotter has nothing to set, and a pen needs no force from it.
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert!(run(&mut s, "job.send", json!({})).get("panel").is_none());
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-hpgl" }),
    );
    assert!(run(&mut s, "job.send", json!({})).get("panel").is_none());
}

/// Steps with different values say which is which.
#[test]
fn a_file_of_several_steps_names_them() {
    let d = dirs();
    let file = "transport = { File = { extension = \"plt\" } }";
    preset(&d, "my-jinka", JINKA, file);
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": "my-jinka" }));
    run(&mut s, "job.set_material", json!({ "id": VINYL }));
    let second = run(&mut s, "steps.add", json!({ "name": "Paper" }))["id"].clone();
    let other = import_svg(&mut s, "other", SQUARE);
    let to = json!({ "ids": [other], "step": second });
    run(&mut s, "object.set_step", to);
    let mut send = |material: &str| {
        let set = json!({ "id": second, "material_id": material });
        run(&mut s, "steps.set", set);
        run(&mut s, "job.send", json!({}))["panel"].clone()
    };
    assert_eq!(send(VINYL), json!([VINYL_LINE]));
    let each = [format!("Step 1: {VINYL_LINE}"), format!("Paper: {UNKNOWN}")];
    assert_eq!(send(PAPER), json!(each));
}

/// Agents read what the numbers are and are not.
#[test]
fn the_texts_for_agents_are_true() {
    let text = |id: &str| flatcraft_engine::registry::get(id).unwrap().description();
    let get = text("materials.get");
    assert!(
        get.contains(
            "On an HPGL cutter: the values of the machines named in them, only to compare"
        )
    );
    let job = text("jobs.get");
    assert!(job.contains("Copy paper: speed 10, force 15, 1 pass, blade 2 (suggestion)"));
    assert!(
        job.contains("null on every other machine, a Skycut and File Output too, and for a pen")
    );
    assert!(text("job.send").contains("panel (only there on a cutter whose panel sets the force"));
}

/// The cards say what a word means and start with a test cut, and no text
/// names where a number comes from.
#[test]
fn the_cards_are_in_plain_words() {
    assert_eq!(NO_PANEL_VALUE, UNKNOWN);
    let (known, unknown) = (panel_card(VINYL_LINE), panel_card(UNKNOWN));
    assert_ne!(known, unknown);
    for (title, text) in [known, unknown] {
        assert!(!title.is_empty());
        assert!(text.contains("Grams differ from plotter to plotter"));
        assert!(text.contains("test cut") && text.contains("FlatCraft") || title == unknown.0);
        assert!(!text.contains('\u{2014}') && !text.contains("http"));
    }
    assert_eq!(known.0, materials::PANEL_TITLE);
}

/// The numbers and names are in the material files, one table per type.
#[test]
fn the_files_have_the_five_cutters() {
    let types = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../materials/types");
    for (id, _) in KNOWN {
        let text = std::fs::read_to_string(types.join(format!("{id}.toml"))).unwrap();
        assert_eq!(text.matches("[[panel]]").count(), 1, "{id}");
        assert!(PANELS.iter().all(|p| text.contains(p)), "{id}");
    }
}
