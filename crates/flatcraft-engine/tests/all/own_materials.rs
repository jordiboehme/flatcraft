//! The person's own materials: "New material...", "Make my own copy",
//! edit, delete, notes and links. Each test goes through the `Session`
//! methods the window calls and checks what they write into the own
//! layer; the layer itself (`flatcraft-materials/tests/layers.rs`) is
//! tested there. None of these is a registry command
//! (`materials_commands::gui_only_actions_have_no_command`).

use crate::common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::job;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::{
    self, ALREADY_YOURS, BUILT_IN, Backing, CutValues, IS_DEFAULT, KIND_STAYS, MaterialUsers,
    NEEDS_A_NAME, NEW_KIND_NO_BRAND, NewMaterial, PICK_A_TYPE, StepAnswer, Through,
};
use flatcraft_engine::session::Session;
use flatcraft_materials::facts::Band;
use flatcraft_materials::layers::Kind;
use flatcraft_materials::model::{FactsOverride, ProductFile, TypeFile};
use flatcraft_materials::own::OWN_DIR;
use flatcraft_materials::setting::SettingState;
use flatcraft_materials::suggest::Suggestion;
use flatcraft_materials::{Database, Materials, OwnLayer, ValueSource};
use serde_json::json;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="20" height="20"/></svg>"#;
const VINYL: &str = "adhesive-vinyl-permanent";
const VINYL_NAME: &str = "Adhesive vinyl (permanent)";
const PAPER: &str = "copy-paper";
const ORACAL_EU: &str = "orafol-oracal-651-eu";
const ORACAL_US: &str = "orafol-oracal-651-us";
const FILE_OUTPUT: &str = "file-output-gpgl-cameo2";

/// The File Output machine (a Cameo 2 to the material data).
fn machine(s: &Session) -> MachineId {
    s.machines.for_profile(FILE_OUTPUT).unwrap().id.clone()
}

/// A 20 mm square on File Output.
fn ready(d: &Dirs) -> (Session, u64) {
    let mut s = session(d);
    let id = import_svg(&mut s, "square", SQUARE);
    run(&mut s, "job.set_plotter", json!({ "id": FILE_OUTPUT }));
    (s, id)
}

fn own_dir(d: &Dirs) -> PathBuf {
    d.config.path().join(OWN_DIR)
}

fn product_file(d: &Dirs, id: &str) -> ProductFile {
    let text = std::fs::read_to_string(own_dir(d).join(format!("products/{id}.toml"))).unwrap();
    toml::from_str(&text).unwrap()
}

fn type_file(d: &Dirs, id: &str) -> TypeFile {
    let text = std::fs::read_to_string(own_dir(d).join(format!("types/{id}.toml"))).unwrap();
    toml::from_str(&text).unwrap()
}

