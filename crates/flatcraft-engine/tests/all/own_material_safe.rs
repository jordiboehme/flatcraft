//! "Edit..." never writes over an own material file that cannot be read.

use crate::common;

use common::{dirs, session};
use flatcraft_engine::materials::NewMaterial;
use flatcraft_materials::model::FactsOverride;
use flatcraft_materials::own::OWN_DIR;

#[test]
fn an_own_material_file_damaged_while_running_is_not_written_over() {
    for (folder, new_kind) in [("products", false), ("types", true)] {
        let d = dirs();
        let mut s = session(&d);
        let fields = |name: &str| NewMaterial {
            name: name.into(),
            brand: None,
            type_id: "adhesive-vinyl-permanent".into(),
            facts: FactsOverride::default(),
            new_kind,
            cleared: Default::default(),
        };
        let id = s.new_material(fields("Glitter")).unwrap();
        let path = d
            .config
            .path()
            .join(OWN_DIR)
            .join(format!("{folder}/{id}.toml"));
        std::fs::write(&path, "id = \n").unwrap();
        let said = s.edit_material(&id, fields("Sparkle")).unwrap_err();
        assert!(
            said.starts_with(&format!(
                "Your material file could not be read, so FlatCraft leaves it alone. Repair it or put back a copy, then try again. materials/own/{folder}/{id}.toml: "
            )),
            "{said}"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "id = \n");
    }
}
