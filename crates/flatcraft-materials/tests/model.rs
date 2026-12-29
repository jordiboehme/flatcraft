use std::path::{Path, PathBuf};

use flatcraft_materials::Database;
use flatcraft_materials::facts::{Band, CutIntent};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tree")
}

const MANIFEST: (&str, &str) = ("manifest.toml", "schema = 1\n");
const BLADE: (&str, &str) = (
    "blades/b.toml",
    "id = \"b\"\nname = \"B\"\ndepth_range = [1, 10]\n",
);
const MACHINE: (&str, &str) = (
    "machines/m.toml",
    "id = \"m\"\nname = \"Acme M\"\nbrand = \"Acme\"\nprofiles = [\"m\"]\nblades = [\"b\"]\nmapping = \"x\"\n",
);

fn ty(id: &str, extra: &str) -> String {
    format!("id = \"{id}\"\nname = \"T\"\ncut_intent = \"kiss\"\n{extra}")
}

fn load(files: &[(&str, &str)]) -> Result<Database, flatcraft_materials::DataError> {
    Database::from_files(files)
}

#[test]
fn the_fixture_tree_loads() {
    let db = Database::from_dir(&fixture()).unwrap();
    assert!(db.machines.contains_key("silhouette-cameo-2"));
    assert!(db.machines.contains_key("fixture-plotter"));
    assert_eq!(db.blades["silhouette-ratchet"].depth_range, Some([1, 10]));
    let vinyl = &db.types["adhesive-vinyl-permanent"];
    assert_eq!(vinyl.name, "Adhesive vinyl (permanent)");
    assert_eq!(vinyl.thickness_um, Some(Band::Range([50.0, 110.0])));
    assert_eq!(vinyl.cut_intent, CutIntent::Kiss);
    assert_eq!(
        db.types["cardstock-heavy"].grammage_gsm,
        Some(Band::One(270.0))
    );
    let p = &db.products["orafol-oracal-651-eu"];
    assert_eq!(p.type_id, "adhesive-vinyl-permanent");
    assert_eq!(p.region.as_deref(), Some("eu"));
    assert_eq!(p.facts.thickness_um, Some(Band::One(70.0)));
    assert_eq!(p.start.len(), 1);
    assert_eq!(db.products.len(), 3);
}

#[test]
fn the_shipped_tree_loads() {
    let db = Database::shipped();
    assert_eq!(db.manifest.schema, 1);
    assert!(db.machines.contains_key("silhouette-cameo-2"));
    assert!(db.blades.contains_key("silhouette-ratchet"));
}

/// An offset of a blade needs a value the knife can have, the plotters it
/// is for and its source.
#[test]
fn a_blade_offset_needs_its_source() {
    let blade = |angle: &str, profiles: &str, mm: &str, source: &str| {
        let text = format!(
            "id = \"b\"\nname = \"B\"\nangle_deg = {angle}\n[[offsets]]\nprofiles = [{profiles}]\noffset_mm = {mm}\nsource = \"{source}\"\n"
        );
        load(&[MANIFEST, ("blades/b.toml", &text)])
    };
    let db = blade("60.0", "\"m\"", "0.23", "A manual.").unwrap();
    assert_eq!(db.blades["b"].angle_deg, Some(60.0));
    assert_eq!(db.blades["b"].offsets[0].offset_mm, 0.23);
    for (angle, profiles, mm, source) in [
        ("0.0", "\"m\"", "0.23", "A manual."),
        ("60.0", "", "0.23", "A manual."),
        ("60.0", "\"m\"", "0.0", "A manual."),
        ("60.0", "\"m\"", "2.1", "A manual."),
        ("60.0", "\"m\"", "nan", "A manual."),
        ("60.0", "\"m\"", "0.23", " "),
    ] {
        assert!(blade(angle, profiles, mm, source).is_err(), "{mm} {source}");
    }
}

/// `min_radius_mm` does nothing any more: a value that was refused once
/// must not keep an own type from loading, and it stays in the file.
#[test]
fn an_own_type_loads_with_any_minimum_radius() {
    use flatcraft_materials::own::{OWN_DIR, OwnLayer, save_type};
    for radius in [99.0, -1.0] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(OWN_DIR).join("types/own-felt-1a2b.toml");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let text = ty("own-felt-1a2b", &format!("min_radius_mm = {radius:?}\n"));
        std::fs::write(&path, text).unwrap();
        for again in [false, true] {
            let own = OwnLayer::load(dir.path());
            assert!(own.diagnostics.is_empty(), "{:?}", own.diagnostics);
            let t = &own.types["own-felt-1a2b"];
            assert_eq!(t.min_radius_mm, Some(radius), "saved: {again}");
            save_type(dir.path(), t).unwrap();
        }
    }
}