fn toml_map(path: &Path) -> BTreeMap<String, String> {
    toml::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Every file of the own folder with its bytes.
fn own_files(d: &Dirs) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                walk(&p, out);
            } else {
                out.insert(p.clone(), std::fs::read(&p).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(&own_dir(d), &mut out);
    out
}

/// FlatCraft's suggestion for `id` on File Output.
fn suggestion(s: &Session, id: &str) -> Suggestion {
    let plotter = s.profiles.plotter(FILE_OUTPUT).unwrap();
    s.suggestion(id, Some(&machine(s)), &plotter, None)
        .unwrap_or_else(|| panic!("no suggestion for {id}"))
}

/// What a person sees of a suggestion: values, range and confidence.
fn shown(x: &Suggestion) -> (u8, u8, u32, Option<u8>, (u8, u8), &'static str) {
    (
        x.speed,
        x.force,
        x.passes,
        x.blade_depth,
        x.range,
        x.confidence.word(),
    )
}

fn product(name: &str, brand: &str, type_id: &str) -> NewMaterial {
    NewMaterial {
        name: name.into(),
        brand: Some(brand.into()),
        type_id: type_id.into(),
        facts: FactsOverride::default(),
        new_kind: false,
        cleared: Default::default(),
    }
}

fn new_kind(name: &str, closest: &str) -> NewMaterial {
    NewMaterial {
        name: name.into(),
        brand: None,
        type_id: closest.into(),
        facts: FactsOverride::default(),
        new_kind: true,
        cleared: Default::default(),
    }
}

const GOOD: CutValues = CutValues {
    speed: 4,
    force: 14,
    passes: 1,
    blade_depth: Some(3),
};

#[test]
fn a_new_material_borrows_from_its_type() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let before = s.materials.revision;
    let f = NewMaterial {
        facts: FactsOverride {
            thickness_um: Some(Band::One(80.0)),
            ..FactsOverride::default()
        },
        ..product("Glitter vinyl", " Sparkle ", VINYL)
    };
    let id = s.new_material(f).unwrap();
    assert!(id.starts_with("own-glitter-vinyl-"), "{id}");
    assert!(
        s.materials.revision > before,
        "the session reads it at once"
    );
    // What was written: the product, its type and the one fact set; no
    // starting values of its own, nothing it is based on.
    let p = product_file(&d, &id);
    assert_eq!(p.id, id);
    assert_eq!(
        (p.type_id.as_str(), p.brand.as_str(), p.product.as_str()),
        (VINYL, "Sparkle", "Glitter vinyl")
    );
    assert_eq!(
        p.facts,
        FactsOverride {
            thickness_um: Some(Band::One(80.0)),
            ..FactsOverride::default()
        }
    );
    assert!(p.start.is_empty());
    assert_eq!(p.based_on, None);
    // Its facts are the type's but for the thickness.
    let data = &s.materials.data;
    let (m, t) = (
        data.material_ref(&id).unwrap(),
        data.material_ref(VINYL).unwrap(),
    );
    assert!(m.own);
    assert_eq!(m.kind, Kind::Product);
    assert_eq!(m.facts.thickness_um, Some(Band::One(80.0)));
    assert_eq!(
        flatcraft_materials::layers::MaterialFacts {
            thickness_um: t.facts.thickness_um,
            ..m.facts.clone()
        },
        t.facts
    );
    // It suggests what its type suggests, and has no cuts yet. Its range
    // is a product's: the type's, a little wider (spec Part 3, product
    // prior), as for a built-in product of the type with nothing of its
    // own.
    let (mine, of_type) = (shown(&suggestion(&s, &id)), shown(&suggestion(&s, VINYL)));
    assert_eq!(
        (mine.0, mine.1, mine.2, mine.3, mine.5),
        (of_type.0, of_type.1, of_type.2, of_type.3, of_type.5)
    );
    assert_eq!(mine, shown(&suggestion(&s, ORACAL_EU)));
    let detail = materials::detail(&s, &id, Some(&machine(&s))).unwrap();
    assert!(detail.cuts.is_empty());
    // A name and a type are needed; nothing is written without them.
    let files = own_files(&d);
    assert_eq!(
        s.new_material(product("  ", "", VINYL)),
        Err(NEEDS_A_NAME.into())
    );
    assert_eq!(
        s.new_material(product("Mine", "", ORACAL_EU)),
        Err(PICK_A_TYPE.into())
    );
    assert_eq!(
        s.new_material(product("Mine", "", "nope")),
        Err(PICK_A_TYPE.into())
    );
    assert_eq!(own_files(&d), files);
}

