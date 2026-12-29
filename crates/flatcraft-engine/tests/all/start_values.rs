//! Start values for every Silhouette, and what they must not move: the
//! person's settings, rated cuts, typed values and own materials.

use crate::common;

use std::path::Path;

use common::{Dirs, dirs, import_svg, own_type, rate_all, run, session};
use flatcraft_core::document::{Step, StepId};
use flatcraft_device::profile::PlotterProfile;
use flatcraft_device::{PresetInfo, ProfileStore};
use flatcraft_engine::cutlog;
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::materials::{self, RowQuery};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::Session;
use flatcraft_materials::record::CutResult;
use flatcraft_materials::resolved::NO_DATA;
use flatcraft_materials::setting::SettingState;
use flatcraft_materials::suggest::Confidence;
use flatcraft_materials::{MaterialProfile, ValueSource};
use serde_json::{Value, json};

const CAMEO_2: &str = "silhouette-cameo-2";
const CAMEO_4: &str = "silhouette-cameo-4";
const PORTRAIT_3: &str = "silhouette-portrait-3";
const CAMEO_5: &str = "silhouette-cameo-5";
const ALPHA: &str = "silhouette-cameo-5-alpha";
const RATCHET: &str = "silhouette-ratchet";
const PAPER: &str = "copy-paper";
const VINYL: &str = "adhesive-vinyl-permanent";
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect width="50" height="50"/></svg>"#;

/// Blade, speed, force and passes; `None` where nothing solid was found.
type Cell = Option<(u8, u8, u8, u32)>;

const fn v(blade: u8, speed: u8, force: u8) -> Cell {
    Some((blade, speed, force, 1))
}

/// The presets of each column of the table.
const COLUMNS: [&[&str]; 4] = [
    &[
        "silhouette-cameo-1",
        CAMEO_2,
        "silhouette-cameo-3",
        "silhouette-portrait-1",
    ],
    &[CAMEO_4, "silhouette-cameo-4-plus", "silhouette-cameo-4-pro"],
    &[PORTRAIT_3, "silhouette-portrait-4"],
    &[
        CAMEO_5,
        ALPHA,
        "silhouette-cameo-5-alpha-plus",
        "silhouette-cameo-pro-mk2",
    ],
];

const TABLE: [(&str, [Cell; 4]); 14] = [
    (VINYL, [v(1, 5, 10), v(1, 5, 10), v(1, 5, 10), v(1, 5, 8)]),
    (
        "adhesive-vinyl-removable",
        [v(1, 5, 10), v(1, 5, 10), v(1, 5, 10), v(1, 5, 8)],
    ),
    (
        "heat-transfer-vinyl",
        [v(2, 8, 4), v(2, 8, 4), v(2, 8, 4), v(2, 8, 4)],
    ),
    (
        "heat-transfer-vinyl-glitter",
        [v(3, 4, 18), v(3, 4, 18), None, v(3, 4, 11)],
    ),
    (
        "heat-transfer-vinyl-flock",
        [v(2, 4, 14), v(2, 4, 14), None, None],
    ),
    (
        "sticker-paper",
        [v(2, 8, 14), v(2, 8, 14), v(2, 8, 14), None],
    ),
    (PAPER, [v(2, 10, 15), v(2, 10, 15), v(2, 10, 15), None]),
    (
        "cardstock-light",
        [v(3, 4, 20), v(3, 4, 20), v(3, 4, 20), None],
    ),
    ("cardstock-heavy", [v(7, 2, 33), v(7, 2, 33), None, None]),
    ("kraft-paper", [v(3, 3, 20), v(3, 3, 20), None, None]),
    ("vellum", [v(1, 6, 19), v(1, 6, 19), None, None]),
    ("stencil-film", [v(1, 5, 4), v(1, 5, 4), None, None]),
    ("window-cling", [v(2, 8, 14), v(2, 8, 14), None, None]),
    (
        "magnet-sheet-thin",
        [v(4, 1, 30), v(4, 1, 15), v(4, 1, 25), None],
    ),
];

fn plotter(s: &Session, id: &str) -> PlotterProfile {
    s.profiles.plotter(id).unwrap()
}

