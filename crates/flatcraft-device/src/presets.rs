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

/// The built-in materials, in the order the material picker lists them
/// inside each group. Their values and sources are in `docs/materials.md`.
pub const MATERIALS: &[(&str, &str)] = &[
    ("vinyl", include_str!("../presets/vinyl.toml")),
    (
        "vinyl-removable",
        include_str!("../presets/vinyl-removable.toml"),
    ),
    (
        "heat-transfer-vinyl",
        include_str!("../presets/heat-transfer-vinyl.toml"),
    ),
    (
        "heat-transfer-vinyl-glitter",
        include_str!("../presets/heat-transfer-vinyl-glitter.toml"),
    ),
    (
        "heat-transfer-vinyl-flock",
        include_str!("../presets/heat-transfer-vinyl-flock.toml"),
    ),
    (
        "sticker-paper",
        include_str!("../presets/sticker-paper.toml"),
    ),
    ("copy-paper", include_str!("../presets/copy-paper.toml")),
    ("cardstock", include_str!("../presets/cardstock.toml")),
    (
        "cardstock-heavy",
        include_str!("../presets/cardstock-heavy.toml"),
    ),
    ("kraft-paper", include_str!("../presets/kraft-paper.toml")),
    ("vellum", include_str!("../presets/vellum.toml")),
    ("stencil-film", include_str!("../presets/stencil-film.toml")),
    ("window-cling", include_str!("../presets/window-cling.toml")),
    ("magnet-sheet", include_str!("../presets/magnet-sheet.toml")),
];

/// True for the id of a built-in plotter or material preset. User presets
/// can never take such an id.
pub fn is_system(id: &str) -> bool {
    PLOTTERS.iter().chain(MATERIALS).any(|(p, _)| *p == id)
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