#[test]
fn a_dir_and_the_same_files_give_the_same_tree() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("blades")).unwrap();
    std::fs::write(dir.path().join("manifest.toml"), MANIFEST.1).unwrap();
    std::fs::write(dir.path().join(BLADE.0), BLADE.1).unwrap();
    let a = Database::from_dir(dir.path()).unwrap();
    let b = load(&[MANIFEST, BLADE]).unwrap();
    assert_eq!(a, b);
}

#[test]
fn a_higher_schema_is_refused() {
    let e = load(&[("manifest.toml", "schema = 2\n")]).unwrap_err();
    assert!(e.message.contains("schema 2"), "{e}");
    assert!(e.message.contains("this FlatCraft reads 1"), "{e}");
}

#[test]
fn an_id_that_differs_from_its_file_name_is_refused() {
    let t = ty("b", "");
    let e = load(&[MANIFEST, ("types/a.toml", &t)]).unwrap_err();
    assert_eq!(e.path, "types/a.toml");
    assert!(e.message.contains("file name"), "{e}");
}

#[test]
fn a_bad_id_is_refused() {
    for bad in ["Vinyl", "-x", "", "a_b"] {
        let t = ty(bad, "");
        let path = format!("types/{bad}.toml");
        assert!(load(&[MANIFEST, (&path, &t)]).is_err(), "{bad}");
    }
    let long = "a".repeat(81);
    let t = ty(&long, "");
    assert!(load(&[MANIFEST, (&format!("types/{long}.toml"), &t)]).is_err());
}

#[test]
fn type_facts_are_validated_with_the_preset_limits() {
    let t = ty("a", "overcut_mm = 9.0\n");
    let e = load(&[MANIFEST, ("types/a.toml", &t)]).unwrap_err();
    assert!(e.message.contains("overcut"), "{e}");
    let t = ty(
        "a",
        "corner_mode = { LiftOvershoot = { overshoot_mm = 3.0 } }\n",
    );
    assert!(load(&[MANIFEST, ("types/a.toml", &t)]).is_err());
    let t = ty("a", "thickness_um = [110, 50]\n");
    assert!(load(&[MANIFEST, ("types/a.toml", &t)]).is_err());
}

#[test]
fn a_product_can_set_a_fact_again_and_is_checked_too() {
    let t = ty("a", "");
    let p = "id = \"p\"\ntype = \"a\"\nbrand = \"X\"\nproduct = \"Y\"\novercut_mm = 9.0\n";
    let e = load(&[MANIFEST, ("types/a.toml", &t), ("products/p.toml", p)]).unwrap_err();
    assert!(e.message.contains("overcut"), "{e}");
}

#[test]
fn an_unknown_reference_is_refused() {
    let t = ty("a", "");
    let p = "id = \"p\"\ntype = \"nope\"\nbrand = \"X\"\nproduct = \"Y\"\n";
    assert!(load(&[MANIFEST, ("types/a.toml", &t), ("products/p.toml", p)]).is_err());

    let start = |machine: &str, blade: &str| {
        ty(
            "a",
            &format!(
                "[[start]]\nmachine = \"{machine}\"\nblade = \"{blade}\"\nspeed = 1\nforce = 1\npasses = 1\nsource = \"s\"\n"
            ),
        )
    };
    let with = |t: &str| load(&[MANIFEST, BLADE, MACHINE, ("types/a.toml", t)]);
    assert!(with(&start("m", "b")).is_ok());
    let e = with(&start("nope", "b")).unwrap_err();
    assert!(e.message.contains("machine"), "{e}");
    let other_blade = ("blades/other.toml", "id = \"other\"\nname = \"O\"\n");
    let t = start("m", "other");
    let e = load(&[MANIFEST, BLADE, other_blade, MACHINE, ("types/a.toml", &t)]).unwrap_err();
    assert!(e.message.contains("blade"), "{e}");
}

#[test]
fn a_start_outside_the_machine_ranges_is_refused() {
    let machine = (
        "machines/m.toml",
        concat!(
            "id = \"m\"\nname = \"Acme M\"\nbrand = \"Acme\"\nprofiles = [\"m\"]\nblades = [\"b\"]\nmapping = \"x\"\n",
            "[force]\nword = \"force\"\nrange = [1, 33]\nsource = \"s\"\n",
            "anchors = [{ value = 1, grams = 7.0 }, { value = 33, grams = 231.0 }]\n",
        ),
    );
    let t = ty(
        "a",
        "[[start]]\nmachine = \"m\"\nblade = \"b\"\nspeed = 1\nforce = 40\npasses = 1\nsource = \"s\"\n",
    );
    let e = load(&[MANIFEST, BLADE, machine, ("types/a.toml", &t)]).unwrap_err();
    assert!(e.message.contains("force"), "{e}");
}

