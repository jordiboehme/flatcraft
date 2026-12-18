//! System presets embedded into the binary.

pub const PLOTTERS: &[(&str, &str)] = &[
    (
        "silhouette-cameo-2",
        include_str!("../presets/silhouette-cameo-2.toml"),
    ),
    (
        "silhouette-cameo-1",
        include_str!("../presets/silhouette-cameo-1.toml"),
    ),
    (
        "silhouette-portrait-1",
        include_str!("../presets/silhouette-portrait-1.toml"),
    ),
    (
        "silhouette-cameo-3",
        include_str!("../presets/silhouette-cameo-3.toml"),
    ),
    (
        "silhouette-cameo-4",
        include_str!("../presets/silhouette-cameo-4.toml"),
    ),
    (
        "silhouette-cameo-4-plus",
        include_str!("../presets/silhouette-cameo-4-plus.toml"),
    ),
    (
        "silhouette-cameo-4-pro",
        include_str!("../presets/silhouette-cameo-4-pro.toml"),
    ),
    (
        "silhouette-cameo-5",
        include_str!("../presets/silhouette-cameo-5.toml"),
    ),
    (
        "silhouette-cameo-5-alpha",
        include_str!("../presets/silhouette-cameo-5-alpha.toml"),
    ),
    (
        "silhouette-cameo-5-alpha-plus",
        include_str!("../presets/silhouette-cameo-5-alpha-plus.toml"),
    ),
    (
        "silhouette-cameo-pro-mk2",
        include_str!("../presets/silhouette-cameo-pro-mk2.toml"),
    ),
    (
        "silhouette-portrait-3",
        include_str!("../presets/silhouette-portrait-3.toml"),
    ),
    (
        "silhouette-portrait-4",
        include_str!("../presets/silhouette-portrait-4.toml"),
    ),
    (
        "file-output-gpgl-cameo2",
        include_str!("../presets/file-output-gpgl-cameo2.toml"),
    ),
    (
        "file-output-hpgl",
        include_str!("../presets/file-output-hpgl.toml"),
    ),
    (
        "file-output-hpgl-pen-select",
        include_str!("../presets/file-output-hpgl-pen-select.toml"),
    ),
    (
        "file-output-hpgl-lines",
        include_str!("../presets/file-output-hpgl-lines.toml"),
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

/// A second product id one Silhouette model is known by, next to the one in its preset
/// (research silhouette-gpgl.md section 1.1: the Portrait 4 shows as `0b4d:113f` in three
/// tables and as `0b4d:113b` for one owner).
const PRODUCT_ALIASES: &[(u16, u16, &str)] = &[(0x0b4d, 0x113b, "silhouette-portrait-4")];

/// The id of the system plotter preset for the USB device `vid:pid`, if there is one.
pub fn preset_for(vid: u16, pid: u16) -> Option<&'static str> {
    if let Some((_, _, id)) = PRODUCT_ALIASES
        .iter()
        .find(|(v, p, _)| (*v, *p) == (vid, pid))
    {
        return Some(id);
    }
    PLOTTERS.iter().find_map(|(id, src)| {
        let t = src.parse::<toml::Table>().ok()?;
        let usb = t.get("transport")?.get("Usb")?;
        let num = |k: &str| usb.get(k)?.as_integer();
        (num("vid")? == i64::from(vid) && num("pid")? == i64::from(pid)).then_some(*id)
    })
}