#[test]
fn a_new_kind_is_an_own_type() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let f = NewMaterial {
        facts: FactsOverride {
            overcut_mm: Some(1.0),
            tips: Some("Slow down \u{2014} it is thick.".into()),
            ..FactsOverride::default()
        },
        ..new_kind("Cork sheet", VINYL)
    };
    let id = s.new_material(f).unwrap();
    let data = &s.materials.data;
    let (m, t) = (
        data.material_ref(&id).unwrap(),
        data.material_ref(VINYL).unwrap(),
    );
    assert_eq!((m.kind, m.own, m.group), (Kind::Type, true, t.group));
    assert_eq!(m.facts.overcut_mm, 1.0);
    assert_eq!(m.facts.tips, "Slow down - it is thick.", "loads back");
    assert_eq!(m.facts.corner_mode, t.facts.corner_mode);
    // The file: an own type with the closest type's facts filled in.
    let file = type_file(&d, &id);
    assert_eq!(
        (file.id.as_str(), file.name.as_str()),
        (id.as_str(), "Cork sheet")
    );
    assert_eq!(file.cut_intent, t.facts.cut_intent);
    assert_eq!(file.overcut_mm, 1.0);
    assert_eq!(file.start, t.start);
    assert!(!own_dir(&d).join("products").exists());
    // A new kind has no brand, and a kind stays a kind.
    let branded = NewMaterial {
        brand: Some("Corky".into()),
        ..new_kind("Cork", VINYL)
    };
    assert_eq!(s.new_material(branded), Err(NEW_KIND_NO_BRAND.into()));
    assert_eq!(
        s.edit_material(&id, product("Cork sheet", "", VINYL)),
        Err(KIND_STAYS.into())
    );
    // Edited with its own id as the closest type: only what is set
    // changes, its starting values stay.
    let edit = NewMaterial {
        facts: FactsOverride {
            track_enhancing: Some(true),
            ..FactsOverride::default()
        },
        ..new_kind("Cork sheet 2 mm", &id)
    };
    s.edit_material(&id, edit).unwrap();
    let file = type_file(&d, &id);
    assert_eq!(file.name, "Cork sheet 2 mm");
    assert_eq!((file.overcut_mm, file.track_enhancing), (1.0, true));
    assert_eq!(file.start, t.start);
    // Whatever type the form names, an edit starts from the own file: it
    // never resets the facts, group or starts to another type's.
    let paper = s.materials.data.material_ref(PAPER).unwrap();
    let edit = NewMaterial {
        facts: FactsOverride {
            overcut_mm: Some(0.75),
            ..FactsOverride::default()
        },
        ..new_kind("Cork sheet 2 mm", PAPER)
    };
    s.edit_material(&id, edit).unwrap();
    let file = type_file(&d, &id);
    assert_eq!((file.overcut_mm, file.track_enhancing), (0.75, true));
    assert_eq!(file.group, t.group);
    assert_ne!(file.group, paper.group, "the test needs another group");
    assert_eq!(file.cut_intent, t.facts.cut_intent);
    assert_eq!(file.start, t.start);
    assert_ne!(file.start, paper.start);
    // An own product of it keeps it: deleting it is refused until then.
    let coaster = s.new_material(product("Coaster cork", "", &id)).unwrap();
    let e = s.delete_material(&id).unwrap_err();
    assert!(e.starts_with("Coaster cork still uses it"), "{e}");
    // Gone, a project's step on it falls back to the default material.
    let default = s
        .materials
        .data
        .material_ref(&s.prefs.default_material)
        .unwrap()
        .name;
    assert_eq!(s.material_users(&id).fallback, default);
    s.delete_material(&coaster).unwrap();
    // The default material is what everything falls back to: it stays.
    let before = std::mem::replace(&mut s.prefs.default_material, id.clone());
    assert_eq!(s.delete_material(&id), Err(IS_DEFAULT.into()));
    s.prefs.default_material = before;
    s.delete_material(&id).unwrap();
    assert!(s.materials.data.material_ref(&id).is_none());
    assert!(!own_dir(&d).join(format!("types/{id}.toml")).exists());
}

