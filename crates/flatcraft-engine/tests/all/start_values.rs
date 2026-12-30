//! Start values for every Silhouette, and what they must not move: the
//! person's settings, rated cuts, typed values and own materials.

use crate::common;

use std::path::Path;

use common::{Dirs, dirs, import_svg, own_type, rate_all, run, session};
use flatcraft_core::document::{Step, StepId, Tool};
use flatcraft_device::profile::PlotterProfile;
use flatcraft_device::{PresetInfo, ProfileStore};
use flatcraft_engine::cutlog;
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::materials::{self, NarrowWhy, RowQuery, narrow_ladder};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_materials::record::CutResult;
use flatcraft_materials::resolved::NO_DATA;
use flatcraft_materials::setting::SettingState;
use flatcraft_materials::suggest::{Confidence, NoRange, Suggestion};
use flatcraft_materials::{MaterialProfile, ValueSource};
use serde_json::{Value, json};

const CAMEO_2: &str = "silhouette-cameo-2";
const CAMEO_4: &str = "silhouette-cameo-4";
const PORTRAIT_3: &str = "silhouette-portrait-3";
const CAMEO_5: &str = "silhouette-cameo-5";
const ALPHA: &str = "silhouette-cameo-5-alpha";
const RATCHET: &str = "silhouette-ratchet";
const PAPER: &str = "copy-paper";
const OWN: &str = "own-paper";
const VINYL: &str = "adhesive-vinyl-permanent";
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="50mm" viewBox="0 0 50 50"><rect width="50" height="50"/></svg>"#;

/// Blade, speed, force and passes.
type Cell = (u8, u8, u8, u32);

const fn v(blade: u8, speed: u8, force: u8) -> Cell {
    (blade, speed, force, 1)
}

/// The presets of each column of the table. The Alphas have the values of the
/// Cameo 5 on their own scale: 40 is 300 g there, not 33.
const COLUMNS: [&[&str]; 5] = [
    &[
        "silhouette-cameo-1",
        CAMEO_2,
        "silhouette-cameo-3",
        "silhouette-portrait-1",
    ],
    &[CAMEO_4, "silhouette-cameo-4-plus", "silhouette-cameo-4-pro"],
    &[PORTRAIT_3, "silhouette-portrait-4"],
    &[CAMEO_5, "silhouette-cameo-pro-mk2"],
    &[ALPHA, "silhouette-cameo-5-alpha-plus"],
];

/// A type with the same value in the first three columns.
const fn row(
    ty: &str,
    (blade, speed): (u8, u8),
    force: u8,
    on_the_5: u8,
    on_an_alpha: u8,
) -> (&str, [Cell; 5]) {
    let first = v(blade, speed, force);
    let five = v(blade, speed, on_the_5);
    (
        ty,
        [first, first, first, five, v(blade, speed, on_an_alpha)],
    )
}

const TABLE: [(&str, [Cell; 5]); 14] = [
    row(VINYL, (1, 5), 10, 8, 9),
    row("adhesive-vinyl-removable", (1, 5), 10, 8, 9),
    row("heat-transfer-vinyl", (2, 8), 4, 4, 4),
    row("heat-transfer-vinyl-glitter", (3, 4), 18, 11, 13),
    row("heat-transfer-vinyl-flock", (2, 4), 14, 9, 10),
    row("sticker-paper", (2, 8), 14, 9, 10),
    row(PAPER, (2, 10), 15, 10, 12),
    row("cardstock-light", (3, 4), 20, 14, 16),
    row("cardstock-heavy", (7, 2), 33, 23, 27),
    row("kraft-paper", (3, 3), 20, 14, 16),
    row("vellum", (1, 6), 19, 13, 15),
    row("stencil-film", (1, 5), 4, 4, 4),
    row("window-cling", (2, 8), 14, 9, 10),
    (
        "magnet-sheet-thin",
        [
            v(4, 1, 30),
            v(4, 1, 15),
            v(4, 1, 25),
            v(4, 1, 15),
            v(4, 1, 18),
        ],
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
    assert_eq!(m.source, ValueSource::Suggestion, "{}", m.id);
    let blade = m.blade_depth.expect("a cap");
    (blade, m.speed, m.force, m.passes)
}

/// A kind of material the person made: copy paper with the start values
/// `starts` (machine, speed, force).
fn own_paper(d: &Dirs, starts: &[(&str, u8, u8)]) {
    own_type(d.config.path(), PAPER, OWN, "My paper", |text| {
        let mut own = text.split("\n[[start]]").next().unwrap().to_string();
        for (machine, speed, force) in starts {
            own += &format!(
                "\n[[start]]\nmachine = \"{machine}\"\nblade = \"silhouette-ratchet\"\nblade_depth = 2\nspeed = {speed}\nforce = {force}\npasses = 1\nsource = \"mine\"\n"
            );
        }
        own
    });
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
                let shown = s.suggestion(ty, None, &p, None).unwrap();
                assert_eq!(shown.confidence, Confidence::StartingGuess);
            }
        }
    }
}

