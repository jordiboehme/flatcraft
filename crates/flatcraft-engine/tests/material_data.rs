use std::path::Path;

use flatcraft_device::presets::{PLOTTERS, own_material_machines};
use flatcraft_device::store::ProfileStore;
use flatcraft_engine::materials::material_machine_of;
use flatcraft_materials::check::check_tree;

#[test]
fn cameo_profiles_inherit_material_machine() {
    let store = ProfileStore::system();
    for id in [
        "silhouette-cameo-2",
        "file-output-gpgl-cameo2",
        "test-machine",
        "simulator:silhouette-cameo-2",
    ] {
        assert_eq!(
            material_machine_of(&store, id).as_deref(),
            Some("silhouette-cameo-2"),
            "{id}"
        );
    }
}

#[test]
fn file_presets_without_a_machine_file_have_no_material_machine() {
    let store = ProfileStore::system();
    for id in [
        "file-output-hpgl",
        "file-output-hpgl-pen-select",
        "file-output-hpgl-lines",
        "cricut-design-space-svg",
        "silhouette-studio-basic-dxf",
        "silhouette-studio-designer-svg",
        "brother-scanncut-svg",
    ] {
        assert_eq!(material_machine_of(&store, id), None, "{id}");
    }
}

#[test]
fn the_data_check_agrees_with_the_plotter_profiles() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../materials");
    let own = own_material_machines();
    assert_eq!(own.len(), PLOTTERS.len());
    let problems = check_tree(&root, &own);
    assert!(problems.is_empty(), "{problems:?}");
}