/// Own materials as 0.1.0 to 0.3.1 wrote them may name a minimum radius
/// (`min_radius_mm`), for a warning that is gone. They load and cut without a
/// word, nobody is shown the number, and an edit leaves it in the file.
#[test]
fn the_old_minimum_radius_stays_in_the_file_and_does_nothing() {
    let d = dirs();
    let put = |rel: &str, text: &str| {
        let path = own_dir(&d).join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    let start = "[[start]]\nmachine = \"silhouette-cameo-2\"\nblade = \"standard\"\nspeed = 5\nforce = 10\npasses = 1\nsource = \"me\"\n";
    let kind = |id: &str, radius: &str| {
        format!(
            "id = \"{id}\"\nname = \"Cork\"\ngroup = \"other\"\ncut_intent = \"kiss\"\novercut_mm = 0.5\n{radius}\n{start}"
        )
    };
    put(
        "types/own-old.toml",
        &kind("own-old", "min_radius_mm = 2.0"),
    );
    put("types/own-plain.toml", &kind("own-plain", ""));
    put(
        "products/own-tile.toml",
        "id = \"own-tile\"\ntype = \"own-old\"\nbrand = \"Corky\"\nproduct = \"Tile\"\nmin_radius_mm = 0.4\n",
    );
    let (mut s, _) = ready(&d);
    assert!(s.materials.data.own.diagnostics.is_empty());

    // The same job as a material without it, and no warning.
    let mut built = |id: &str| {
        run(&mut s, "job.set_material", json!({ "id": id }));
        let r = job::build(&s).unwrap();
        (r.job.bytes, r.warnings)
    };
    let plain = built("own-plain");
    assert_eq!(plain.1, Vec::<String>::new());
    assert_eq!(built("own-old"), plain);
    assert_eq!(built("own-tile"), plain);
    for id in ["own-old", "own-tile"] {
        let told = run(&mut s, "materials.get", json!({ "id": id }));
        assert!(!told.to_string().contains("min_radius"), "{told}");
    }

    // Edited, both files keep it.
    s.edit_material("own-old", new_kind("Cork sheet", "own-old"))
        .unwrap();
    let file = type_file(&d, "own-old");
    assert_eq!(
        (file.name.as_str(), file.min_radius_mm),
        ("Cork sheet", Some(2.0))
    );
    let facts = product_file(&d, "own-tile").facts;
    let edit = NewMaterial {
        facts,
        ..product("Cork tile", "Corky", "own-old")
    };
    s.edit_material("own-tile", edit).unwrap();
    let file = product_file(&d, "own-tile");
    assert_eq!(
        (file.product.as_str(), file.facts.min_radius_mm),
        ("Cork tile", Some(0.4))
    );
    // A new material has none.
    let id = s.new_material(new_kind("Felt", "own-old")).unwrap();
    assert_eq!(type_file(&d, &id).min_radius_mm, None);
}

#[test]
fn a_new_kind_starts_with_the_values_of_its_closest_type() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let id = s.new_material(new_kind("Washi paper", PAPER)).unwrap();
    let data = &s.materials.data;
    assert_eq!(
        data.material_ref(&id).unwrap().start,
        data.material_ref(PAPER).unwrap().start
    );
    let mine = suggestion(&s, &id);
    assert_eq!(shown(&mine), shown(&suggestion(&s, PAPER)));
    assert_eq!(mine.confidence.word(), "Starting guess");
    // It cuts right away.
    run(&mut s, "job.set_material", json!({ "id": id }));
    let doc = &s.doc().document;
    let p = s.resolve_step(doc, doc.job.primary()).unwrap();
    assert_eq!(p.id, id);
    assert_eq!(p.source, ValueSource::Suggestion);
    assert_eq!(
        (p.speed, p.force, p.passes),
        (mine.speed, mine.force, mine.passes)
    );
    run(&mut s, "job.send", json!({}));
    let e = s.cut_log().entries.last().unwrap().clone();
    assert_eq!(e.steps[0].material_id, id);
    assert_eq!(e.steps[0].material_type, id);
}

