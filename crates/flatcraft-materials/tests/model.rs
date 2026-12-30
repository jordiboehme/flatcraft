use std::path::{Path, PathBuf};

use flatcraft_materials::facts::{Band, CutIntent};
use flatcraft_materials::model::TypeFile;
use flatcraft_materials::starts::starts_on;
use flatcraft_materials::{Database, Materials};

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

/// An offset of a blade needs a value the knife can have and the plotters it
/// is for.
#[test]
fn a_blade_offset_needs_a_value_and_its_plotters() {
    let blade = |angle: &str, profiles: &str, mm: &str| {
        let text = format!(
            "id = \"b\"\nname = \"B\"\nangle_deg = {angle}\n[[offsets]]\nprofiles = [{profiles}]\noffset_mm = {mm}\n"
        );
        load(&[MANIFEST, ("blades/b.toml", &text)])
    };
    let db = blade("60.0", "\"m\"", "0.23").unwrap();
    assert_eq!(db.blades["b"].angle_deg, Some(60.0));
    assert_eq!(db.blades["b"].offsets[0].offset_mm, 0.23);
    for (angle, profiles, mm) in [
        ("0.0", "\"m\"", "0.23"),
        ("60.0", "", "0.23"),
        ("60.0", "\"m\"", "0.0"),
        ("60.0", "\"m\"", "2.1"),
        ("60.0", "\"m\"", "nan"),
    ] {
        assert!(
            blade(angle, profiles, mm).is_err(),
            "{angle} {profiles} {mm}"
        );
    }
}