#[test]
fn an_em_dash_in_a_text_field_is_refused() {
    let t = ty("a", "tips = \"one \u{2014} two\"\n");
    let e = load(&[MANIFEST, ("types/a.toml", &t)]).unwrap_err();
    assert!(e.message.contains("tips"), "{e}");
}

#[test]
fn a_machine_without_force_or_speed_loads() {
    let db = load(&[MANIFEST, BLADE, MACHINE]).unwrap();
    assert!(db.machines["m"].force.is_none());
    assert!(db.machines["m"].speed.is_none());
}

#[test]
fn anchors_must_rise() {
    let machine = (
        "machines/m.toml",
        concat!(
            "id = \"m\"\nname = \"Acme M\"\nbrand = \"Acme\"\nprofiles = [\"m\"]\nblades = [\"b\"]\nmapping = \"x\"\n",
            "[force]\nword = \"force\"\nrange = [1, 33]\nsource = \"s\"\n",
            "anchors = [{ value = 1, grams = 70.0 }, { value = 33, grams = 31.0 }]\n",
        ),
    );
    assert!(load(&[MANIFEST, BLADE, machine]).is_err());
}

#[test]
fn a_product_with_a_misspelt_key_is_refused() {
    let t = ty("a", "");
    let p = "id = \"p\"\ntype = \"a\"\nbrand = \"X\"\nproduct = \"Y\"\nthicknes_um = 5\n";
    let e = load(&[MANIFEST, ("types/a.toml", &t), ("products/p.toml", p)]).unwrap_err();
    assert!(e.message.contains("thicknes_um"), "{e}");
}

#[test]
fn short_name_drops_the_brand() {
    let db = Database::from_dir(&fixture()).unwrap();
    assert_eq!(db.machines["silhouette-cameo-2"].short_name(), "Cameo 2");
    assert_eq!(db.machines["fixture-plotter"].short_name(), "Cutter 9000");
    let db = load(&[MANIFEST, BLADE, MACHINE]).unwrap();
    assert_eq!(db.machines["m"].short_name(), "M");
}

#[test]
fn short_name_keeps_a_name_without_the_brand() {
    let m = "id = \"m\"\nname = \"Cricut Maker\"\nbrand = \"Silhouette\"\nprofiles = [\"m\"]\nblades = [\"b\"]\nmapping = \"x\"\n";
    let db = load(&[MANIFEST, BLADE, ("machines/m.toml", m)]).unwrap();
    assert_eq!(db.machines["m"].short_name(), "Cricut Maker");
}

#[test]
fn a_nested_product_must_carry_the_folder_in_its_id() {
    let t = ty("a", "");
    let body = |id: &str| format!("id = \"{id}\"\ntype = \"a\"\nbrand = \"X\"\nproduct = \"Y\"\n");
    let bare = body("y");
    let e = load(&[MANIFEST, ("types/a.toml", &t), ("products/x/y.toml", &bare)]).unwrap_err();
    assert!(e.message.contains("\"x-y\""), "{e}");
    let joined = body("x-y");
    assert!(
        load(&[
            MANIFEST,
            ("types/a.toml", &t),
            ("products/x/y.toml", &joined)
        ])
        .is_ok()
    );
    // A flat file must be the bare stem.
    assert!(load(&[MANIFEST, ("types/a.toml", &t), ("products/y.toml", &joined)]).is_err());
    assert!(load(&[MANIFEST, ("types/a.toml", &t), ("products/y.toml", &bare)]).is_ok());
}

#[test]
fn corner_mode_reads_the_documented_toml_form() {
    use flatcraft_materials::facts::CornerModeSpec;
    #[derive(serde::Deserialize)]
    struct T {
        corner_mode: CornerModeSpec,
    }
    let t: T = toml::from_str("corner_mode = { LiftOvershoot = { overshoot_mm = 0.1 } }").unwrap();
    assert_eq!(
        t.corner_mode,
        CornerModeSpec::LiftOvershoot { overshoot_mm: 0.1 }
    );
    let t: T = toml::from_str("corner_mode = \"Arc\"").unwrap();
    assert_eq!(t.corner_mode, CornerModeSpec::Arc);
}