#[test]
fn make_my_own_copy_borrows_from_the_shipped_product() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let id = s.copy_material(ORACAL_EU).unwrap();
    let p = product_file(&d, &id);
    assert_eq!(p.based_on.as_deref(), Some(ORACAL_EU));
    assert_eq!(
        (p.type_id.as_str(), p.brand.as_str(), p.product.as_str()),
        (VINYL, "ORAFOL", "ORACAL 651 (my copy)")
    );
    assert_eq!(p.region.as_deref(), Some("eu"));
    assert!(p.start.is_empty() && p.aliases.is_empty());
    assert_eq!(p.facts, FactsOverride::default());
    let data = &s.materials.data;
    let (m, from) = (
        data.material_ref(&id).unwrap(),
        data.material_ref(ORACAL_EU).unwrap(),
    );
    assert!(m.own);
    assert_eq!(m.parent.as_deref(), Some(ORACAL_EU));
    assert_eq!(m.facts, from.facts);
    assert_eq!(m.start, from.start);
    assert_eq!(
        data.link_offer(&id),
        None,
        "a copy is never offered as a link to its own original"
    );
    assert_eq!(
        shown(&suggestion(&s, &id)),
        shown(&suggestion(&s, ORACAL_EU))
    );
    // Its facts can change; it keeps borrowing the rest.
    let edit = NewMaterial {
        facts: FactsOverride {
            overcut_mm: Some(1.5),
            ..FactsOverride::default()
        },
        ..product("ORACAL 651 matt", "ORAFOL", VINYL)
    };
    s.edit_material(&id, edit).unwrap();
    let p = product_file(&d, &id);
    assert_eq!(p.product, "ORACAL 651 matt");
    assert_eq!(p.based_on.as_deref(), Some(ORACAL_EU), "edit keeps it");
    assert_eq!(p.region.as_deref(), Some("eu"));
    let m = s.materials.data.material_ref(&id).unwrap();
    assert_eq!(m.facts.overcut_mm, 1.5);
    assert_eq!(m.facts.thickness_um, from.facts.thickness_um);
    // Another type: the copy is a plain own product of it, with only the
    // person's own facts; nothing of the vinyl product is left.
    let card = "cardstock-heavy";
    let edit = NewMaterial {
        facts: FactsOverride {
            overcut_mm: Some(1.5),
            ..FactsOverride::default()
        },
        ..product("ORACAL 651 matt", "ORAFOL", card)
    };
    s.edit_material(&id, edit.clone()).unwrap();
    let p = product_file(&d, &id);
    assert_eq!((p.type_id.as_str(), p.based_on.as_deref()), (card, None));
    let data = &s.materials.data;
    let (m, of_card) = (
        data.material_ref(&id).unwrap(),
        data.material_ref(card).unwrap(),
    );
    assert_eq!(m.parent.as_deref(), Some(card));
    assert_eq!(m.facts.overcut_mm, 1.5);
    assert_eq!(
        flatcraft_materials::layers::MaterialFacts {
            overcut_mm: of_card.facts.overcut_mm,
            ..m.facts.clone()
        },
        of_card.facts,
        "no vinyl fact is left"
    );
    assert_eq!(m.start, of_card.start);
    // Its prior is the card's, as for a fresh own product of card.
    let fresh = s.new_material(edit).unwrap();
    assert_eq!(shown(&suggestion(&s, &id)), shown(&suggestion(&s, &fresh)));
    assert_ne!(
        shown(&suggestion(&s, &id)),
        shown(&suggestion(&s, ORACAL_EU))
    );
    // A copy of a built-in type is an own product of that type.
    let of_type = s.copy_material(PAPER).unwrap();
    let p = product_file(&d, &of_type);
    assert_eq!((p.type_id.as_str(), p.based_on), (PAPER, None));
    assert_eq!(p.product, "Copy paper (my copy)");
    // An own material is copied by editing it.
    assert_eq!(s.copy_material(&id), Err(ALREADY_YOURS.into()));
}

#[test]
fn shipped_materials_are_read_only() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let revision = s.materials.revision;
    for id in [VINYL, ORACAL_EU] {
        assert_eq!(
            s.edit_material(id, product("Mine", "", VINYL)),
            Err(BUILT_IN.into())
        );
        assert_eq!(s.delete_material(id), Err(BUILT_IN.into()));
        assert_eq!(s.link(id, ORACAL_US), Err(BUILT_IN.into()));
        assert_eq!(s.unlink(id), Err(BUILT_IN.into()));
    }
    assert!(!own_dir(&d).exists(), "nothing was written");
    assert_eq!(s.materials.revision, revision);
    assert!(s.delete_material("own-nothing-0000").is_err());
}

#[test]
fn deleting_names_the_fallback_and_keeps_records() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let m = machine(&s);
    let id = s
        .new_material(product("Glitter vinyl", "Sparkle", VINYL))
        .unwrap();
    run(&mut s, "job.set_material", json!({ "id": id }));
    s.save_as_my_setting(
        &id,
        &m,
        GOOD,
        flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
    )
    .unwrap();
    run(&mut s, "job.send", json!({}));
    let entry = s.cut_log().entries.last().unwrap().clone();
    assert_eq!(entry.steps[0].material_type, VINYL);
    // The question before the delete.
    assert_eq!(
        s.material_users(&id),
        MaterialUsers {
            projects_open: 1,
            records: 1,
            fallback: VINYL_NAME.into(),
        }
    );
    let revision = s.materials.revision;
    s.delete_material(&id).unwrap();
    assert!(s.materials.revision > revision);
    assert!(!own_dir(&d).join(format!("products/{id}.toml")).exists());
    assert!(s.materials.data.material_ref(&id).is_none());
    // The records stay in the cut log, and the project falls back.
    assert_eq!(s.cut_log().records().len(), 1);
    assert_eq!(s.cut_log().records()[0].local.material, id);
    let doc = &s.doc().document;
    let p = s.resolve_step(doc, doc.job.primary()).unwrap();
    assert_eq!(p.id, VINYL);
    assert_eq!(
        p.note.as_deref(),
        Some("Glitter vinyl is not on this computer. Using Adhesive vinyl (permanent) instead.")
    );
    // A cut rated after the delete keeps the type it was cut as.
    let answer = StepAnswer {
        step: 0,
        through: Through::Yes,
        backing: Some(Backing::No),
        something_else: false,
        blade_depth: None,
    };
    s.record_rating(&entry.id, &[answer], "", false).unwrap();
    let all = s.cut_log().records().to_vec();
    assert_eq!(all.len(), 2);
    let r = &all[1];
    assert_eq!(
        (r.record.product.as_str(), r.record.type_id.as_str()),
        ("", VINYL)
    );
    assert_eq!(r.local.material, id);
    assert_eq!(s.material_users(&id).records, 2);
}