fn step(material: &str) -> Step {
    Step::new(StepId(0), "Step 1", material)
}

fn info(id: &str, name: &str) -> PresetInfo {
    PresetInfo {
        id: id.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    }
}

/// A preset of the person's own: `from`, writing files, so a test can cut.
fn own_preset(config: &Path, id: &str, from: &str) {
    let dir = config.join("plotters");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{id}.toml")),
        format!("id = \"{id}\"\nname = \"{id}\"\ninherits = \"{from}\"\ntransport = {{ File = {{ extension = \"gpgl\" }} }}\n"),
    )
    .unwrap();
}

/// A session with one more machine, on `preset`.
fn with_machine(d: &Dirs, preset: &str) -> (Session, MachineId) {
    let mut m = Machines::seeded(Some(d.out.path().to_path_buf()));
    let id = m.add(&info(preset, "Mine"), false);
    m.save(d.config.path()).unwrap();
    (again(d), id)
}

/// A new start of FlatCraft on the same config dir.
fn again(d: &Dirs) -> Session {
    let dir = d.config.path().to_path_buf();
    let profiles = ProfileStore::load(&dir).unwrap();
    Session::new(profiles, Preferences::default(), false, dir)
}

fn write_log(d: &Dirs, lines: &[Value]) {
    let text: String = lines.iter().map(|l| format!("{l}\n")).collect();
    std::fs::write(d.config.path().join(cutlog::FILE), text).unwrap();
    let log = cutlog::read(d.config.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
}

fn cell(m: &MaterialProfile) -> Cell {
    match m.source {
        ValueSource::Suggestion => {
            Some((m.blade_depth.expect("a cap"), m.speed, m.force, m.passes))
        }
        ValueSource::NoData => None,
        other => panic!("{}: {other:?}", m.id),
    }
}

/// The whole table of the design, over every built-in Silhouette preset.
#[test]
fn every_silhouette_has_the_values_of_the_table() {
    let d = dirs();
    let s = session(&d);
    let named: Vec<&str> = COLUMNS.iter().flat_map(|c| c.iter().copied()).collect();
    for id in flatcraft_device::presets::PLOTTERS.iter().map(|p| p.0) {
        let cuts = id.starts_with("silhouette-") && !id.starts_with("silhouette-studio-");
        assert_eq!(cuts, named.contains(&id), "{id} is in the table");
    }
    let types: Vec<String> = s.materials.data.types().into_iter().map(|t| t.id).collect();
    assert_eq!(types.len(), TABLE.len());
    for (ty, cells) in TABLE {
        assert!(types.iter().any(|t| t == ty), "{ty}");
        for (want, presets) in cells.iter().zip(COLUMNS) {
            for id in presets {
                let p = plotter(&s, id);
                let got = s.resolve_material(&step(ty), &p, None).unwrap();
                assert_eq!(cell(&got), *want, "{ty} on {id}");
                assert_eq!(got.clip, None, "{ty} on {id}");
                let shown = s.suggestion(ty, None, &p, None);
                assert_eq!(shown.is_some(), want.is_some(), "{ty} on {id}");
                if let Some(x) = shown {
                    assert_eq!(x.confidence, Confidence::StartingGuess);
                }
            }
        }
    }
}

/// Where the table is blank every place says so, and none makes up a number
/// from the value of another model.
#[test]
fn a_type_without_a_value_says_so_everywhere() {
    for (preset, blank) in [
        (PORTRAIT_3, "vellum"),
        ("silhouette-portrait-4", "heat-transfer-vinyl-glitter"),
        (CAMEO_5, PAPER),
        (ALPHA, "magnet-sheet-thin"),
    ] {
        let d = dirs();
        let (mut s, m) = with_machine(&d, preset);
        let p = plotter(&s, preset);
        // The Job card and the picker, with values of the step, too.
        let mut two = step(blank);
        two.passes = Some(2);
        let mut cap = step(blank);
        cap.blade_setting = Some(3);
        for st in [step(blank), two, cap] {
            let got = s.resolve_material(&st, &p, Some(&m)).unwrap();
            assert_eq!(got.source, ValueSource::NoData, "{blank} on {preset}");
            assert_eq!((got.speed, got.force), (1, 1), "the lowest values");
            assert_eq!(got.note.as_deref(), Some(NO_DATA));
        }
        // The list.
        let rows = materials::rows(
            &s,
            &RowQuery {
                machine: Some(m.clone()),
                ..RowQuery::default()
            },
        );
        let row = rows.iter().find(|r| r.id == blank).unwrap();
        assert_eq!((&row.suggestion, &row.setting), (&None, &None));
        assert!(!row.clipped);
        // The details and the graph.
        let detail = materials::detail(&s, blank, Some(&m)).unwrap();
        assert!(detail.pools.iter().all(|(_, x)| x.is_none()));
        assert!(detail.material.start.is_empty(), "no start mark");
        let areas = materials::envelopes(&s, Some(&m));
        assert!(
            areas
                .iter()
                .all(|(id, hull)| id != blank || hull.is_empty())
        );
        assert!(
            areas
                .iter()
                .any(|(id, hull)| id == VINYL && !hull.is_empty())
        );
        // What an agent reads.
        let got = run(
            &mut s,
            "materials.get",
            json!({ "id": blank, "machine": m.0 }),
        );
        assert_eq!(got["material"]["start"], json!([]));
        assert_eq!(got["pools"][0]["suggestion"], Value::Null);
        // It cannot be saved as "Your setting" either.
        run(&mut s, "job.set_plotter", json!({ "id": preset }));
        run(&mut s, "job.set_material", json!({ "id": blank }));
        let ladder = run(&mut s, "materials.force_ladder", json!({ "id": blank }));
        let forces: Vec<u8> = serde_json::from_value(ladder["forces"].clone()).unwrap();
        let top = p.force_range[1];
        assert!(forces.iter().all(|f| (1..=top).contains(f)), "{forces:?}");
    }
}

/// A copy the person made of a preset, a simulator and a machine with two
/// tool holders have the values of the plotter.
#[test]
fn copies_simulators_and_two_holders_have_the_values_of_the_plotter() {
    let d = dirs();
    own_preset(d.config.path(), "user-four", CAMEO_4);
    let (s, m) = with_machine(&d, "user-four");
    assert_eq!(plotter(&s, "user-four").holders, 2);
    let magnet = step("magnet-sheet-thin");
    for (id, machine) in [
        ("user-four", Some(&m)),
        ("user-four", None),
        ("simulator:silhouette-cameo-4", None),
        (CAMEO_4, None),
    ] {
        let got = s.resolve_material(&magnet, &plotter(&s, id), machine);
        assert_eq!(cell(&got.unwrap()), v(4, 1, 15), "{id}");
    }
}

/// A range the person narrowed clips the value, and the card says so.
#[test]
fn a_narrow_copy_clips_the_value_and_says_so() {
    let d = dirs();
    own_preset(d.config.path(), "user-four", CAMEO_4);
    let file = d.config.path().join("plotters/user-four.toml");
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, text + "force_range = [1, 12]\n").unwrap();
    let (s, m) = with_machine(&d, "user-four");
    let got = s.resolve_material(&step(PAPER), &plotter(&s, "user-four"), Some(&m));
    let got = got.unwrap();
    assert_eq!((got.speed, got.force), (10, 12));
    let clip = got.clip.unwrap();
    assert!(clip.contains("force 15"), "{clip}");
}