/// 0.5.0 wanted a `source` line for each offset. A file with one still loads,
/// whatever it says.
#[test]
fn a_blade_file_with_a_source_still_loads() {
    for source in ["A manual.", " "] {
        let text = format!(
            "id = \"b\"\nname = \"B\"\nangle_deg = 60.0\n[[offsets]]\nprofiles = [\"m\"]\noffset_mm = 0.23\nsource = \"{source}\"\n"
        );
        let db = load(&[MANIFEST, ("blades/b.toml", &text)]).unwrap();
        assert_eq!(db.blades["b"].offsets[0].offset_mm, 0.23);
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

/// A machine with a line `from` about its start values, or none.
fn machine(id: &str, from: &str) -> String {
    let (_, text) = MACHINE;
    text.replace("\"m\"", &format!("\"{id}\"")) + from + AXES
}

/// [`machine`] with twice the pressure at every number, at half the speed.
fn stronger(id: &str, from: &str) -> String {
    machine(id, from)
        .replace("10.0", "20.0")
        .replace("100.0", "200.0")
        .replace("50.0", "100.0")
        .replace("mm_s = 200.0", "mm_s = 50.0")
        .replace("mm_s = 100.0", "mm_s = 25.0")
        .replace("mm_s = 20.0", "mm_s = 5.0")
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

/// The start values of `machine` for a type with `starts`.
fn starts(db: &Database, machine: &str, starts: &str) -> Vec<(u8, u8, Option<String>)> {
    let read: TypeFile = toml::from_str(&ty("t", starts)).unwrap();
    let here = &db.machines[machine];
    starts_on(here, |id| db.machines.get(id), &read.start)
        .into_iter()
        .map(|s| {
            assert_eq!(s.machine, machine);
            (s.speed, s.force, s.worked_out_from)
        })
        .collect()
}

const LIKE_A: &str = "starts_like = \"a\"\n";
const FROM_A: &str = "starts_from = \"a\"\n";

/// A machine without a start value takes the one of the machine it names, with
/// the same numbers or worked out, along a chain. Its own one always wins.
#[test]
fn a_machine_takes_its_starts_from_the_one_it_names() {
    let db = load(&[
        MANIFEST,
        BLADE,
        ("machines/a.toml", &machine("a", "")),
        ("machines/b.toml", &machine("b", LIKE_A)),
        ("machines/c.toml", &stronger("c", "starts_from = \"b\"\n")),
        ("machines/d.toml", &stronger("d", "starts_like = \"c\"\n")),
    ])
    .unwrap();
    let a = start("start", "a", 7);
    let name = || Some(db.machines["b"].short_name().to_string());
    assert_eq!(starts(&db, "a", &a), [(5, 7, None)]);
    assert_eq!(starts(&db, "b", &a), [(5, 7, None)], "the same numbers");
    // 70 g is 3.5 there: rounded down. 50 mm/s is its speed 10.
    assert_eq!(starts(&db, "c", &a), [(10, 3, name())]);
    assert_eq!(starts(&db, "d", &a), [(10, 3, name())], "like that one");
    assert_eq!(
        starts(&db, "c", &start("start", "a", 1)),
        [(10, 1, name())],
        "at least 1"
    );
    let own = a.clone() + &start("start", "c", 9);
    assert_eq!(starts(&db, "c", &own), [(5, 9, None)], "its own one wins");
    assert_eq!(starts(&db, "d", &own), [(5, 9, None)]);
    assert_eq!(starts(&db, "b", &own), [(5, 7, None)]);
}

/// A start value for a machine nobody names is worked out for the others, when
/// both have a force scale.
#[test]
fn a_start_for_one_machine_counts_on_the_others() {
    let panel = machine("p", "")
        .split("[force]")
        .next()
        .unwrap()
        .to_string();
    let db = load(&[
        MANIFEST,
        BLADE,
        ("machines/a.toml", &machine("a", "")),
        ("machines/b.toml", &machine("b", LIKE_A)),
        ("machines/c.toml", &stronger("c", "")),
        ("machines/p.toml", &panel),
    ])
    .unwrap();
    let c = start("start", "c", 4);
    let name = || Some(db.machines["c"].short_name().to_string());
    for id in ["a", "b"] {
        assert_eq!(starts(&db, id, &c), [(2, 8, name())], "{id}");
    }
    assert_eq!(starts(&db, "p", &c), [], "the panel sets its force");
    let p = start("start", "p", 4);
    assert_eq!(starts(&db, "a", &p), [], "nobody knows its grams");
    assert_eq!(starts(&db, "p", &p), [(5, 4, None)]);
}

/// A name nobody has, a circle, both fields at once and a machine without a
/// force scale are errors of the data. So is `worked_out_from` in a file.
#[test]
fn a_wrong_source_of_starts_is_refused() {
    let (a, plain) = (machine("a", ""), "");
    let of = |field: &str, id: &str| format!("{field} = \"{id}\"\n");
    let both = LIKE_A.to_string() + FROM_A;
    for (b, c, says) in [
        (of("starts_like", "x"), plain.into(), "does not exist"),
        (of("starts_from", "x"), plain.into(), "does not exist"),
        (of("starts_like", "b"), plain.into(), "a circle: b, b"),
        (
            of("starts_from", "c"),
            of("starts_like", "b"),
            "a circle: b, c, b",
        ),
        (both, plain.into(), "only one of them"),
    ] {
        let (b, c) = (machine("b", &b), machine("c", &c));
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
    let panel = machine("b", FROM_A)
        .split("[force]")
        .next()
        .unwrap()
        .to_string();
    let e = load(&[
        MANIFEST,
        BLADE,
        ("machines/a.toml", &a),
        ("machines/b.toml", &panel),
    ]);
    assert!(e.unwrap_err().message.contains("need a [force]"));
    let told = start("start", "a", 4) + "worked_out_from = \"x\"\n";
    let told = ty("t", &told);
    assert!(
        load(&[
            MANIFEST,
            BLADE,
            ("machines/a.toml", &a),
            ("types/t.toml", &told)
        ])
        .is_err()
    );
}

/// 210 g and 300 g at the top are 0.7: what comes out whole does not fall one
/// step through the rounded numbers of the scales, and nothing is rounded up.
#[test]
fn whole_results_stay_whole() {
    let db = Database::shipped();
    for force in 1..=33_u32 {
        let four = start("start", "silhouette-cameo-4", force as u8);
        let got = starts(&db, "silhouette-cameo-5", &four);
        let want = (force * 7 / 10).max(1) as u8;
        assert_eq!((got[0].0, got[0].1), (5, want), "force {force}");
    }
}

/// A start value that a machine takes with the same number must fit its own
/// range; one that is worked out always does.
#[test]
fn a_taken_start_fits_the_machine() {
    let small = |from: &str| {
        machine("b", from)
            .replace("range = [1, 10]", "range = [1, 5]")
            .replace(
                "{ value = 5, grams = 50.0 }, { value = 10, grams = 100.0 }",
                "{ value = 3, grams = 30.0 }, { value = 5, grams = 50.0 }",
            )
            .replace(
                "{ value = 5, mm_s = 50.0 }, { value = 10, mm_s = 100.0 }",
                "{ value = 3, mm_s = 30.0 }, { value = 5, mm_s = 50.0 }",
            )
    };
    let load_with = |from: &str, force: u8| {
        load(&[
            MANIFEST,
            BLADE,
            ("machines/a.toml", &machine("a", "")),
            ("machines/b.toml", &small(from)),
            ("types/t.toml", &ty("t", &start("start", "a", force))),
        ])
    };
    load_with(LIKE_A, 4).unwrap();
    assert_eq!(load_with(LIKE_A, 8).unwrap_err().path, "types/t.toml");
    let db = load_with(FROM_A, 8).unwrap();
    assert_eq!(starts(&db, "b", &start("start", "a", 8))[0].1, 5, "its top");
}

/// Every blade to pick by name, value for value as the report on blade
/// offsets has it (docs/protocol/research/blade-offsets.md, "Blades to pick
/// by name").
#[test]
fn the_blades_to_pick_by_name_are_those_of_the_report() {
    let db = Database::shipped();
    let all = Materials::new(vec![db], Default::default());
    let named: Vec<_> = (all.named_blades())
        .map(|b| {
            (
                b.name.as_str(),
                b.angle_deg,
                b.offset_mm.unwrap(),
                b.shank_mm,
            )
        })
        .collect();
    let report = [
        ("GCC black cap", Some(50.0), 0.175, Some(2.0)),
        ("GCC green cap", Some(60.0), 0.5, Some(2.0)),
        ("Graphtec CB09", None, 0.45, Some(0.9)),
        ("Graphtec CB15U", None, 0.75, Some(1.5)),
        ("Mimaki SPB-0001", None, 0.3, Some(1.5)),
        ("Mimaki SPB-0003", None, 0.15, Some(1.5)),
        ("Mimaki SPB-0005", None, 0.75, Some(1.5)),
        ("Mimaki SPB-0006", None, 0.75, Some(1.5)),
        ("Mimaki SPB-0030", None, 0.3, Some(1.5)),
        // The numbers of the packet come first.
        ("Roland ZEC-U3017", Some(45.0), 0.175, Some(2.0)),
        ("Roland ZEC-U3050", Some(60.0), 0.5, Some(2.0)),
        ("Roland ZEC-U3075", Some(60.0), 0.75, Some(2.0)),
        ("Roland ZEC-U3100", Some(60.0), 1.0, Some(2.0)),
        ("Roland 30° replacement blade", Some(30.0), 0.25, Some(2.0)),
        ("Roland 35° blade", Some(35.0), 0.25, Some(2.0)),
        ("Roland 45° blade", Some(45.0), 0.25, Some(2.0)),
        ("Roland 60° replacement blade", Some(60.0), 0.25, Some(2.0)),
        ("Siser 45° blade", Some(45.0), 0.25, None),
        ("Siser 60° blade", Some(60.0), 0.25, None),
        ("Summa 391-231", Some(60.0), 0.5, Some(1.5)),
        ("Summa 391-358", Some(55.0), 0.9, Some(2.0)),
        ("Summa red cap", Some(36.0), 0.43, Some(1.5)),
    ];
    assert_eq!(named, report);
    for b in all.named_blades() {
        let text = [Some(&b.name), b.suits.as_ref(), b.note.as_ref()];
        for t in text.into_iter().flatten() {
            // No source, and no name of a trade mark as a sign.
            for word in ["manual", "http", "guide", "source", "®", "™", "\u{2014}"] {
                assert!(!t.to_lowercase().contains(word), "{}: {t}", b.id);
            }
        }
        assert!(b.suits.as_ref().unwrap().len() <= 24, "{}", b.id);
    }
    // They say nothing about a blade that is only an angle.
    assert!(all.named_blades().all(|b| b.offsets.is_empty()));
}

/// A blade to pick by name needs its offset and what it is for.
#[test]
fn a_named_blade_is_whole() {
    let blade = |more: &str| {
        let text = format!("id = \"b\"\nname = \"Acme X1\"\n{more}");
        load(&[MANIFEST, ("blades/b.toml", &text)])
    };
    let whole = "maker = \"Acme\"\noffset_mm = 0.5\nsuits = \"card\"\n";
    assert_eq!(blade(whole).unwrap().blades["b"].offset_mm, Some(0.5));
    assert!(blade("").unwrap().blades["b"].maker.is_none());
    for wrong in [
        "offset_mm = 0.5\n",
        "note = \"n\"\n",
        "maker = \"Acme\"\nsuits = \"card\"\n",
        "maker = \"Acme\"\noffset_mm = 0.5\n",
        "maker = \"Acme\"\noffset_mm = 0.0\nsuits = \"card\"\n",
        "maker = \"Acme\"\noffset_mm = 2.5\nsuits = \"card\"\n",
        "maker = \"Other\"\noffset_mm = 0.5\nsuits = \"card\"\n",
        "maker = \"Acme\"\noffset_mm = 0.5\nsuits = \"card\"\nshank_mm = 0.0\n",
        "maker = \"Acme\"\noffset_mm = 0.5\nsuits = \"card\"\n[[offsets]]\nprofiles = [\"m\"]\noffset_mm = 0.5\n",
    ] {
        assert!(blade(wrong).is_err(), "{wrong}");
    }
}
