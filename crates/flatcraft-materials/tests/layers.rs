use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_materials::Database;
use flatcraft_materials::facts::Band;
use flatcraft_materials::layers::{Kind, Materials};
use flatcraft_materials::model::{ProductFile, TypeFile};
use flatcraft_materials::own::{self, Hidden, OWN_DIR, OwnLayer, new_own_id};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tree")
}

fn shipped() -> Arc<Database> {
    Arc::new(Database::from_dir(&fixture()).unwrap())
}

fn put(config: &Path, rel: &str, text: &str) {
    let path = config.join(OWN_DIR).join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

const OWN_ORACAL: &str = "id = \"own-oracal-1a2b\"\ntype = \"adhesive-vinyl-permanent\"\nbrand = \"Orafol\"\nproduct = \"Oracal 651\"\nregion = \"EU\"\n";

fn materials(config: &Path) -> Materials {
    Materials::new(vec![shipped()], OwnLayer::load(config))
}

#[test]
fn own_wins_over_shipped() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "products/own-mine-0001.toml",
        "id = \"own-mine-0001\"\ntype = \"cardstock-heavy\"\nbrand = \"Me\"\nproduct = \"Mine\"\naliases = [\"heavy cardstock\"]\n",
    );
    // An own type may not take a shipped id, in a file of that name or not.
    put(
        dir.path(),
        "types/cardstock-heavy.toml",
        "id = \"cardstock-heavy\"\nname = \"Fake\"\ncut_intent = \"kiss\"\n",
    );
    put(
        dir.path(),
        "types/own-fake-0002.toml",
        "id = \"cardstock-heavy\"\nname = \"Fake\"\ncut_intent = \"kiss\"\n",
    );
    let m = materials(dir.path());
    assert_eq!(m.own.diagnostics.len(), 2, "{:?}", m.own.diagnostics);
    assert!(m.own.types.is_empty());
    assert_eq!(
        m.material_ref("cardstock-heavy").unwrap().name,
        "Cardstock (heavy)"
    );
    let mine = m.material_ref("own-mine-0001").unwrap();
    assert!(mine.own);
    assert_eq!(mine.kind, Kind::Product);
    assert_eq!(mine.parent.as_deref(), Some("cardstock-heavy"));
    assert!(!m.material_ref("fixture-heavy-card").unwrap().own);
}

#[test]
fn own_files_are_untouched_when_the_shipped_tree_changes() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "products/own-oracal-1a2b.toml", OWN_ORACAL);
    let path = dir
        .path()
        .join(OWN_DIR)
        .join("products/own-oracal-1a2b.toml");
    let before = std::fs::read(&path).unwrap();
    let own = OwnLayer::load(dir.path());
    let a = Materials::new(vec![shipped()], own.clone());
    let other = Database::from_files(&[
        ("manifest.toml", "schema = 1\n"),
        (
            "types/adhesive-vinyl-permanent.toml",
            "id = \"adhesive-vinyl-permanent\"\nname = \"Vinyl\"\ncut_intent = \"kiss\"\n",
        ),
    ])
    .unwrap();
    let b = Materials::new(vec![Arc::new(other)], own);
    assert!(a.material_ref("own-oracal-1a2b").is_some());
    assert_eq!(
        b.material_ref("own-oracal-1a2b").unwrap().type_id,
        "adhesive-vinyl-permanent"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_broken_own_file_is_skipped_with_a_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "products/own-x-1a2b.toml", "nonsense");
    put(dir.path(), "products/own-oracal-1a2b.toml", OWN_ORACAL);
    put(dir.path(), "links.toml", "this is = = broken");
    put(dir.path(), "notes.toml", "own-oracal-1a2b = \"thin\"\n");
    let own = OwnLayer::load(dir.path());
    assert_eq!(own.diagnostics.len(), 2, "{:?}", own.diagnostics);
    assert!(own.diagnostics[0].contains("own-x-1a2b.toml"));
    assert!(own.diagnostics[1].contains("links.toml"));
    assert!(own.products.contains_key("own-oracal-1a2b"));
    assert_eq!(own.notes["own-oracal-1a2b"], "thin");
    assert!(own.links.is_empty());
}