/// Force 40 is the top of an Alpha: values above 33 are values there, and a
/// ladder around one stays inside the range.
#[test]
fn force_goes_to_forty_on_the_alpha() {
    let d = dirs();
    let (mut s, m) = with_machine(&d, ALPHA);
    let p = plotter(&s, ALPHA);
    let line = rated(
        &json!({ "app": "0.6.0", "machine": ALPHA, "blade": RATCHET, "blade_depth": 3 }),
        ("r1", &m.0, "cardstock-light"),
        "send",
        (20, 38),
        "worked",
    );
    write_log(&d, &[line]);
    let got = s.resolve_material(&step("cardstock-light"), &p, Some(&m));
    let got = got.unwrap();
    assert_eq!(
        (got.speed, got.force, got.source, got.clip),
        (20, 38, ValueSource::Setting, None)
    );
    let x = s.suggestion("cardstock-light", Some(&m), &p, None).unwrap();
    assert!(x.force > 33 && x.range.1 <= 40, "{x:?}");
    // 40 is 300 g and speed 20 is 200 mm/s.
    assert!((x.grams - f64::from(x.force) * 7.5).abs() < 0.1, "{x:?}");
    assert_eq!(x.speed_mm_s, Some(200.0));
    run(&mut s, "job.set_plotter", json!({ "id": ALPHA }));
    let ladder = run(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "cardstock-light" }),
    );
    let forces: Vec<u8> = serde_json::from_value(ladder["forces"].clone()).unwrap();
    assert!(forces.iter().any(|f| *f > 33), "{forces:?}");
    assert!(forces.iter().all(|f| *f <= 40), "{forces:?}");
}