fn machine(id: &str, like: &str) -> String {
    let like = match like {
        "" => String::new(),
        id => format!("starts_like = \"{id}\"\n"),
    };
    let (_, text) = MACHINE;
    text.replace("\"m\"", &format!("\"{id}\"")) + &like + AXES
}

const AXES: &str = r#"
[force]
word = "force"
range = [1, 10]
anchors = [{ value = 1, grams = 10.0 }, { value = 5, grams = 50.0 }, { value = 10, grams = 100.0 }]
source = "A test"
[speed]
word = "speed"
range = [1, 10]
anchors = [{ value = 1, mm_s = 10.0 }, { value = 5, mm_s = 50.0 }, { value = 10, mm_s = 100.0 }]
source = "A test"
"#;

fn start(kind: &str, machine: &str, force: u8) -> String {
    format!(
        "\n[[{kind}]]\nmachine = \"{machine}\"\nblade = \"b\"\nspeed = 5\nforce = {force}\npasses = 1\nsource = \"A test\"\n"
    )
}

/// `starts_like` takes the start values of that machine for every type
/// without one for this machine, and those of no other machine.
#[test]
fn a_machine_starts_like_the_one_it_names() {
    let (a, b, c) = (machine("a", ""), machine("b", "a"), machine("c", ""));
    let one = ty("one", &start("start", "a", 3));
    let both = ty("both", &(start("start", "a", 3) + &start("start", "b", 7)));
    let db = load(&[
        MANIFEST,
        BLADE,
        ("machines/a.toml", &a),
        ("machines/b.toml", &b),
        ("machines/c.toml", &c),
        ("types/one.toml", &one),
        ("types/both.toml", &both),
    ])
    .unwrap();
    let starts = |machine: &str, ty: &str| -> Vec<(String, u8)> {
        let starts = db.machines[machine].starts_in(&db.types[ty].start);
        starts.into_iter().map(|s| (s.machine, s.force)).collect()
    };
    assert_eq!(starts("a", "one"), [("a".into(), 3)]);
    assert_eq!(starts("b", "one"), [("b".into(), 3)], "as its own");
    assert_eq!(starts("b", "both"), [("b".into(), 7)], "its own one wins");
    assert_eq!(starts("c", "one"), [], "of no other machine");
}

/// One level only: a name nobody has, the machine itself and a machine that
/// is like another one are errors of the data.
#[test]
fn a_wrong_starts_like_is_refused() {
    let a = machine("a", "");
    for (b, c, says) in [
        ("x", "", "does not exist"),
        ("b", "", "like itself"),
        ("c", "a", "name that one"),
    ] {
        let (b, c) = (machine("b", b), machine("c", c));
        let e = load(&[
            MANIFEST,
            BLADE,
            ("machines/a.toml", &a),
            ("machines/b.toml", &b),
            ("machines/c.toml", &c),
        ])
        .unwrap_err();
        assert_eq!(e.path, "machines/b.toml");
        assert!(e.message.contains(says), "{e}");
    }
}

/// A start value that a machine takes over must fit its own ranges, and so
/// must one of before.
#[test]
fn taken_and_former_starts_fit_the_machine() {
    let a = machine("a", "");
    let small = machine("b", "a").replace("range = [1, 10]", "range = [1, 5]");
    let small = small
        .replace(
            "{ value = 10, grams = 100.0 }",
            "{ value = 4, grams = 40.0 }",
        )
        .replace("{ value = 10, mm_s = 100.0 }", "{ value = 4, mm_s = 40.0 }");
    let small = small
        .replace(
            "{ value = 5, grams = 50.0 }, { value = 4, grams = 40.0 }",
            "{ value = 4, grams = 40.0 }, { value = 5, grams = 50.0 }",
        )
        .replace(
            "{ value = 5, mm_s = 50.0 }, { value = 4, mm_s = 40.0 }",
            "{ value = 4, mm_s = 40.0 }, { value = 5, mm_s = 50.0 }",
        );
    let load_with = |t: &str| {
        load(&[
            MANIFEST,
            BLADE,
            ("machines/a.toml", &a),
            ("machines/b.toml", &small),
            ("types/t.toml", t),
        ])
    };
    let fits = ty("t", &start("start", "a", 4));
    load_with(&fits).unwrap();
    for wrong in [start("start", "a", 8), start("start_before", "a", 11)] {
        let e = load_with(&ty("t", &wrong)).unwrap_err();
        assert_eq!(e.path, "types/t.toml", "{e}");
    }
}
