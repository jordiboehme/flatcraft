//! The overcut per object: a cut option that sets the overcut of one
//! object's closed rings, or follows the material.

use flatcraft_core::document::ObjectId;
use flatcraft_device::ProfileStore;
use flatcraft_engine::job;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use serde_json::{Value, json};

fn session(dir: &tempfile::TempDir) -> Session {
    let profiles = ProfileStore::load(dir.path()).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(dir.path().join("output")))
        .save(dir.path())
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, dir.path().to_path_buf())
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// A 20 mm square at (`x`, 20) on a 200 mm page.
fn square(s: &mut Session, x: f64, name: &str) -> u64 {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="{x}" y="20" width="20" height="20"/></svg>"#
    );
    run(s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"]
        .as_u64()
        .unwrap()
}

/// The blade-down length of the cut of object `id`, mm.
fn cut_length(s: &Session, id: u64) -> f64 {
    let result = job::build(s).unwrap();
    result
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.source.object == ObjectId(id))
        .flat_map(|t| t.runs())
        .map(|r| {
            r.points
                .windows(2)
                .map(|w| w[0].distance(w[1]))
                .sum::<f64>()
        })
        .sum()
}

#[test]
fn an_object_cuts_with_its_own_overcut() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 20.0, "a");
    let b = square(&mut s, 100.0, "b");
    let material = s
        .profiles
        .material(&s.doc().document.job.primary().material_id)
        .unwrap();
    let overcut = material.overcut_mm;
    assert!(overcut > 0.0);
    assert!(
        (cut_length(&s, a) - (80.0 + overcut)).abs() < 1e-4,
        "{} {overcut}",
        cut_length(&s, a)
    );

    let r = run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [a], "overcut_mm": 0.0 }),
    );
    assert_eq!(r["objects"][0]["cut"]["overcut_mm"], json!(0.0));
    assert!(
        (cut_length(&s, a) - 80.0).abs() < 1e-4,
        "{}",
        cut_length(&s, a)
    );
    assert!((cut_length(&s, b) - (80.0 + overcut)).abs() < 1e-4);

    // "material" follows the material again.
    let r = run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [a], "overcut_mm": "material" }),
    );
    assert_eq!(r["objects"][0]["cut"]["overcut_mm"], json!("material"));
    assert!((cut_length(&s, a) - (80.0 + overcut)).abs() < 1e-4);
}

#[test]
fn the_overcut_of_an_object_is_checked() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 20.0, "a");
    for bad in [-0.1, 5.1] {
        let e = s
            .execute(
                "object.set_cut_options",
                json!({ "ids": [a], "overcut_mm": bad }),
                Origin::User,
            )
            .unwrap_err();
        assert!(matches!(e, CommandError::InvalidParams(_)), "{bad}: {e}");
    }
}

#[test]
fn the_overcut_of_an_object_is_saved_with_the_project() {
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(&dir);
    let a = square(&mut s, 20.0, "a");
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [a], "overcut_mm": 1.5 }),
    );
    let path = dir.path().join("out").join("p.flatcraft");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    run(&mut s, "project.save", json!({ "path": path }));
    run(&mut s, "project.open", json!({ "path": path }));
    let o = &s.doc().document.objects[0];
    assert_eq!(o.cut.overcut_mm, Some(1.5));
}