/// One rated cut as a line of the cut log; `is` has what differs from a cut
/// of copy paper or the like on a machine without a name.
fn rated(
    is: &Value,
    (id, machine, material): (&str, &str, &str),
    origin: &str,
    (speed, force): (u8, u8),
    result: &str,
) -> Value {
    let kiss = !matches!(
        material,
        PAPER | "cardstock-light" | "vellum" | "magnet-sheet-thin"
    );
    let mut record = json!({
        "schema": 1, "app": "0.4.0", "type": material, "machine": CAMEO_2, "blade": RATCHET,
        "cut_intent": if kiss { "kiss" } else { "through" }, "date": "2026-12",
        "origin": origin,
        "cut": [{ "speed": speed, "force": force, "passes": 1, "result": result }],
    });
    for (k, x) in is.as_object().unwrap() {
        record[k] = x.clone();
    }
    json!({
        "kind": "result", "record": record,
        "local": {
            "id": id, "machine_id": machine, "material": material,
            "at": "2026-12-01T10:00:00Z",
        },
    })
}

/// A cut on a Cameo 4 as FlatCraft 0.5.0 logged it: no model, no mapping and
/// a blade without an id of the material data.
fn without_model(depth: u8, app: &str) -> Value {
    json!({ "app": app, "machine": "", "mapping": "", "blade": "first-blade", "blade_depth": depth })
}

/// "Your setting" on a Cameo 2 keeps its numbers, whichever version it was
/// made with.
#[test]
fn your_setting_keeps_its_numbers() {
    for app in ["0.1.0", "0.4.0", "0.5.0"] {
        let d = dirs();
        let s = session(&d);
        let m = s.machines.list[0].id.clone();
        let is = json!({ "app": app, "blade_depth": 2 });
        let line = rated(&is, ("r1", &m.0, PAPER), "send", (5, 11), "worked");
        write_log(&d, &[line]);
        let s = again(&d);
        let got = s
            .resolve_material(&step(PAPER), &plotter(&s, CAMEO_2), Some(&m))
            .unwrap();
        assert_eq!(
            (got.source, got.speed, got.force, got.blade_depth),
            (ValueSource::Setting, 5, 11, Some(2)),
            "{app}"
        );
    }
}

/// Speed and force typed on a step of a project stay, on the Cameo 2 and on
/// the plotters that had no material machine, also where the material has no
/// value now (the Cameo 5).
#[test]
fn values_typed_on_a_step_keep_their_numbers() {
    for preset in [CAMEO_2, CAMEO_4, CAMEO_5] {
        let d = dirs();
        let mut s = session(&d);
        import_svg(&mut s, "square", SQUARE);
        run(&mut s, "job.set_plotter", json!({ "id": preset }));
        run(&mut s, "job.set_material", json!({ "id": PAPER }));
        let typed = json!({ "speed": 6, "force": 21, "passes": 2 });
        run(&mut s, "job.set_overrides", typed);
        let path = d.out.path().join("typed.flatcraft");
        run(&mut s, "project.save", json!({ "path": path }));
        let mut s = again(&d);
        run(&mut s, "project.open", json!({ "path": path }));
        let set = run(&mut s, "job.preview", json!({}))["settings"].clone();
        assert_eq!(
            (&set["speed"], &set["force"], &set["passes"]),
            (&json!(6), &json!(21), &json!(2)),
            "{preset}: {set}"
        );
    }
}

