//! System presets embedded into the binary.

pub const PLOTTERS: &[(&str, &str)] = &[
    (
        "silhouette-cameo-2",
        include_str!("../presets/silhouette-cameo-2.toml"),
    ),
    (
        "file-output-gpgl-cameo2",
        include_str!("../presets/file-output-gpgl-cameo2.toml"),
    ),
    (
        "cricut-design-space-svg",
        include_str!("../presets/cricut-design-space-svg.toml"),
    ),
    (
        "silhouette-studio-basic-dxf",
        include_str!("../presets/silhouette-studio-basic-dxf.toml"),
    ),
    (
        "silhouette-studio-designer-svg",
        include_str!("../presets/silhouette-studio-designer-svg.toml"),
    ),
    (
        "brother-scanncut-svg",
        include_str!("../presets/brother-scanncut-svg.toml"),
    ),
    ("test-machine", include_str!("../presets/test-machine.toml")),
];

/// True for the id of a built-in plotter preset. User presets
/// can never take such an id.
pub fn is_system(id: &str) -> bool {
    PLOTTERS.iter().any(|(p, _)| *p == id)
}

/// Every system plotter preset with its `material_machine` as written in
/// its own file (not inherited), for the materials data check.
pub fn own_material_machines() -> Vec<(String, Option<String>)> {
    PLOTTERS
        .iter()
        .map(|(id, src)| {
            let own = src
                .parse::<toml::Table>()
                .ok()
                .and_then(|t| t.get("material_machine")?.as_str().map(str::to_string));
            (id.to_string(), own)
        })
        .collect()
}
