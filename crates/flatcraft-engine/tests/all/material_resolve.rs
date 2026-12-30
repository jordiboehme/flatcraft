//! What a job step cuts with: the session resolves a step into a
//! `MaterialProfile` from the material database ("Your setting", the
//! suggestion, the fallbacks).

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Dirs, dirs, run, session};
use flatcraft_core::document::{Step, StepId};
use flatcraft_device::profile::PlotterProfile;
use flatcraft_engine::cutlog;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::session::Session;
use flatcraft_materials::own::OWN_DIR;
use flatcraft_materials::resolved::NO_DATA;
use flatcraft_materials::{Database, Materials, ValueSource};
use serde_json::{Value, json};

const CAMEO: &str = "silhouette-cameo-2";

fn plotter(s: &Session, id: &str) -> PlotterProfile {
    s.profiles.plotter(id).unwrap()
}

fn step(material: &str) -> Step {
    Step::new(StepId(0), "Step 1", material)
}

fn machine(s: &Session) -> MachineId {
    s.machines.list[0].id.clone()
}

/// A rated send of copy paper at blade 2, speed 5, one pass.
fn result_line(id: &str, machine_id: &str, force: u8, result: &str, at: &str) -> Value {
    result_line_at(id, machine_id, 2, force, result, at)
}

/// A rated send of copy paper at blade `depth`, speed 5, one pass.
fn result_line_at(
    id: &str,
    machine_id: &str,
    depth: u8,
    force: u8,
    result: &str,
    at: &str,
) -> Value {
    json!({
        "kind": "result",
        "record": {
            "schema": 1, "app": "0.1.0", "type": "copy-paper",
            "machine": CAMEO, "mapping": "2026-11-30", "blade": "silhouette-ratchet",
            "blade_depth": depth, "cut_intent": "through", "date": "2026-12",
            "origin": "send",
            "cut": [{ "speed": 5, "force": force, "passes": 1, "result": result }],
        },
        "local": {
            "id": id, "machine_id": machine_id, "material": "copy-paper", "at": at,
        },
    })
}

