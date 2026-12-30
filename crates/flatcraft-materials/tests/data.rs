use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_materials::check::{Problem, check_tree, suggestion_at};
use flatcraft_materials::layers::Materials;
use flatcraft_materials::suggest::Confidence;
use flatcraft_materials::{Database, OwnLayer};

const CAMEO: &str = "silhouette-cameo-2";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn shipped_dir() -> PathBuf {
    repo_root().join("materials")
}

fn hard(problems: &[Problem]) -> Vec<&Problem> {
    problems.iter().filter(|p| !p.warning).collect()
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        let target = to.join(e.file_name());
        if e.path().is_dir() {
            copy_tree(&e.path(), &target);
        } else {
            std::fs::copy(e.path(), target).unwrap();
        }
    }
}

#[test]
fn every_file_in_materials_parses_and_validates() {
    let problems = check_tree(&shipped_dir(), &[]);
    assert!(hard(&problems).is_empty(), "{problems:?}");
}

#[test]
fn each_type_gives_its_start_value_on_the_cameo_2() {
    // (type id, speed, force, passes, blade depth)
    let table: [(&str, u8, u8, u32, u8); 14] = [
        ("adhesive-vinyl-permanent", 5, 10, 1, 1),
        ("adhesive-vinyl-removable", 5, 10, 1, 1),
        ("heat-transfer-vinyl", 8, 4, 1, 2),
        ("heat-transfer-vinyl-glitter", 4, 18, 1, 3),
        ("heat-transfer-vinyl-flock", 4, 14, 1, 2),
        ("sticker-paper", 8, 14, 1, 2),
        ("copy-paper", 10, 15, 1, 2),
        ("cardstock-light", 4, 20, 1, 3),
        ("cardstock-heavy", 2, 33, 1, 7),
        ("kraft-paper", 3, 20, 1, 3),
        ("vellum", 6, 19, 1, 1),
        ("stencil-film", 5, 4, 1, 1),
        ("window-cling", 8, 14, 1, 2),
        ("magnet-sheet-thin", 1, 30, 1, 4),
    ];
    let db = Database::from_dir(&shipped_dir()).unwrap();
    let materials = Materials::new(vec![Arc::new(db.clone())], OwnLayer::default());
    let machine = &db.machines[CAMEO];
    for (id, speed, force, passes, depth) in table {
        let m = materials.material_ref(id).unwrap();
        let start = m.start.iter().find(|s| s.machine == CAMEO);
        let s = suggestion_at(&materials, machine, &m, start).unwrap();
        assert_eq!(
            (s.speed, s.force, s.passes, s.blade_depth),
            (speed, force, passes, Some(depth)),
            "{id}"
        );
        assert_eq!(s.confidence, Confidence::StartingGuess, "{id}");
    }
}

#[test]
fn the_ids_are_the_migrated_ones() {
    let db = Database::from_dir(&shipped_dir()).unwrap();
    let types: BTreeSet<&str> = db.types.keys().map(String::as_str).collect();
    let want_types: BTreeSet<&str> = [
        "adhesive-vinyl-permanent",
        "adhesive-vinyl-removable",
        "heat-transfer-vinyl",
        "heat-transfer-vinyl-glitter",
        "heat-transfer-vinyl-flock",
        "sticker-paper",
        "copy-paper",
        "cardstock-light",
        "cardstock-heavy",
        "kraft-paper",
        "vellum",
        "stencil-film",
        "window-cling",
        "magnet-sheet-thin",
    ]
    .into();
    assert_eq!(types, want_types);
    let products: BTreeSet<&str> = db.products.keys().map(String::as_str).collect();
    let want_products: BTreeSet<&str> = [
        "orafol-oracal-631",
        "orafol-oracal-641",
        "orafol-oracal-651-eu",
        "orafol-oracal-651-us",
        "orafol-oracal-751c",
        "orafol-oracal-951",
    ]
    .into();
    assert_eq!(products, want_products);
    // Facts only: no product carries a starting value of its own.
    assert!(db.products.values().all(|p| p.start.is_empty()));
}

#[test]
fn duplicate_aliases_are_warnings() {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(&shipped_dir(), dir.path());
    let original = std::fs::read_to_string(dir.path().join("products/orafol/oracal-631.toml"))
        .unwrap()
        .replace("orafol-oracal-631", "orafol-oracal-631-copy")
        .replace("ORACAL 631", "ORACAL 631 copy")
        .replace(
            r#"aliases = ["oracal 631", "orafol 631", "631 vinyl"]"#,
            r#"aliases = ["Oracal  631"]"#,
        );
    std::fs::write(
        dir.path().join("products/orafol/oracal-631-copy.toml"),
        original,
    )
    .unwrap();
    let problems = check_tree(dir.path(), &[]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems.iter().all(|p| p.warning), "{problems:?}");
}