/// A kind of material without any start value: every place says so, and none
/// makes up a number.
#[test]
fn a_type_without_a_value_says_so_everywhere() {
    let blank = OWN;
    for preset in [CAMEO_2, PORTRAIT_3, CAMEO_5, ALPHA] {
        let d = dirs();
        own_paper(&d, &[]);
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
        assert_eq!(narrow_ladder(&s, blank, &m), Err(NarrowWhy::NoData));
        // The force ladder is a way out.
        run(&mut s, "job.set_plotter", json!({ "id": preset }));
        run(&mut s, "job.set_material", json!({ "id": blank }));
        let ladder = run(&mut s, "materials.force_ladder", json!({ "id": blank }));
        let forces: Vec<u8> = serde_json::from_value(ladder["forces"].clone()).unwrap();
        let top = p.force_range[1];
        assert!(forces.iter().all(|f| (1..=top).contains(f)), "{forces:?}");
    }
}

/// What works for a material without values is what the refusal names: a
/// force ladder, or a typed force. The test cut is refused like the design.
#[test]
fn the_refusal_names_the_ways_that_work() {
    let d = dirs();
    own_paper(&d, &[]);
    own_preset(d.config.path(), "user-five", CAMEO_5);
    let mut s = session(&d);
    let square = import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": "user-five" }));
    run(&mut s, "job.set_material", json!({ "id": OWN }));
    let peel = json!({ "preset": "peel_test", "place": "free_spot" });
    let peel = run(&mut s, "tools.test_patterns", peel)["id"].clone();
    for ids in [json!([square]), json!([peel])] {
        let e = s.execute("job.send", json!({ "ids": ids }), Origin::User);
        assert_eq!(e.unwrap_err(), CommandError::Refused(NO_DATA.into()));
    }
    assert!(NO_DATA.contains("force ladder") && NO_DATA.contains("type a force"));
    assert!(!NO_DATA.contains("test cut"), "that one is refused");
    // Both ways work.
    run(&mut s, "object.delete", json!({ "ids": [peel] }));
    let ladder = run(&mut s, "materials.force_ladder", json!({ "id": OWN }));
    run(&mut s, "job.send", json!({ "ids": [ladder["id"]] }));
    run(&mut s, "job.set_overrides", json!({ "force": 12 }));
    run(&mut s, "job.send", json!({ "ids": [square] }));
    assert_eq!(s.cut_log().entries.len(), 2);
}