/// A kind of material the person made has its own start value: the numbers
/// of 0.5.0 stay, on the Cameo 2 and on the plotters that start like it.
#[test]
fn own_materials_keep_their_numbers() {
    let d = dirs();
    own_type(d.config.path(), PAPER, "own-paper", "My paper", |text| {
        let head = text.split("\n[[start]]").next().unwrap().to_string();
        head + "\n[[start]]\nmachine = \"silhouette-cameo-2\"\nblade = \"silhouette-ratchet\"\nblade_depth = 2\nspeed = 5\nforce = 10\npasses = 1\nsource = \"mine\"\n"
    });
    let s = session(&d);
    for id in [CAMEO_2, "silhouette-cameo-1", CAMEO_4] {
        let got = s.resolve_material(&step("own-paper"), &plotter(&s, id), None);
        assert_eq!(cell(&got.unwrap()), v(2, 5, 10), "{id}");
    }
    // Nobody rated the shipped one: it has the new value.
    let got = s.resolve_material(&step(PAPER), &plotter(&s, CAMEO_2), None);
    assert_eq!(cell(&got.unwrap()), v(2, 10, 15));
}

/// A type, a rated cut of it (blade, speed and force, then the result), and
/// the speed and force that FlatCraft 0.5.0 suggested after it.
type Rated = (&'static str, (u8, u8, u8), &'static str, (u8, u8));

const RATED_IN_0_5_0: &[Rated] = &[
    ("adhesive-vinyl-permanent", (1, 5, 9), "worked", (5, 8)),
    (
        "adhesive-vinyl-permanent",
        (1, 5, 9),
        "too_shallow",
        (5, 10),
    ),
    ("adhesive-vinyl-permanent", (1, 5, 9), "too_deep", (5, 6)),
    ("heat-transfer-vinyl", (2, 5, 5), "worked", (5, 4)),
    ("heat-transfer-vinyl", (2, 5, 5), "too_shallow", (5, 5)),
    ("heat-transfer-vinyl", (2, 5, 5), "too_deep", (5, 3)),
    ("sticker-paper", (2, 4, 15), "worked", (4, 14)),
    ("sticker-paper", (2, 4, 15), "too_shallow", (4, 18)),
    ("sticker-paper", (2, 4, 15), "too_deep", (4, 10)),
    ("copy-paper", (2, 5, 11), "worked", (5, 10)),
    ("copy-paper", (2, 5, 11), "too_shallow", (5, 13)),
    ("copy-paper", (2, 5, 11), "too_deep", (5, 8)),
    ("cardstock-light", (3, 3, 12), "worked", (3, 11)),
    ("cardstock-light", (3, 3, 12), "too_shallow", (3, 13)),
    ("cardstock-light", (3, 3, 12), "too_deep", (3, 8)),
    ("vellum", (1, 3, 18), "worked", (3, 19)),
    ("vellum", (1, 3, 18), "too_shallow", (3, 23)),
    ("vellum", (1, 3, 18), "too_deep", (3, 13)),
    ("window-cling", (1, 5, 9), "worked", (5, 8)),
    ("window-cling", (1, 5, 9), "too_shallow", (5, 10)),
    ("window-cling", (1, 5, 9), "too_deep", (5, 6)),
    ("magnet-sheet-thin", (4, 1, 22), "worked", (1, 23)),
    ("magnet-sheet-thin", (4, 1, 22), "too_shallow", (1, 29)),
    ("magnet-sheet-thin", (4, 1, 22), "too_deep", (1, 17)),
];

/// Only a type nobody rated gets the new value: the suggestion of a rated
/// one is what it was, to the number. The next cuts move it as before.
#[test]
fn the_suggestion_of_a_rated_type_does_not_move() {
    for (ty, (depth, speed, force), result, was) in RATED_IN_0_5_0 {
        let d = dirs();
        let s = session(&d);
        let m = s.machines.list[0].id.clone();
        let is = json!({ "mapping": "2026-11-30", "blade_depth": depth });
        let line = rated(&is, ("r1", &m.0, ty), "ladder", (*speed, *force), result);
        write_log(&d, &[line]);
        let s = again(&d);
        let p = plotter(&s, CAMEO_2);
        let got = s.resolve_material(&step(ty), &p, None).unwrap();
        assert_eq!(got.source, ValueSource::Suggestion);
        assert_eq!((got.speed, got.force), *was, "{ty} {result} at {force}");
        // Another type is not known by it.
        let other = if *ty == PAPER { VINYL } else { PAPER };
        let want = TABLE.iter().find(|(t, _)| *t == other).unwrap().1[0];
        let got = s.resolve_material(&step(other), &p, None).unwrap();
        assert_eq!(cell(&got), want);
    }
}