#[test]
fn a_report_outside_its_machine_range_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    copy_tree(
        &repo_root().join("crates/flatcraft-materials/tests/fixtures/tree"),
        dir.path(),
    );
    let report = dir
        .path()
        .join("reports/orafol-oracal-651-eu/2026-11-a.toml");
    let text = std::fs::read_to_string(&report).unwrap();
    assert!(text.contains("force = 9"));
    std::fs::write(&report, text.replace("force = 9", "force = 40")).unwrap();
    let problems = check_tree(dir.path(), &[]);
    let bad = hard(&problems);
    assert_eq!(bad.len(), 1, "{problems:?}");
    assert!(bad[0].message.contains("force 40"), "{bad:?}");
}

#[test]
fn machine_profiles_must_agree_with_the_plotter_profiles() {
    // Only the machine of the Cameo 2 stays, with the start values made for
    // it: `agree` then has one profile to list, and a new model needs no line
    // here.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().to_path_buf();
    copy_tree(&shipped_dir(), &root);
    for e in std::fs::read_dir(root.join("machines")).unwrap() {
        let path = e.unwrap().path();
        if !path.ends_with("silhouette-cameo-2.toml") {
            std::fs::remove_file(path).unwrap();
        }
    }
    for e in std::fs::read_dir(root.join("types")).unwrap() {
        let path = e.unwrap().path();
        // A Windows checkout may end the lines with \r\n.
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\r\n", "\n");
        let text = text.split("\n[[panel]]\n").next().unwrap();
        let keep = |part: &&str| {
            let first = part.lines().next().unwrap_or_default();
            !first.starts_with("machine =") || first.contains(CAMEO)
        };
        let starts: Vec<&str> = text.split("\n[[start]]\n").filter(keep).collect();
        std::fs::write(&path, starts.join("\n[[start]]\n")).unwrap();
    }
    let agree = [
        ("silhouette-cameo-2".to_string(), Some(CAMEO.to_string())),
        ("file-output-gpgl-cameo2".to_string(), None),
    ];
    assert!(hard(&check_tree(&root, &agree)).is_empty());

    let extra = [
        ("silhouette-cameo-2".to_string(), Some(CAMEO.to_string())),
        ("x".to_string(), Some(CAMEO.to_string())),
    ];
    let problems = check_tree(&root, &extra);
    let bad = hard(&problems);
    assert_eq!(bad.len(), 1, "{problems:?}");
    assert!(bad[0].message.contains("\"x\""), "{bad:?}");

    let missing = [("x".to_string(), Some(CAMEO.to_string()))];
    let problems = check_tree(&root, &missing);
    assert!(hard(&problems).iter().any(|p| p.message.contains("\"x\"")));
}

/// What to set on a panel: real numbers, for plotter profiles that are there
/// and that take no force from FlatCraft.
#[test]
fn a_wrong_panel_value_is_an_error() {
    let table = |profiles: &str, force: &str| {
        format!(
            "\n[[panel]]\nprofiles = {profiles}\nforce_g = {force}\nspeed_mm_s = 200\nblade_out_mm = 0.15\n"
        )
    };
    let profiles = [
        ("a-panel".to_string(), None),
        ("silhouette-cameo-2".to_string(), Some(CAMEO.to_string())),
    ];
    let problems = |more: &str| {
        let dir = tempfile::tempdir().unwrap();
        copy_tree(
            &repo_root().join("crates/flatcraft-materials/tests/fixtures/tree"),
            dir.path(),
        );
        let file = dir.path().join("types/adhesive-vinyl-permanent.toml");
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(&file, text + more).unwrap();
        let all: Vec<String> = hard(&check_tree(dir.path(), &profiles))
            .iter()
            .map(|p| p.message.clone())
            .filter(|m| m.starts_with("panel"))
            .collect();
        all.join("\n")
    };
    assert_eq!(problems(&table("[\"a-panel\"]", "70")), "");
    let twice = table("[\"a-panel\"]", "70").repeat(2);
    for (more, says) in [
        (table("[\"a-panel\"]", "0"), "force_g must be above 0"),
        (table("[\"a-panel\"]", "nan"), "force_g must be above 0"),
        (table("[]", "70"), "profiles is empty"),
        (twice, "is there twice"),
        (table("[\"gone\"]", "70"), "does not exist"),
        (
            table("[\"silhouette-cameo-2\"]", "70"),
            "takes its force from FlatCraft",
        ),
    ] {
        let got = problems(&more);
        assert!(got.contains(says), "{says}: {got}");
    }
}
