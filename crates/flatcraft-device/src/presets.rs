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
        "jinka-xl-pro-721",
        include_str!("../presets/jinka-xl-pro-721.toml"),
    ),
    (
        "jinka-xl-pro-1351",
        include_str!("../presets/jinka-xl-pro-1351.toml"),
    ),
    (
        "skycut-makercraft",
        include_str!("../presets/skycut-makercraft.toml"),
    ),
    (
        "vevor-eh-720ts",
        include_str!("../presets/vevor-eh-720ts.toml"),
    ),
    (
        "vevor-sk-720t",
        include_str!("../presets/vevor-sk-720t.toml"),
    ),
    (
        "uscutter-mh-mk2",
        include_str!("../presets/uscutter-mh-mk2.toml"),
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

/// The id of the system plotter preset for the USB device `vid:pid`, when exactly one preset
/// has these ids ([`presets_for`]). `None` for an id that several presets share, like
/// `0483:5750` of the HPGL printer-class cutters: the person picks the model, FlatCraft never
/// does.
pub fn preset_for(vid: u16, pid: u16) -> Option<&'static str> {
    match presets_for(vid, pid).as_slice() {
        [one] => Some(one),
        _ => None,
    }
}

/// Every system plotter preset with the USB ids `vid:pid`, in [`PLOTTERS`] order, then the
/// presets that know these ids as a second product id (`PRODUCT_ALIASES`). Not to be mixed
/// up with the engine's `Machines::presets_for`, which lists the preset family of one machine.
pub fn presets_for(vid: u16, pid: u16) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = usb_ids()
        .iter()
        .filter(|(v, p, _)| (*v, *p) == (vid, pid))
        .map(|(_, _, id)| *id)
        .collect();
    for (v, p, id) in PRODUCT_ALIASES {
        if (*v, *p) == (vid, pid) && !out.contains(id) {
            out.push(id);
        }
    }
    out
}

/// The USB ids of every system preset with a USB transport, in [`PLOTTERS`] order, parsed
/// once.
fn usb_ids() -> &'static [(u16, u16, &'static str)] {
    static IDS: std::sync::OnceLock<Vec<(u16, u16, &'static str)>> = std::sync::OnceLock::new();
    IDS.get_or_init(|| {
        PLOTTERS
            .iter()
            .filter_map(|(id, src)| {
                let t = src.parse::<toml::Table>().ok()?;
                let usb = t.get("transport")?.get("Usb")?;
                let num = |k: &str| u16::try_from(usb.get(k)?.as_integer()?).ok();
                Some((num("vid")?, num("pid")?, *id))
            })
            .collect()
    })
}

/// How a preset reaches its machine: the plotter language and the transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Connection {
    /// GPGL over USB (the Silhouette plotters).
    UsbGpgl,
    /// HPGL over USB to a printer-class cutter, send-only.
    UsbHpglPrinter,
    /// A GPGL file.
    GpglFile,
    /// An HPGL (`.plt`) file.
    HpglFile,
    /// A file for another program's cutting software (SVG or DXF).
    Export,
    /// The developer test machine.
    Test,
}

/// One system plotter preset, for the list of supported machines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetSummary {
    pub id: &'static str,
    pub name: String,
    pub vendor: String,
    pub model: String,
    pub connection: Connection,
    /// Cut on real hardware ([`crate::profile::PlotterProfile::tested`]).
    pub tested: bool,
    /// A developer-only preset (the test machine).
    pub developer: bool,
}

/// Every system plotter preset, in [`PLOTTERS`] order, resolved through
/// [`ProfileStore::system`](crate::store::ProfileStore::system).
pub fn summaries() -> Vec<PresetSummary> {
    use crate::profile::{Protocol, TransportSpec};
    let store = crate::store::ProfileStore::system();
    PLOTTERS
        .iter()
        .map(|(id, _)| {
            let p = store
                .plotter(id)
                .expect("the built-in presets resolve (a test guards it)");
            let connection = match (&p.protocol, &p.transport) {
                (_, TransportSpec::Test) => Connection::Test,
                (Protocol::Export { .. }, _) => Connection::Export,
                (Protocol::Gpgl { .. }, TransportSpec::Usb { .. }) => Connection::UsbGpgl,
                (Protocol::Hpgl { .. }, TransportSpec::Usb { .. }) => Connection::UsbHpglPrinter,
                (Protocol::Gpgl { .. }, _) => Connection::GpglFile,
                (Protocol::Hpgl { .. }, _) => Connection::HpglFile,
            };
            PresetSummary {
                id,
                developer: connection == Connection::Test,
                name: p.name,
                vendor: p.vendor,
                model: p.model,
                connection,
                tested: p.tested,
            }
        })
        .collect()
}