#[test]
fn notes_are_saved_in_own_notes_toml() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let file = own_dir(&d).join("notes.toml");
    let revision = s.materials.revision;
    // Notes on a built-in material are the person's too.
    s.set_notes(VINYL, "Blue mat, new blade.").unwrap();
    assert!(s.materials.revision > revision);
    assert_eq!(
        toml_map(&file),
        BTreeMap::from([(VINYL.to_string(), "Blue mat, new blade.".to_string())])
    );
    let detail = materials::detail(&s, VINYL, Some(&machine(&s))).unwrap();
    assert_eq!(detail.notes, "Blue mat, new blade.");
    // A long dash becomes "-", so the file always loads back.
    let own = s.new_material(product("Mine", "", VINYL)).unwrap();
    s.set_notes(&own, "Weed slowly \u{2014} it tears.").unwrap();
    assert_eq!(toml_map(&file)[&own], "Weed slowly - it tears.");
    assert!(OwnLayer::load(d.config.path()).diagnostics.is_empty());
    // Empty text removes them; deleting the material removes its notes.
    s.set_notes(VINYL, "  ").unwrap();
    assert!(!toml_map(&file).contains_key(VINYL));
    s.delete_material(&own).unwrap();
    assert!(toml_map(&file).is_empty());
    assert!(s.set_notes("nope", "x").is_err());
    // A notes file that does not read is left alone.
    std::fs::write(&file, "not toml [").unwrap();
    s.reload_materials();
    let e = s.set_notes(VINYL, "x").unwrap_err();
    assert!(e.starts_with("Your notes file could not be read"), "{e}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "not toml [");
}

#[test]
fn link_and_unlink() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let m = machine(&s);
    let own = s
        .new_material(product("ORACAL 651 from the shop", "ORAFOL", VINYL))
        .unwrap();
    s.save_as_my_setting(
        &own,
        &m,
        GOOD,
        flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
    )
    .unwrap();
    s.set_notes(&own, "Mine.").unwrap();
    let active =
        |s: &Session, id: &str| matches!(s.your_setting(id, &m, None), SettingState::Active(_));
    assert!(active(&s, &own) && !active(&s, ORACAL_EU));
    // Linked: the own cuts count for the built-in product.
    let revision = s.materials.revision;
    s.link(&own, ORACAL_EU).unwrap();
    assert!(s.materials.revision > revision);
    let links = own_dir(&d).join("links.toml");
    assert_eq!(
        toml_map(&links),
        BTreeMap::from([(own.clone(), ORACAL_EU.to_string())])
    );
    assert!(active(&s, ORACAL_EU));
    assert_eq!(s.materials.data.canonical(&own), ORACAL_EU);
    assert_eq!(s.materials.data.own.notes[&own], "Mine.", "notes stay");
    // Only an own product links, and only to a built-in product.
    let kind = s.new_material(new_kind("Cork", VINYL)).unwrap();
    assert!(s.link(&kind, ORACAL_EU).is_err());
    assert!(s.link(&own, VINYL).is_err());
    assert!(s.link(&own, &kind).is_err());
    assert!(s.link(&own, "nope").is_err());
    // Only to a product of the same type.
    assert_eq!(
        s.link(&own, "orafol-oracal-631"),
        Err("ORACAL 631 is another type of material than yours. Link only to a product of the same type.".into())
    );
    assert_eq!(toml_map(&links).len(), 1);
    // Linked again, then another type: the link ends with the type, and
    // the own cuts count for it alone again.
    s.link(&own, ORACAL_EU).unwrap();
    assert!(active(&s, ORACAL_EU));
    let revision = s.materials.revision;
    s.edit_material(
        &own,
        product("ORACAL 651 from the shop", "ORAFOL", "cardstock-heavy"),
    )
    .unwrap();
    assert!(s.materials.revision > revision);
    assert!(toml_map(&links).is_empty());
    assert_eq!(s.materials.data.canonical(&own), own);
    assert!(active(&s, &own) && !active(&s, ORACAL_EU));
    s.edit_material(&own, product("ORACAL 651 from the shop", "ORAFOL", VINYL))
        .unwrap();
    s.link(&own, ORACAL_EU).unwrap();
    // Unlinked: they count for it alone again.
    s.unlink(&own).unwrap();
    assert!(toml_map(&links).is_empty());
    assert!(active(&s, &own) && !active(&s, ORACAL_EU));
    let revision = s.materials.revision;
    s.unlink(&own).unwrap();
    assert_eq!(s.materials.revision, revision, "nothing to unlink");
}