fn append_lines(d: &Dirs, lines: &[Value]) {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(d.config.path().join(cutlog::FILE))
        .unwrap();
    for l in lines {
        writeln!(f, "{l}").unwrap();
    }
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_dir(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

fn shipped_tree() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../materials")
}

#[test]
fn without_cuts_the_suggestion_is_the_start_value() {
    let d = dirs();
    let s = session(&d);
    let p = s
        .resolve_material(&step("copy-paper"), &plotter(&s, CAMEO), None)
        .unwrap();
    assert_eq!(
        (p.speed, p.force, p.passes, p.blade_depth, p.source),
        (10, 15, 1, Some(2), ValueSource::Suggestion)
    );
    assert_eq!(p.id, "copy-paper");
    assert_eq!(p.name, "Copy paper");
    assert_eq!(p.type_id, "copy-paper");
    assert_eq!(p.note, None);
    assert_eq!(p.clip, None);
    assert_eq!(ValueSource::Suggestion.word(), "suggestion");
}

#[test]
fn your_setting_wins_over_the_suggestion() {
    let d = dirs();
    let s = session(&d);
    let m = machine(&s);
    // Two that worked: the newer one is the setting, and the suggestion
    // lies between them.
    append_lines(
        &d,
        &[
            result_line("r0", &m.0, 14, "worked", "2026-11-30T10:00:00Z"),
            result_line("r1", &m.0, 10, "worked", "2026-12-01T10:00:00Z"),
        ],
    );
    let cameo = plotter(&s, CAMEO);
    let p = s
        .resolve_material(&step("copy-paper"), &cameo, Some(&m))
        .unwrap();
    assert_eq!((p.force, p.speed, p.passes), (10, 5, 1));
    assert_eq!(p.blade_depth, Some(2));
    assert_eq!(p.source, ValueSource::Setting);
    assert_eq!(p.source.word(), "your setting");
    let sug = s.suggestion("copy-paper", Some(&m), &cameo, None).unwrap();
    assert!(sug.force > 10, "the start prior keeps it above: {sug:?}");
}

#[test]
fn a_changed_database_and_new_reports_never_move_your_setting() {
    let d = dirs();
    let mut s = session(&d);
    let m = machine(&s);
    append_lines(
        &d,
        &[
            result_line("r0", &m.0, 8, "worked", "2026-11-30T10:00:00Z"),
            result_line("r1", &m.0, 14, "worked", "2026-12-01T10:00:00Z"),
        ],
    );
    let cameo = plotter(&s, CAMEO);
    let before = s.suggestion("copy-paper", Some(&m), &cameo, None).unwrap();

    // A new tree: copy paper starts at 6, and five reports worked at 7.
    let tree = tempfile::tempdir().unwrap();
    copy_dir(&shipped_tree(), tree.path());
    let paper = tree.path().join("types/copy-paper.toml");
    let text = std::fs::read_to_string(&paper).unwrap();
    assert!(text.contains("force = 15"));
    std::fs::write(&paper, text.replace("force = 15", "force = 6")).unwrap();
    let reports = tree.path().join("reports/_type/copy-paper");
    std::fs::create_dir_all(&reports).unwrap();
    for n in ["a", "b", "c", "d", "e"] {
        std::fs::write(
            reports.join(format!("2026-12-{n}.toml")),
            "schema = 1\napp = \"0.1.0\"\ntype = \"copy-paper\"\n\
             machine = \"silhouette-cameo-2\"\nmapping = \"2026-11-30\"\n\
             blade = \"silhouette-ratchet\"\nblade_depth = 2\ncut_intent = \"through\"\n\
             date = \"2026-12\"\norigin = \"send\"\n\n\
             [[cut]]\nspeed = 5\nforce = 7\npasses = 1\nresult = \"worked\"\n",
        )
        .unwrap();
    }
    let db = Database::from_dir(tree.path()).unwrap();
    let own = s.materials.data.own.clone();
    let revision = s.materials.revision;
    s.replace_materials(Materials::new(vec![Arc::new(db)], own));
    assert_eq!(s.materials.revision, revision + 1);

    let p = s
        .resolve_material(&step("copy-paper"), &cameo, Some(&m))
        .unwrap();
    assert_eq!((p.force, p.source), (14, ValueSource::Setting));
    // The new data did reach the suggestion: only the setting held.
    let after = s.suggestion("copy-paper", Some(&m), &cameo, None).unwrap();
    assert_ne!(before, after);
    assert!(after.force < before.force, "{before:?} {after:?}");
}

#[test]
fn the_step_pool_key_follows_blade_setting_and_passes() {
    let d = dirs();
    let s = session(&d);
    let cameo = plotter(&s, CAMEO);

    let mut blade_3 = step("copy-paper");
    blade_3.blade_setting = Some(3);
    let p = s.resolve_material(&blade_3, &cameo, None).unwrap();
    assert_eq!(
        p.note.as_deref(),
        Some("No cuts with blade 3 yet. This is FlatCraft's first guess for blade 3.")
    );
    // Blade 3's own pool, starting from the start value.
    assert_eq!(
        (p.speed, p.force, p.passes, p.blade_depth, p.source),
        (10, 15, 1, Some(3), ValueSource::Suggestion)
    );

    let mut two_passes = step("copy-paper");
    two_passes.passes = Some(2);
    let p = s.resolve_material(&two_passes, &cameo, None).unwrap();
    assert_eq!(
        p.note.as_deref(),
        Some("No cuts with 2 passes yet. This is FlatCraft's first guess for 2 passes.")
    );
    assert_eq!((p.force, p.passes, p.blade_depth), (15, 2, Some(2)));

    // The start value's own pool needs no note.
    let mut blade_2 = step("copy-paper");
    blade_2.blade_setting = Some(2);
    let p = s.resolve_material(&blade_2, &cameo, None).unwrap();
    assert_eq!(p.note, None);
}

#[test]
fn simulator_and_file_output_use_the_cameo_2_mapping() {
    let d = dirs();
    let s = session(&d);
    let values = |id: &str| {
        let p = s
            .resolve_material(&step("copy-paper"), &plotter(&s, id), None)
            .unwrap();
        (p.speed, p.force, p.passes, p.blade_depth, p.source)
    };
    let cameo = values(CAMEO);
    assert_eq!(cameo, (10, 15, 1, Some(2), ValueSource::Suggestion));
    assert_eq!(values("simulator:silhouette-cameo-2"), cameo);
    assert_eq!(values("file-output-gpgl-cameo2"), cameo);
}

#[test]
fn export_machine_needs_no_force() {
    let d = dirs();
    let s = session(&d);
    let cricut = plotter(&s, "cricut-design-space-svg");
    let p = s
        .resolve_material(&step("copy-paper"), &cricut, None)
        .unwrap();
    assert_eq!(p.source, ValueSource::NoMachine);
    assert_eq!(p.source.word(), "");
    assert_eq!(p.clip, None);
    assert_eq!(p.note, None);
    assert!((cricut.force_range[0]..=cricut.force_range[1]).contains(&p.force));
    assert!((cricut.speed_range[0]..=cricut.speed_range[1]).contains(&p.speed));
    assert_eq!(s.suggestion("copy-paper", None, &cricut, None), None);
}

#[test]
fn unknown_id_falls_back_to_its_type() {
    let d = dirs();
    let s = session(&d);
    let mut st = step("own-glitter-7f3a");
    st.material_type = "cardstock-heavy".into();
    st.material_name = "Glitter card".into();
    let p = s.resolve_material(&st, &plotter(&s, CAMEO), None).unwrap();
    assert_eq!(p.id, "cardstock-heavy");
    assert_eq!(
        p.note.as_deref(),
        Some("Glitter card is not on this computer. Using Cardstock (heavy) instead.")
    );
    assert_eq!(p.source, ValueSource::Suggestion);
}

#[test]
fn unknown_id_and_type_fall_back_to_the_default_material() {
    let d = dirs();
    let s = session(&d);
    let mut st = step("own-glitter-7f3a");
    st.material_type = "own-sparkle-card-1b2c".into();
    st.material_name = "Glitter card".into();
    let p = s.resolve_material(&st, &plotter(&s, CAMEO), None).unwrap();
    assert_eq!(p.id, "copy-paper");
    assert_eq!(
        p.note.as_deref(),
        Some("Glitter card is not on this computer. Using Copy paper instead.")
    );
    assert_eq!((p.force, p.source), (15, ValueSource::Suggestion));
}

#[test]
fn job_set_material_fills_type_and_name() {
    let d = dirs();
    let mut s = session(&d);
    let out = run(
        &mut s,
        "job.set_material",
        json!({ "id": "orafol-oracal-651-eu" }),
    );
    assert_eq!(out["material_id"], "orafol-oracal-651-eu");
    let st = s.doc().document.job.primary();
    assert_eq!(st.material_id, "orafol-oracal-651-eu");
    assert_eq!(st.material_type, "adhesive-vinyl-permanent");
    assert_eq!(st.material_name, "ORACAL 651 (EU)");

    // They are written into the project and read back.
    let text = serde_json::to_value(st).unwrap();
    assert_eq!(text["material_type"], "adhesive-vinyl-permanent");
    assert_eq!(text["material_name"], "ORACAL 651 (EU)");
    let plain = serde_json::to_value(step("copy-paper")).unwrap();
    assert!(plain.get("material_type").is_none() && plain.get("material_name").is_none());
}

#[test]
fn a_result_line_bumps_the_cache() {
    let d = dirs();
    let s = session(&d);
    let cameo = plotter(&s, CAMEO);
    let first = s.suggestion("copy-paper", None, &cameo, None).unwrap();
    assert_eq!(first.force, 15);
    assert_eq!(first.counts.total, 0);
    // Another FlatCraft writes a result line: too deep at 10.
    append_lines(
        &d,
        &[result_line(
            "r1",
            "m-other",
            10,
            "too_deep",
            "2026-12-01T10:00:00Z",
        )],
    );
    let second = s.suggestion("copy-paper", None, &cameo, None).unwrap();
    assert_eq!(second.counts.total, 1);
    assert!(second.force < 15, "{second:?}");
}

#[test]
fn no_data_resolves_with_the_range_lows() {
    let d = dirs();
    let types = d.config.path().join(OWN_DIR).join("types");
    std::fs::create_dir_all(&types).unwrap();
    std::fs::write(
        types.join("own-mystery-foil.toml"),
        "id = \"own-mystery-foil\"\nname = \"Mystery foil\"\ngroup = \"other\"\n\
         cut_intent = \"kiss\"\nbacking = true\ncut_from_back = false\nmat_tack = \"light\"\n\
         overcut_mm = 0.5\ncorner_mode = \"Arc\"\ntrack_enhancing = false\n\
         reverse_alternate_passes = false\ntips = \"\"\n",
    )
    .unwrap();
    let s = session(&d);
    assert!(
        s.materials.data.own.diagnostics.is_empty(),
        "{:?}",
        s.materials.data.own.diagnostics
    );
    let cameo = plotter(&s, CAMEO);
    let p = s
        .resolve_material(&step("own-mystery-foil"), &cameo, None)
        .unwrap();
    assert_eq!(p.id, "own-mystery-foil");
    assert_eq!(p.source, ValueSource::NoData);
    assert_eq!(
        (p.speed, p.force, p.passes),
        (
            cameo.speed_range[0],
            cameo.force_range[0],
            cameo.passes_range[0]
        )
    );
    assert_eq!(p.note.as_deref(), Some(NO_DATA));
    assert_eq!(
        NO_DATA,
        "No data yet for this material. Cut a force ladder to find its force, or type a force for the step."
    );
}

#[test]
fn a_step_pool_without_data_starts_from_the_start_value_not_another_setting() {
    let d = dirs();
    let s = session(&d);
    let m = machine(&s);
    // Your setting at blade 1, well away from the start value (blade 2, 15).
    append_lines(
        &d,
        &[result_line_at(
            "r1",
            &m.0,
            1,
            20,
            "worked",
            "2026-12-01T10:00:00Z",
        )],
    );
    let cameo = plotter(&s, CAMEO);
    let p = s
        .resolve_material(&step("copy-paper"), &cameo, Some(&m))
        .unwrap();
    assert_eq!(
        (p.force, p.blade_depth, p.source),
        (20, Some(1), ValueSource::Setting)
    );

    let mut blade_3 = step("copy-paper");
    blade_3.blade_setting = Some(3);
    let p = s.resolve_material(&blade_3, &cameo, Some(&m)).unwrap();
    assert_eq!(
        (p.speed, p.force, p.passes, p.blade_depth, p.source),
        (10, 15, 1, Some(3), ValueSource::Suggestion)
    );
    assert_eq!(
        p.note.as_deref(),
        Some("No cuts with blade 3 yet. This is FlatCraft's first guess for blade 3.")
    );
}

#[test]
fn a_start_value_past_the_plotters_range_is_clipped_and_says_so() {
    let d = dirs();
    // An own paper that starts at force 40 and 25 passes on the Cameo 2.
    common::own_type(
        d.config.path(),
        "copy-paper",
        "own-wild-0001",
        "Wild",
        |t| {
            t.lines()
                .map(|l| match l {
                    l if l.starts_with("force = ") => "force = 40",
                    l if l.starts_with("passes = ") => "passes = 25",
                    l => l,
                })
                .collect::<Vec<_>>()
                .join("\n")
        },
    );
    let s = session(&d);
    let cameo = plotter(&s, CAMEO);
    let p = s
        .resolve_material(&step("own-wild-0001"), &cameo, None)
        .unwrap();
    assert_eq!(
        (p.force, p.passes),
        (cameo.force_range[1], cameo.passes_range[1])
    );
    // The force through the suggestion's own clip, the passes here.
    let clip = p.clip.expect("the clip is said");
    assert!(clip.contains("tops out"), "{clip}");
    assert!(clip.contains("passes 25"), "{clip}");
    assert!(!clip.contains('\u{2014}'), "{clip}");
    // A value inside the range says nothing.
    let paper = s
        .resolve_material(&step("copy-paper"), &cameo, None)
        .unwrap();
    assert_eq!(paper.clip, None);
}

#[test]
fn your_setting_past_the_plotters_range_is_clipped_and_says_so() {
    let d = dirs();
    let s = session(&d);
    let m = machine(&s);
    // A cut that worked at force 40 (the data came from elsewhere).
    append_lines(
        &d,
        &[result_line(
            "r1",
            &m.0,
            40,
            "worked",
            "2026-12-01T10:00:00Z",
        )],
    );
    let cameo = plotter(&s, CAMEO);
    let p = s
        .resolve_material(&step("copy-paper"), &cameo, Some(&m))
        .unwrap();
    assert_eq!(p.source, ValueSource::Setting);
    assert_eq!(p.force, cameo.force_range[1]);
    assert!(
        p.clip.as_deref().is_some_and(|c| c.contains("force 40")),
        "{p:?}"
    );
}

/// The Job card's two lines read the material on its own: "Your setting"
/// and the suggestion of the pool a step without its own passes and blade
/// uses, whatever the step sets, so a step's own passes read as a change.
/// A product without a setting of its own names its type's setting.
#[test]
fn the_job_card_lines_read_the_material_on_its_own() {
    let d = dirs();
    let s = session(&d);
    let m = machine(&s);
    // The File Output preset imitates the Cameo 2; the seeded machine
    // is its machine.
    let profile = s.machines.list[0].profile_id.clone();
    let cameo = plotter(&s, &profile);
    let lines = flatcraft_engine::materials::job_card_lines(&s, &step("copy-paper"), &cameo, None);
    assert_eq!(lines.machine.as_ref(), Some(&m));
    assert!(matches!(
        lines.setting,
        flatcraft_materials::setting::SettingState::None
    ));
    let sug = lines.suggestion.clone().unwrap();
    assert_eq!((sug.speed, sug.force, sug.passes), (10, 15, 1));
    assert_eq!(lines.type_hint, None);
    append_lines(
        &d,
        &[result_line(
            "r1",
            &m.0,
            14,
            "worked",
            "2026-12-01T10:00:00Z",
        )],
    );
    let mut own = step("copy-paper");
    own.passes = Some(2);
    own.blade_setting = Some(3);
    let lines = flatcraft_engine::materials::job_card_lines(&s, &own, &cameo, None);
    match &lines.setting {
        flatcraft_materials::setting::SettingState::Active(set) => {
            assert_eq!((set.speed, set.force, set.passes), (5, 14, 1));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(lines.suggestion.unwrap().passes, 1, "the main pool");
    // An export machine has neither.
    let export = plotter(&s, "cricut-design-space-svg");
    let lines = flatcraft_engine::materials::job_card_lines(&s, &step("copy-paper"), &export, None);
    assert!(lines.suggestion.is_none());
    assert!(matches!(
        lines.setting,
        flatcraft_materials::setting::SettingState::None
    ));
}
