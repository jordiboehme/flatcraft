//! The hierarchy of the fit for an own copy of a product (spec Part 3,
//! Priors and borrowing): the product it is based on is its parent.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::fit::product_prior;
use flatcraft_materials::layers::Materials;
use flatcraft_materials::observe::PoolKey;
use flatcraft_materials::own::OWN_DIR;
use flatcraft_materials::record::{
    BladeAge, CutResult, Local, OwnRecord, RecordCut, RecordOrigin, ResultRecord,
};
use flatcraft_materials::resolved::{FitInput, hierarchy_fit, hierarchy_prior, suggestion_for};
use flatcraft_materials::{Database, OwnLayer, Timestamp};

const CAMEO: &str = "silhouette-cameo-2";
const BLADE: &str = "silhouette-ratchet";
const PRODUCT: &str = "orafol-oracal-651-eu";
const TYPE: &str = "adhesive-vinyl-permanent";
const OWN: &str = "own-my-651";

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

/// The fixture tree with ORACAL 651 (EU) starting at force 20, far from its
/// type's 8, and without its report; plus an own copy based on it.
fn materials(dir: &Path) -> Materials {
    let tree = dir.join("tree");
    copy_dir(
        &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tree"),
        &tree,
    );
    let product = tree.join("products/orafol/oracal-651-eu.toml");
    let text = std::fs::read_to_string(&product).unwrap();
    assert!(text.contains("force = 9"));
    std::fs::write(&product, text.replace("force = 9", "force = 20")).unwrap();
    std::fs::remove_dir_all(tree.join(format!("reports/{PRODUCT}"))).unwrap();

    let config = dir.join("config");
    let products = config.join(OWN_DIR).join("products");
    std::fs::create_dir_all(&products).unwrap();
    std::fs::write(
        products.join(format!("{OWN}.toml")),
        format!(
            "id = \"{OWN}\"\ntype = \"{TYPE}\"\nbrand = \"Me\"\nproduct = \"My 651\"\n\
             based_on = \"{PRODUCT}\"\n"
        ),
    )
    .unwrap();
    let own = OwnLayer::load(&config);
    assert!(own.diagnostics.is_empty(), "{:?}", own.diagnostics);
    Materials::new(vec![Arc::new(Database::from_dir(&tree).unwrap())], own)
}

/// An own send of the own copy on machine `m-1` at blade 1.
fn own_cut(id: &str, force: u8, result: CutResult) -> OwnRecord {
    OwnRecord {
        record: ResultRecord {
            schema: 1,
            app: "0.1.0".into(),
            product: OWN.into(),
            type_id: TYPE.into(),
            reported_as: String::new(),
            machine: CAMEO.into(),
            mapping: String::new(),
            blade: BLADE.into(),
            blade_depth: Some(1),
            blade_age: BladeAge::Unknown,
            cut_intent: CutIntent::Kiss,
            date: "2026-12".into(),
            origin: RecordOrigin::Send,
            cut: vec![RecordCut {
                speed: 5,
                force,
                passes: 1,
                result,
                through: String::new(),
                backing: String::new(),
            }],
        },
        local: Local {
            id: id.into(),
            machine_id: "m-1".into(),
            material: OWN.into(),
            entry: None,
            step: None,
            at: "2026-12-01T10:00:00Z".into(),
            note: String::new(),
            same_cut_as: None,
            angle_deg: None,
        },
    }
}

fn input<'a>(m: &'a Materials, own: &'a [OwnRecord]) -> FitInput<'a> {
    FitInput {
        materials: m,
        own,
        machine_id: "m-1",
        machine: m.machine(CAMEO).unwrap(),
        now: "2026-12-08T12:00:00Z".parse::<Timestamp>().unwrap(),
    }
}

#[test]
fn an_own_copy_borrows_from_the_product_it_is_based_on() {
    let dir = tempfile::tempdir().unwrap();
    let m = materials(dir.path());
    let key = PoolKey {
        blade: BLADE.into(),
        depth: Some(1),
        passes: 1,
        intent: CutIntent::Kiss,
    };
    let copy = m.material_ref(OWN).unwrap();
    assert_eq!(copy.parent.as_deref(), Some(PRODUCT));
    assert!(!copy.start_own, "the start values are the parent's");

    let none: Vec<OwnRecord> = Vec::new();
    let input0 = input(&m, &none);
    let prior = hierarchy_prior(&input0, &copy, &key, &[]);
    // Only the parent's fit: the parent's start is not counted a second time.
    assert_eq!(prior.normals.len(), 1, "{prior:?}");
    let parent = m.material_ref(PRODUCT).unwrap();
    let parent_fit = hierarchy_fit(&input0, &parent, &key, &[OWN]).unwrap();
    assert_eq!(prior.normals[0], product_prior(&parent_fit));
    // Not the type's fit: ORACAL 651 starts at 20, the type at 8.
    let type_ref = m.material_ref(TYPE).unwrap();
    let type_fit = hierarchy_fit(&input0, &type_ref, &key, &[OWN]).unwrap();
    let from_type = product_prior(&type_fit);
    assert!(
        prior.normals[0].m_l > from_type.m_l + 0.3,
        "{prior:?} {from_type:?}"
    );

    // The copy's own cuts go into its own fit, never into its prior.
    let cuts = vec![
        own_cut("r1", 12, CutResult::TooShallow),
        own_cut("r2", 16, CutResult::Worked),
        own_cut("r3", 24, CutResult::TooDeep),
    ];
    let input3 = input(&m, &cuts);
    assert_eq!(hierarchy_prior(&input3, &copy, &key, &[]), prior);
    let s = suggestion_for(&input3, &copy, &key).unwrap();
    assert_eq!((s.counts.own, s.counts.total), (3, 3), "{s:?}");
    // The type's fit sees them, so leaving them out is what keeps the prior.
    let type_with = hierarchy_fit(&input3, &type_ref, &key, &[]).unwrap();
    assert_ne!(type_with.summary(), type_fit.summary());
}