/// A link joins products of one type. When the link cannot be ended, the
/// product keeps its type: a link across two types never stays.
#[test]
fn a_type_change_whose_unlink_fails_keeps_the_type() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let own = s
        .new_material(product("ORACAL 651 from the shop", "ORAFOL", VINYL))
        .unwrap();
    s.link(&own, ORACAL_EU).unwrap();
    // The links file breaks behind FlatCraft's back.
    let links = own_dir(&d).join("links.toml");
    std::fs::write(&links, "this is = = not toml").unwrap();
    let r = s.edit_material(
        &own,
        product("ORACAL 651 from the shop", "ORAFOL", "cardstock-heavy"),
    );
    assert!(r.is_err(), "{r:?}");
    assert_eq!(product_file(&d, &own).type_id, VINYL, "the type stays");
}

#[test]
fn own_files_survive_a_shipped_change() {
    let d = dirs();
    let (mut s, _) = ready(&d);
    let mine = s
        .new_material(product("Glitter vinyl", "Sparkle", VINYL))
        .unwrap();
    let copy = s.copy_material(ORACAL_EU).unwrap();
    let kind = s.new_material(new_kind("Cork", PAPER)).unwrap();
    s.set_notes(VINYL, "Blue mat.").unwrap();
    s.link(&mine, ORACAL_US).unwrap();
    let before = own_files(&d);
    assert_eq!(before.len(), 5, "{:?}", before.keys());
    // A new app version: the type has new tips, one product is gone.
    let mut next: Database = (*Database::shipped()).clone();
    next.types.get_mut(VINYL).unwrap().tips = "New tips.".into();
    next.products.remove(ORACAL_US);
    let own = OwnLayer::load(d.config.path());
    s.replace_materials(Materials::new(vec![Arc::new(next)], own));
    assert_eq!(
        own_files(&d),
        before,
        "own files are byte for byte the same"
    );
    let data = &s.materials.data;
    assert_eq!(data.material_ref(&mine).unwrap().facts.tips, "New tips.");
    assert_eq!(data.material_ref(&mine).unwrap().id, mine);
    assert!(data.material_ref(&copy).is_some() && data.material_ref(&kind).is_some());
    // The next own write reads the own layer again over the new tree.
    s.set_notes(&copy, "Matt.").unwrap();
    let data = &s.materials.data;
    assert!(data.material_ref(ORACAL_US).is_none());
    assert_eq!(data.material_ref(VINYL).unwrap().facts.tips, "New tips.");
    assert_eq!(data.own.notes[&copy], "Matt.");
}

