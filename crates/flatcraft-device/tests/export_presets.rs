use std::fs;

use flatcraft_device::profile::{ExportFile, ExportFlavour};
use flatcraft_device::*;
use tempfile::tempdir;

fn store() -> (tempfile::TempDir, ProfileStore) {
    let d = tempdir().unwrap();
    let s = ProfileStore::load(d.path()).unwrap();
    (d, s)
}

#[test]
fn export_presets_load_with_their_format_and_mats() {
    let (_d, s) = store();
    let cases = [
        (
            "cricut-design-space-svg",
            ExportFile::Svg,
            ExportFlavour::FilledShapes,
            "In Design Space, choose Upload, then pick this SVG. It keeps the sizes in mm.",
        ),
        (
            "silhouette-studio-basic-dxf",
            ExportFile::Dxf,
            ExportFlavour::Outlines,
            "In Silhouette Studio, choose File, Open and pick this DXF. Choose mm when it asks for units.",
        ),
        (
            "silhouette-studio-designer-svg",
            ExportFile::Svg,
            ExportFlavour::Outlines,
            "In Silhouette Studio Designer Edition, choose File, Open and pick this SVG.",
        ),
        (
            "brother-scanncut-svg",
            ExportFile::Svg,
            ExportFlavour::Outlines,
            "In CanvasWorkspace, import this SVG. Check the size after import.",
        ),
    ];
    for (id, format, flavour, hint) in cases {
        let p = s.plotter(id).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(p.protocol, Protocol::Export { format, flavour }, "{id}");
        assert!(matches!(p.transport, TransportSpec::File { .. }), "{id}");
        assert_eq!(p.import_hint.as_deref(), Some(hint), "{id}");
        let names: Vec<_> = p.media.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["Mat 12x12", "Mat 12x24"], "{id}");
        assert_eq!(
            (p.media[0].grid.width_mm, p.media[0].grid.height_mm),
            (304.8, 304.8)
        );
        assert_eq!(
            (p.media[1].grid.width_mm, p.media[1].grid.height_mm),
            (304.8, 609.6)
        );
        let list = s.plotters();
        let info = list.iter().find(|i| i.id == id).unwrap();
        assert!(!info.developer, "{id}");
        assert_eq!(info.import_hint.as_deref(), Some(hint), "{id}");
    }
}

#[test]
fn export_presets_skip_gpgl_checks() {
    let d = tempdir().unwrap();
    let dir = d.path().join("plotters");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("bare.toml"),
        "id = \"bare\"\nname = \"Bare\"\nvendor = \"V\"\nmodel = \"M\"\n\
         protocol = { Export = { format = \"Svg\", flavour = \"Outlines\" } }\n\
         transport = { File = { extension = \"svg\" } }\n\
         ring_direction = \"ccw\"\n\
         media = [{ id = \"m\", name = \"M\", kind = \"Mat\", width_mm = 100.0, height_mm = 100.0 }]\n",
    )
    .unwrap();
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(s.broken_plotter_file("bare").is_none());
    s.plotter("bare").unwrap();
}

#[test]
fn test_machine_is_a_developer_preset() {
    let (_d, s) = store();
    let p = s.plotter("test-machine").unwrap();
    assert_eq!(p.name, "Test machine");
    assert_eq!(p.transport, TransportSpec::Test);
    assert_eq!(p.inherits.as_deref(), Some("silhouette-cameo-2"));
    assert!(matches!(p.protocol, Protocol::Gpgl { .. }));
    // Hidden from the list while the developer switch is off.
    assert!(
        s.plotters()
            .iter()
            .all(|i| i.id != "test-machine" && !i.developer)
    );
}

#[test]
fn a_file_transport_has_no_directory_key() {
    let d = tempdir().unwrap();
    let dir = d.path().join("plotters");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("old.toml"),
        "id = \"old\"\nname = \"Old\"\ninherits = \"silhouette-cameo-2\"\n\
         transport = { File = { directory = \"/tmp/x\", extension = \"gpgl\" } }\n",
    )
    .unwrap();
    let s = ProfileStore::load(d.path()).unwrap();
    let e = s.plotter("old").unwrap_err().to_string();
    assert!(e.contains("directory"), "{e}");
}

#[test]
fn a_gpgl_preset_missing_units_per_mm_fails() {
    let d = tempdir().unwrap();
    let dir = d.path().join("plotters");
    fs::create_dir_all(&dir).unwrap();
    // No parent to inherit it from.
    fs::write(
        dir.join("lonely.toml"),
        "id = \"lonely\"\nname = \"Lonely\"\nvendor = \"V\"\nmodel = \"M\"\n\
         protocol = { Gpgl = { dialect = \"Cameo12\" } }\n\
         transport = { File = { extension = \"gpgl\" } }\n\
         ring_direction = \"ccw\"\n\
         media = [{ id = \"m\", name = \"M\", kind = \"Mat\", width_mm = 100.0, height_mm = 100.0 }]\n",
    )
    .unwrap();
    let s = ProfileStore::load(d.path()).unwrap();
    let e = s.plotter("lonely").unwrap_err().to_string();
    assert!(e.contains("units_per_mm"), "{e}");
}