#[test]
fn links_make_own_cuts_count_for_the_shipped_product_and_unlink_restores() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "products/own-oracal-1a2b.toml", OWN_ORACAL);
    let mut own = OwnLayer::load(dir.path());
    own.links
        .insert("own-oracal-1a2b".into(), "orafol-oracal-651-eu".into());
    own::save_links(dir.path(), &own.links).unwrap();
    let m = Materials::new(vec![shipped()], OwnLayer::load(dir.path()));
    assert_eq!(m.canonical("own-oracal-1a2b"), "orafol-oracal-651-eu");
    assert_eq!(m.canonical("something-else"), "something-else");
    assert_eq!(
        m.resolve_id("own-oracal-1a2b", None, "x", "cardstock-heavy")
            .id,
        "orafol-oracal-651-eu"
    );
    own::save_links(dir.path(), &Default::default()).unwrap();
    let m = Materials::new(vec![shipped()], OwnLayer::load(dir.path()));
    assert_eq!(m.canonical("own-oracal-1a2b"), "own-oracal-1a2b");
}

#[test]
fn a_link_is_offered_when_brand_product_and_region_match() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "products/own-oracal-1a2b.toml", OWN_ORACAL);
    // Accents, case and punctuation do not matter; the region does.
    put(
        dir.path(),
        "products/own-us-0003.toml",
        "id = \"own-us-0003\"\ntype = \"adhesive-vinyl-permanent\"\nbrand = \"ORAFOL\"\nproduct = \"oracal-651\"\nregion = \"us\"\n",
    );
    put(
        dir.path(),
        "products/own-other-0004.toml",
        "id = \"own-other-0004\"\ntype = \"adhesive-vinyl-permanent\"\nbrand = \"Orafol\"\nproduct = \"Oracal 751\"\nregion = \"eu\"\n",
    );
    put(
        dir.path(),
        "products/own-alias-0005.toml",
        "id = \"own-alias-0005\"\ntype = \"adhesive-vinyl-permanent\"\nbrand = \"Mine\"\nproduct = \"Black vinyl\"\nregion = \"eu\"\naliases = [\"Oracal 651\"]\n",
    );
    // Same product name and region, another brand: no offer.
    for (id, product) in [
        ("own-brand-0006", "Oracal 651"),
        ("own-brand-0007", "oracal-651"),
    ] {
        put(
            dir.path(),
            &format!("products/{id}.toml"),
            &format!(
                "id = \"{id}\"\ntype = \"adhesive-vinyl-permanent\"\nbrand = \"Mine\"\nproduct = \"{product}\"\nregion = \"eu\"\n"
            ),
        );
    }
    let m = materials(dir.path());
    assert_eq!(
        m.link_offer("own-oracal-1a2b").as_deref(),
        Some("orafol-oracal-651-eu")
    );
    assert_eq!(
        m.link_offer("own-us-0003").as_deref(),
        Some("orafol-oracal-651-us")
    );
    assert_eq!(
        m.link_offer("own-alias-0005").as_deref(),
        Some("orafol-oracal-651-eu")
    );
    assert_eq!(m.link_offer("own-other-0004"), None);
    assert_eq!(m.link_offer("own-brand-0006"), None);
    assert_eq!(m.link_offer("own-brand-0007"), None);
    assert_eq!(m.link_offer("orafol-oracal-651-eu"), None);
}

#[test]
fn an_unknown_id_resolves_to_its_type_else_the_default() {
    let dir = tempfile::tempdir().unwrap();
    let m = materials(dir.path());
    let r = m.resolve_id(
        "own-glitter-7f3a",
        Some("cardstock-heavy"),
        "Glitter card",
        "adhesive-vinyl-permanent",
    );
    assert_eq!(r.id, "cardstock-heavy");
    assert_eq!(
        r.missing.as_deref(),
        Some("Glitter card is not on this computer. Using Cardstock (heavy) instead.")
    );
    let r = m.resolve_id(
        "own-glitter-7f3a",
        Some("no-such-type"),
        "Glitter card",
        "adhesive-vinyl-permanent",
    );
    assert_eq!(r.id, "adhesive-vinyl-permanent");
    assert!(
        r.missing
            .unwrap()
            .ends_with("Using Adhesive vinyl (permanent) instead.")
    );
    let r = m.resolve_id("own-glitter-7f3a", None, "", "cardstock-heavy");
    assert!(
        r.missing
            .unwrap()
            .starts_with("own-glitter-7f3a is not on this computer.")
    );
    let r = m.resolve_id("fixture-heavy-card", Some("x"), "Heavy", "cardstock-heavy");
    assert_eq!((r.id.as_str(), r.missing), ("fixture-heavy-card", None));
}