/// The blade-down length of the cut of object `id`, mm.
fn cut_length(s: &Session, id: u64) -> f64 {
    job::build(s)
        .unwrap()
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
fn editing_an_own_products_overcut_changes_the_cut() {
    let d = dirs();
    let (mut s, square) = ready(&d);
    let with = |overcut: f64| NewMaterial {
        facts: FactsOverride {
            overcut_mm: Some(overcut),
            ..FactsOverride::default()
        },
        ..product("Thick vinyl", "", VINYL)
    };
    let id = s.new_material(with(0.5)).unwrap();
    run(&mut s, "job.set_material", json!({ "id": id }));
    // The overcut reaches the cut through the plan's PipelineSettings
    // (the material resolved again after the edit), so the cut length
    // checks that the edit is cut.
    let first = cut_length(&s, square);
    assert!((first - 80.5).abs() < 1e-4, "{first}");
    assert!(s.current_cut_geometry().is_some(), "the build is cached");
    s.edit_material(&id, with(2.0)).unwrap();
    // This check is the cache key: the material data revision in it drops
    // the geometry cached for the facts before the edit. Without it the
    // old geometry would still count as current.
    assert!(s.current_cut_geometry().is_none());
    let second = cut_length(&s, square);
    assert!((second - 82.0).abs() < 1e-4, "{second}");
    assert!(s.current_cut_geometry().is_some(), "built again, cached");
}

#[test]
fn own_material_files_of_0_1_0_and_0_2_0_load_and_take_steady_feed() {
    // What 0.1.0 and 0.2.0 wrote into the own folder (the shape is the
    // same in both): a product with no track_enhancing key, a "my copy"
    // with no facts, a full own type with it off.
    let d = dirs();
    let own = own_dir(&d);
    std::fs::create_dir_all(own.join("products")).unwrap();
    std::fs::create_dir_all(own.join("types")).unwrap();
    std::fs::write(
        own.join("products/own-glitter.toml"),
        "id = \"own-glitter\"\ntype = \"adhesive-vinyl-permanent\"\nbrand = \"Sparkle\"\n\
         product = \"Glitter vinyl\"\n",
    )
    .unwrap();
    std::fs::write(
        own.join("products/own-copy.toml"),
        "id = \"own-copy\"\ntype = \"adhesive-vinyl-permanent\"\nbrand = \"ORAFOL\"\n\
         product = \"ORACAL 651 (my copy)\"\nregion = \"eu\"\nbased_on = \"orafol-oracal-651-eu\"\n",
    )
    .unwrap();
    std::fs::write(
        own.join("types/own-cork.toml"),
        "id = \"own-cork\"\nname = \"Cork\"\ngroup = \"other\"\n\
         cut_intent = \"kiss\"\nbacking = true\ncut_from_back = false\nmat_tack = \"light\"\n\
         overcut_mm = 0.5\ncorner_mode = \"Arc\"\ntrack_enhancing = false\n\
         reverse_alternate_passes = false\ntips = \"\"\n",
    )
    .unwrap();
    let layer = OwnLayer::load(d.config.path());
    assert!(layer.diagnostics.is_empty(), "{:?}", layer.diagnostics);
    assert_eq!((layer.products.len(), layer.types.len()), (2, 1));
    let (mut s, _) = ready(&d);
    let steady = |s: &Session, id: &str| {
        s.materials
            .data
            .material_ref(id)
            .unwrap_or_else(|| panic!("{id} loads"))
            .facts
            .track_enhancing
    };
    for id in ["own-glitter", "own-copy", "own-cork"] {
        assert!(!steady(&s, id), "{id}");
    }
    // Steady feed on, then off again, on the product and the own type.
    for on in [true, false] {
        let facts = FactsOverride {
            track_enhancing: Some(on),
            ..FactsOverride::default()
        };
        let glitter = NewMaterial {
            facts: facts.clone(),
            ..product("Glitter vinyl", "Sparkle", VINYL)
        };
        s.edit_material("own-glitter", glitter).unwrap();
        let cork = NewMaterial {
            facts,
            ..new_kind("Cork", "own-cork")
        };
        s.edit_material("own-cork", cork).unwrap();
        assert_eq!(
            product_file(&d, "own-glitter").facts.track_enhancing,
            Some(on)
        );
        assert_eq!(type_file(&d, "own-cork").track_enhancing, on);
        let layer = OwnLayer::load(d.config.path());
        assert!(layer.diagnostics.is_empty(), "{:?}", layer.diagnostics);
        let s2 = session(&d);
        for id in ["own-glitter", "own-cork"] {
            assert_eq!(steady(&s, id), on, "{id}");
            assert_eq!(steady(&s2, id), on, "{id} after a reload");
        }
        assert!(!steady(&s2, "own-copy"));
    }
}
