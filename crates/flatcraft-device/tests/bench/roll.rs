//! The jobs of the bench test for the end of a job on a roll (gpgl.md section
//! 9, "The end of a job on a roll"): one 20 mm square, drawn with the pen on
//! the roll medium of the Cameo 2, once with the feed block and once with
//! `H`. The library's own emitter writes them, so the test runs the bytes
//! FlatCraft would send.

use flatcraft_device::gpgl::{CutSettings, EmitPath, EmittedJob, GeometryKind, emit_job_ending};
use flatcraft_device::{JobEnd, KnifeCompensation, PlotterProfile, ProfileStore};
use kurbo::Point;

/// Where the square begins, along the feed and across.
pub const START_MM: f64 = 10.0;
/// The side of the square.
pub const SIDE_MM: f64 = 20.0;

/// One file of the bench folder.
pub struct RollFile {
    pub name: &'static str,
    pub end: JobEnd,
}

pub const FILES: [RollFile; 2] = [
    RollFile {
        name: "square-new-end",
        end: JobEnd::BehindLastCut,
    },
    RollFile {
        name: "square-old-end",
        end: JobEnd::Origin,
    },
];

pub fn job(end: JobEnd) -> EmittedJob {
    let cameo = ProfileStore::system()
        .plotter("silhouette-cameo-2")
        .expect("a built-in preset");
    // A pen has no trailing blade.
    let pen = PlotterProfile {
        knife_compensation: KnifeCompensation::None,
        ..cameo
    };
    let (a, b) = (START_MM, START_MM + SIDE_MM);
    let square = EmitPath {
        points: [(a, a), (b, a), (b, b), (a, b), (a, a)]
            .map(Point::from)
            .to_vec(),
        note: "20 mm square".into(),
        speeds: Vec::new(),
    };
    let settings = CutSettings {
        speed: 5,
        force: super::PEN_FORCE,
        track_enhancing: false,
    };
    emit_job_ending(&[square], GeometryKind::Tip, &pen, "no-mat", &settings, end)
        .expect("the square fits the roll")
}