#[test]
fn product_facts_override_type_facts() {
    let dir = tempfile::tempdir().unwrap();
    let m = materials(dir.path());
    let t = m.material_ref("adhesive-vinyl-permanent").unwrap();
    assert_eq!(t.facts.thickness_um, Some(Band::Range([50.0, 110.0])));
    let p = m.material_ref("orafol-oracal-651-eu").unwrap();
    assert_eq!(p.facts.thickness_um, Some(Band::One(70.0)));
    assert_eq!(p.facts.overcut_mm, 0.5);
    assert_eq!(p.brand.as_deref(), Some("ORAFOL"));
    assert_eq!(p.start[0].force, 9);
    // The fixture card has no start of its own: the type's counts.
    let c = m.material_ref("fixture-heavy-card").unwrap();
    assert_eq!(c.start, m.material_ref("cardstock-heavy").unwrap().start);
    assert_eq!(c.facts.tips, "Stiffer than the usual heavy card.");
    assert_eq!(m.types().len(), 2);
    assert!(m.products().len() >= 3);
    assert!(m.machine("silhouette-cameo-2").is_some());
    assert!(m.blade("silhouette-ratchet").is_some());
}

#[test]
fn the_layer_list_takes_a_third_read_only_layer() {
    let dir = tempfile::tempdir().unwrap();
    let extra = Database::from_files(&[
        ("manifest.toml", "schema = 1\n"),
        (
            "types/extra-type.toml",
            "id = \"extra-type\"\nname = \"Extra\"\ncut_intent = \"through\"\ngrammage_gsm = 270\n",
        ),
        (
            "products/extra-card.toml",
            "id = \"extra-card\"\ntype = \"extra-type\"\nbrand = \"Extra\"\nproduct = \"Card\"\nthickness_um = 300\n",
        ),
    ])
    .unwrap();
    let m = Materials::new(vec![shipped(), Arc::new(extra)], OwnLayer::load(dir.path()));
    let p = m.material_ref("extra-card").unwrap();
    assert_eq!(p.facts.thickness_um, Some(Band::One(300.0)));
    assert_eq!(p.facts.grammage_gsm, Some(Band::One(270.0)));
}

#[test]
fn own_ids_get_a_slug_and_a_suffix() {
    let dir = tempfile::tempdir().unwrap();
    let c = dir.path();
    let id = new_own_id(c, "Glitter cardstock", &[]).unwrap();
    let suffix = id.strip_prefix("own-glitter-cardstock-").unwrap();
    assert_eq!(suffix.len(), 4);
    assert!(
        suffix
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );
    let id = new_own_id(c, "  Größe: Ärger & Öl!! ", &[]).unwrap();
    assert!(id.starts_with("own-groesse-aerger-oel-"), "{id}");
    assert!(
        new_own_id(c, "???", &[])
            .unwrap()
            .starts_with("own-material-")
    );
    assert!(flatcraft_materials::validate::is_valid_id(
        &new_own_id(c, &"x".repeat(200), &[]).unwrap()
    ));
}

/// Every id of a 4-hex suffix but one, for the slug "card".
fn all_but(keep: &str) -> Vec<String> {
    (0..=0xffffu32)
        .map(|n| format!("own-card-{n:04x}"))
        .filter(|id| id != keep)
        .collect()
}

#[test]
fn a_new_own_id_is_not_a_file_that_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let c = dir.path();
    // Every id but two is taken; one of those two has a file already (one
    // that does not even load), so the other one is the answer.
    let mut taken = all_but("own-card-0001");
    taken.retain(|id| id != "own-card-0002");
    let taken: Vec<&str> = taken.iter().map(String::as_str).collect();
    let products = c.join(OWN_DIR).join("products");
    std::fs::create_dir_all(&products).unwrap();
    std::fs::write(products.join("own-card-0002.toml"), "not toml [").unwrap();
    for _ in 0..3 {
        assert_eq!(new_own_id(c, "Card", &taken).unwrap(), "own-card-0001");
    }
    // Nothing free at all is an error, never an endless search.
    let full = all_but("");
    let full: Vec<&str> = full.iter().map(String::as_str).collect();
    assert!(new_own_id(c, "Card", &full).is_err());
}