/// Cuts that say nothing (other, a newer version) do not keep an old value.
#[test]
fn only_old_ratings_keep_an_old_value() {
    let d = dirs();
    let s = session(&d);
    let m = s.machines.list[0].id.clone();
    let is = json!({ "blade_depth": 2 });
    let line = rated(&is, ("r1", &m.0, PAPER), "send", (5, 11), "other");
    write_log(&d, &[line]);
    let s = again(&d);
    let got = s.resolve_material(&step(PAPER), &plotter(&s, CAMEO_2), None);
    assert_eq!(cell(&got.unwrap()), v(2, 10, 15));
}

/// Cuts logged on a Cameo 4 before it had a material machine load and keep
/// their rating. They count for the suggestion, but make no "Your setting"
/// the person never saw.
#[test]
fn old_cuts_without_a_model_count_and_make_no_setting() {
    for (preset, first) in [("silhouette-cameo-1", "user-one"), (CAMEO_4, "user-four")] {
        let d = dirs();
        own_preset(d.config.path(), first, preset);
        let (_, m) = with_machine(&d, preset);
        let lines: Vec<Value> = [
            ("r1", 19, "worked"),
            ("r2", 20, "worked"),
            ("r3", 12, "too_shallow"),
        ]
        .map(|(id, force, result)| {
            rated(
                &without_model(2, "0.5.0"),
                (id, &m.0, PAPER),
                "send",
                (10, force),
                result,
            )
        })
        .into();
        write_log(&d, &lines);
        let s = again(&d);
        let p = plotter(&s, preset);
        let log = s.cut_log();
        assert_eq!(log.records.len(), 3);
        assert_eq!(log.records[0].record.cut[0].result, CutResult::Worked);
        assert_eq!(log.records[0].record.cut[0].force, 19);
        let got = s.resolve_material(&step(PAPER), &p, Some(&m)).unwrap();
        assert_eq!(got.source, ValueSource::Suggestion, "{preset}: no setting");
        let x = s.suggestion(PAPER, Some(&m), &p, None).unwrap();
        assert_ne!(
            x.confidence,
            Confidence::StartingGuess,
            "{preset}: they count"
        );
        assert!((13..=20).contains(&x.force), "{preset}: {x:?}");
        let detail = materials::detail(&s, PAPER, Some(&m)).unwrap();
        assert_eq!(detail.cuts.len(), 3, "{preset}");
        // The file is as it was.
        let text = std::fs::read_to_string(d.config.path().join(cutlog::FILE)).unwrap();
        assert_eq!(text.lines().count(), 3);
        assert!(text.contains(r#""machine":"""#));
    }
}

/// An old cut without a model that failed with the values of a setting made
/// since does not end that setting, whatever its time says.
#[test]
fn old_cuts_without_a_model_end_no_setting() {
    let d = dirs();
    let (_, m) = with_machine(&d, CAMEO_4);
    let is = json!({
        "app": "0.6.0", "machine": CAMEO_4, "mapping": "2026-12-29", "blade_depth": 2,
    });
    let setting = rated(&is, ("r1", &m.0, PAPER), "send", (10, 18), "worked");
    let mut old = rated(
        &without_model(2, "0.5.0"),
        ("r2", &m.0, PAPER),
        "send",
        (10, 18),
        "too_shallow",
    );
    old["local"]["at"] = "2026-12-20T10:00:00Z".into();
    write_log(&d, &[setting, old]);
    let s = again(&d);
    let detail = materials::detail(&s, PAPER, Some(&m)).unwrap();
    assert!(
        matches!(detail.setting, SettingState::Active(_)),
        "{:?}",
        detail.setting
    );
    let got = s.resolve_material(&step(PAPER), &plotter(&s, CAMEO_4), Some(&m));
    let got = got.unwrap();
    assert_eq!((got.source, got.force), (ValueSource::Setting, 18));
}

/// The first blade of a plotter had no id of the material data: its cuts are
/// not of "another blade" now.
#[test]
fn the_first_blade_is_the_same_blade_as_before() {
    let d = dirs();
    let (s, m) = with_machine(&d, CAMEO_4);
    let is = |was, now| s.two_blades((Some(&m), was), (Some(&m), now));
    assert_eq!(is("first-blade", RATCHET), None);
    assert!(is("another-one", RATCHET).is_some());
}

/// A cut made and rated with this version on a Cameo 4 makes a setting.
#[test]
fn a_new_rating_on_a_cameo_4_makes_a_setting() {
    let d = dirs();
    own_preset(d.config.path(), "user-four", CAMEO_4);
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": "user-four" }));
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    run(&mut s, "job.send", json!({}));
    let entry = s.cut_log().entries.last().unwrap().id.clone();
    rate_all(&mut s, &entry, true, "").unwrap();
    let r = s.cut_log().records.last().unwrap().record.clone();
    assert_eq!((r.machine.as_str(), r.blade.as_str()), (CAMEO_4, RATCHET));
    let doc = &s.doc().document;
    let got = s.resolve_step(doc, doc.job.primary()).unwrap();
    assert_eq!(
        (got.source, got.speed, got.force),
        (ValueSource::Setting, 10, 15)
    );
}

/// The whole log of a cut that FlatCraft 0.5.0 made on a copy of the Cameo 4
/// and the person rated: the cut, then its result.
#[test]
fn a_rated_cut_of_0_5_0_on_a_cameo_4_still_counts() {
    let d = dirs();
    own_preset(d.config.path(), "user-four", CAMEO_4);
    let (_, m) = with_machine(&d, "user-four");
    let cut = json!({
        "kind": "cut", "id": "c1", "date": "2026-12-20T10:00:00Z", "document": "flatcraft-job",
        "plotter_id": "user-four", "plotter": "Four", "material_id": PAPER,
        "material": "Copy paper", "mat_id": "mat-12x12", "mat": "Mat 12x12", "speed": 5,
        "force": 10, "passes": 1, "strategy": "quality", "keep_mode": "pieces",
        "size": { "bytes": 161, "toolpaths": 1, "cut_mm": 200.5, "travel_mm": 7.1 },
        "target": { "kind": "file", "files": ["flatcraft-job.gpgl"] },
        "machine_id": m.0, "machine": "Mine", "end": { "state": "done" },
        "steps": [{
            "name": "Step 1", "tool": "blade", "material_id": PAPER, "material": "Copy paper",
            "speed": 5, "force": 10, "passes": 1, "state": "done", "blade_depth": 2,
            "cut_intent": "through", "step_id": 1, "material_type": PAPER, "cut_mm": 200.5,
        }],
        "blade_depth": 2, "cut_intent": "through",
    });
    let is = json!({
        "app": "0.5.0", "product": "", "reported_as": "Copy paper", "machine": "",
        "mapping": "", "blade": "", "blade_depth": 2, "blade_age": "",
    });
    let mut result = rated(&is, ("r1", &m.0, PAPER), "send", (5, 10), "worked");
    result["local"]["entry"] = "c1".into();
    result["local"]["step"] = 0.into();
    write_log(&d, &[cut, result]);
    let s = again(&d);
    let p = plotter(&s, "user-four");
    let got = s.resolve_material(&step(PAPER), &p, Some(&m)).unwrap();
    assert_eq!(
        got.source,
        ValueSource::Suggestion,
        "no setting by accident"
    );
    let x = s.suggestion(PAPER, Some(&m), &p, None).unwrap();
    assert_ne!(x.confidence, Confidence::StartingGuess, "it counts: {x:?}");
    assert!(x.force < 15, "10 worked: {x:?}");
    // The cut says no wrong things about its blade.
    let log = s.cut_log();
    assert_eq!(log.entries.len(), 1);
    assert_eq!(log.records[0].record.cut[0].result, CutResult::Worked);
}