/// A worked out value is a starting guess that says from which model it is,
/// for people and agents. A value of the model itself says nothing.
#[test]
fn a_worked_out_value_says_from_which_model() {
    for (preset, ty, from) in [
        (CAMEO_5, PAPER, Some("Cameo 4")),
        ("silhouette-cameo-pro-mk2", PAPER, Some("Cameo 4")),
        (ALPHA, PAPER, Some("Cameo 5")),
        (ALPHA, VINYL, Some("Cameo 5")),
        (CAMEO_5, VINYL, None),
        (CAMEO_4, PAPER, None),
        (PORTRAIT_3, "vellum", None),
    ] {
        let d = dirs();
        let (mut s, m) = with_machine(&d, preset);
        let of = json!({ "id": ty, "machine": m.0 });
        let got = run(&mut s, "materials.get", of);
        let start = got["material"]["start"].as_array().unwrap();
        assert_eq!(start.len(), 1, "{ty} on {preset}");
        assert_eq!(start[0]["machine"], preset);
        assert_eq!(
            start[0].get("worked_out_from"),
            from.map(Value::from).as_ref()
        );
        let want = match from {
            Some(from) => format!("Worked out from the {from}."),
            None => "From the starting guess.".into(),
        };
        let suggestion = &got["pools"][0]["suggestion"];
        assert_eq!(suggestion["based_on"], json!(want), "{ty} on {preset}");
        assert_eq!(suggestion["confidence"], "starting_guess");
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
    let is = json!({ "app": "0.6.0", "machine": ALPHA, "blade": RATCHET, "blade_depth": 3 });
    let mut lines = Vec::new();
    for (i, (force, result)) in [
        (34, "too_shallow"),
        (35, "too_shallow"),
        (34, "too_shallow"),
        (39, "worked"),
        (38, "worked"),
    ]
    .into_iter()
    .enumerate()
    {
        let of = (&*format!("r{i}"), &*m.0, "cardstock-light");
        lines.push(rated(&is, of, "send", (20, force), result));
    }
    write_log(&d, &lines);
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

/// The two lines of a cut of copy paper that FlatCraft 0.5.0 made on a
/// plotter without a material machine, and that the person rated.
fn old_cut(
    id: &str,
    m: &MachineId,
    plotter: &str,
    (speed, force): (u8, u8),
    result: &str,
) -> [Value; 2] {
    let cut = json!({
        "kind": "cut", "id": format!("c-{id}"), "date": "2026-12-20T10:00:00Z",
        "document": "flatcraft-job",
        "plotter_id": plotter, "plotter": "Four", "material_id": PAPER,
        "material": "Copy paper", "mat_id": "mat-12x12", "mat": "Mat 12x12", "speed": speed,
        "force": force, "passes": 1, "strategy": "quality", "keep_mode": "pieces",
        "size": { "bytes": 161, "toolpaths": 1, "cut_mm": 200.5, "travel_mm": 7.1 },
        "target": { "kind": "file", "files": ["flatcraft-job.gpgl"] },
        "machine_id": m.0, "machine": "Mine", "end": { "state": "done" },
        "steps": [{
            "name": "Step 1", "tool": "blade", "material_id": PAPER, "material": "Copy paper",
            "speed": speed, "force": force, "passes": 1, "state": "done", "blade_depth": 2,
            "cut_intent": "through", "step_id": 1, "material_type": PAPER, "cut_mm": 200.5,
        }],
        "blade_depth": 2, "cut_intent": "through",
    });
    let is = json!({
        "app": "0.5.0", "product": "", "reported_as": "Copy paper", "machine": "",
        "mapping": "", "blade": "", "blade_depth": 2, "blade_age": "",
    });
    let mut rating = rated(&is, (id, &m.0, PAPER), "send", (speed, force), result);
    rating["local"]["entry"] = format!("c-{id}").into();
    rating["local"]["step"] = 0.into();
    [cut, rating]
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
/// the plotters that had no material machine.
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

/// A kind of material the person made with 0.5.0 has a start value for the
/// Cameo 2 only. The numbers stay there and on the plotters that start like
/// it, and the others have them worked out: a value on every Silhouette.
#[test]
fn own_materials_have_a_value_on_every_silhouette() {
    let d = dirs();
    own_paper(&d, &[(CAMEO_2, 5, 10)]);
    let s = session(&d);
    for (presets, force) in COLUMNS.iter().zip([10, 10, 10, 7, 8]) {
        for id in *presets {
            let got = s.resolve_material(&step(OWN), &plotter(&s, id), None);
            assert_eq!(cell(&got.unwrap()), v(2, 5, force), "{id}");
        }
    }
    // The file is as it was.
    let file = d.config.path().join(flatcraft_materials::own::OWN_DIR);
    let text = std::fs::read_to_string(file.join("types/own-paper.toml")).unwrap();
    assert_eq!(text.matches("[[start]]").count(), 1);
}

/// One made for a Cameo 5 only is not in the row of the older ones, and still
/// has a value there: 8 is about 73 g.
#[test]
fn a_start_for_one_newer_plotter_counts_on_the_others_too() {
    let d = dirs();
    own_paper(&d, &[(CAMEO_5, 20, 8)]);
    let s = session(&d);
    // The Cameo 2 has no speed above 10.
    for (presets, (speed, force)) in
        (COLUMNS.iter()).zip([(10, 10), (20, 11), (20, 11), (20, 8), (20, 9)])
    {
        for id in *presets {
            let got = s.resolve_material(&step(OWN), &plotter(&s, id), None);
            let got = got.unwrap();
            assert_eq!(cell(&got), v(2, speed, force), "{id}");
            assert_eq!(got.clip, None, "{id}");
        }
    }
}

/// FlatCraft does not know the force of a cutter with a panel: nothing is
/// worked out for it.
#[test]
fn a_panel_cutter_gets_no_worked_out_value() {
    let d = dirs();
    let s = session(&d);
    for id in ["jinka-xl-pro-721", "file-output-hpgl"] {
        let p = plotter(&s, id);
        assert!(s.suggestion(PAPER, None, &p, None).is_none(), "{id}");
        let got = s.resolve_material(&step(PAPER), &p, None).unwrap();
        assert_eq!(got.source, ValueSource::NoMachine, "{id}");
    }
    // "Narrow it down" is about the machine there, not about the material.
    let d = dirs();
    let (s, m) = with_machine(&d, "jinka-xl-pro-721");
    assert_eq!(narrow_ladder(&s, PAPER, &m), Err(NarrowWhy::NoMachine));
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
        .into_iter()
        .flat_map(|(id, force, result)| old_cut(id, &m, preset, (10, force), result))
        .collect();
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
        assert_eq!(text.lines().count(), 6);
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
    let [cut, old] = old_cut("r2", &m, CAMEO_4, (10, 18), "too_shallow");
    // Newer than the setting.
    assert!(setting["local"]["at"].as_str() < Some("2026-12-02"));
    let mut old = old;
    old["local"]["at"] = "2026-12-20T10:00:00Z".into();
    write_log(&d, &[setting, cut, old]);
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
    write_log(&d, &old_cut("r1", &m, "user-four", (5, 10), "worked"));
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

/// The machine was a Cameo 4 and has another preset now: its old cuts are of
/// the Cameo 4. Without the cut (it is archived) nobody knows, so the result
/// stays without a model.
#[test]
fn old_cuts_of_a_switched_machine_are_of_the_old_model() {
    let d = dirs();
    let (_, m) = with_machine(&d, CAMEO_2);
    let [cut, with] = old_cut("r1", &m, CAMEO_4, (10, 19), "worked");
    let [_, without] = old_cut("r2", &m, CAMEO_4, (10, 20), "worked");
    write_log(&d, &[cut, with, without]);
    let s = again(&d);
    let log = s.cut_log();
    let models: Vec<&str> = (log.records.iter())
        .map(|r| r.record.machine.as_str())
        .collect();
    assert_eq!(models, [CAMEO_4, ""]);
    let detail = materials::detail(&s, PAPER, Some(&m)).unwrap();
    assert!(matches!(detail.setting, SettingState::None));
}

/// The suggestion for `material` on a Cameo 2 after ladder squares at the
/// given speed and force.
fn after_a_ladder(material: &str, cap: u8, squares: &[((u8, u8), &str)]) -> Suggestion {
    let cuts: Vec<_> = squares.iter().map(|(v, r)| (*v, *r, NOW)).collect();
    after_cuts(material, cap, &cuts)
}

/// A day of the cuts of today, and one long ago: such a cut weighs less.
const NOW: &str = "2026-12-01T10:00:00Z";
const LONG_AGO: &str = "2025-01-10T10:00:00Z";

/// As [`after_a_ladder`], for cuts of different days.
fn after_cuts(material: &str, cap: u8, squares: &[((u8, u8), &str, &str)]) -> Suggestion {
    let d = dirs();
    let (_, m) = with_machine(&d, CAMEO_2);
    let is = json!({ "blade_depth": cap });
    let lines: Vec<Value> = (squares.iter().enumerate())
        .map(|(i, (values, result, at))| {
            let id = format!("r{i}");
            let mut line = rated(&is, (&id, &m.0, material), "ladder", *values, result);
            line["local"]["at"] = (*at).into();
            line["record"]["date"] = at[..7].into();
            line
        })
        .collect();
    write_log(&d, &lines);
    let s = again(&d);
    let p = plotter(&s, CAMEO_2);
    let shown = s.suggestion(material, Some(&m), &p, None).unwrap();
    // The job cuts with it, and it lies in the range it names.
    let cut = s.resolve_material(&step(material), &p, Some(&m)).unwrap();
    assert_eq!((cut.speed, cut.force), (shown.speed, shown.force));
    assert!((shown.range.0..=shown.range.1).contains(&shown.force));
    assert_eq!(shown.counts.own, squares.len());
    shown
}

/// The person's own ratings win over the start value and the fit.
#[test]
fn a_suggestion_never_goes_against_your_own_ratings() {
    let card = |force, result| after_a_ladder("cardstock-light", 3, &[((4, force), result)]);
    let paper = |force, result| after_a_ladder(PAPER, 2, &[((10, force), result)]);
    assert_eq!(card(12, "worked").force, 12);
    let deep = card(12, "too_deep");
    assert!(deep.force <= 11 && deep.range.1 <= 11, "{deep:?}");
    assert!(paper(11, "too_deep").force <= 10);
    let shallow = paper(10, "too_shallow");
    assert!(shallow.force >= 11 && shallow.range.0 >= 11, "{shallow:?}");
    // The start value is 15: shallow above it moves the suggestion up.
    assert!(paper(17, "too_shallow").force >= 18);
    // Nothing below force 1, nothing above 33.
    assert_eq!(paper(1, "too_deep").force, 1);
    assert_eq!(paper(33, "too_shallow").force, 33);
    // Without a rating: the start value.
    assert_eq!(after_a_ladder("cardstock-light", 3, &[]).force, 20);
    assert_eq!(after_a_ladder(PAPER, 2, &[]).force, 15);
}

/// Several ratings bound it together, and what contradicts itself is left to
/// the fit.
#[test]
fn several_ratings_of_yours_bound_the_suggestion_together() {
    let paper = |squares: &[(u8, &str)]| {
        let at_ten: Vec<_> = squares.iter().map(|(f, r)| ((10, *f), *r)).collect();
        after_a_ladder(PAPER, 2, &at_ten).force
    };
    assert_eq!(paper(&[(8, "too_shallow"), (10, "too_deep")]), 9);
    let next_to_each_other = paper(&[(9, "too_shallow"), (10, "too_deep")]);
    assert!([9, 10].contains(&next_to_each_other));
    // A good one is closer than the two others.
    assert_eq!(
        paper(&[(8, "too_shallow"), (10, "worked"), (14, "too_deep")]),
        10
    );
    let good = paper(&[(9, "worked"), (11, "worked")]);
    assert!((9..=11).contains(&good), "{good}");
    // Good at 12 and not through at 12: more force, as the line of the
    // ended setting says. What does not contradict still holds.
    assert!(paper(&[(12, "worked"), (12, "too_shallow")]) > 12);
    let below = paper(&[(12, "worked"), (12, "too_shallow"), (14, "too_deep")]);
    assert!(below < 14, "{below}");
    // Too deep at 9 and not through at 12 cannot both be true.
    let fit = paper(&[(9, "too_deep"), (12, "too_shallow")]);
    assert!((1..=33).contains(&fit), "{fit}");
}

/// Ratings at another speed count while there is none at the speed of the
/// suggestion: 0.6.0 starts some materials faster than 0.5.0 did.
#[test]
fn ratings_at_another_speed_count_too() {
    let paper = |cuts: &[((u8, u8), &str, &str)]| after_cuts(PAPER, 2, cuts).force;
    let card = |values, result, at| {
        let s = after_cuts("cardstock-light", 3, &[(values, result, at)]);
        assert_eq!(s.speed, 4, "the start speed");
        s.force
    };
    let ladder = [
        ((5, 8), "too_shallow", NOW),
        ((5, 10), "too_deep", NOW),
        ((5, 12), "too_deep", NOW),
    ];
    assert_eq!(paper(&ladder), 9);
    for at in [NOW, LONG_AGO] {
        assert!(card((3, 12), "too_deep", at) <= 11, "{at}");
        assert!(card((3, 6), "too_deep", at) <= 5, "{at}");
        assert!(card((3, 30), "too_shallow", at) >= 31, "{at}");
    }
    assert!(paper(&[((5, 5), "too_deep", NOW)]) <= 4);
}

/// Each side goes by the cuts at the speed of the suggestion when it has
/// some.
#[test]
fn a_cut_at_the_new_speed_beats_an_older_one_at_the_old_speed() {
    let paper = |cuts: &[((u8, u8), &str, &str)]| {
        let s = after_cuts(PAPER, 2, cuts);
        assert_eq!(s.speed, 10);
        s.force
    };
    // The same side: 8 was too deep at the old speed, 12 is now.
    let deep = [
        ((5, 8), "too_deep", LONG_AGO),
        ((10, 10), "too_shallow", NOW),
        ((10, 12), "too_deep", NOW),
    ];
    assert_eq!(paper(&deep), 11);
    // Two sides that contradict each other.
    let sides = [
        ((5, 17), "too_shallow", LONG_AGO),
        ((10, 12), "too_deep", NOW),
    ];
    assert!(paper(&sides) <= 11);
    let good = [((5, 11), "too_deep", LONG_AGO), ((10, 13), "worked", NOW)];
    assert_eq!(paper(&good), 13);
}

/// Of two ratings of the same force the later one counts, and what does not
/// contradict it still holds.
#[test]
fn a_contradiction_drops_only_what_contradicts() {
    let paper = |cuts: &[((u8, u8), &str, &str)]| after_cuts(PAPER, 2, cuts);
    let sharp = paper(&[
        ((10, 15), "worked", LONG_AGO),
        ((10, 15), "too_deep", NOW),
        ((10, 13), "worked", NOW),
    ]);
    assert!([13, 14].contains(&sharp.force), "{sharp:?}");
    assert!(sharp.range.1 < 15, "{sharp:?}");
    // Whatever stands first in the log.
    let turned = paper(&[
        ((10, 13), "worked", NOW),
        ((10, 15), "too_deep", NOW),
        ((10, 15), "worked", LONG_AGO),
    ]);
    assert_eq!((turned.force, turned.range), (sharp.force, sharp.range));
    // Worked, then too deep at the same force, on one day.
    let deep = paper(&[((10, 12), "worked", NOW), ((10, 12), "too_deep", NOW)]);
    assert!(deep.force <= 11 && deep.range.1 <= 11, "{deep:?}");
    // 9 and 12 contradict each other. 6 and 14 do not.
    let both = paper(&[
        ((10, 6), "too_shallow", NOW),
        ((10, 9), "too_deep", NOW),
        ((10, 12), "too_shallow", NOW),
        ((10, 14), "too_deep", NOW),
    ]);
    assert!((7..=13).contains(&both.force), "{both:?}");
    assert!(both.range.0 >= 7 && both.range.1 <= 13, "{both:?}");
}

/// The range has every force that worked, also far from the start value.
#[test]
fn the_range_has_the_forces_that_worked() {
    let paper = |cuts: &[((u8, u8), &str, &str)]| after_cuts(PAPER, 2, cuts);
    for force in [4, 25] {
        let s = paper(&[((10, force), "worked", NOW)]);
        assert_eq!((s.force, s.no_range), (force, None));
    }
    let two = paper(&[((10, 5), "worked", NOW), ((10, 25), "worked", NOW)]);
    assert!(two.range.0 <= 5 && two.range.1 >= 25, "{two:?}");
    // Without one there may be no range, and the reason is the true one.
    let deep = [((10, 9), "too_deep", NOW), ((10, 12), "too_deep", NOW)];
    assert_eq!(paper(&deep).no_range, Some(NoRange::TooFewCuts));
    let both = [((10, 9), "too_deep", NOW), ((10, 12), "too_shallow", NOW)];
    let both = paper(&both);
    assert_eq!(both.no_range, Some(NoRange::CutsDisagree), "{both:?}");
}

/// A pen step without numbers of its own, as the arrow of 0.5.0 and
/// `job.set_overrides` with null leave it, draws like a new pen step and not
/// with what cuts the material.
#[test]
fn a_pen_step_without_numbers_draws_like_a_new_one() {
    let old: Step = serde_json::from_value(json!({
        "id": 1, "name": "Step 1", "tool": "pen", "material_id": PAPER,
        "speed": null, "force": null, "passes": null, "strategy": "quality",
    }))
    .unwrap();
    let d = dirs();
    own_preset(d.config.path(), "user-two", CAMEO_2);
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": "user-two" }));
    run(&mut s, "job.set_material", json!({ "id": PAPER }));
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let none = json!({ "speed": null, "force": null });
    run(&mut s, "job.set_overrides", none);
    let now = s.doc().document.job.primary().clone();
    assert_eq!((now.tool, now.speed, now.force), (old.tool, None, None));
    let m = s
        .resolve_material(&old, &plotter(&s, "user-two"), None)
        .unwrap();
    assert_eq!((m.speed, m.force), (10, 15), "what cuts the paper");
    let values = (materials::speed_of(&old, &m), materials::force_of(&old, &m));
    assert_eq!(values, (5, 10));
    run(&mut s, "job.send", json!({}));
    let e = s.cut_log().entries.last().unwrap().clone();
    assert_eq!((e.speed, e.force), (5, 10));
    let blade = Step {
        tool: Tool::Blade,
        ..old
    };
    assert_eq!(materials::force_of(&blade, &m), 15);
}

/// An own material with values for several plotters and none in the row of
/// this one: the one that presses the least is worked out, wherever it
/// stands in the file. Force 9 of a Cameo 5 is less than 12 of an Alpha.
#[test]
fn the_gentlest_of_several_starts_is_worked_out() {
    for starts in [
        [(CAMEO_5, 20, 9), (ALPHA, 20, 12)],
        [(ALPHA, 20, 12), (CAMEO_5, 20, 9)],
    ] {
        let both = dirs();
        own_paper(&both, &starts);
        let one = dirs();
        own_paper(&one, &[(CAMEO_5, 20, 9)]);
        let value = |d: &Dirs| {
            let s = session(d);
            let got = s.resolve_material(&step(OWN), &plotter(&s, CAMEO_4), None);
            cell(&got.unwrap())
        };
        assert_eq!(value(&both), value(&one));
    }
}

/// A product of the person's own with a value of its own has that one worked
/// out, also where its type has a written value.
#[test]
fn an_own_products_value_wins_over_the_types_written_one() {
    let d = dirs();
    let dir = d.config.path().join(flatcraft_materials::own::OWN_DIR);
    std::fs::create_dir_all(dir.join("products")).unwrap();
    std::fs::write(
        dir.join("products/own-foil.toml"),
        format!("id = \"own-foil\"\ntype = \"{VINYL}\"\nbrand = \"\"\nproduct = \"My foil\"\n\n[[start]]\nmachine = \"{CAMEO_2}\"\nblade = \"{RATCHET}\"\nblade_depth = 1\nspeed = 5\nforce = 20\npasses = 1\nsource = \"mine\"\n"),
    )
    .unwrap();
    let s = session(&d);
    // The type has 8 written for the Cameo 5.
    let of = |id: &str| {
        let got = s.resolve_material(&step(id), &plotter(&s, CAMEO_5), None);
        cell(&got.unwrap())
    };
    assert_eq!(of(VINYL), v(1, 5, 8));
    assert_eq!(of("own-foil"), v(1, 5, 14));
}

/// "Save as my setting" names what works for a material without values.
#[test]
fn nothing_to_save_names_what_works() {
    let why = materials::NOTHING_TO_SAVE;
    assert!(why.contains("force ladder") && why.contains("type the force"));
    assert!(!why.contains("Cut a test"), "that one is refused: {why}");
}