#[test]
fn an_own_folder_that_does_not_read_is_a_diagnostic() {
    let dir = tempfile::tempdir().unwrap();
    let c = dir.path();
    let root = c.join(OWN_DIR);
    std::fs::create_dir_all(&root).unwrap();
    // A file where the types folder should be: it cannot be read as a
    // folder, so it is named, and no new id can be checked against it.
    std::fs::write(root.join("types"), "").unwrap();
    let own = OwnLayer::load(c);
    assert_eq!(own.diagnostics.len(), 1, "{:?}", own.diagnostics);
    assert!(
        own.diagnostics[0].starts_with("materials/own/types: "),
        "{:?}",
        own.diagnostics
    );
    assert!(new_own_id(c, "Card", &[]).is_err());
    // A missing folder is no problem.
    assert!(OwnLayer::load(&c.join("nothing")).diagnostics.is_empty());
}

#[test]
fn own_files_that_would_not_load_back_are_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let c = dir.path();
    let notes = BTreeMap::from([("own-x-0001".to_string(), "a \u{2014} b".to_string())]);
    let e = own::save_notes(c, &notes).unwrap_err();
    assert!(e.to_string().contains("em-dash"), "{e}");
    let mut p: ProductFile = shipped().products["orafol-oracal-651-eu"].clone();
    p.id = "own-vinyl-0001".into();
    p.facts.overcut_mm = Some(99.0);
    assert!(own::save_product(c, &p).is_err());
    assert!(!c.join(OWN_DIR).exists(), "nothing was written");
}

#[test]
fn saved_own_files_load_back_and_delete_cleans_up() {
    let dir = tempfile::tempdir().unwrap();
    let c = dir.path();
    let shipped = shipped();
    let mut t: TypeFile = shipped.types["cardstock-heavy"].clone();
    t.id = "own-card-1111".into();
    own::save_type(c, &t).unwrap();
    let mut p: ProductFile = shipped.products["orafol-oracal-651-eu"].clone();
    p.id = "own-vinyl-2222".into();
    p.based_on = Some("orafol-oracal-651-eu".into());
    own::save_product(c, &p).unwrap();
    own::save_notes(
        c,
        &[("own-vinyl-2222".to_string(), "good".to_string())].into(),
    )
    .unwrap();
    own::save_links(
        c,
        &[(
            "own-vinyl-2222".to_string(),
            "orafol-oracal-651-eu".to_string(),
        )]
        .into(),
    )
    .unwrap();
    let hidden = Hidden {
        reports: [("r1".to_string(), 2)].into(),
        own: [("rec".to_string(), 0)].into(),
    };
    own::save_hidden(c, &hidden).unwrap();
    let back = OwnLayer::load(c);
    assert!(back.diagnostics.is_empty(), "{:?}", back.diagnostics);
    assert_eq!(back.types["own-card-1111"], t);
    assert_eq!(back.products["own-vinyl-2222"], p);
    assert_eq!(back.hidden, hidden);
    own::delete_material(c, "own-vinyl-2222").unwrap();
    own::delete_material(c, "own-vinyl-2222").unwrap();
    let back = OwnLayer::load(c);
    assert!(back.products.is_empty() && back.links.is_empty() && back.notes.is_empty());
    assert!(back.types.contains_key("own-card-1111"));
    // A shipped id is never written or deleted.
    assert!(own::delete_material(c, "cardstock-heavy").is_err());
    let mut bad = t.clone();
    bad.id = "../evil".into();
    assert!(own::save_type(c, &bad).is_err());
}

#[test]
fn a_link_to_a_vanished_shipped_id_keeps_the_own_product() {
    let dir = tempfile::tempdir().unwrap();
    put(dir.path(), "products/own-oracal-1a2b.toml", OWN_ORACAL);
    put(
        dir.path(),
        "links.toml",
        "own-oracal-1a2b = \"gone-from-shipped\"\n",
    );
    let m = materials(dir.path());
    let r = m.resolve_id("own-oracal-1a2b", None, "Oracal", "cardstock-heavy");
    assert_eq!((r.id.as_str(), r.missing), ("own-oracal-1a2b", None));
}
