//! Running a job again on a machine that changed since: what differs is
//! said, and nothing is sent until the person says so at the window.

use crate::common;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::kept::{self, Entries, edit_json, entry, pack, rehash, unpack};
use common::{Dirs, dirs, file_output_writes, import_svg, run, session};
use flatcraft_core::document::{Step, StepId, Tool};
use flatcraft_core::geometry::RingDirection;
use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::profile::{ExportFile, ExportFlavour};
use flatcraft_device::{
    Checkpoint, GpglDialect, HpglPacing, HpglVariant, KnifeCompensation, MediaKind, PlotterProfile,
    PresetInfo, ProfileStore, Protocol, RunControl, SendReport, Transport, TransportError,
    TransportSpec,
};
use flatcraft_engine::jobs::again::{
    self as repeat, DAMAGED, EXPORT_IS_ONE_FILE, OTHER_PLOTTER, OTHER_PLOTTER_LATER,
    OTHER_PLOTTER_PAUSED, OUT_OF_RANGE, OUT_OF_RANGE_LATER, OUT_OF_RANGE_PAUSED, PRESET_UNREADABLE,
    PRESET_UNREADABLE_LATER, PRESET_UNREADABLE_PAUSED, compare, mat_gone, mat_gone_later,
    mat_gone_paused, past_the_mat, past_the_mat_later, past_the_mat_paused, unusable,
};
use flatcraft_engine::jobs::check::END_NOT_SEEN;
use flatcraft_engine::jobs::freeze::freeze_built;
use flatcraft_engine::jobs::runner::{
    AGENT_START_REFUSAL, CHANGED_START, DeviceTransports, FOLDER_WAIT_START, MACHINE_GONE,
    NOT_WAITING, OTHER_CHECK, OutputFolder,
};
use flatcraft_engine::jobs::send::headless_asks;
use flatcraft_engine::jobs::stored::{self, Logged, Unusable};
use flatcraft_engine::jobs::usb::other_preset;
use flatcraft_engine::jobs::{
    Again, Bounds, Check, CheckReason, FrozenJob, JobId, JobRunner, JobState, JobView, Payload,
    Setup, StepState, Then, ToolLine, TransportFactory, freeze,
};
use flatcraft_engine::machines::{Machine, MachineId, Machines, SaveTo};
use flatcraft_engine::prefs::{JobsListLimit, Preferences};
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::{calibrate, cutlog, registry, unlocked};
use serde_json::json;

const CAMEO: &str = "silhouette-cameo-2";
const JINKA: &str = "jinka-xl-pro-1351";
const EXPORT: &str = "cricut-design-space-svg";
const MAT: &str = "mat-12x12";
const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;

const AGAIN_CALIBRATED: &str = "Mat 12x12 was calibrated again.";

fn off(mm: &str) -> String {
    format!("This job lands up to {mm} mm from where a new one would.")
}

fn shipped(id: &str) -> PlotterProfile {
    ProfileStore::system().plotter(id).unwrap()
}

// ----------------------------------------------------------------- compare

const BOX: Bounds = Bounds {
    x0: 20.0,
    y0: 30.0,
    x1: 50.0,
    y1: 60.0,
};

/// `preset` as then, with the medium `mat` for its one step.
fn then_of(preset: &PlotterProfile, mat: &str) -> Then {
    Then {
        profile: preset.clone(),
        media: vec![match preset.protocol {
            Protocol::Export { .. } => None,
            _ => preset.media.iter().find(|m| m.id == mat).cloned(),
        }],
    }
}

const CORNERS_ON: &str = "Slowing down at corners was off then and is on now.";
const CORNERS_OFF: &str = "Slowing down at corners was on then and is off now.";

fn set_speed(p: &mut PlotterProfile, vs: Option<u16>) {
    match &mut p.protocol {
        Protocol::Hpgl { speed, .. } => *speed = vs,
        other => panic!("{other:?}"),
    }
}

type Change = fn(&mut PlotterProfile);

#[test]
fn the_same_preset_has_no_lines() {
    let changes: [(&str, Change); 8] = [
        ("nothing", |_| {}),
        ("detail offset", |p| p.detail_offset_mm = Some(0.2)),
        ("blade offset under FC", |p| p.blade_offset_mm = 0.25),
        ("id and name", |p| {
            p.id = "my-cameo".into();
            p.name = "My Cameo".into();
            p.inherits = Some(CAMEO.into());
        }),
        ("notes", |p| p.notes = Some("Squeaks.".into())),
        ("tested", |p| p.tested = !p.tested),
        ("material_machine", |p| p.material_machine = None),
        ("the mat's name and colour, and another mat", |p| {
            p.media[0].name = "Green mat".into();
            p.media[0].color = Some([1, 2, 3]);
            p.media[1].grid.origin_x_mm = 9.0;
        }),
    ];
    let mut bad = Vec::new();
    for (what, change) in changes {
        let then = shipped(CAMEO);
        let mut now = then.clone();
        change(&mut now);
        let got = compare(&then_of(&then, MAT), &now, MAT, 0, Tool::Blade, Some(BOX));
        if got != Ok(Vec::new()) {
            bad.push((what, got));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn every_value_that_shapes_the_bytes_has_its_line() {
    const FC18: &str = "the plotter's own (FC 18)";
    let s = |t: &str| t.to_string();
    let compensation = |a: &str, b: &str| {
        vec![format!(
            "Blade compensation was {a} and is {b} now. This job keeps {a}."
        )]
    };
    let changed = |what: &str| {
        vec![format!(
            "The preset's {what} changed. This job keeps the old one."
        )]
    };
    let same: Change = |_| {};
    let mirrored: Change = |p| p.axis.mirror_x = true;
    let host: Change = |p| {
        p.knife_compensation = KnifeCompensation::Host {
            offset_mm: 0.25,
            pivot_threshold_deg: 0.0,
        }
    };
    let mirrors = "The plotter preset mirrors another way now. This job runs the way it did then.";
    let cases: Vec<(&str, &str, Change, Change, Vec<String>)> = vec![
        (
            "grid origin",
            CAMEO,
            same,
            |p| p.media[0].grid.origin_y_mm = 2.0,
            vec![s(AGAIN_CALIBRATED), off("2.0")],
        ),
        (
            "grid size",
            CAMEO,
            same,
            |p| p.media[0].grid.width_mm = 300.0,
            vec![s(AGAIN_CALIBRATED)],
        ),
        (
            "calibrated",
            CAMEO,
            same,
            |p| p.media[0].calibrated = true,
            vec![s(AGAIN_CALIBRATED)],
        ),
        (
            "medium size",
            CAMEO,
            same,
            |p| p.media[0].width_mm = 310.0,
            vec![s(
                "Mat 12x12 was 304.8 x 330.2 mm and is 310.0 x 330.2 mm now.",
            )],
        ),
        (
            "medium size on a plotter that mirrors",
            CAMEO,
            mirrored,
            |p| p.media[0].width_mm = 310.0,
            vec![
                s("Mat 12x12 was 304.8 x 330.2 mm and is 310.0 x 330.2 mm now."),
                off("5.2"),
            ],
        ),
        (
            "medium size by less than the line shows",
            CAMEO,
            same,
            |p| p.media[0].width_mm = 304.81,
            changed("mat size"),
        ),
        (
            "scale",
            CAMEO,
            same,
            |p| p.scale_x = 1.01,
            vec![
                s("The plotter's scale was 1.0000 x 1.0000 and is 1.0100 x 1.0000 now."),
                off("0.5"),
            ],
        ),
        (
            "scale by less than the line shows",
            CAMEO,
            same,
            |p| p.scale_y = 1.00001,
            changed("scale"),
        ),
        (
            "mirror",
            CAMEO,
            same,
            |p| p.axis.mirror_x = true,
            vec![s(mirrors), off("264.8")],
        ),
        (
            "firmware to host",
            CAMEO,
            same,
            |p| {
                p.knife_compensation = KnifeCompensation::Host {
                    offset_mm: 0.45,
                    pivot_threshold_deg: 0.0,
                }
            },
            vec![
                compensation(FC18, "FlatCraft's (0.45 mm)").remove(0),
                s(CORNERS_ON),
            ],
        ),
        (
            "firmware value",
            CAMEO,
            same,
            |p| p.knife_compensation = KnifeCompensation::Firmware { fc: 40 },
            compensation(FC18, "the plotter's own (FC 40)"),
        ),
        (
            "host to off",
            CAMEO,
            host,
            |p| p.knife_compensation = KnifeCompensation::None,
            vec![
                compensation("FlatCraft's (0.25 mm)", "off").remove(0),
                s(CORNERS_OFF),
            ],
        ),
        (
            "host offset, and the blade offset with it",
            CAMEO,
            host,
            |p| {
                p.blade_offset_mm = 0.3;
                p.knife_compensation = KnifeCompensation::Host {
                    offset_mm: 0.3,
                    pivot_threshold_deg: 0.0,
                }
            },
            compensation("FlatCraft's (0.25 mm)", "FlatCraft's (0.30 mm)"),
        ),
        (
            "the old default, and the one of today",
            CAMEO,
            host,
            |p| {
                p.blade_offset_mm = 0.45;
                p.knife_compensation = KnifeCompensation::Host {
                    offset_mm: 0.45,
                    pivot_threshold_deg: 0.0,
                }
            },
            compensation("FlatCraft's (0.25 mm)", "FlatCraft's (0.45 mm)"),
        ),
        (
            "host pivot threshold",
            CAMEO,
            host,
            |p| {
                p.knife_compensation = KnifeCompensation::Host {
                    offset_mm: 0.25,
                    pivot_threshold_deg: 5.0,
                }
            },
            changed("blade compensation"),
        ),
        (
            "firmware value, and a blade offset that is not in the bytes",
            CAMEO,
            same,
            |p| {
                p.blade_offset_mm = 0.45;
                p.knife_compensation = KnifeCompensation::Firmware { fc: 40 };
            },
            compensation(FC18, "the plotter's own (FC 40)"),
        ),
        (
            "firmware to host, which does not say the offset of then",
            CAMEO,
            same,
            |p| {
                p.blade_offset_mm = 0.45;
                p.knife_compensation = KnifeCompensation::Host {
                    offset_mm: 0.45,
                    pivot_threshold_deg: 0.0,
                };
            },
            vec![
                compensation(FC18, "FlatCraft's (0.45 mm)").remove(0),
                changed("blade offset").remove(0),
                s(CORNERS_ON),
            ],
        ),
        (
            "host offset, and another blade offset",
            CAMEO,
            host,
            |p| {
                p.blade_offset_mm = 0.45;
                p.knife_compensation = KnifeCompensation::Host {
                    offset_mm: 0.3,
                    pivot_threshold_deg: 0.0,
                };
            },
            vec![
                compensation("FlatCraft's (0.25 mm)", "FlatCraft's (0.30 mm)").remove(0),
                changed("blade offset").remove(0),
            ],
        ),
        (
            "both by less than the line shows",
            CAMEO,
            host,
            |p| {
                p.blade_offset_mm = 0.251;
                p.knife_compensation = KnifeCompensation::Host {
                    offset_mm: 0.251,
                    pivot_threshold_deg: 0.0,
                };
            },
            vec![
                changed("blade compensation").remove(0),
                changed("blade offset").remove(0),
            ],
        ),
        (
            "blade offset alone",
            CAMEO,
            host,
            |p| p.blade_offset_mm = 0.45,
            changed("blade offset"),
        ),
        (
            "HPGL speed set",
            "file-output-hpgl",
            same,
            |p| set_speed(p, Some(20)),
            vec![
                s("The preset's speed was none and is 20 now. This job still sends none."),
                s(CORNERS_ON),
            ],
        ),
        (
            "HPGL speed gone",
            "file-output-hpgl",
            |p| set_speed(p, Some(30)),
            |p| set_speed(p, None),
            vec![
                s("The preset's speed was 30 and is none now. This job still sends 30."),
                s(CORNERS_OFF),
            ],
        ),
        (
            "ring direction",
            CAMEO,
            same,
            |p| {
                p.ring_direction = match p.ring_direction {
                    RingDirection::Ccw => RingDirection::Cw,
                    _ => RingDirection::Ccw,
                }
            },
            changed("ring direction"),
        ),
        (
            "flatten tolerance",
            CAMEO,
            same,
            |p| p.flatten_tolerance_mm = 0.02,
            changed("curve tolerance"),
        ),
        (
            "track enhancing",
            CAMEO,
            same,
            |p| p.capabilities.track_enhancing = false,
            changed("track enhancing"),
        ),
        (
            "several: how far comes once, after what moves the job",
            CAMEO,
            host,
            |p| {
                p.media[0].grid.origin_x_mm = 1.5;
                p.media[0].height_mm = 340.0;
                p.scale_x = 1.01;
                p.blade_offset_mm = 0.45;
                p.flatten_tolerance_mm = 0.02;
            },
            vec![
                s(AGAIN_CALIBRATED),
                s("Mat 12x12 was 304.8 x 330.2 mm and is 304.8 x 340.0 mm now."),
                s("The plotter's scale was 1.0000 x 1.0000 and is 1.0100 x 1.0000 now."),
                // (50 + 1.5) * 1.01 - 50 is 2.015 mm: 1040 units less 1000.
                off("2.0"),
                changed("blade offset").remove(0),
                changed("curve tolerance").remove(0),
            ],
        ),
    ];
    let mut bad = Vec::new();
    for (what, preset, before, after, want) in cases {
        let mut then = shipped(preset);
        if preset == CAMEO {
            // A job of 0.3, when the preset had this blade offset.
            then.blade_offset_mm = 0.25;
        }
        before(&mut then);
        let mut now = then.clone();
        after(&mut now);
        let mat = then.media[0].id.clone();
        let got = compare(&then_of(&then, &mat), &now, &mat, 0, Tool::Blade, Some(BOX));
        if got.as_ref() != Ok(&want) {
            bad.push((what, got, want));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The switch counts only where it can work: a job of a plotter that
/// steers the blade itself has one speed, whatever its preset says.
#[test]
fn corner_speed_has_its_line_where_it_shapes_the_bytes() {
    fn set(p: &mut PlotterProfile, knife: KnifeCompensation, on: bool) {
        p.knife_compensation = knife;
        p.corner_speed = on;
    }
    const HOST: KnifeCompensation = KnifeCompensation::Host {
        offset_mm: 0.25,
        pivot_threshold_deg: 0.0,
    };
    const HPGL: &str = "file-output-hpgl";
    let on: Change = |p| p.corner_speed = true;
    let off: Change = |p| p.corner_speed = false;
    let host_on: Change = |p| set(p, HOST, true);
    let host_off: Change = |p| set(p, HOST, false);
    let none_on: Change = |p| set(p, KnifeCompensation::None, true);
    let none_off: Change = |p| set(p, KnifeCompensation::None, false);
    let vs_on: Change = |p| {
        set_speed(p, Some(20));
        p.corner_speed = true;
    };
    let vs_off: Change = |p| {
        set_speed(p, Some(20));
        p.corner_speed = false;
    };
    // Only the lines about corner speed: the others have their own test.
    let cases: [(&str, &str, Change, Change, Option<&str>); 14] = [
        (
            "Host, turned on",
            CAMEO,
            host_off,
            host_on,
            Some(CORNERS_ON),
        ),
        (
            "Host, turned off",
            CAMEO,
            host_on,
            host_off,
            Some(CORNERS_OFF),
        ),
        ("Host, on as then", CAMEO, host_on, host_on, None),
        ("Firmware, turned on", CAMEO, off, on, None),
        ("Firmware, turned off", CAMEO, on, off, None),
        ("None, turned on", CAMEO, none_off, none_on, None),
        ("Firmware to Host, on", CAMEO, on, host_on, Some(CORNERS_ON)),
        (
            "Host to Firmware, on",
            CAMEO,
            host_on,
            on,
            Some(CORNERS_OFF),
        ),
        // The job of then had one speed, and so has a new one.
        ("Firmware on to Host off", CAMEO, on, host_off, None),
        ("Host off to Firmware on", CAMEO, host_off, on, None),
        ("HPGL with a speed", HPGL, vs_off, vs_on, Some(CORNERS_ON)),
        ("HPGL without a speed", HPGL, off, on, None),
        ("the Jinka form", JINKA, off, on, None),
        ("an export", EXPORT, off, on, None),
    ];
    let mut bad = Vec::new();
    for (what, preset, before, after, want) in cases {
        let (mut then, mut now) = (shipped(preset), shipped(preset));
        before(&mut then);
        after(&mut now);
        let mat = then.media[0].id.clone();
        let mut got =
            compare(&then_of(&then, &mat), &now, &mat, 0, Tool::Blade, Some(BOX)).unwrap();
        got.retain(|l| l.contains("Slowing down at corners"));
        if got != Vec::from_iter(want.map(String::from)) {
            bad.push((what, got, want));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The lowest speed of the preset is the slowest a corner gets.
#[test]
fn the_lowest_speed_has_its_line_where_corners_slow_down() {
    const LOWEST: &str = "The preset's lowest speed changed. This job keeps the old one.";
    const VEVOR: &str = "vevor-eh-720ts";
    /// `preset` with FlatCraft's compensation and this speed range.
    fn ranged(preset: &str, on: bool, range: Option<[u16; 2]>) -> PlotterProfile {
        let mut p = shipped(preset);
        p.corner_speed = on;
        p.knife_compensation = KnifeCompensation::Host {
            offset_mm: 0.25,
            pivot_threshold_deg: 0.0,
        };
        match &mut p.protocol {
            Protocol::Hpgl {
                speed, vs_range, ..
            } => {
                *speed = Some(50);
                *vs_range = range;
            }
            _ => p.speed_range = range.unwrap().map(|v| v as u8),
        }
        p
    }
    let firmware = |lo| {
        let mut p = ranged(CAMEO, true, Some([lo, 10]));
        p.knife_compensation = KnifeCompensation::Firmware { fc: 18 };
        p
    };
    let silent = |lo| {
        let mut p = ranged(VEVOR, true, Some([lo, 400]));
        set_speed(&mut p, None);
        p
    };
    let gpgl = |on, lo, hi| ranged(CAMEO, on, Some([lo, hi]));
    let hpgl = |on, lo, hi| ranged(VEVOR, on, Some([lo, hi]));
    let file = |range| ranged("file-output-hpgl", true, range);
    const SPEED: &str = "The preset's speed was 50 and is 100 now. This job still sends 50.";
    let at_speed = |vs, range| {
        let mut p = file(Some(range));
        set_speed(&mut p, Some(vs));
        p
    };
    let cases = [
        (
            "GPGL, down",
            gpgl(true, 5, 10),
            gpgl(true, 1, 10),
            vec![LOWEST],
        ),
        (
            "GPGL, up",
            gpgl(true, 1, 10),
            gpgl(true, 5, 10),
            vec![LOWEST],
        ),
        (
            "GPGL, high end",
            gpgl(true, 1, 10),
            gpgl(true, 1, 8),
            vec![],
        ),
        ("GPGL, off", gpgl(false, 5, 10), gpgl(false, 1, 10), vec![]),
        (
            "GPGL, turned on",
            gpgl(false, 5, 10),
            gpgl(true, 1, 10),
            vec![CORNERS_ON],
        ),
        (
            "GPGL, turned off",
            gpgl(true, 5, 10),
            gpgl(false, 1, 10),
            vec![CORNERS_OFF],
        ),
        ("Firmware", firmware(5), firmware(1), vec![]),
        (
            "HPGL, down",
            hpgl(true, 20, 400),
            hpgl(true, 5, 400),
            vec![LOWEST],
        ),
        (
            "HPGL, up",
            hpgl(true, 5, 400),
            hpgl(true, 20, 400),
            vec![LOWEST],
        ),
        (
            "HPGL, high end",
            hpgl(true, 20, 400),
            hpgl(true, 20, 300),
            vec![],
        ),
        (
            "HPGL, off",
            hpgl(false, 20, 400),
            hpgl(false, 5, 400),
            vec![],
        ),
        (
            "HPGL, turned on",
            hpgl(false, 20, 400),
            hpgl(true, 5, 400),
            vec![CORNERS_ON],
        ),
        (
            "HPGL, turned off",
            hpgl(true, 20, 400),
            hpgl(false, 5, 400),
            vec![CORNERS_OFF],
        ),
        ("HPGL without a speed", silent(20), silent(5), vec![]),
        (
            "HPGL, a range is new",
            file(None),
            file(Some([20, 400])),
            vec![LOWEST],
        ),
        (
            "HPGL, the range is gone",
            file(Some([20, 400])),
            file(None),
            vec![LOWEST],
        ),
        (
            "HPGL, no range counts as 1",
            file(None),
            file(Some([1, 400])),
            vec![],
        ),
        // Its speed is 50, and no corner gets less than a fifth of that.
        (
            "HPGL, both below a fifth",
            file(Some([1, 400])),
            file(Some([10, 400])),
            vec![],
        ),
        (
            "HPGL, one above a fifth",
            file(Some([1, 400])),
            file(Some([11, 400])),
            vec![LOWEST],
        ),
        // The speed has its own line, and the range is as it was.
        (
            "HPGL, another speed",
            at_speed(50, [5, 400]),
            at_speed(100, [5, 400]),
            vec![SPEED],
        ),
        // At the speed of now the new range counts.
        (
            "HPGL, another speed and range",
            at_speed(200, [5, 400]),
            at_speed(50, [20, 400]),
            vec![
                "The preset's speed was 200 and is 50 now. This job still sends 200.",
                LOWEST,
            ],
        ),
        // Its `speed_range` is GPGL's and means nothing here.
        (
            "HPGL, the GPGL range",
            hpgl(true, 20, 400),
            PlotterProfile {
                speed_range: [5, 10],
                ..hpgl(true, 20, 400)
            },
            vec![],
        ),
    ];
    let mut bad = Vec::new();
    for (what, then, now, want) in cases {
        let mat = then.media[0].id.clone();
        let got = compare(&then_of(&then, &mat), &now, &mat, 0, Tool::Blade, Some(BOX)).unwrap();
        if got != want {
            bad.push((what, got, want));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Only FlatCraft's own compensation reads the blade offset.
#[test]
fn the_blade_offset_has_its_line_only_with_host() {
    use KnifeCompensation as K;
    let host = K::Host {
        offset_mm: 0.25,
        pivot_threshold_deg: 0.0,
    };
    let firmware = K::Firmware { fc: 18 };
    let mut bad = Vec::new();
    for (was, is, want) in [
        (host, host, true),
        (host, firmware, true),
        (host, K::None, true),
        (firmware, host, true),
        (K::None, host, true),
        (firmware, firmware, false),
        (firmware, K::None, false),
        (K::None, firmware, false),
        (K::None, K::None, false),
    ] {
        let (mut then, mut now) = (shipped(CAMEO), shipped(CAMEO));
        then.knife_compensation = was;
        now.knife_compensation = is;
        then.blade_offset_mm = 0.25;
        now.blade_offset_mm = 0.45;
        let lines = compare(&then_of(&then, MAT), &now, MAT, 0, Tool::Blade, Some(BOX)).unwrap();
        if lines.iter().any(|l| l.contains("blade offset")) != want {
            bad.push((was, is, lines));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A pen has no blade and one speed: what the preset says of them does not
/// hold back a job that draws.
#[test]
fn a_pen_has_no_line_about_the_blade_or_the_corners() {
    let host = |mm| KnifeCompensation::Host {
        offset_mm: mm,
        pivot_threshold_deg: 0.0,
    };
    let firmware = KnifeCompensation::Firmware { fc: 18 };
    let cases: [(&str, &str, KnifeCompensation, Change, usize); 6] = [
        (
            "compensation",
            CAMEO,
            firmware,
            |p| {
                p.knife_compensation = KnifeCompensation::Host {
                    offset_mm: 0.45,
                    pivot_threshold_deg: 0.0,
                }
            },
            2,
        ),
        (
            "FC",
            CAMEO,
            firmware,
            |p| p.knife_compensation = KnifeCompensation::Firmware { fc: 30 },
            1,
        ),
        (
            "blade offset",
            CAMEO,
            host(0.25),
            |p| p.blade_offset_mm = 0.3,
            1,
        ),
        (
            "corner speed",
            CAMEO,
            host(0.25),
            |p| p.corner_speed = false,
            1,
        ),
        (
            "lowest speed",
            CAMEO,
            host(0.25),
            |p| p.speed_range = [3, 10],
            1,
        ),
        (
            "corner speed in HPGL",
            HPGL,
            host(0.25),
            |p| p.corner_speed = false,
            1,
        ),
    ];
    let mut bad = Vec::new();
    for (what, preset, knife, change, blade_lines) in cases {
        let mut then = shipped(preset);
        then.knife_compensation = knife;
        if preset == HPGL {
            set_speed(&mut then, Some(20));
        }
        let mut now = then.clone();
        change(&mut now);
        let mat = then.media[0].id.clone();
        let lines = |tool| compare(&then_of(&then, &mat), &now, &mat, 0, tool, Some(BOX)).unwrap();
        if lines(Tool::Blade).len() != blade_lines || !lines(Tool::Pen).is_empty() {
            bad.push((what, lines(Tool::Blade), lines(Tool::Pen)));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");

    // What a pen has too keeps its line.
    let mut then = shipped(HPGL);
    set_speed(&mut then, Some(20));
    let mut now = then.clone();
    set_speed(&mut now, Some(30));
    now.scale_x = 1.01;
    let mat = then.media[0].id.clone();
    let got = compare(&then_of(&then, &mat), &now, &mat, 0, Tool::Pen, Some(BOX)).unwrap();
    assert_eq!(got.len(), 3, "{got:#?}");
}

/// The same through the runner: a drawn job asks nothing when only the
/// blade of the preset changed.
#[test]
fn a_pen_job_runs_again_on_another_blade() {
    let mut b = bench();
    b.s.doc_mut().document.job.steps[0].tool = Tool::Pen;
    let id = b.submit("Bench", |p| {
        p.blade_offset_mm = 0.3;
        p.knife_compensation = KnifeCompensation::Host {
            offset_mm: 0.3,
            pivot_threshold_deg: 0.0,
        };
    });
    let c = b.check("the check", id, |_| true);
    assert_eq!(c.changed_since, Vec::<String>::new());
}

#[test]
fn a_moved_grid_says_how_far_the_job_lands_off() {
    let then = shipped(CAMEO);
    let moved = |x: f64, y: f64, bounds| {
        let mut now = then.clone();
        now.media[0].grid.origin_x_mm = x;
        now.media[0].grid.origin_y_mm = y;
        compare(&then_of(&then, MAT), &now, MAT, 0, Tool::Blade, bounds).unwrap()
    };
    let calibrated = AGAIN_CALIBRATED.to_string();
    let cases = [
        ("1.5 in x", moved(1.5, 0.0, Some(BOX)), Some("1.5")),
        ("3 and 4", moved(3.0, 4.0, Some(BOX)), Some("5.0")),
        ("just enough", moved(0.1, 0.0, Some(BOX)), Some("0.1")),
        ("too little", moved(0.05, 0.0, Some(BOX)), None),
        ("a step that cuts nothing", moved(1.5, 0.0, None), None),
    ];
    let mut bad = Vec::new();
    for (what, got, mm) in cases {
        let mut want = vec![calibrated.clone()];
        want.extend(mm.map(off));
        if got != want {
            bad.push((what, got, want));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn another_plotter_is_refused() {
    fn hpgl(p: &mut PlotterProfile, variant: HpglVariant, swap_xy: bool) {
        p.protocol = Protocol::Hpgl {
            variant,
            speed: None,
            swap_xy,
            pacing: HpglPacing::default(),
            vs_range: None,
        };
    }
    let cases: Vec<(&str, &str, Change)> = vec![
        ("vendor", CAMEO, |p| p.vendor = "Other".into()),
        ("model", CAMEO, |p| p.model = "Cameo 1".into()),
        ("vid", CAMEO, |p| {
            p.transport = TransportSpec::Usb {
                vid: 1,
                pid: 0x112b,
            }
        }),
        ("pid", CAMEO, |p| {
            p.transport = TransportSpec::Usb {
                vid: 0x0b4d,
                pid: 1,
            }
        }),
        ("transport", CAMEO, |p| p.transport = TransportSpec::Test),
        ("extension", "file-output-hpgl", |p| {
            p.transport = TransportSpec::File {
                extension: "hpgl".into(),
            }
        }),
        ("dialect", CAMEO, |p| {
            p.protocol = Protocol::Gpgl {
                dialect: GpglDialect::Cameo3Plus,
            }
        }),
        ("language", CAMEO, |p| hpgl(p, HpglVariant::Plain, false)),
        ("HPGL variant", "file-output-hpgl", |p| {
            hpgl(p, HpglVariant::PenSelect, false)
        }),
        ("swap_xy", "file-output-hpgl", |p| {
            hpgl(p, HpglVariant::Plain, true)
        }),
        ("units", CAMEO, |p| p.units_per_mm = 40.0),
        ("holders", CAMEO, |p| p.holders = 2),
        ("export format", EXPORT, |p| {
            p.protocol = Protocol::Export {
                format: ExportFile::Dxf,
                flavour: ExportFlavour::FilledShapes,
            }
        }),
        ("export flavour", EXPORT, |p| {
            p.protocol = Protocol::Export {
                format: ExportFile::Svg,
                flavour: ExportFlavour::Outlines,
            }
        }),
    ];
    let mut bad = Vec::new();
    for (what, preset, change) in cases {
        let then = shipped(preset);
        let mut now = then.clone();
        change(&mut now);
        assert_ne!(then, now, "{what}");
        let mat = then.media[0].id.clone();
        let got = compare(&then_of(&then, &mat), &now, &mat, 0, Tool::Blade, Some(BOX));
        if got != Err(OTHER_PLOTTER.to_string()) {
            bad.push((what, got));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a_gone_mat_a_roll_and_another_mat_code_are_refused() {
    let cases: Vec<(&str, &str, Change)> = vec![
        ("gone", CAMEO, |p| {
            p.media.remove(0);
        }),
        ("a roll now", CAMEO, |p| p.media[0].kind = MediaKind::Roll),
        ("another code", "silhouette-cameo-4", |p| {
            p.media[0].mat_code = match p.media[0].mat_code {
                Some(9) => Some(8),
                _ => Some(9),
            }
        }),
        ("gone from an export", EXPORT, |p| {
            p.media.remove(0);
        }),
    ];
    let mut bad = Vec::new();
    for (what, preset, change) in cases {
        let then = shipped(preset);
        let mut now = then.clone();
        change(&mut now);
        let mat = then.media[0].clone();
        let got = compare(
            &then_of(&then, &mat.id),
            &now,
            &mat.id,
            0,
            Tool::Blade,
            Some(BOX),
        );
        if got != Err(mat_gone(&mat.name)) {
            bad.push((what, got));
        }
    }
    // A mat the preset of then does not know either.
    let p = shipped(CAMEO);
    let got = compare(&then_of(&p, MAT), &p, "no-such-mat", 0, Tool::Blade, None);
    if got != Err(mat_gone("no-such-mat")) {
        bad.push(("unknown", got));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A preset file of the person: `from` with `rest`.
fn write_preset(d: &Dirs, id: &str, from: &str, rest: &str) {
    let dir = d.config.path().join("plotters");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{id}.toml")),
        format!("id = \"{id}\"\nname = \"{id}\"\ninherits = \"{from}\"\n{rest}"),
    )
    .unwrap();
}

/// The active document frozen for the preset `preset`.
fn frozen_on(s: &Session, preset: &str) -> FrozenJob {
    let mut m = s.machines.list[0].clone();
    m.profile_id = preset.into();
    freeze(s, s.doc().id(), &m, None, None).unwrap_or_else(|e| panic!("freeze failed: {e}"))
}

fn bytes_of(job: &FrozenJob) -> Vec<Vec<u8>> {
    job.steps
        .iter()
        .map(|s| match &s.payload {
            Payload::Commands(c) => c.bytes.clone(),
            Payload::Export(b) => b.clone(),
            Payload::Simulate(_) => panic!("simulated"),
        })
        .collect()
}

#[test]
fn a_mirroring_roll_compares_the_jobs_own_roll() {
    let d = dirs();
    // The same cutter with a moved origin, and with another scale.
    write_preset(
        &d,
        "moved",
        JINKA,
        r#"media = [{ id = "roll", name = "Roll", kind = "Roll", width_mm = 1215.0, height_mm = 5003.0, grid = { origin_x_mm = 5.0, origin_y_mm = 3.0, width_mm = 1210.0, height_mm = 5000.0 } }]"#,
    );
    write_preset(&d, "scaled", JINKA, "scale_y = 1.05\n");
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    run(&mut s, "job.set_media", json!({ "id": "roll" }));
    let id = import_svg(&mut s, "square", SQUARE);
    run(
        &mut s,
        "object.move",
        json!({ "ids": [id], "x_mm": 30, "y_mm": 40 }),
    );
    run(&mut s, "job.set_roll_width", json!({ "width_mm": 600 }));
    run(&mut s, "job.set_start_at_origin", json!({ "on": false }));
    let job = again(frozen_on(&s, JINKA));
    let then = &job.again.as_ref().unwrap().then;
    let own = then.media[0].as_ref().unwrap();
    assert_ne!(own, &then.profile.media[0], "the job has a roll of its own");
    let lines = |now: &PlotterProfile| {
        compare(then, now, &job.mat_id, 0, Tool::Blade, job.steps[0].bounds)
            .expect("the same plotter")
    };
    assert_eq!(lines(&job.profile), Vec::<String>::new());

    // The mirror is across the job's own roll, so a moved origin moves no
    // cut: a new job has the same bytes, and no line says otherwise.
    let moved = frozen_on(&s, "moved");
    assert_eq!(bytes_of(&moved), bytes_of(&job));
    let got = lines(&moved.profile);
    assert_eq!(got[0], "Roll was calibrated again.");
    assert!(
        got.iter().all(|l| !l.contains("lands up to")),
        "nothing moved: {got:?}"
    );

    // What does move is measured on that roll, not on the longest one.
    let scaled = frozen_on(&s, "scaled");
    let b = job.steps[0].bounds.unwrap();
    let far = (own.height_mm - b.y0) * 0.05;
    let got = lines(&scaled.profile);
    assert_eq!(got.len(), 2, "{got:?}");
    assert_eq!(got[1], off(&format!("{far:.1}")));

    // A preset that starts to mirror a roll: where a new job would lie
    // depends on its own roll, so no number is made up.
    let mut plain = then.clone();
    plain.profile.axis.mirror_x = false;
    plain.profile.axis.mirror_y = false;
    plain.media = vec![Some(plain.profile.media[0].clone())];
    let got = compare(
        &plain,
        &job.profile,
        &job.mat_id,
        0,
        Tool::Blade,
        job.steps[0].bounds,
    )
    .unwrap();
    assert_eq!(
        got,
        ["The plotter preset mirrors another way now. This job runs the way it did then."]
    );
}

#[test]
fn an_export_compares_only_what_it_is() {
    let then = shipped(EXPORT);
    let mut now = then.clone();
    now.media[0].grid.origin_x_mm = 1.5;
    now.media[0].width_mm = 400.0;
    now.media[0].calibrated = true;
    now.scale_x = 1.1;
    now.axis.mirror_y = true;
    now.blade_offset_mm = 0.9;
    now.knife_compensation = KnifeCompensation::Firmware { fc: 18 };
    now.flatten_tolerance_mm = 0.05;
    now.capabilities.track_enhancing = true;
    let got = compare(&then_of(&then, MAT), &now, MAT, 0, Tool::Blade, Some(BOX));
    assert_eq!(got, Ok(Vec::new()));
}

// ------------------------------------------------------------- the runner

#[derive(Default)]
struct ShopState {
    /// The preset every machine uses now; `None`: cannot be read.
    preset: Option<PlotterProfile>,
    /// How often it was asked for.
    asked: usize,
    /// The bytes of each send.
    sent: Vec<Vec<u8>>,
    /// Sends wait before their only checkpoint while this is set.
    hold: bool,
    /// Sends that got past their checkpoint: the rest of the bytes.
    passed: usize,
    /// The next send breaks off.
    fail: bool,
    /// The next send ends without the plotter saying that it is done.
    unconfirmed: bool,
    /// File machines write real files.
    write_files: bool,
}

/// Transports with a preset the test can change.
#[derive(Clone, Default)]
struct Shop {
    state: Arc<(Mutex<ShopState>, Condvar)>,
    /// Asked at every `profile_now`: it needs the runner's state lock.
    runner: Arc<Mutex<Option<std::sync::Weak<JobRunner>>>>,
}

impl Shop {
    fn with<R>(&self, f: impl FnOnce(&mut ShopState) -> R) -> R {
        let r = f(&mut self.state.0.lock().unwrap());
        self.state.1.notify_all();
        r
    }
    fn sent(&self) -> Vec<Vec<u8>> {
        self.with(|s| s.sent.clone())
    }
    /// The preset changes now.
    fn change(&self, f: impl FnOnce(&mut PlotterProfile)) {
        self.with(|s| f(s.preset.as_mut().unwrap()));
    }
}

impl Transport for Shop {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        _name: &str,
        _log: &mut ByteLog,
        ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        self.with(|s| s.sent.push(job.bytes.clone()));
        ctl.progress(0.5);
        let guard = self.state.0.lock().unwrap();
        let wait = Duration::from_secs(10);
        let (guard, out) = self
            .state
            .1
            .wait_timeout_while(guard, wait, |s| s.hold)
            .unwrap();
        drop(guard);
        assert!(!out.timed_out(), "the send was never let go");
        if ctl.checkpoint() == Checkpoint::Stop {
            return Err(TransportError::Stopped);
        }
        self.with(|s| s.passed += 1);
        if self.with(|s| std::mem::take(&mut s.fail)) {
            return Err(TransportError::Io("cut off".into()));
        }
        Ok(SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: !self.with(|s| std::mem::take(&mut s.unconfirmed)),
        })
    }
}

impl TransportFactory for Shop {
    fn open(
        &self,
        machine: &Machine,
        profile: &PlotterProfile,
        folder: Option<OutputFolder>,
        estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        if folder.is_some() && self.with(|s| s.write_files) {
            return DeviceTransports.open(machine, profile, folder, estimate_s);
        }
        Ok(Box::new(self.clone()))
    }

    fn profile_now(&self, _machine: &MachineId) -> Option<PlotterProfile> {
        // It reads files in the app: never under the state lock.
        let runner = self.runner.lock().unwrap().as_ref()?.upgrade()?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            runner.busy();
            let _ = tx.send(());
        });
        rx.recv_timeout(Duration::from_secs(5))
            .expect("profile_now was asked with the state lock held");
        self.with(|s| {
            s.asked += 1;
            s.preset.clone()
        })
    }
}

/// `job` as a repeat of itself: the bytes and the preset are then's.
fn again(job: FrozenJob) -> FrozenJob {
    FrozenJob {
        again: Some(Again {
            of: "18c2f-7".into(),
            unsaved_changes: false,
            then: Then {
                profile: job.profile.clone(),
                media: job
                    .steps
                    .iter()
                    .map(|s| s.result.as_ref().map(|r| r.media.clone()))
                    .collect(),
            },
        }),
        at_click: None,
        ..job
    }
}

struct Bench {
    d: Dirs,
    s: Session,
    shop: Shop,
}

/// Machines "Bench" (a test machine), File Output and "Cricut" (an
/// export), and a square on the mat.
fn bench() -> Bench {
    let d = dirs();
    let out = d.out.path().to_path_buf();
    let mut m = Machines::seeded(Some(out.clone()));
    for (id, name) in [
        ("test-machine", "Bench"),
        (EXPORT, "Cricut"),
        (CAMEO, "Cameo"),
    ] {
        let info = PresetInfo {
            id: id.into(),
            name: name.into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: id == "test-machine",
            import_hint: None,
        };
        let id = m.add(&info, id == EXPORT);
        if info.id == EXPORT {
            let m = m.list.iter_mut().find(|m| m.id == id).unwrap();
            m.save_to = Some(SaveTo::Remember(Some(out.clone())));
        }
    }
    m.save(d.config.path()).unwrap();
    let mut s = Session::new(
        ProfileStore::load(d.config.path()).unwrap(),
        Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    );
    let shop = Shop::default();
    s.use_transports(Box::new(shop.clone()));
    *shop.runner.lock().unwrap() = Some(Arc::downgrade(&s.jobs));
    import_svg(&mut s, "square", SQUARE);
    Bench { d, s, shop }
}

fn moved(p: &mut PlotterProfile) {
    p.media[0].grid.origin_x_mm += 1.5;
}

impl Bench {
    fn frozen(&self, machine: &str) -> FrozenJob {
        let all = &self.s.machines.list;
        let m = all.iter().find(|m| m.name == machine).unwrap();
        freeze(&self.s, self.s.doc().id(), m, None, None)
            .unwrap_or_else(|e| panic!("freeze failed: {e}"))
    }

    /// Queues the document's job for `machine` as a repeat, with its
    /// preset unchanged so far.
    fn submit(&self, machine: &str, change: impl FnOnce(&mut PlotterProfile)) -> JobId {
        let job = again(self.frozen(machine));
        let mut preset = job.profile.clone();
        change(&mut preset);
        self.shop.with(|s| s.preset = Some(preset));
        self.s.jobs.submit(job)
    }

    /// A second step on the same material that cuts a square of its own.
    fn add_step(&mut self, pause_before: bool) {
        let job = &mut self.s.doc_mut().document.job;
        let mut step = Step::new(StepId(2), "Second pass", job.primary().material_id.clone());
        step.pause_before = pause_before;
        step.force = Some(20);
        job.steps.push(step);
        let id = import_svg(&mut self.s, "small", SQUARE);
        run(
            &mut self.s,
            "object.set_step",
            json!({ "ids": [id], "step": 2 }),
        );
    }

    fn state(&self, id: JobId) -> JobState {
        self.s.jobs.get(id).unwrap().state
    }

    fn until(&self, what: &str, id: JobId, f: impl Fn(&JobState) -> bool) -> JobState {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let state = self.state(id);
            if f(&state) {
                return state;
            }
            assert!(Instant::now() < deadline, "never {what}: {state:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Waits for a check that `f` takes.
    fn check(&self, what: &str, id: JobId, f: impl Fn(&Check) -> bool) -> Check {
        match self.until(what, id, |s| matches!(s, JobState::Waiting(c) if f(c))) {
            JobState::Waiting(c) => c,
            _ => unreachable!(),
        }
    }

    /// The check of a job that has lines.
    fn changed(&self, id: JobId, step: usize) -> Check {
        self.check("a check with lines", id, |c| {
            c.step_index == step && !c.changed_since.is_empty()
        })
    }

    fn done(&self, id: JobId) {
        self.until("done", id, |s| *s == JobState::Done);
    }

    fn as_then(&self, id: JobId, c: &Check) -> Result<(), CommandError> {
        self.s.jobs.start_as_then(
            id,
            c.number,
            c.step_index,
            &c.reason,
            &c.changed_since,
            Origin::User,
        )
    }

    /// Over a short while the job stays in `state` and nothing is sent
    /// past `sent` sends or written.
    fn stays(&self, id: JobId, sent: usize) {
        let before = self.state(id);
        let end = Instant::now() + Duration::from_millis(80);
        while Instant::now() < end {
            assert_eq!(self.state(id), before);
            assert_eq!(self.shop.sent().len(), sent);
            assert_eq!(self.files(), 0);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn files(&self) -> usize {
        std::fs::read_dir(self.d.out.path()).unwrap().count()
    }
}

fn refused(text: &str) -> Result<(), CommandError> {
    Err(CommandError::Refused(text.into()))
}

fn moved_lines() -> Vec<String> {
    vec![AGAIN_CALIBRATED.into(), off("1.5")]
}

#[test]
fn a_calibration_while_queued_shows_on_the_check() {
    let b = bench();
    let first = b.submit("Bench", |_| {});
    let c = b.check("the first check", first, |_| true);
    assert_eq!(c.changed_since, Vec::<String>::new());
    let second = b.s.jobs.submit(again(b.frozen("Bench")));
    assert_eq!(b.state(second), JobState::Queued);
    b.shop.change(moved);
    b.s.jobs.cancel(first);
    let c = b.changed(second, 0);
    assert_eq!(c.reason, CheckReason::Start);
    assert_eq!(c.changed_since, moved_lines());
    assert!(b.shop.sent().is_empty());
}

#[test]
fn a_change_after_the_go_asks_again() {
    // The card had lines, and the preset changed on.
    let b = bench();
    let id = b.submit("Bench", moved);
    let old = b.changed(id, 0);
    b.shop.change(moved);
    b.as_then(id, &old).unwrap();
    let new = b.check("the new lines", id, |c| {
        c.changed_since != old.changed_since
    });
    assert_eq!(new.changed_since, [AGAIN_CALIBRATED.into(), off("3.0")]);
    assert_eq!(new.reason, CheckReason::Start);
    b.stays(id, 0);
    // A second click on the old card starts nothing.
    assert_eq!(b.as_then(id, &old), refused(OTHER_CHECK));
    b.stays(id, 0);
    b.as_then(id, &new).unwrap();
    b.done(id);

    // The card had none, and the person pressed the plain start.
    let b = bench();
    let id = b.submit("Bench", |_| {});
    b.check("the plain check", id, |c| c.changed_since.is_empty());
    b.shop.change(moved);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let new = b.changed(id, 0);
    assert_eq!(new.changed_since, moved_lines());
    b.stays(id, 0);

    // The preset is put back: a plain card, which a click on the old one
    // does not start.
    b.shop.change(|p| p.media[0].grid.origin_x_mm = 0.0);
    b.as_then(id, &new).unwrap();
    b.check("the plain check again", id, |c| c.changed_since.is_empty());
    assert_eq!(b.as_then(id, &new), refused(OTHER_CHECK));
    b.stays(id, 0);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.done(id);

    // It cannot be read any more, or is another plotter.
    let changes: [(&str, ShopChange); 2] = [
        (PRESET_UNREADABLE, |s| s.preset = None),
        (OTHER_PLOTTER, |s| {
            s.preset.as_mut().unwrap().model = "Other".into()
        }),
    ];
    for (text, change) in changes {
        let b = bench();
        let id = b.submit("Bench", moved);
        let c = b.changed(id, 0);
        b.shop.with(change);
        b.as_then(id, &c).unwrap();
        b.until("failed", id, |s| *s == JobState::Failed(text.into()));
        assert!(b.shop.sent().is_empty());
    }
}

#[test]
fn a_new_card_keeps_what_the_old_one_asked() {
    // The job before failed: that stays on the card that replaces the
    // first one.
    let b = bench();
    let failed = b.submit("Bench", |_| {});
    b.check("its check", failed, |_| true);
    b.shop.with(|s| s.preset = None);
    b.s.jobs.start(failed, Origin::User, false).unwrap();
    b.until("failed", failed, |s| matches!(s, JobState::Failed(_)));

    let id = b.submit("Bench", |_| {});
    let c = b.check("its check", id, |_| true);
    let why = CheckReason::AfterFailure(PRESET_UNREADABLE.into());
    assert_eq!(c.reason, why);
    b.shop.change(moved);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    assert_eq!(b.changed(id, 0).reason, why);

    // Nobody saw the end of the job before: the go for the first card was
    // no answer to that on the second.
    let b = bench();
    b.shop.with(|s| s.unconfirmed = true);
    let id = b.submit("Bench", |_| {});
    b.check("its check", id, |_| true);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.done(id);
    let asks = |c: &Check| c.hand_actions.contains(&END_NOT_SEEN.to_string());
    let id = b.submit("Bench", |_| {});
    assert!(asks(&b.check("its check", id, |_| true)));
    b.shop.change(moved);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    let c = b.changed(id, 0);
    assert!(asks(&c));
    b.as_then(id, &c).unwrap();
    b.done(id);
    let id = b.submit("Bench", |_| {});
    assert!(!asks(&b.check("its check", id, |_| true)));
}

#[test]
fn start_and_start_if_refuse_a_changed_job() {
    let b = bench();
    let id = b.submit("Bench", moved);
    let c = b.changed(id, 0);
    let r = &b.s.jobs;
    let mut bad = Vec::new();
    for origin in [Origin::User, Origin::Agent] {
        for allow in [false, true] {
            for (how, got) in [
                ("start", r.start(id, origin, allow)),
                (
                    "start_if",
                    r.start_if(id, c.number, 0, &c.reason, origin, allow),
                ),
            ] {
                if got != refused(CHANGED_START) {
                    bad.push((how, origin, allow, got));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    b.stays(id, 0);

    // The person's own way needs the card as it is.
    let other = ["Something else.".to_string()];
    let go = |step, reason: &CheckReason, l: &[String]| {
        r.start_as_then(id, c.number, step, reason, l, Origin::User)
    };
    let lines = &c.changed_since;
    let shown = [
        ("other lines", go(0, &c.reason, &other)),
        ("no lines", go(0, &c.reason, &[])),
        ("fewer lines", go(0, &c.reason, &lines[..1])),
        ("another step", go(1, &c.reason, lines)),
        ("another reason", go(0, &CheckReason::Resume, lines)),
    ];
    for (what, got) in shown {
        assert_eq!(got, refused(OTHER_CHECK), "{what}");
    }
    b.stays(id, 0);
    b.as_then(id, &c).unwrap();
    b.done(id);
    assert_eq!(b.as_then(id, &c), refused(NOT_WAITING));
}

#[test]
fn an_agent_never_starts_a_changed_job() {
    let mut b = bench();
    b.add_step(true);
    std::fs::write(
        b.d.config.path().join("preferences.toml"),
        "allow_agent_cuts = true\n",
    )
    .unwrap();
    b.shop.with(|s| s.hold = true);
    let id = b.submit("Bench", moved);
    // Every way an agent has, on the check `c`.
    let agent = |b: &mut Bench, c: &Check, at: &str| {
        let r = Arc::clone(&b.s.jobs);
        let (step, reason) = (c.step_index, &c.reason);
        let lines = &c.changed_since;
        assert_eq!(*lines, moved_lines(), "{at}");
        let command =
            b.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent);
        let ways = [
            ("start", r.start(id, Origin::Agent, true)),
            (
                "start_if",
                r.start_if(id, c.number, step, reason, Origin::Agent, true),
            ),
            (
                "start_as_then",
                r.start_as_then(id, c.number, step, reason, lines, Origin::Agent),
            ),
            ("jobs.start", command.map(|_| ())),
        ];
        for (how, got) in ways {
            assert_eq!(got, refused(CHANGED_START), "{how} at {at}");
        }
    };
    let c = b.changed(id, 0);
    agent(&mut b, &c, "the first step");
    b.stays(id, 0);
    b.as_then(id, &c).unwrap();

    // Paused: the agent's jobs.start resumes, and stops at the check.
    let running = |s: &JobState| matches!(s, JobState::Running { progress, .. } if *progress > 0.0);
    b.until("running", id, running);
    b.s.jobs.pause(id);
    let got =
        b.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent);
    assert_eq!(got.map(|_| ()), refused(CHANGED_START), "a paused job");
    let c = b.changed(id, 0);
    assert_eq!(c.reason, CheckReason::Resume);
    agent(&mut b, &c, "the resume");
    b.as_then(id, &c).unwrap();
    assert!(matches!(b.state(id), JobState::Running { .. }));
    b.shop.with(|s| s.hold = false);

    let c = b.changed(id, 1);
    assert_eq!(c.reason, CheckReason::NextStep);
    agent(&mut b, &c, "the next step");
    b.stays(id, 1);
    b.as_then(id, &c).unwrap();
    b.done(id);
    assert_eq!(b.shop.sent().len(), 2);
}

#[test]
fn an_agent_never_resumes_a_changed_file_job() {
    // A file machine has no start check, so a resume went on at once.
    let mut b = bench();
    std::fs::write(
        b.d.config.path().join("preferences.toml"),
        "allow_agent_cuts = true\n",
    )
    .unwrap();
    b.shop.with(|s| s.hold = true);
    let id = b.submit("File Output", moved);
    let c = b.changed(id, 0);
    b.as_then(id, &c).unwrap();
    b.until(
        "running",
        id,
        |s| matches!(s, JobState::Running { progress, .. } if *progress > 0.0),
    );
    b.s.jobs.pause(id);
    let got =
        b.s.execute("jobs.start", json!({ "id": id.0 }), Origin::Agent);
    assert_eq!(got.map(|_| ()), refused(CHANGED_START));
    let c = b.changed(id, 0);
    assert_eq!(c.reason, CheckReason::Resume);
    b.as_then(id, &c).unwrap();
    b.shop.with(|s| s.hold = false);
    b.done(id);

    // Unchanged, it goes on without a check, as ever.
    b.shop.with(|s| s.hold = true);
    let id = b.submit("File Output", |_| {});
    b.until(
        "running",
        id,
        |s| matches!(s, JobState::Running { progress, .. } if *progress > 0.0),
    );
    b.s.jobs.pause(id);
    b.s.jobs.resume(id).unwrap();
    assert!(matches!(b.state(id), JobState::Running { .. }));
    b.shop.with(|s| s.hold = false);
    b.done(id);
}

#[test]
fn an_unchanged_repeat_is_a_job_like_any_other() {
    let b = bench();
    let id = b.submit("Bench", |_| {});
    b.check("the check", id, |c| c.changed_since.is_empty());
    let r = &b.s.jobs;
    assert_eq!(
        r.start(id, Origin::Agent, false),
        refused(AGENT_START_REFUSAL)
    );
    r.start(id, Origin::Agent, true).unwrap();
    b.done(id);

    // File Output and an export run at once.
    for machine in ["File Output", "Cricut"] {
        let id = b.submit(machine, |_| {});
        b.until("over", id, |s| {
            assert!(!matches!(s, JobState::Waiting(_)), "{machine} waits");
            *s == JobState::Done
        });
    }
}

#[test]
fn as_then_runs_the_same_bytes_and_asks_once() {
    let mut b = bench();
    b.add_step(false);
    let job = again(b.frozen("Bench"));
    let want = bytes_of(&job);
    assert_eq!(want.len(), 2);
    let id = b.submit("Bench", moved);
    let c = b.changed(id, 0);
    let later = Arc::new(Mutex::new(Vec::new()));
    let (seen, runner) = (Arc::clone(&later), Arc::downgrade(&b.s.jobs));
    b.s.jobs.on_change(Box::new(move || {
        if let Some(JobState::Waiting(c)) = runner
            .upgrade()
            .and_then(|r| r.get(id))
            .map(|j| j.state)
            .filter(|s| matches!(s, JobState::Waiting(c) if c.step_index > 0))
        {
            seen.lock().unwrap().push(c);
        }
    }));
    b.as_then(id, &c).unwrap();
    b.done(id);
    assert_eq!(b.shop.sent(), want);
    assert!(later.lock().unwrap().is_empty(), "asked twice");

    // A step that changes otherwise than the person accepted asks, also
    // one that starts by itself.
    b.shop.with(|s| {
        s.sent.clear();
        s.hold = true;
    });
    let id = b.submit("Bench", moved);
    let c = b.changed(id, 0);
    b.as_then(id, &c).unwrap();
    b.until("running", id, |s| matches!(s, JobState::Running { .. }));
    b.shop.change(moved);
    b.shop.with(|s| s.hold = false);
    let c = b.changed(id, 1);
    assert_eq!(c.changed_since, [AGAIN_CALIBRATED.into(), off("3.0")]);
    b.stays(id, 1);
    b.as_then(id, &c).unwrap();
    b.done(id);
    assert_eq!(b.shop.sent(), want);
}

#[test]
fn a_changed_file_job_waits_before_it_writes() {
    let b = bench();
    b.shop.with(|s| s.write_files = true);
    let want = bytes_of(&b.frozen("File Output")).remove(0);
    let id = b.submit("File Output", moved);
    let c = b.changed(id, 0);
    assert_eq!(c.reason, CheckReason::Start);
    b.stays(id, 0);
    b.as_then(id, &c).unwrap();
    b.done(id);
    let files = b.s.jobs.get(id).unwrap().files;
    assert!(
        files.iter().any(|f| std::fs::read(f).unwrap() == want),
        "{files:?}"
    );

    // An export only fails to fit: it never waits.
    let b = bench();
    let id = b.submit("Cricut", |p| p.media[0].name = "Blue mat".into());
    b.done(id);
    let b = bench();
    let id = b.submit("Cricut", |p| p.media.clear());
    b.until("failed", id, |s| {
        *s == JobState::Failed(mat_gone("Mat 12x12"))
    });
    assert_eq!(b.files(), 0);

    // After a wait for a folder.
    let b = bench();
    b.shop.with(|s| s.write_files = true);
    let gone = b.d.out.path().join("gone");
    let mut job = again(b.frozen("File Output"));
    job.folder = None;
    let id = {
        let all = Machines::read(b.d.config.path()).unwrap();
        let (_, written) = Machines::update(b.d.config.path(), &all, |m| {
            let m = m.list.iter_mut().find(|m| m.id == job.machine).unwrap();
            m.save_to = Some(SaveTo::Remember(Some(gone.clone())));
        });
        written.unwrap();
        let mut preset = job.profile.clone();
        moved(&mut preset);
        b.shop.with(|s| s.preset = Some(preset));
        b.s.jobs.submit(job)
    };
    let c = b.check("the folder wait", id, |c| c.reason == CheckReason::Folder);
    assert_eq!(b.as_then(id, &c), refused(FOLDER_WAIT_START));
    b.stays(id, 0);
    let folder = b.d.out.path().to_path_buf();
    b.s.jobs.set_folder(id, folder, Origin::User).unwrap();
    let c = b.changed(id, 0);
    assert_eq!(c.changed_since, moved_lines());
    b.stays(id, 0);
    b.as_then(id, &c).unwrap();
    b.done(id);
    assert!(b.files() > 0);
}

#[test]
fn an_unreadable_preset_sends_nothing() {
    for machine in ["Bench", "File Output", "Cricut"] {
        let b = bench();
        b.shop.with(|s| s.write_files = true);
        let id = b.s.jobs.submit(again(b.frozen(machine)));
        b.until("failed", id, |s| {
            *s == JobState::Failed(PRESET_UNREADABLE.into())
        });
        assert!(b.shop.sent().is_empty(), "{machine}");
        assert_eq!(b.files(), 0, "{machine}");
        let log = cutlog::read(b.d.config.path());
        assert!(log.entries.is_empty(), "{machine}: nothing ran");
    }

    // Before a later step.
    let mut b = bench();
    b.add_step(false);
    b.shop.with(|s| s.hold = true);
    let id = b.submit("Bench", |_| {});
    b.check("the check", id, |_| true);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.until("running", id, |s| matches!(s, JobState::Running { .. }));
    b.shop.with(|s| {
        s.preset = None;
        s.hold = false;
    });
    b.until("failed", id, |s| {
        *s == JobState::Failed(PRESET_UNREADABLE_LATER.into())
    });
    assert_eq!(b.shop.sent().len(), 1);
    let steps = b.s.jobs.get(id).unwrap().steps;
    assert_eq!(steps[1].1, StepState::Pending);
}

#[test]
fn a_stop_or_cancel_wins_over_a_preset_that_does_not_fit() {
    // The person takes the job back right after it was picked.
    let b = bench();
    b.s.jobs.set_pick_hook(|r, id| r.cancel(id));
    let id = b.s.jobs.submit(again(b.frozen("Bench")));
    b.until("cancelled", id, |s| *s == JobState::Cancelled);
    b.stays(id, 0);

    // Stopped at the check with lines, and cancelled there.
    let b = bench();
    let id = b.submit("Bench", moved);
    b.changed(id, 0);
    b.s.jobs.stop(id);
    b.until("stopped", id, |s| *s == JobState::Stopped);
    let id = b.submit("File Output", moved);
    b.changed(id, 0);
    b.s.jobs.cancel(id);
    b.until("cancelled", id, |s| *s == JobState::Cancelled);
    b.stays(id, 0);
}

#[test]
fn a_job_that_is_no_repeat_never_asks_for_the_preset() {
    let mut b = bench();
    b.add_step(false);
    // The preset cannot even be read.
    let id = b.s.jobs.submit(b.frozen("Bench"));
    let c = b.check("the check", id, |_| true);
    assert_eq!(c.changed_since, Vec::<String>::new());
    b.shop.with(|s| s.hold = true);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.until("running", id, |s| matches!(s, JobState::Running { .. }));
    b.s.jobs.pause(id);
    b.s.jobs.resume(id).unwrap();
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.shop.with(|s| s.hold = false);
    b.done(id);
    for machine in ["File Output", "Cricut"] {
        b.done(b.s.jobs.submit(b.frozen(machine)));
    }
    assert_eq!(b.shop.with(|s| s.asked), 0);
    b.submit("Cricut", |_| {});
    let deadline = Instant::now() + Duration::from_secs(10);
    while b.shop.with(|s| s.asked) == 0 {
        assert!(Instant::now() < deadline, "a repeat does ask");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn an_agent_reads_what_changed_in_jobs_get() {
    let mut b = bench();
    let id = b.submit("Bench", moved);
    b.changed(id, 0);
    let get = |b: &mut Bench, id: JobId| {
        b.s.execute("jobs.get", json!({ "id": id.0 }), Origin::Agent)
            .unwrap()
    };
    assert_eq!(
        get(&mut b, id)["check"]["changed_since"],
        json!(moved_lines())
    );
    b.s.jobs.cancel(id);
    let id = b.s.jobs.submit(b.frozen("Bench"));
    b.check("the check", id, |_| true);
    assert_eq!(get(&mut b, id)["check"]["changed_since"], json!([]));
    for id in ["jobs.get", "jobs.start"] {
        let text = flatcraft_engine::registry::get(id).unwrap().description();
        assert!(text.contains("changed_since"), "{id}");
        assert!(text.contains("Run it as then"), "{id}");
    }
}

/// The real transports read the preset from disk, as saved now.
#[test]
fn the_preset_is_the_one_saved_now() {
    let d = dirs();
    let grid = |x: f64| {
        format!(
            r#"media = [{{ id = "{MAT}", name = "Mat 12x12", kind = "Mat", width_mm = 320.0, height_mm = 330.2, grid = {{ origin_x_mm = {x:?}, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 304.8 }} }}]"#
        )
    };
    write_preset(&d, "mine", "file-output-gpgl-cameo2", &grid(0.0));
    let mut m = Machines::seeded(Some(d.out.path().to_path_buf()));
    m.list[0].profile_id = "mine".into();
    m.save(d.config.path()).unwrap();
    let mut s = Session::new(
        ProfileStore::load(d.config.path()).unwrap(),
        Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    );
    import_svg(&mut s, "square", SQUARE);
    let machine = s.machines.list[0].name.clone();
    let b = Bench {
        d,
        s,
        shop: Shop::default(),
    };
    let submit = || b.s.jobs.submit(again(b.frozen(&machine)));
    b.done(submit());
    let files = b.files();
    assert!(files > 0);

    // Another process saved the preset: this session does not know it.
    write_preset(&b.d, "mine", "file-output-gpgl-cameo2", &grid(1.5));
    let id = submit();
    let c = b.changed(id, 0);
    assert_eq!(c.changed_since, moved_lines());
    b.s.jobs.cancel(id);

    let preset = b.d.config.path().join("plotters/mine.toml");
    std::fs::write(&preset, "id = \"mine").unwrap();
    let id = submit();
    b.until("failed", id, |s| {
        *s == JobState::Failed(PRESET_UNREADABLE.into())
    });
    std::fs::remove_file(&preset).unwrap();
    let id = submit();
    b.until("failed", id, |s| {
        *s == JobState::Failed(PRESET_UNREADABLE.into())
    });
    assert_eq!(b.files(), files, "nothing more was written");
}

// ------------------------------------------------------------- the pause

/// Runs `f` for every case and names all that fail.
fn each<T: std::fmt::Debug + std::panic::RefUnwindSafe>(cases: &[T], f: impl Fn(&T)) {
    let f = std::panic::AssertUnwindSafe(f);
    let failed: Vec<&T> = cases
        .iter()
        .filter(|c| std::panic::catch_unwind(|| f(c)).is_err())
        .collect();
    assert!(failed.is_empty(), "failed for {failed:#?}");
}

const PAUSABLE: [&str; 2] = ["Bench", "File Output"];

impl Bench {
    /// A repeat on `machine`, started on the preset `change` leaves and
    /// paused in the middle of its step. The transport is ready to go on
    /// the moment the pause ends.
    fn paused(&self, machine: &str, change: impl FnOnce(&mut PlotterProfile)) -> JobId {
        std::fs::write(
            self.d.config.path().join("preferences.toml"),
            "allow_agent_cuts = true\n",
        )
        .unwrap();
        self.shop.with(|s| s.hold = true);
        let id = self.submit(machine, change);
        let mid = |s: &JobState| matches!(s, JobState::Running { progress, .. } if *progress > 0.0);
        self.until("under way", id, |s| {
            if let JobState::Waiting(c) = s {
                let _ = self.as_then(id, c);
            }
            mid(s)
        });
        self.s.jobs.pause(id);
        self.shop.with(|s| s.hold = false);
        id
    }

    /// Over a short while no byte after the pause goes out.
    fn holds(&self, id: JobId) {
        let before = self.state(id);
        let end = Instant::now() + Duration::from_millis(80);
        while Instant::now() < end {
            assert_eq!(self.state(id), before);
            assert_eq!(self.shop.with(|s| s.passed), 0);
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The job ended, with its bytes sent once and whole.
    fn went_on(&self, id: JobId) {
        self.done(id);
        let job = self.s.jobs.frozen(id).unwrap();
        assert_eq!(self.shop.sent(), bytes_of(&job));
        assert_eq!(self.shop.with(|s| s.passed), 1);
    }

    fn agent_starts(&mut self, id: JobId) -> Result<(), CommandError> {
        self.s
            .execute("jobs.start", json!({ "id": id.0 }), Origin::Agent)
            .map(|_| ())
    }

    fn resume_check(&self, id: JobId) -> Check {
        self.check("the resume check", id, |c| c.reason == CheckReason::Resume)
    }
}

#[test]
fn a_change_during_a_pause_needs_the_person() {
    each(&PAUSABLE, |machine| {
        let mut b = bench();
        let id = b.paused(machine, |_| {});
        b.shop.change(moved);
        assert_eq!(b.agent_starts(id), refused(CHANGED_START));
        let c = b.resume_check(id);
        assert_eq!(c.changed_since, moved_lines());
        assert_eq!(b.agent_starts(id), refused(CHANGED_START));
        b.holds(id);
        b.as_then(id, &c).unwrap();
        b.went_on(id);
    });
}

#[test]
fn a_resume_shows_what_applies_now() {
    each(&PAUSABLE, |machine| {
        // Accepted at the start, and moved further in the pause.
        let b = bench();
        let id = b.paused(machine, moved);
        b.shop.change(moved);
        b.s.jobs.resume(id).unwrap();
        let c = b.resume_check(id);
        assert_eq!(c.changed_since, [AGAIN_CALIBRATED.into(), off("3.0")]);
        let old = Check {
            changed_since: moved_lines(),
            ..c.clone()
        };
        assert_eq!(b.as_then(id, &old), refused(OTHER_CHECK));
        b.holds(id);
        b.as_then(id, &c).unwrap();
        b.went_on(id);

        // Put back in the pause: nothing to decide any more.
        let b = bench();
        let id = b.paused(machine, moved);
        b.shop.change(|p| p.media[0].grid.origin_x_mm = 0.0);
        b.s.jobs.resume(id).unwrap();
        if *machine == "Bench" {
            assert_eq!(b.resume_check(id).changed_since, Vec::<String>::new());
            b.holds(id);
            b.s.jobs.start(id, Origin::User, false).unwrap();
        }
        b.went_on(id);
    });
}

type ShopChange = fn(&mut ShopState);

fn smaller_mat(s: &mut ShopState) {
    s.preset.as_mut().unwrap().media[0].width_mm = 12.0;
}

fn narrower_range(s: &mut ShopState) {
    s.preset.as_mut().unwrap().force_range = [33, 33];
}

/// What does not fit any more, with its text for a later step and for a
/// paused job.
fn misfits() -> [(ShopChange, String, String); 5] {
    [
        (
            |s| s.preset = None,
            PRESET_UNREADABLE_LATER.into(),
            PRESET_UNREADABLE_PAUSED.into(),
        ),
        (
            |s| s.preset.as_mut().unwrap().model = "Other".into(),
            OTHER_PLOTTER_LATER.into(),
            OTHER_PLOTTER_PAUSED.into(),
        ),
        (
            |s| s.preset.as_mut().unwrap().media.clear(),
            mat_gone_later("Mat 12x12"),
            mat_gone_paused("Mat 12x12"),
        ),
        (
            smaller_mat,
            past_the_mat_later("Mat 12x12"),
            past_the_mat_paused("Mat 12x12"),
        ),
        (
            narrower_range,
            OUT_OF_RANGE_LATER.into(),
            OUT_OF_RANGE_PAUSED.into(),
        ),
    ]
}

#[test]
fn a_paused_job_that_does_not_fit_stays_paused() {
    let cases: Vec<_> = PAUSABLE
        .iter()
        .flat_map(|m| misfits().map(|(change, _, text)| (*m, change, text)))
        .collect();
    each(&cases, |(machine, change, text)| {
        let mut b = bench();
        let id = b.paused(machine, |_| {});
        let good = b.shop.with(|s| s.preset.clone());
        b.shop.with(change);
        assert_eq!(b.s.jobs.resume(id), refused(text));
        assert_eq!(b.agent_starts(id), refused(text));
        assert!(matches!(b.state(id), JobState::Paused { step: 0, .. }));
        b.holds(id);
        // The preset is put right.
        b.shop.with(|s| s.preset = good);
        assert_eq!(b.agent_starts(id), Ok(()));
        b.went_on(id);
    });
}

#[test]
fn a_change_between_the_resume_check_and_its_go_asks_again() {
    each(&PAUSABLE, |machine| {
        let b = bench();
        let id = b.paused(machine, moved);
        b.s.jobs.resume(id).unwrap();
        let old = b.resume_check(id);
        b.shop.change(moved);
        assert_eq!(b.as_then(id, &old), refused(OTHER_CHECK));
        let new = b.resume_check(id);
        assert_eq!(new.changed_since, [AGAIN_CALIBRATED.into(), off("3.0")]);
        b.holds(id);
        // The go for the old lines accepted nothing.
        b.shop.with(|s| s.preset = None);
        assert_eq!(b.as_then(id, &new), refused(PRESET_UNREADABLE_PAUSED));
        assert!(matches!(b.state(id), JobState::Paused { step: 0, .. }));
        b.holds(id);
        let mut preset = b.s.jobs.frozen(id).unwrap().profile.clone();
        moved(&mut preset);
        b.shop.with(|s| s.preset = Some(preset));
        b.s.jobs.resume(id).unwrap();
        b.as_then(id, &b.resume_check(id)).unwrap();
        b.went_on(id);
    });

    // A check without lines, passed by an agent and by the person.
    each(&[Origin::Agent, Origin::User], |origin| {
        let b = bench();
        let id = b.paused("Bench", |_| {});
        b.s.jobs.resume(id).unwrap();
        assert_eq!(b.resume_check(id).changed_since, Vec::<String>::new());
        b.shop.change(moved);
        let got = b.s.jobs.start(id, *origin, true);
        assert_eq!(got, refused(OTHER_CHECK));
        assert_eq!(b.resume_check(id).changed_since, moved_lines());
        assert_eq!(b.s.jobs.start(id, *origin, true), refused(CHANGED_START));
        b.holds(id);
    });
}

#[test]
fn a_later_step_that_does_not_fit_says_what_is_done() {
    each(&misfits(), |(change, text, _)| {
        let mut b = bench();
        b.add_step(false);
        b.shop.with(|s| s.hold = true);
        let id = b.submit("Bench", |_| {});
        b.check("the check", id, |_| true);
        b.s.jobs.start(id, Origin::User, false).unwrap();
        b.until("running", id, |s| matches!(s, JobState::Running { .. }));
        b.shop.with(|s| {
            change(s);
            s.hold = false;
        });
        let state = b.until("over", id, |s| !s.is_active());
        assert_eq!(state, JobState::Failed(text.clone()));
        assert_eq!(b.shop.sent().len(), 1);
    });
    for (_, later, paused) in misfits() {
        for text in [&later, &paused] {
            assert!(!text.contains("Nothing was sent"), "{text}");
            assert!(!text.contains("run the job again"), "{text}");
            assert!(text.contains("nothing more was sent"), "{text}");
        }
    }
}

#[test]
fn a_smaller_mat_or_range_is_refused_before_and_after_the_go() {
    let cases: [(ShopChange, String); 2] = [
        (smaller_mat, past_the_mat("Mat 12x12")),
        (narrower_range, OUT_OF_RANGE.into()),
    ];
    each(&cases, |(change, text)| {
        // Changed while it waited in the queue: no card.
        let b = bench();
        b.shop.with(|s| s.preset = None);
        let job = again(b.frozen("Bench"));
        b.shop.with(|s| {
            s.preset = Some(job.profile.clone());
            change(s);
        });
        let id = b.s.jobs.submit(job);
        let state = b.until("refused or on its card", id, |s| {
            !s.is_active() || matches!(s, JobState::Waiting(_))
        });
        assert_eq!(state, JobState::Failed(text.clone()));
        assert_eq!(b.shop.sent().len(), 0);

        // Changed while the card stood there.
        let b = bench();
        let id = b.submit("Bench", |_| {});
        b.check("the check", id, |_| true);
        b.shop.with(change);
        b.s.jobs.start(id, Origin::User, false).unwrap();
        let state = b.until("over", id, |s| !s.is_active());
        assert_eq!(state, JobState::Failed(text.clone()));
        assert_eq!(b.shop.sent().len(), 0);

        // A job from the open design never asks.
        let b = bench();
        let job = b.frozen("Bench");
        b.shop.with(|s| {
            s.preset = Some(job.profile.clone());
            change(s);
        });
        let id = b.s.jobs.submit(job);
        b.check("the check", id, |_| true);
        b.s.jobs.start(id, Origin::User, false).unwrap();
        b.done(id);
    });
    // They name their moment.
    for text in [past_the_mat("Mat 12x12"), OUT_OF_RANGE.into()] {
        assert!(text.contains("so nothing was sent"), "{text}");
    }
}

#[test]
fn a_usb_machine_on_another_preset_is_refused_before_the_card() {
    // The open would refuse it after the person decided.
    let b = bench();
    let id = b.submit("Cameo", |p| {
        p.id = "mine".into();
        moved(p);
    });
    let state = b.until("past the line", id, |s| *s != JobState::Queued);
    assert_eq!(state, JobState::Failed(other_preset("Cameo")));

    // Moved while the card was open.
    let id = b.submit("Cameo", moved);
    let c = b.changed(id, 0);
    b.shop.change(|p| p.id = "mine".into());
    b.as_then(id, &c).unwrap();
    let state = b.until("over", id, |s| !s.is_active());
    assert_eq!(state, JobState::Failed(other_preset("Cameo")));
    assert!(b.shop.sent().is_empty());

    // From the second step on the connection is open already.
    let mut b = bench();
    b.add_step(false);
    let id = b.submit("Cameo", |_| {});
    b.check("the check", id, |_| true);
    b.shop.with(|s| s.hold = true);
    b.s.jobs.start(id, Origin::User, false).unwrap();
    b.until("running", id, |s| matches!(s, JobState::Running { .. }));
    b.shop.change(|p| p.id = "mine".into());
    b.shop.with(|s| s.hold = false);
    b.done(id);
    assert_eq!(b.shop.sent().len(), 2);

    // Another machine does not care about the id.
    let b = bench();
    let id = b.submit("File Output", |p| p.id = "mine".into());
    b.done(id);
}

#[test]
fn a_repeat_that_never_ran_keeps_why_the_job_before_failed() {
    // Refused before its card, and after the go on it.
    each(&["before", "after"], |when| {
        let b = bench();
        b.shop.with(|s| s.fail = true);
        let id = b.submit("Bench", |_| {});
        b.check("its check", id, |_| true);
        b.s.jobs.start(id, Origin::User, false).unwrap();
        let JobState::Failed(why) = b.until("failed", id, |s| !s.is_active()) else {
            panic!("it did not fail");
        };
        let why = CheckReason::AfterFailure(why);

        let id = if *when == "before" {
            b.submit("Bench", |p| p.model = "Other".into())
        } else {
            let id = b.submit("Bench", |_| {});
            assert_eq!(b.check("its check", id, |_| true).reason, why);
            b.shop.change(|p| p.model = "Other".into());
            b.s.jobs.start(id, Origin::User, false).unwrap();
            id
        };
        let state = b.until("over", id, |s| !s.is_active());
        assert_eq!(state, JobState::Failed(OTHER_PLOTTER.into()));

        let id = b.submit("Bench", |_| {});
        assert_eq!(b.check("its check", id, |_| true).reason, why);
    });
}

#[test]
fn a_changed_file_job_asks_nothing_by_hand() {
    each(&PAUSABLE, |machine| {
        let b = bench();
        let mut job = again(b.frozen(machine));
        job.previous = Setup {
            tool: Some(Tool::Pen),
            ..Setup::default()
        };
        let mut preset = job.profile.clone();
        moved(&mut preset);
        b.shop.with(|s| s.preset = Some(preset));
        let id = b.s.jobs.submit(job);
        let c = b.changed(id, 0);
        assert_eq!(
            c.hand_actions.is_empty(),
            *machine == "File Output",
            "{c:?}"
        );
    });
}

// ------------------------------------------------- the job from its file

const HPGL: &str = "file-output-hpgl";

/// Curves, so host compensation leads in beside them.
const CIRCLES: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><path d="M1,10A9 9 0 1 0 19 10A9 9 0 1 0 1 10ZM8,10A2 2 0 1 1 12 10A2 2 0 1 1 8 10ZM25,10A5 5 0 1 1 35 10A5 5 0 1 1 25 10Z"/></svg>"#;

/// Names the cases that did not come out as they should.
fn all_good(bad: &[String]) {
    assert!(bad.is_empty(), "{} wrong:\n{}", bad.len(), bad.join("\n"));
}

/// A blade step with corners, holes, an open line and circles, and a pen
/// step.
fn mixed(s: &mut Session) {
    import_svg(s, "donkey", common::DONKEY);
    let mut put = |svg, x: i32, y: i32| {
        let id = import_svg(s, "part", svg);
        run(
            s,
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": y }),
        );
        id
    };
    put(CIRCLES, 60, 90);
    let pen = put(CIRCLES, 20, 130);
    let step = run(s, "steps.add", json!({ "tool": "pen" }))["id"].clone();
    run(s, "object.set_step", json!({ "ids": [pen], "step": step }));
}

fn typed(s: &mut Session, force: u8) {
    import_svg(s, "circles", CIRCLES);
    let step = &mut s.doc_mut().document.job.steps[0];
    step.material_id = "own-mystery-foil".into();
    step.force = Some(force);
}

/// Shapes a few device units in size, many corners and an open zigzag.
fn small(s: &mut Session) {
    let dots: String = (0..40)
        .map(|i| {
            let r = 0.04 + 0.03 * f64::from(i);
            let (x, y) = (
                3.013 + 3.1 * f64::from(i % 10),
                3.027 + 3.1 * f64::from(i / 10),
            );
            format!(
                "M{:.3},{y:.3}a{r:.3} {r:.3} 0 1 0 {:.3} 0a{r:.3} {r:.3} 0 1 0 -{:.3} 0Z",
                x - r,
                2.0 * r,
                2.0 * r
            )
        })
        .collect();
    let star: String = (0..36)
        .map(|i| {
            let (r, a) = ([4.0, 1.0][i % 2], i as f64 * std::f64::consts::PI / 18.0);
            let c = if i == 0 { 'M' } else { 'L' };
            format!("{c}{:.3},{:.3}", 8.0 + r * a.cos(), 20.0 + r * a.sin())
        })
        .collect();
    let zigzag: String = (0..60)
        .map(|i| {
            let c = if i == 0 { 'M' } else { 'L' };
            format!(
                "{c}{:.3},{:.3}",
                15.0 + 0.11 * f64::from(i),
                18.0 + 0.3 * f64::from(i % 2)
            )
        })
        .collect();
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 40 30"><path d="{dots}{star}Z"/><path fill="none" stroke="black" d="{zigzag}"/></svg>"#
    );
    let id = import_svg(s, "small", &svg);
    common::move_in(s, id);
}

/// `frozen` through its file and back, built again for the machine of `s`
/// whole and each step alone. Says what went wrong.
fn through_its_file(d: &Dirs, s: &Session, frozen: &FrozenJob) -> Result<(), String> {
    let logged = Logged {
        entry_id: "18c2f-0",
        machine_name: "It",
        document: "Fox",
        path: None,
        unsaved_changes: false,
    };
    let c = d.config.path();
    stored::write(c, frozen, &logged).map_err(|e| format!("not written: {e}"))?;
    let kept = stored::read(c, "18c2f-0").map_err(|e| format!("not read: {e:?}"))?;
    let build = |only| {
        let today = repeat::today(s, &kept, Origin::User)?;
        repeat::rebuild(&kept, today, only)
    };
    let whole = build(None).map_err(|e| format!("whole: {e}"))?;
    let want = bytes_of(frozen);
    if bytes_of(&whole) != want {
        return Err("whole: other bytes".into());
    }
    if !matches!(frozen.steps[0].payload, Payload::Export(_)) {
        for (i, want) in want.into_iter().enumerate() {
            let one = build(Some(i)).map_err(|e| format!("step {i}: {e}"))?;
            if bytes_of(&one) != [want] {
                return Err(format!("step {i}: other bytes"));
            }
        }
    }
    Ok(())
}

/// The cases of the test below whose job must slow down at corners.
const SLOWS: &str = "slower corners,";

const VS_20: &str = "protocol = { Hpgl = { variant = \"Plain\", speed = 20 } }\n";

/// How many speeds the first step of `job` sends.
fn speeds_of(job: &FrozenJob) -> usize {
    let swap_xy = matches!(
        job.profile.protocol,
        flatcraft_device::Protocol::Hpgl { swap_xy: true, .. }
    );
    match &job.steps[0].payload {
        Payload::Commands(c) => c.facts(swap_xy).unwrap().speeds.len(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn every_fresh_job_passes_its_own_checks() {
    type Make = Box<dyn Fn(&mut Session)>;
    let host = |mm: f64| {
        format!(
            "knife_compensation = {{ Host = {{ offset_mm = {mm:?}, pivot_threshold_deg = 0.0 }} }}\nblade_offset_mm = {mm:?}\n"
        )
    };
    let make = |f: fn(&mut Session)| -> Make { Box::new(f) };
    let roll: fn(&mut Session) = |s| {
        mixed(s);
        run(s, "job.set_plotter", json!({ "id": JINKA }));
        run(s, "job.set_media", json!({ "id": "roll" }));
        run(s, "job.set_roll_width", json!({ "width_mm": 200 }));
    };
    let mut cases: Vec<(String, String, String, Make)> = vec![(
        "no compensation".into(),
        CAMEO.into(),
        "knife_compensation = \"None\"\n".into(),
        make(mixed),
    )];
    for mm in [0.1, 0.25, 0.45, 1.0, 2.0] {
        for (from, what) in [(CAMEO, "GPGL"), (HPGL, "HPGL")] {
            cases.push((
                format!("host {mm} {what}"),
                from.into(),
                host(mm),
                make(mixed),
            ));
        }
        cases.push((
            format!("host {mm}, a corner that lifts"),
            CAMEO.into(),
            host(mm),
            make(|s| {
                mixed(s);
                s.doc_mut().document.job.steps[0].material_id = "cardstock-heavy".into();
            }),
        ));
    }
    let weeding: fn(&mut Session) = |s| {
        let id = import_svg(s, "circles", CIRCLES);
        common::move_in(s, id);
        run(
            s,
            "job.set_weeding",
            json!({ "box": true, "margin_mm": 8.0, "lines": "both", "spacing_mm": 10.0 }),
        );
    };
    cases.push((
        "weed box".into(),
        CAMEO.into(),
        String::new(),
        make(weeding),
    ));
    cases.push((
        "weed box, host".into(),
        CAMEO.into(),
        host(1.0),
        make(weeding),
    ));
    for (what, rest) in [
        ("firmware", String::new()),
        ("host", host(0.25)),
        (
            "host, turns under 60 deg cut through",
            host(0.25).replace("= 0.0", "= 60.0"),
        ),
    ] {
        cases.push((
            format!("passes there and back, {what}"),
            CAMEO.into(),
            rest,
            make(|s| {
                mixed(s);
                small(s);
                let step = &mut s.doc_mut().document.job.steps[0];
                step.material_id = "own-reverse-foil".into();
                step.force = Some(9);
                step.passes = Some(4);
            }),
        ));
    }
    cases.push((
        "host, scaled apart".into(),
        CAMEO.into(),
        format!("{}scale_x = 1.02\nscale_y = 0.97\n", host(0.25)),
        make(|s| {
            mixed(s);
            small(s);
        }),
    ));
    for mirror in ["layout", "each_group"] {
        cases.push((
            format!("mirrored {mirror}"),
            CAMEO.into(),
            host(0.25),
            Box::new(move |s| {
                mixed(s);
                run(s, "job.set_mirror", json!({ "mirror": mirror }));
            }),
        ));
    }
    cases.push((
        "three passes at both ends of the mat".into(),
        CAMEO.into(),
        String::new(),
        make(|s| {
            for (x, y) in [(5, 5), (259, 279)] {
                let id = import_svg(s, "circles", CIRCLES);
                run(
                    s,
                    "object.move",
                    json!({ "ids": [id], "x_mm": x, "y_mm": y }),
                );
            }
            s.doc_mut().document.job.steps[0].passes = Some(3);
        }),
    ));
    cases.push((
        "calibrated, scaled, mirrored in x".into(),
        CAMEO.into(),
        "scale_x = 1.01\nscale_y = 0.99\naxis = { mirror_x = true, mirror_y = false }\nmedia = [{ id = \"mat-12x12\", name = \"Mat 12x12\", kind = \"Mat\", width_mm = 312.3, height_mm = 340.7, calibrated = true, grid = { origin_x_mm = 1.37, origin_y_mm = 2.61, width_mm = 304.8, height_mm = 304.8 } }]\n".into(),
        make(mixed),
    ));
    cases.push((
        "a roll on the Cameo".into(),
        CAMEO.into(),
        String::new(),
        make(|s| {
            mixed(s);
            run(s, "job.set_media", json!({ "id": "no-mat" }));
        }),
    ));
    cases.push((
        "a mirroring roll".into(),
        JINKA.into(),
        String::new(),
        make(roll),
    ));
    // At the origin, as close as it goes, and with room; and where Layout
    // has it.
    for (what, from) in [("the Cameo", CAMEO), ("the Jinka", JINKA), ("HPGL", HPGL)] {
        for (at, on, gap) in [("0", true, 0.0), ("40", true, 40.0), ("no", false, 0.0)] {
            for (rest, blade) in [
                ("", "its own blade"),
                ("scale_x = 1.01\nscale_y = 1.02\n", "scaled"),
            ] {
                cases.push((
                    format!("at the origin, {at} mm, {what}, {blade}"),
                    from.into(),
                    rest.into(),
                    Box::new(move |s| {
                        mixed(s);
                        file_output_writes(s, from);
                        run(s, "job.set_plotter", json!({ "id": from }));
                        let media = if from == CAMEO { "no-mat" } else { "roll" };
                        run(s, "job.set_media", json!({ "id": media }));
                        run(s, "job.set_roll_width", json!({ "width_mm": 200 }));
                        run(
                            s,
                            "job.set_start_at_origin",
                            json!({ "on": on, "distance_mm": gap }),
                        );
                    }),
                ));
            }
        }
    }
    cases.push((
        "a mirroring roll with an origin, no width set".into(),
        JINKA.into(),
        r#"media = [{ id = "roll", name = "Roll", kind = "Roll", width_mm = 1215.3, height_mm = 5003.0, calibrated = true, grid = { origin_x_mm = 5.3, origin_y_mm = 3.0, width_mm = 1210.0, height_mm = 5000.0 } }]"#.into(),
        make(mixed),
    ));
    for v in HpglVariant::ALL {
        for swap in [false, true] {
            let speed = if v == HpglVariant::JinkaPage {
                ""
            } else {
                ", speed = 20"
            };
            cases.push((
                format!("{v:?}, swapped {swap}"),
                HPGL.into(),
                format!(
                    "protocol = {{ Hpgl = {{ variant = \"{v:?}\", swap_xy = {swap}{speed} }} }}\n"
                ),
                make(mixed),
            ));
        }
    }
    // Corner speed is on in all of these with a speed: here with other
    // offsets, corners that lift, and passes.
    for v in HpglVariant::ALL {
        for swap in [false, true] {
            if v == HpglVariant::JinkaPage {
                continue;
            }
            for (mm, speed, range) in [
                (0.45, 20, ""),
                (1.0, 7, ""),
                (0.25, 400, ", vs_range = [100, 600]"),
            ] {
                cases.push((
                    format!("{SLOWS} {v:?}, swapped {swap}, host {mm}, VS{speed}"),
                    HPGL.into(),
                    format!(
                        "protocol = {{ Hpgl = {{ variant = \"{v:?}\", swap_xy = {swap}, speed = {speed}{range} }} }}\n{}",
                        host(mm)
                    ),
                    make(|s| {
                        mixed(s);
                        small(s);
                        let step = &mut s.doc_mut().document.job.steps[0];
                        step.passes = Some(2);
                        step.material_id = "cardstock-heavy".into();
                    }),
                ));
            }
        }
    }
    for from in [CAMEO, "silhouette-cameo-3", "silhouette-cameo-4"] {
        for mm in [0.25, 0.45, 1.0] {
            cases.push((
                format!("{SLOWS} {from}, host {mm}"),
                from.into(),
                host(mm),
                make(|s| {
                    mixed(s);
                    small(s);
                    let step = &mut s.doc_mut().document.job.steps[0];
                    step.speed = Some(8);
                }),
            ));
        }
        cases.push((
            format!("corner speed off, {from}"),
            from.into(),
            format!("{}corner_speed = false\n", host(0.45)),
            make(mixed),
        ));
    }
    // The alignment cut keeps clear of the other steps, and the check of the
    // file knows them.
    for mm in [0.25, 0.45, 1.0, 2.0] {
        for (from, what) in [(CAMEO, "GPGL"), (HPGL, "HPGL")] {
            cases.push((
                format!("steps beside and in each other, host {mm} {what}"),
                from.into(),
                host(mm),
                make(|s| {
                    mixed(s);
                    for (svg, x, y) in [
                        (CIRCLES, 95, 5),
                        (common::LETTER_O, 95, 60),
                        (common::LETTER_O, 5, 70),
                    ] {
                        let id = import_svg(s, "more", svg);
                        run(
                            s,
                            "object.move",
                            json!({ "ids": [id], "x_mm": x, "y_mm": y }),
                        );
                        let step = run(s, "steps.add", json!({ "tool": "blade" }))["id"].clone();
                        run(s, "object.set_step", json!({ "ids": [id], "step": step }));
                    }
                    let steps = &mut s.doc_mut().document.job.steps;
                    steps[1].mat_stays_loaded = false;
                    steps[2].material_id = "cardstock-heavy".into();
                }),
            ));
        }
    }
    cases.push((
        "a test pattern".into(),
        CAMEO.into(),
        String::new(),
        make(|s| {
            run(s, "tools.test_patterns", json!({ "tests": ["peel"] }));
        }),
    ));
    cases.push((
        "a pen on a material nobody knows".into(),
        CAMEO.into(),
        String::new(),
        make(|s| {
            import_svg(s, "circles", CIRCLES);
            let step = &mut s.doc_mut().document.job.steps[0];
            step.tool = Tool::Pen;
            step.material_id = "own-mystery-foil".into();
        }),
    ));
    // Somebody typed it, so somebody knew it.
    for force in [1, 2, 33] {
        cases.push((
            format!("force {force} typed on a material nobody knows"),
            CAMEO.into(),
            String::new(),
            make(match force {
                1 => |s| typed(s, 1),
                2 => |s| typed(s, 2),
                _ => |s| typed(s, 33),
            }),
        ));
    }
    for (from, what) in [(CAMEO, "GPGL"), (HPGL, "HPGL")] {
        for mm in [0.0, 0.05, 0.25, 1.0, 2.0] {
            for lifts in [false, true] {
                let rest = if mm == 0.0 {
                    "knife_compensation = \"None\"\n".into()
                } else {
                    host(mm)
                };
                cases.push((
                    format!("small and dense, host {mm} {what}, lifts {lifts}"),
                    from.into(),
                    rest,
                    Box::new(move |s| {
                        small(s);
                        let step = &mut s.doc_mut().document.job.steps[0];
                        step.passes = Some(3);
                        if lifts {
                            step.material_id = "cardstock-heavy".into();
                        }
                    }),
                ));
            }
        }
    }

    let mut bad = Vec::new();
    let turned = std::cell::Cell::new(0);
    let mut check = |what: &str, d: &Dirs, s: &Session, job: &FrozenJob| {
        let first = job.steps.iter().filter_map(|s| s.toolpaths()?.0.first());
        let first = first.filter(|t| t.kind == flatcraft_path::ToolpathKind::Alignment);
        turned.set(turned.get() + first.count());
        if let Err(e) = through_its_file(d, s, job) {
            bad.push(format!("{what}: {e}"));
        }
        if what.starts_with(SLOWS) && speeds_of(job) < 3 {
            bad.push(format!("{what}: one speed only"));
        }
    };
    let mystery = "id = \"own-mystery-foil\"\nname = \"Mystery foil\"\ngroup = \"other\"\n\
         cut_intent = \"kiss\"\nbacking = true\ncut_from_back = false\nmat_tack = \"light\"\n\
         overcut_mm = 0.5\ncorner_mode = \"Arc\"\ntrack_enhancing = false\n\
         reverse_alternate_passes = false\ntips = \"\"\n";
    for (what, from, rest, make) in &cases {
        let d = dirs();
        write_preset(&d, "mine", from, rest);
        let types = d.config.path().join(flatcraft_materials::own::OWN_DIR);
        std::fs::create_dir_all(types.join("types")).unwrap();
        std::fs::write(types.join("types/own-mystery-foil.toml"), mystery).unwrap();
        let back = mystery
            .replace("mystery", "reverse")
            .replace("passes = false", "passes = true");
        std::fs::write(types.join("types/own-reverse-foil.toml"), back).unwrap();
        let mut s = session(&d);
        make(&mut s);
        s.machines.list[0].profile_id = "mine".into();
        check(what, &d, &s, &frozen_on(&s, "mine"));
    }

    // Every preset FlatCraft ships.
    let d = dirs();
    let mut s = session(&d);
    mixed(&mut s);
    let presets: Vec<String> = s.profiles.plotters().into_iter().map(|p| p.id).collect();
    assert!(presets.len() > 20);
    for preset in presets.iter().filter(|p| !p.starts_with("simulator:")) {
        s.machines.list[0].profile_id = preset.clone();
        check(preset, &d, &s, &frozen_on(&s, preset));
    }

    // The offset series: its tiles have offsets of their own.
    for from in [CAMEO, HPGL, JINKA] {
        for offsets in [
            &[0.05, 0.25, 0.5, 1.0][..],
            &[1.0, 0.05],
            &[0.05, 1.0],
            &[1.0, 0.9, 0.8, 0.7, 0.6, 0.5],
        ] {
            let d = dirs();
            let speed = if from == HPGL { VS_20 } else { "" };
            write_preset(&d, "mine", from, &format!("{speed}{}", host(0.25)));
            let mut s = session(&d);
            run(&mut s, "job.set_plotter", json!({ "id": "mine" }));
            let series = calibrate::offset_series(&s, offsets).unwrap();
            s.machines.list[0].profile_id = "mine".into();
            let m = s.machines.list[0].clone();
            let job = freeze_built(&s, s.doc().id(), &m, Arc::new(series), None).unwrap();
            let slows = if from == JINKA { "one speed," } else { SLOWS };
            check(&format!("{slows} series {offsets:?}, {from}"), &d, &s, &job);
        }
    }

    // One step, with the alignment cut right beside the design.
    for (from, rest) in [(CAMEO, ""), (HPGL, VS_20)] {
        for mm in [0.25, 0.45, 1.0] {
            let d = dirs();
            write_preset(&d, "mine", from, &format!("{rest}{}", host(mm)));
            let mut s = session(&d);
            run(&mut s, "job.set_plotter", json!({ "id": "mine" }));
            import_svg(&mut s, "donkey", common::DONKEY);
            let id = import_svg(&mut s, "circles", CIRCLES);
            run(
                &mut s,
                "object.move",
                json!({ "ids": [id], "x_mm": 60, "y_mm": 90 }),
            );
            s.machines.list[0].profile_id = "mine".into();
            let job = frozen_on(&s, "mine");
            check(&format!("{SLOWS} alignment cut {mm}, {from}"), &d, &s, &job);
        }
    }
    all_good(&bad);
    assert!(turned.get() > 100, "only {} steps turn first", turned.get());
}

/// A bench whose jobs come from their files.
struct Recent {
    d: Dirs,
    s: Mutex<Session>,
    shop: Shop,
}

/// What a try to run a job again came to.
#[derive(Debug, PartialEq)]
enum Try {
    /// It was queued, and ran to its end.
    Ran,
    /// It was queued, and did not get to its end.
    Broke(String),
    Refused(String),
}

/// Writes the machines of `s`: a job writes the file too, and the session
/// follows it then.
fn store(s: &Session) {
    s.machines.save(&s.config_dir).unwrap();
}

impl Recent {
    fn new(b: Bench) -> Self {
        // Many runs of one job: its file must not leave with the oldest.
        let prefs = Preferences {
            jobs_list: JobsListLimit::Last(100),
            ..Preferences::default()
        };
        prefs.save(b.d.config.path()).unwrap();
        Self {
            d: b.d,
            s: Mutex::new(b.s),
            shop: b.shop,
        }
    }

    /// A bench whose machine `machine` uses the preset "mine": `from` with
    /// `rest`.
    fn on(machine: &str, from: &str, rest: &str) -> Self {
        let r = Self::new(bench());
        r.preset(machine, from, rest);
        r
    }

    /// The machine uses the preset "mine" from now on: `from` with `rest`.
    fn preset(&self, machine: &str, from: &str, rest: &str) {
        write_preset(&self.d, "mine", from, rest);
        let mut s = self.s();
        s.profiles.reload().unwrap();
        s.profiles.plotter("mine").unwrap();
        let m = s.machines.list.iter_mut().find(|m| m.name == machine);
        m.unwrap().profile_id = "mine".into();
        store(&s);
    }

    fn s(&self) -> std::sync::MutexGuard<'_, Session> {
        self.s.lock().unwrap()
    }

    fn jobs(&self) -> Arc<JobRunner> {
        Arc::clone(&self.s().jobs)
    }

    fn config(&self) -> &std::path::Path {
        self.d.config.path()
    }

    /// The runner sees the machine's preset as the session does.
    fn show_preset(&self, machine: &MachineId) {
        let s = self.s();
        let preset = s
            .machines
            .get(machine)
            .and_then(|m| s.plotter_on(&m.profile_id, Some(m)).ok());
        self.shop.with(|x| x.preset = preset);
    }

    /// The document's job on `machine`, sent as any other.
    fn send(&self, machine: &str) -> JobId {
        let (job, jobs) = {
            let s = self.s();
            let m = s.machines.list.iter().find(|m| m.name == machine).unwrap();
            let job = freeze(&s, s.doc().id(), m, None, None)
                .unwrap_or_else(|e| panic!("freeze failed: {e}"));
            (job, Arc::clone(&s.jobs))
        };
        jobs.submit(job)
    }

    /// The document's job on `machine`, run to its end: its log entry.
    fn ran(&self, machine: &str) -> String {
        self.finish(self.send(machine)).entry_id
    }

    fn until(&self, what: &str, id: JobId, f: impl Fn(&JobState) -> bool) -> JobState {
        let jobs = self.jobs();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let state = jobs.get(id).unwrap().state;
            if f(&state) {
                return state;
            }
            assert!(Instant::now() < deadline, "never {what}: {state:?}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn check(&self, id: JobId) -> Check {
        match self.until("a check", id, |s| matches!(s, JobState::Waiting(_))) {
            JobState::Waiting(c) => c,
            _ => unreachable!(),
        }
    }

    /// The job once it is done; the person confirms every check.
    fn finish(&self, id: JobId) -> JobView {
        assert_eq!(self.end(id), JobState::Done);
        self.jobs().get(id).unwrap()
    }

    fn end(&self, id: JobId) -> JobState {
        let jobs = self.jobs();
        self.until("over", id, |s| {
            if let JobState::Waiting(c) = s {
                let _ = if c.changed_since.is_empty() {
                    jobs.start(id, Origin::User, false)
                } else {
                    jobs.start_as_then(
                        id,
                        c.number,
                        c.step_index,
                        &c.reason,
                        &c.changed_since,
                        Origin::User,
                    )
                };
            }
            !s.is_active()
        })
    }

    fn run(&self, entry: &str, only: Option<usize>) -> Result<JobId, CommandError> {
        let machine = self
            .s()
            .cut_log()
            .get(entry)
            .and_then(|e| e.machine_id.clone());
        if let Some(m) = machine {
            self.show_preset(&m);
        }
        unlocked::run_again(&self.s, entry, only)
    }

    fn file(&self, entry: &str) -> std::path::PathBuf {
        stored::path(self.config(), entry).unwrap()
    }

    /// Runs `entry` again. A refusal must queue nothing, send nothing and
    /// leave the file as it is.
    fn attempt(&self, entry: &str, only: Option<usize>) -> Try {
        let seen = || {
            (
                self.jobs().jobs().len(),
                self.shop.sent().len(),
                std::fs::read(self.file(entry)).ok(),
            )
        };
        let before = seen();
        match self.run(entry, only) {
            Ok(id) => match self.end(id) {
                JobState::Done => Try::Ran,
                other => Try::Broke(format!("{other:?}")),
            },
            Err(CommandError::Refused(text)) => {
                assert!(before == seen(), "refused, but something changed: {text}");
                Try::Refused(text)
            }
            Err(e) => panic!("no refusal: {e:?}"),
        }
    }

    /// [`Recent::attempt`] with the file of `entry` changed by hand, its
    /// hashes put right. The file is good again after.
    fn edited(&self, entry: &str, change: &dyn Fn(&mut Entries)) -> Try {
        let file = self.file(entry);
        let good = std::fs::read(&file).unwrap();
        let mut e = unpack(&good);
        change(&mut e);
        rehash(&mut e);
        std::fs::write(&file, pack(&e)).unwrap();
        // The log says what the file says, so the check under test is the
        // one that sees the change.
        let mut job = serde_json::Value::Null;
        edit_json(&mut e, "job.json", |v| job = v.clone());
        let log = self.log_line(entry, |line| {
            let steps = job["steps"].as_array().unwrap();
            let cut = |s: &serde_json::Value| s["summary"]["cut_mm"].as_f64().unwrap();
            line["size"]["cut_mm"] = json!(steps.iter().map(cut).sum::<f64>());
            for (l, s) in line["steps"].as_array_mut().unwrap().iter_mut().zip(steps) {
                l["bounds"] = s["bounds"].clone();
                l["passes"] = s["passes"].clone();
                l["cut_mm"] = json!(cut(s));
            }
        });
        let readable = stored::read(self.config(), entry).is_ok();
        let got = readable.then(|| self.attempt(entry, None));
        self.put_log(&log);
        std::fs::write(&file, good).unwrap();
        got.expect("the reader refuses this one, not the check under test")
    }

    /// Changes the line of `entry` in the cut log. Gives back the log as it
    /// was.
    fn log_line(&self, entry: &str, change: impl FnOnce(&mut serde_json::Value)) -> String {
        let old = std::fs::read_to_string(cutlog::path(self.config())).unwrap();
        let mut change = Some(change);
        let new: String = old
            .lines()
            .map(|l| {
                let mut v: serde_json::Value = serde_json::from_str(l).unwrap();
                if v["kind"] == "cut" && v["id"] == entry {
                    change.take().unwrap()(&mut v);
                }
                format!("{v}\n")
            })
            .collect();
        assert!(change.is_none(), "{entry} is not in the log");
        self.put_log(&new);
        old
    }

    /// Writes the log. A session reads a changed one again, by its length
    /// and its time. Two writes of one length can fall into one tick of the
    /// clock of Windows, so each gets a later time than the one before.
    fn put_log(&self, text: &str) {
        let path = cutlog::path(self.config());
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::fs::write(&path, text).unwrap();
        let f = std::fs::File::options().write(true).open(&path).unwrap();
        f.set_modified(before + std::time::Duration::from_secs(1))
            .unwrap();
    }

    /// Every case of `cases` changes the file of `entry` and comes to
    /// `want`. Gives back those that do not.
    fn each_edit(&self, entry: &str, want: &Try, cases: &[(&str, Edit)]) -> Vec<String> {
        assert_eq!(self.edited(entry, &|_| {}), Try::Ran, "packed again");
        cases
            .iter()
            .filter_map(|(what, change)| {
                let one = std::panic::AssertUnwindSafe(|| self.edited(entry, &**change));
                match std::panic::catch_unwind(one) {
                    Ok(got) if got == *want => None,
                    Ok(got) => Some(format!("{what}: {got:?}")),
                    Err(e) => {
                        let text = e.downcast_ref::<String>().map(String::as_str);
                        let text = text.or_else(|| e.downcast_ref::<&str>().copied());
                        Some(format!("{what}: {text:?}"))
                    }
                }
            })
            .collect()
    }
}

type Edit = Box<dyn Fn(&mut Entries)>;

fn edit(f: impl Fn(&mut Entries) + 'static) -> Edit {
    Box::new(f)
}

fn damaged() -> Try {
    Try::Refused(DAMAGED.into())
}

/// Changes the commands of step `i`, in its bytes and its listing alike.
/// GPGL, or HPGL in the plain form.
fn commands(e: &mut Entries, i: usize, change: impl FnOnce(&mut Vec<String>)) {
    let bin = format!("steps/{i}.bin");
    let gpgl = entry(e, &bin).starts_with(b"\x1b\x04");
    let mut out = Vec::new();
    edit_json(e, &format!("steps/{i}.listing.json"), |v| {
        let lines: Vec<(String, String)> = serde_json::from_value(v.clone()).unwrap();
        out = lines.into_iter().map(|(c, _)| c).collect();
        change(&mut out);
        *v = out.iter().map(|c| json!([c, "a note"])).collect();
    });
    let end = if gpgl { "\x03" } else { ";" };
    let mut text = String::from(if gpgl { "\x1b\x04" } else { "" });
    for c in out.iter().skip(usize::from(gpgl)) {
        text.push_str(c);
        text.push_str(end);
    }
    if !gpgl {
        text.push(' ');
    }
    *entry(e, &bin) = text.into_bytes();
}

/// The first command that starts with `prefix` becomes `to`.
fn set(prefix: &'static str, to: impl Into<String>) -> Edit {
    let to = to.into();
    edit(move |e| {
        commands(e, 0, |c| {
            let at = c.iter().position(|c| c.starts_with(prefix));
            c[at.unwrap_or_else(|| panic!("no {prefix}"))] = to.clone();
        });
    })
}

/// The command a job ends with: `H`, or the `PU` with a point.
fn end_of(c: &[String]) -> usize {
    let point = |c: &str| c.strip_prefix("PU").is_some_and(|p| !p.is_empty());
    c.iter().rposition(|c| c == "H" || point(c)).unwrap()
}

/// `add` right before the way home.
fn at_the_end(add: &'static [&'static str]) -> Edit {
    edit(move |e| add_at_the_end(e, add))
}

fn add_at_the_end(e: &mut Entries, add: &[&str]) {
    commands(e, 0, |c| {
        let home = end_of(c);
        c.splice(home..home, add.iter().map(ToString::to_string));
    });
}

/// The card and the preview say that step 0 cuts 1 mm more, to `x`, `y`
/// from its left.
fn stretch(e: &mut Entries, x: f64, y: f64) {
    edit_json(e, "job.json", |v| {
        let b = &mut v["steps"][0]["bounds"];
        b["x1"] = json!(x);
        b["y1"] = json!(y);
        let cut = &mut v["steps"][0]["summary"]["cut_mm"];
        *cut = json!(cut.as_f64().unwrap() + 1.0);
    });
    edit_json(e, "steps/0.plan.json", |v| {
        let paths = v["cut"]["toolpaths"].as_array_mut().unwrap();
        let um = |mm: f64| (mm * 1000.0).round() as i64;
        let mut line = paths[0].clone();
        line["points"] = json!([[um(x - 1.0), um(y)], [um(x), um(y)]]);
        line["closed"] = json!(false);
        line["lap_range"] = json!([0, 2]);
        paths.push(line);
    });
}

/// One value of `job.json`.
fn job_value(at: &'static str, to: serde_json::Value) -> Edit {
    edit(move |e| {
        edit_json(e, "job.json", |v| {
            *v.pointer_mut(at).unwrap_or_else(|| panic!("no {at}")) = to.clone();
        });
    })
}

/// A project "Fox" with the steps "Cut" and "Kiss".
fn fox() -> Recent {
    let mut b = bench();
    b.add_step(true);
    let doc = b.s.doc_mut();
    doc.path = Some("/designs/Fox.flatcraft".into());
    doc.document.job.steps[0].name = "Cut".into();
    doc.document.job.steps[1].name = "Kiss".into();
    Recent::new(b)
}

#[test]
fn the_whole_job_runs_again_byte_for_byte() {
    let r = fox();
    let first = r.send("Bench");
    let entry = r.finish(first).entry_id;
    let want = r.shop.sent();
    assert_eq!(want.len(), 2);
    r.shop.with(|s| s.sent.clear());

    let id = r.run(&entry, None).unwrap();
    assert_ne!(id, first);
    let view = r.finish(id);
    assert_eq!(r.shop.sent(), want);
    assert_ne!(view.entry_id, entry);
    let was = r.jobs().frozen(first).unwrap();
    let is = r.jobs().frozen(id).unwrap();
    assert_eq!((&is.name, &is.document), (&was.name, &was.document));
    assert_eq!((&is.thumbnail, &is.path), (&was.thumbnail, &was.path));
    assert_eq!((is.origin, &is.at_click), (Origin::User, &None));
    let log = r.s().cut_log();
    let e = log.get(&view.entry_id).unwrap();
    assert_eq!(e.again_of.as_deref(), Some(entry.as_str()));
    assert_eq!(e.machine_id, log.get(&entry).unwrap().machine_id);
    assert_eq!(e.steps, log.get(&entry).unwrap().steps);
}

/// A job that started at the origin repeats its bytes, whatever the switch
/// and the setting are now, and says nothing about a move.
#[test]
fn a_job_at_the_origin_runs_again_as_it_was() {
    use flatcraft_engine::jobs::check::STARTS_AT_ORIGIN;
    for from in [HPGL, JINKA] {
        let mut b = bench();
        file_output_writes(&mut b.s, from);
        run(&mut b.s, "job.set_plotter", json!({ "id": from }));
        run(&mut b.s, "job.set_media", json!({ "id": "roll" }));
        let square = b.s.doc().document.objects[0].id;
        run(
            &mut b.s,
            "object.move",
            json!({ "ids": [square], "x_mm": 70, "y_mm": 90 }),
        );
        let r = Recent::new(b);
        r.preset("File Output", from, "");
        let first = r.send("File Output");
        let entry = r.finish(first).entry_id;
        let was = r.jobs().frozen(first).unwrap();
        assert!(was.moved);
        {
            let mut s = r.s();
            s.prefs.roll_start_gap_mm = 30.0;
            s.doc_mut().document.job.start_at_origin = false;
        }
        let id = r.run(&entry, None).unwrap();
        r.finish(id);
        let is = r.jobs().frozen(id).unwrap();
        assert_eq!(bytes_of(&is), bytes_of(&was), "{from}");
        assert_eq!(is.thumbnail, was.thumbnail);
        assert!(!is.moved);
        let check = flatcraft_engine::jobs::check::build(
            CheckReason::Start,
            &is,
            "it",
            true,
            0,
            &Default::default(),
        );
        assert!(!check.info.iter().any(|l| l == STARTS_AT_ORIGIN));
    }
}

/// The design is named as the log names it, which anybody can edit too.
#[test]
fn a_long_design_name_in_the_log_is_cut() {
    let r = fox();
    let entry = r.ran("Bench");
    r.log_line(&entry, |v| {
        v["document"] = json!("\u{1f98a}".repeat(5000));
    });
    let id = r.run(&entry, None).unwrap();
    let document = r.jobs().frozen(id).unwrap().document.clone();
    assert_eq!(document, "\u{1f98a}".repeat(stored::MAX_NAME));
    r.jobs().cancel(id);
}

#[test]
fn one_step_runs_alone_and_waits_at_its_start_check() {
    let r = fox();
    let entry = r.ran("Bench");
    let want = r.shop.sent().remove(1);
    r.shop.with(|s| s.sent.clear());

    let id = r.run(&entry, Some(1)).unwrap();
    let c = r.check(id);
    assert_eq!(c.reason, CheckReason::Start);
    assert_eq!((c.step_index, c.step_count), (0, 1));
    assert_eq!(
        (c.job.as_str(), c.step_name.as_str()),
        ("Fox - Kiss", "Kiss")
    );
    assert_eq!(c.force, 20);
    assert!(r.shop.sent().is_empty());
    let view = r.finish(id);
    assert_eq!(r.shop.sent(), std::slice::from_ref(&want));

    // The only step of a job is the whole job.
    r.shop.with(|s| s.sent.clear());
    let id = r.run(&view.entry_id, Some(0)).unwrap();
    assert_eq!(r.check(id).job, "Fox - Kiss");
    r.finish(id);
    assert_eq!(r.shop.sent(), [want]);

    // There is no third step.
    let jobs = r.jobs().jobs().len();
    assert!(r.run(&entry, Some(2)).is_err());
    assert_eq!(r.jobs().jobs().len(), jobs);
}

/// The colours are the ones of then, whatever the open document says now,
/// and no reason to ask what changed.
#[test]
fn a_repeat_names_the_colours_of_then() {
    let r = fox();
    let paint = |colours: [[u8; 3]; 2]| {
        let mut s = r.s();
        let steps = &mut s.doc_mut().document.job.steps;
        for (step, c) in steps.iter_mut().zip(colours) {
            step.material_colour = Some(c);
        }
    };
    let (red, blue) = ([0xD6, 0x28, 0x28], [0x25, 0x63, 0xC9]);
    paint([red, blue]);
    let first = r.send("Bench");
    let entry = r.finish(first).entry_id;
    let material = r.jobs().frozen(first).unwrap().steps[1].material.clone();
    paint([[0x00, 0xA0, 0x00]; 2]);

    let id = r.run(&entry, None).unwrap();
    let c = r.check(id);
    assert_eq!((c.material_colour, c.step_index), (Some(red), 0));
    assert!(c.changed_since.is_empty(), "{:?}", c.changed_since);
    r.jobs().start(id, Origin::User, false).unwrap();
    let state = r.until(
        "at the second check",
        id,
        |s| matches!(s, JobState::Waiting(c) if c.step_index == 1),
    );
    let JobState::Waiting(c) = state else {
        unreachable!()
    };
    assert_eq!(c.material_colour, Some(blue));
    assert!(c.changed_since.is_empty(), "{:?}", c.changed_since);
    let sheet = format!("The sheet is now {material} in blue.");
    assert!(c.hand_actions.contains(&sheet), "{:?}", c.hand_actions);
    r.finish(id);

    // The second step alone: nothing came before it.
    let id = r.run(&entry, Some(1)).unwrap();
    let c = r.check(id);
    assert_eq!((c.material_colour, c.step_index), (Some(blue), 0));
    assert!(c.changed_since.is_empty(), "{:?}", c.changed_since);
    let sheet = |l: &String| l.starts_with("Load ") || l.starts_with("The sheet");
    assert!(!c.hand_actions.iter().any(sheet), "{:?}", c.hand_actions);
    r.finish(id);
}

#[test]
fn a_file_job_writes_the_same_files_again() {
    let r = fox();
    r.shop.with(|s| s.write_files = true);
    let read = |files: &[std::path::PathBuf]| -> Vec<(String, Vec<u8>)> {
        files
            .iter()
            .filter(|f| !f.to_string_lossy().ends_with(".jsonl"))
            .map(|f| {
                let name = f.file_name().unwrap().to_string_lossy().into_owned();
                (name, std::fs::read(f).unwrap())
            })
            .collect()
    };
    let first = r.finish(r.send("File Output"));
    let was = read(&first.files);
    assert_eq!(was.len(), 4, "bytes and listing of two steps: {was:?}");
    let second = r.finish(r.run(&first.entry_id, None).unwrap());
    let is = read(&second.files);
    assert_eq!(read(&first.files), was, "the first files stay");
    for (a, b) in was.iter().zip(&is) {
        assert_eq!(a.1, b.1, "{} and {}", a.0, b.0);
        assert!(!a.0.contains("-2.") && b.0.contains("-2."), "{}", b.0);
    }
    assert_eq!(is.len(), was.len());
}

#[test]
fn an_export_runs_again_whole_only() {
    let r = fox();
    r.shop.with(|s| s.write_files = true);
    let first = r.finish(r.send("Cricut"));
    let entry = first.entry_id;
    for i in [0, 1] {
        assert_eq!(
            r.attempt(&entry, Some(i)),
            Try::Refused(EXPORT_IS_ONE_FILE.into())
        );
    }
    let second = r.finish(r.run(&entry, None).unwrap());
    let read = |f: &std::path::PathBuf| std::fs::read(f).unwrap();
    assert_eq!((first.files.len(), second.files.len()), (1, 1));
    assert_ne!(first.files, second.files);
    assert_eq!(read(&first.files[0]), read(&second.files[0]));

    // With one step, that step is the whole file.
    let r = Recent::new(bench());
    let entry = r.ran("Cricut");
    assert_eq!(r.attempt(&entry, Some(0)), Try::Ran);
}

#[test]
fn a_pen_job_runs_again_with_its_pen() {
    let mut b = bench();
    b.s.doc_mut().document.job.steps[0].tool = Tool::Pen;
    let r = Recent::new(b);
    let entry = r.ran("Bench");
    let id = r.run(&entry, None).unwrap();
    assert_eq!(r.check(id).tool, ToolLine::Pen { name: None });
    r.finish(id);
    let sent = r.shop.sent();
    assert_eq!(sent[0], sent[1]);
    let log = r.s().cut_log();
    assert_eq!(log.entries.last().unwrap().steps[0].tool, Tool::Pen);
}

#[test]
fn a_stopped_job_runs_again_from_its_first_step() {
    let r = fox();
    let id = r.send("Bench");
    let c = r.check(id);
    assert_eq!(c.step_index, 0);
    r.jobs().start(id, Origin::User, false).unwrap();
    r.until(
        "at step 2",
        id,
        |s| matches!(s, JobState::Waiting(c) if c.step_index == 1),
    );
    r.jobs().stop(id);
    r.until("over", id, |s| !s.is_active());
    let entry = r.jobs().get(id).unwrap().entry_id;
    assert_eq!(r.shop.sent().len(), 1);

    let id = r.run(&entry, None).unwrap();
    assert_eq!((r.check(id).step_index, r.check(id).step_count), (0, 2));
    r.finish(id);
    let job = r.jobs().frozen(id).unwrap();
    assert_eq!(r.shop.sent()[1..], bytes_of(&job));
}

#[test]
fn a_job_run_again_can_be_run_again() {
    let r = fox();
    let first = r.ran("Bench");
    let second = r.finish(r.run(&first, None).unwrap()).entry_id;
    let third = r.finish(r.run(&second, None).unwrap()).entry_id;
    let sent = r.shop.sent();
    assert_eq!(sent.len(), 6);
    assert_eq!(sent[..2], sent[4..]);
    let log = r.s().cut_log();
    assert_eq!(
        log.get(&third).unwrap().again_of.as_deref(),
        Some(second.as_str())
    );

    // Also after the preset changed: the bytes are still the first job's.
    r.preset(
        "Bench",
        "test-machine",
        "knife_compensation = { Firmware = { fc = 40 } }\n",
    );
    let fourth = r.finish(r.run(&third, None).unwrap()).entry_id;
    assert_eq!(r.attempt(&fourth, None), Try::Ran);
    assert_eq!(r.shop.sent()[..2], r.shop.sent()[8..]);
}

#[test]
fn the_gone_machine_says_so_and_queues_nothing() {
    let r = Recent::new(bench());
    let entry = r.ran("Bench");
    r.s().machines.list.retain(|m| m.name != "Bench");
    store(&r.s());
    assert_eq!(r.attempt(&entry, None), Try::Refused(MACHINE_GONE.into()));

    // Its preset is gone.
    let r = Recent::on("Bench", "test-machine", "");
    let entry = r.ran("Bench");
    std::fs::remove_file(r.config().join("plotters/mine.toml")).unwrap();
    r.s().profiles.reload().unwrap();
    assert_eq!(
        r.attempt(&entry, None),
        Try::Refused(PRESET_UNREADABLE.into())
    );
}

#[test]
fn a_gone_mat_is_named() {
    // Also on a plotter, whose send names the mat of the open project.
    each(&["Bench", "Cameo", "File Output"], |machine| {
        let r = Recent::new(bench());
        let entry = r.ran(machine);
        r.preset(
            machine,
            match *machine {
                "Bench" => "test-machine",
                "Cameo" => CAMEO,
                _ => "file-output-gpgl-cameo2",
            },
            "media = [{ id = \"mat-12x12\", hidden = true }]\n",
        );
        assert_eq!(r.attempt(&entry, None), Try::Refused(mat_gone("Mat 12x12")));
    });
}

#[test]
fn a_send_that_is_refused_is_refused_again() {
    let r = Recent::new(bench());
    let entry = r.ran("File Output");
    for m in &mut r.s().machines.list {
        m.save_to = Some(SaveTo::Ask);
    }
    store(&r.s());
    assert_eq!(
        r.attempt(&entry, None),
        Try::Refused(headless_asks("File Output"))
    );
}

#[test]
fn a_removed_job_is_refused() {
    let r = Recent::new(bench());
    let entry = r.ran("Bench");
    let file = std::fs::read(r.file(&entry)).unwrap();
    r.s()
        .remove_cut_entries(std::slice::from_ref(&entry))
        .unwrap();
    assert_eq!(
        r.attempt(&entry, None),
        Try::Refused(unusable(Unusable::Missing).into())
    );
    // The file is back, the entry is not.
    std::fs::write(r.file(&entry), &file).unwrap();
    assert_eq!(
        r.attempt(&entry, None),
        Try::Refused("That job was removed from the journal.".into())
    );

    // A file no entry belongs to.
    let mut e = unpack(&file);
    edit_json(&mut e, "head.json", |v| v["entry_id"] = json!("18c2f-99"));
    std::fs::write(r.file("18c2f-99"), pack(&e)).unwrap();
    assert_eq!(
        r.attempt("18c2f-99", None),
        Try::Refused("That job is not in the journal.".into())
    );
}

#[test]
fn a_file_that_cannot_be_read_says_why() {
    let r = Recent::new(bench());
    let entry = r.ran("Bench");
    std::fs::write(r.file(&entry), b"no zip").unwrap();
    assert_eq!(r.attempt(&entry, None), damaged());
    let head = br#"{"kind":"flatcraft-recent-job","format_version":99}"#;
    let newer = vec![("head.json".to_string(), head.to_vec())];
    std::fs::write(r.file(&entry), pack(&newer)).unwrap();
    assert_eq!(
        r.attempt(&entry, None),
        Try::Refused(unusable(Unusable::Newer).into())
    );
}

#[test]
fn bytes_past_the_mat_are_refused() {
    let mut bad = Vec::new();
    // The card and the preview say the same as the bytes in every case.
    // Mat 12x12: 6096 x 6604 units.
    let r = Recent::new(bench());
    let entry = r.ran("Bench");
    let to = |commands: &'static [&'static str], x: f64, y: f64| {
        edit(move |e| {
            add_at_the_end(e, commands);
            stretch(e, x, y);
        })
    };
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            ("feed", to(&["M6605,380", "D6605,400"], 20.0, 330.25)),
            ("carriage", to(&["M400,6077", "D400,6097"], 304.85, 20.0)),
        ],
    ));
    bad.extend(r.each_edit(
        &entry,
        &Try::Ran,
        &[(
            "the corner",
            to(&["M6604,6076", "D6604,6096"], 304.8, 330.2),
        )],
    ));

    // A plotter without a reported size: 1200 x 5000 mm at 40 units.
    let r = Recent::on("File Output", HPGL, "");
    r.s().doc_mut().document.job.start_at_origin = false;
    let entry = r.ran("File Output");
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            (
                "HPGL feed",
                to(
                    &["PU", "PA760,200001", "PD", "PA800,200001"],
                    20.0,
                    5000.025,
                ),
            ),
            (
                "HPGL carriage",
                to(&["PU", "PA47961,800", "PD", "PA48001,800"], 1200.025, 20.0),
            ),
        ],
    ));
    bad.extend(r.each_edit(
        &entry,
        &Try::Ran,
        &[(
            "the HPGL corner",
            to(
                &["PU", "PA47960,200000", "PD", "PA48000,200000"],
                1200.0,
                5000.0,
            ),
        )],
    ));

    // Whole then, but past the smaller mat of today.
    let mut b = bench();
    let id = import_svg(&mut b.s, "far", SQUARE);
    run(
        &mut b.s,
        "object.move",
        json!({ "ids": [id], "x_mm": 200, "y_mm": 200 }),
    );
    let r = Recent::new(b);
    let entry = r.ran("Bench");
    let past = || Try::Refused(past_the_mat("Mat 12x12"));
    for (what, w, h, want) in [
        ("long enough", 220.0, 220.0, Try::Ran),
        ("too short", 304.8, 219.0, past()),
        ("too narrow", 219.0, 330.2, past()),
    ] {
        r.preset(
            "Bench",
            "test-machine",
            &format!(
                "media = [{{ id = \"mat-12x12\", name = \"Mat 12x12\", kind = \"Mat\", width_mm = {w:?}, height_mm = {h:?}, grid = {{ origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = {w:?}, height_mm = {h:?} }} }}]\n"
            ),
        );
        let got = r.attempt(&entry, None);
        if got != want {
            bad.push(format!("{what}: {got:?}"));
        }
    }
    all_good(&bad);
}

#[test]
fn bytes_with_another_force_than_the_card_are_refused() {
    let mut bad = Vec::new();
    let mut b = bench();
    let step = &mut b.s.doc_mut().document.job.steps[0];
    step.speed = Some(5);
    step.force = Some(10);
    let r = Recent::new(b);
    let entry = r.ran("Bench");
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            ("force", set("FX", "FX33")),
            ("less force", set("FX", "FX9")),
            ("speed", set("!", "!6")),
            ("a lower speed first", set("!", "!4")),
            ("a later force", at_the_end(&["FX33"])),
            ("a later higher speed", at_the_end(&["!6"])),
            // Only a cut FlatCraft compensates has more than one speed. The
            // plotter's own compensation goes to the left edge at a `!`.
            ("a later lower speed", at_the_end(&["!4"])),
            ("the same speed again", at_the_end(&["!5"])),
            ("FC", set("FC", "FC30")),
            ("a later FC", at_the_end(&["FC30"])),
            ("no force", set("FX", "L0")),
            ("no speed", set("!", "L0")),
            ("no FC", set("FC", "L0")),
            ("work area", set("Z", "Z6605,6096")),
            ("the card's force", job_value("/steps/0/force", json!(9))),
            ("the card's speed", job_value("/steps/0/speed", json!(6))),
            ("the card's passes", job_value("/steps/0/passes", json!(9))),
            (
                "the summary's force",
                job_value("/steps/0/summary/force", json!(9)),
            ),
            (
                "the preset's FC",
                job_value("/profile/knife_compensation/Firmware/fc", json!(30)),
            ),
        ],
    ));

    // A pen has no FC, whatever the preset says.
    let mut b = bench();
    b.s.doc_mut().document.job.steps[0].tool = Tool::Pen;
    let r = Recent::new(b);
    let entry = r.ran("Bench");
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            ("a pen", set("FC", "FC18")),
            ("a later speed of a pen", at_the_end(&["!4"])),
        ],
    ));

    // HPGL begins with the speed of the preset, or has none.
    // Without corner speed the edits are the only other speeds in it.
    let speed = "protocol = { Hpgl = { variant = \"Plain\", speed = 20 } }\ncorner_speed = false\n";
    let r = Recent::on("File Output", HPGL, speed);
    let entry = r.ran("File Output");
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            ("VS", set("VS", "VS30")),
            (
                "no VS",
                edit(|e| {
                    commands(e, 0, |c| {
                        assert_eq!(c.remove(1), "VS20");
                    });
                }),
            ),
        ],
    ));
    let r = Recent::on("File Output", HPGL, "");
    let entry = r.ran("File Output");
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[(
            "a VS the preset had not",
            edit(|e| {
                commands(e, 0, |c| c.insert(1, "VS20".into()));
            }),
        )],
    ));

    // The mat code of the newer Cameos.
    let r = Recent::on("Cameo", "silhouette-cameo-4", "");
    let entry = r.ran("Cameo");
    bad.extend(r.each_edit(&entry, &damaged(), &[("the mat code", set("TG", "TG2"))]));
    all_good(&bad);
}

#[test]
fn bytes_outside_the_shown_box_are_refused() {
    let mut bad = Vec::new();
    // A square of 20 mm.
    let r = Recent::new(bench());
    let entry = r.ran("Bench");
    let b = r.s().cut_log().get(&entry).unwrap().steps[0]
        .bounds
        .unwrap();
    let units = |mm: f64| (mm * 20.0).round() as i64;
    let to = |x: f64, y: f64| {
        let command = format!("M{},{}", units(y), units(x));
        edit(move |e| add_at_the_end(e, &[&command]))
    };
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            ("right", to(b.x1 + 3.1, b.y1)),
            ("below", to(b.x1, b.y1 + 3.1)),
            ("far", to(250.0, 250.0)),
            (
                "left and above of a smaller box",
                edit(move |e| {
                    let x = b.x0 + 4.0;
                    let y = b.y0 + 4.0;
                    edit_json(e, "job.json", |v| {
                        v["steps"][0]["bounds"]["x0"] = json!(x);
                        v["steps"][0]["bounds"]["y0"] = json!(y);
                    });
                    edit_json(e, "steps/0.plan.json", |v| {
                        for t in v["cut"]["toolpaths"].as_array_mut().unwrap() {
                            for p in t["points"].as_array_mut().unwrap() {
                                for (i, low) in [x, y].into_iter().enumerate() {
                                    let low = (low * 1000.0).round();
                                    p[i] = json!(p[i].as_f64().unwrap().max(low) as i64);
                                }
                            }
                        }
                    });
                }),
            ),
            ("no box", job_value("/steps/0/bounds", json!(null))),
        ],
    ));
    bad.extend(r.each_edit(
        &entry,
        &Try::Ran,
        &[("within 3 mm", to(b.x1 + 2.9, b.y1 + 2.9))],
    ));

    // The preview draws the plan, the card its box: they are one.
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            (
                "the box alone",
                job_value("/steps/0/bounds/x1", json!(200.0)),
            ),
            (
                "the plan alone",
                edit(|e| {
                    edit_json(e, "steps/0.plan.json", |v| {
                        v["cut"]["toolpaths"][0]["points"][0] = json!([200_000, 200_000]);
                    });
                }),
            ),
            (
                "no plan",
                edit(|e| {
                    edit_json(e, "steps/0.plan.json", |v| {
                        v["cut"]["toolpaths"] = json!([]);
                    });
                }),
            ),
        ],
    ));

    // A blade offset of 1 mm may lead in from 9 mm away.
    let host = "knife_compensation = { Host = { offset_mm = 1.0, pivot_threshold_deg = 0.0 } }\n";
    let r = Recent::on("File Output", "file-output-gpgl-cameo2", host);
    let entry = r.ran("File Output");
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[("past a lead-in", to(b.x1 + 9.1, b.y1))],
    ));
    bad.extend(r.each_edit(&entry, &Try::Ran, &[("a lead-in", to(b.x1 + 8.9, b.y1))]));

    // A pen has no lead-in, whatever the preset says of the blade.
    let mut b = bench();
    b.s.doc_mut().document.job.steps[0].tool = Tool::Pen;
    let r = Recent::new(b);
    r.preset("File Output", "file-output-gpgl-cameo2", host);
    let entry = r.ran("File Output");
    let b = r.s().cut_log().get(&entry).unwrap().steps[0]
        .bounds
        .unwrap();
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[("beside a pen", to(b.x1 + 3.1, b.y1))],
    ));
    bad.extend(r.each_edit(&entry, &Try::Ran, &[("a pen", to(b.x1 + 2.9, b.y1))]));

    // On a roll that mirrors both axes, and writes them the other way.
    let mut s = bench();
    run(&mut s.s, "job.set_plotter", json!({ "id": JINKA }));
    run(&mut s.s, "job.set_media", json!({ "id": "roll" }));
    run(&mut s.s, "job.set_roll_width", json!({ "width_mm": 200 }));
    let r = Recent::new(s);
    r.preset("File Output", JINKA, "");
    let entry = r.ran("File Output");
    let far = edit(|e| {
        // The Jinka form ends in PU<feed>,0;PG; and CR LF.
        for (name, home, add) in [
            ("steps/0.bin", "PU", "PU100,100;PD110,110;"),
            (
                "steps/0.listing.json",
                "[\"PU",
                "[\"PU100,100\",\"x\"],[\"PD110,110\",\"x\"],",
            ),
        ] {
            let mut new = String::from_utf8(entry_of(e, name)).unwrap();
            new.insert_str(new.rfind(home).unwrap(), add);
            *kept::entry(e, name) = new.into_bytes();
        }
    });
    bad.extend(r.each_edit(&entry, &damaged(), &[("on a roll that mirrors", far)]));
    all_good(&bad);
}

/// Where each path of `c` starts, and the way home at last.
fn starts(c: &[String]) -> Vec<usize> {
    let up = |c: &str| c.starts_with('M') || c == "PU";
    let home = end_of(c);
    let mut at: Vec<usize> = (0..home).filter(|i| up(&c[*i])).collect();
    at.push(home);
    at
}

fn repeated<T: Clone>(all: &[T], n: usize) -> Vec<T> {
    std::iter::repeat_n(all, n).flatten().cloned().collect()
}

/// The whole cut `n` times, in the bytes and the listing alike.
fn cut_times(e: &mut Entries, n: usize) {
    commands(e, 0, |c| {
        let at = starts(c);
        let (first, home) = (at[0], at[at.len() - 1]);
        let more = repeated(&c[first..home], n - 1);
        c.splice(home..home, more);
    });
}

fn plan_times(e: &mut Entries, n: usize) {
    edit_json(e, "steps/0.plan.json", |v| {
        let paths = v["cut"]["toolpaths"].as_array_mut().unwrap();
        *paths = repeated(paths, n);
    });
}

fn card_times(e: &mut Entries, by: f64) {
    edit_json(e, "job.json", |v| {
        let cut = &mut v["steps"][0]["summary"]["cut_mm"];
        *cut = json!(cut.as_f64().unwrap() * by);
    });
}

#[test]
fn bytes_that_cut_more_or_less_than_the_plan_are_refused() {
    let host = |mm: f64| {
        format!(
            "knife_compensation = {{ Host = {{ offset_mm = {mm:?}, pivot_threshold_deg = 0.0 }} }}\n"
        )
    };
    let gpgl = "file-output-gpgl-cameo2";
    let none = "knife_compensation = \"None\"\n".to_string();
    let mut bad = Vec::new();
    for (name, from, rest, tool, material) in [
        ("firmware", gpgl, String::new(), Tool::Blade, None),
        ("no compensation", gpgl, none, Tool::Blade, None),
        ("a pen", gpgl, host(1.0), Tool::Pen, None),
        ("host 0.25", gpgl, host(0.25), Tool::Blade, None),
        ("host 1.0", gpgl, host(1.0), Tool::Blade, None),
        (
            "host 0.25, lifted corners",
            gpgl,
            host(0.25),
            Tool::Blade,
            Some("cardstock-heavy"),
        ),
        ("HPGL", HPGL, String::new(), Tool::Blade, None),
        ("HPGL, host 0.25", HPGL, host(0.25), Tool::Blade, None),
    ] {
        // Two paths that count: a square of 20 mm, and circles.
        let mut b = bench();
        let id = import_svg(&mut b.s, "circles", CIRCLES);
        run(
            &mut b.s,
            "object.move",
            json!({ "ids": [id], "x_mm": 60, "y_mm": 60 }),
        );
        let step = &mut b.s.doc_mut().document.job.steps[0];
        step.tool = tool;
        if let Some(m) = material {
            step.material_id = m.into();
        }
        let r = Recent::new(b);
        r.preset("File Output", from, &rest);
        let entry = r.ran("File Output");
        let cases = [
            ("the cut twice", edit(|e| cut_times(e, 2))),
            ("the cut five times", edit(|e| cut_times(e, 5))),
            (
                "one path twice",
                edit(|e| {
                    commands(e, 0, |c| {
                        let at = starts(c);
                        let path = c[at[0]..at[1]].to_vec();
                        c.splice(at[0]..at[0], path);
                    });
                }),
            ),
            (
                "half of the paths missing",
                edit(|e| {
                    commands(e, 0, |c| {
                        let at = starts(c);
                        c.drain(at[at.len() / 2]..at[at.len() - 1]);
                        // An end beyond what is left would be refused
                        // as soon as the file is read.
                        let end = end_of(c);
                        if c[end] != "H" {
                            c[end] = "PU0,0".into();
                        }
                    });
                }),
            ),
            (
                "the first path missing",
                edit(|e| {
                    commands(e, 0, |c| {
                        let at = starts(c);
                        c.drain(at[0]..at[1]);
                    });
                }),
            ),
            ("the card says twice", edit(|e| card_times(e, 2.0))),
            ("the card says half", edit(|e| card_times(e, 0.5))),
            ("the plan twice", edit(|e| plan_times(e, 2))),
            (
                "bytes and card twice",
                edit(|e| {
                    cut_times(e, 2);
                    card_times(e, 2.0);
                }),
            ),
            (
                "bytes and plan twice",
                edit(|e| {
                    cut_times(e, 2);
                    plan_times(e, 2);
                }),
            ),
            (
                "another pass in the plan than on the card",
                edit(|e| {
                    edit_json(e, "steps/0.plan.json", |v| {
                        v["cut"]["toolpaths"][0]["pass"] = json!(7);
                    });
                }),
            ),
            (
                "more passes on the card than in the plan",
                edit(|e| {
                    edit_json(e, "job.json", |v| {
                        let passes = v["steps"][0]["passes"].as_u64().unwrap() + 1;
                        v["steps"][0]["passes"] = json!(passes);
                        v["steps"][0]["summary"]["passes"] = json!(passes);
                    });
                }),
            ),
            (
                "laps the plan does not name",
                edit(|e| {
                    cut_times(e, 3);
                    card_times(e, 3.0);
                    edit_json(e, "steps/0.plan.json", |v| {
                        for t in v["cut"]["toolpaths"].as_array_mut().unwrap() {
                            let points = t["points"].as_array_mut().unwrap();
                            *points = repeated(points, 3);
                        }
                    });
                }),
            ),
        ];
        let got = r.each_edit(&entry, &damaged(), &cases);
        bad.extend(got.into_iter().map(|b| format!("{name}, {b}")));
    }

    // Shapes so small that the way in to them is as long as they are: the
    // card's length still is that of the bytes.
    for (name, from) in [("GPGL", gpgl), ("HPGL", HPGL)] {
        for mm in [0.25, 2.0] {
            let mut b = bench();
            small(&mut b.s);
            let r = Recent::new(b);
            r.preset("File Output", from, &host(mm));
            let entry = r.ran("File Output");
            let cases = [
                ("the cut twice", edit(|e| cut_times(e, 2))),
                (
                    "one path missing",
                    edit(|e| {
                        commands(e, 0, |c| {
                            let at = starts(c);
                            c.drain(at[5]..at[6]);
                        });
                    }),
                ),
            ];
            let got = r.each_edit(&entry, &damaged(), &cases);
            bad.extend(got.into_iter().map(|b| format!("small, {name} {mm}, {b}")));
        }
    }
    all_good(&bad);
}

/// Cuts the first draw of three points or more in three, with the speed
/// `inside` before its second point and `after` behind it. GPGL, or HPGL in
/// the plain form.
fn slower_inside(inside: &'static str, after: &'static str) -> Edit {
    edit(move |e| {
        commands(e, 0, |c| {
            let mut down = false;
            let at = c.iter().position(|c| {
                down = c == "PD" || (down && c != "PU");
                (c.starts_with('D') || (down && c.starts_with("PA"))) && c.matches(',').count() > 4
            });
            let at = at.expect("a draw of three points");
            let word = if c[at].starts_with('D') { "D" } else { "PA" };
            let numbers: Vec<&str> = c[at][word.len()..].split(',').collect();
            let draw = |numbers: &[&str]| format!("{word}{}", numbers.join(","));
            let new = [
                draw(&numbers[..2]),
                inside.into(),
                draw(&numbers[2..4]),
                after.into(),
                draw(&numbers[4..]),
            ];
            c.splice(at..=at, new);
        });
    })
}

/// The speed `speed` before the move to the last line. A draw of the whole
/// job is one line: its last points become a line of their own, which
/// adds no length.
fn slower_before_the_last(speed: &'static str) -> Edit {
    edit(move |e| {
        commands(e, 0, |c| {
            let at = c.iter().rposition(|c| c.starts_with('D')).unwrap();
            let numbers: Vec<&str> = c[at][1..].split(',').collect();
            assert!(numbers.len() > 2, "{numbers:?}");
            let (first, last) = numbers.split_at(numbers.len() - 2);
            let from = &first[first.len() - 2..];
            let new = [
                format!("D{}", first.join(",")),
                speed.into(),
                format!("M{}", from.join(",")),
                format!("D{}", last.join(",")),
            ];
            c.splice(at..=at, new);
        });
    })
}

/// Only FlatCraft's own compensation lets a speed change inside a line: with
/// the plotter's own the head goes to the left edge and back in the cut.
#[test]
fn a_speed_inside_a_line_needs_host_compensation() {
    let gpgl = "file-output-gpgl-cameo2";
    let none = "knife_compensation = \"None\"\n";
    let mut bad = Vec::new();
    for (name, rest, tool, want) in [
        ("host", HOST, Tool::Blade, Try::Ran),
        ("firmware", "", Tool::Blade, damaged()),
        ("no compensation", none, Tool::Blade, damaged()),
        ("a pen", HOST, Tool::Pen, damaged()),
    ] {
        let mut b = bench();
        let step = &mut b.s.doc_mut().document.job.steps[0];
        (step.tool, step.speed) = (tool, Some(5));
        let r = Recent::new(b);
        r.preset("File Output", gpgl, rest);
        let entry = r.ran("File Output");
        let cases = [
            ("slower and back", slower_inside("!2", "!5")),
            ("slower to the end", slower_inside("!2", "!2")),
            // The machine does not look at the value.
            ("the same speed", slower_inside("!5", "!5")),
            (
                "before the first draw",
                edit(|e| {
                    commands(e, 0, |c| {
                        let at = starts(c)[0];
                        c.insert(at + 1, "!2".into());
                    });
                }),
            ),
        ];
        let got = r.each_edit(&entry, &want, &cases);
        bad.extend(got.into_iter().map(|b| format!("{name}, {b}")));
        let between = [
            ("slower between lines", slower_before_the_last("!2")),
            ("the same between lines", slower_before_the_last("!5")),
        ];
        let got = r.each_edit(&entry, &want, &between);
        bad.extend(got.into_iter().map(|b| format!("{name}, {b}")));
        let faster = [
            ("faster", slower_inside("!6", "!5")),
            ("faster after", slower_inside("!2", "!6")),
        ];
        let got = r.each_edit(&entry, &damaged(), &faster);
        bad.extend(got.into_iter().map(|b| format!("{name}, {b}")));
    }
    all_good(&bad);
}

#[test]
fn an_hpgl_job_may_slow_down() {
    // The job itself has one speed here, so the edits are the only others.
    let speed = "protocol = { Hpgl = { variant = \"Plain\", speed = 20 } }\ncorner_speed = false\n";
    let mut bad = Vec::new();
    let r = Recent::on("File Output", HPGL, speed);
    let entry = r.ran("File Output");
    let slow = || {
        [
            ("slower and back", slower_inside("VS4", "VS20")),
            ("slower to the end", slower_inside("VS4", "VS3")),
            (
                // As FlatCraft writes it: the set speed again before the end.
                "slower to the end, and back after it",
                edit(|e| {
                    slower_inside("VS4", "VS3")(e);
                    commands(e, 0, |c| {
                        let end = end_of(c);
                        c.insert(end, "VS20".into());
                    });
                }),
            ),
        ]
    };
    bad.extend(r.each_edit(&entry, &Try::Ran, &slow()));
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            ("slower from the start", set("VS", "VS4")),
            ("faster from the start", set("VS", "VS21")),
        ],
    ));
    // The safety check of the bytes sees these already.
    let good = std::fs::read(r.file(&entry)).unwrap();
    for (what, change) in [
        ("faster inside", slower_inside("VS21", "VS20")),
        ("faster later", slower_inside("VS4", "VS21")),
        (
            "slower first, then the speed of the preset",
            edit(|e| {
                set("VS", "VS4")(e);
                slower_inside("VS4", "VS20")(e);
            }),
        ),
    ] {
        let mut e = unpack(&good);
        change(&mut e);
        rehash(&mut e);
        std::fs::write(r.file(&entry), pack(&e)).unwrap();
        let got = r.attempt(&entry, None);
        if got != damaged() {
            bad.push(format!("{what}: {got:?}"));
        }
    }

    // Without FlatCraft's compensation no job slows down.
    let none = format!("{speed}knife_compensation = \"None\"\n");
    let r = Recent::on("File Output", HPGL, &none);
    let entry = r.ran("File Output");
    bad.extend(r.each_edit(&entry, &damaged(), &slow()));

    // A preset without a speed sends none: that of the panel is not known.
    let r = Recent::on("File Output", HPGL, "");
    let entry = r.ran("File Output");
    let all = edit(|e| {
        commands(e, 0, |c| c.insert(1, "VS20".into()));
        slower_inside("VS4", "VS20")(e);
    });
    bad.extend(r.each_edit(&entry, &damaged(), &[("no speed in the preset", all)]));
    all_good(&bad);
}

type Mm = (f64, f64);

/// How a preset puts a point of the mat into device units.
#[derive(Clone, Copy)]
struct Units {
    per_mm: f64,
    /// Where x counts back from, in units.
    mirror_x: Option<f64>,
}

const GPGL_UNITS: Units = Units {
    per_mm: 20.0,
    mirror_x: None,
};

const HPGL_UNITS: Units = Units {
    per_mm: 40.0,
    mirror_x: None,
};

impl Units {
    fn of(self, (x, y): Mm) -> (f64, f64) {
        let x = x * self.per_mm;
        let x = self.mirror_x.map_or(x, |far| far - x);
        (x.round(), (y * self.per_mm).round())
    }

    /// The commands of a cut along `line`.
    fn cut(self, line: &[Mm]) -> Vec<String> {
        let hpgl = self.per_mm == 40.0;
        let mut out = Vec::new();
        for (i, (x, y)) in line.iter().map(|p| self.of(*p)).enumerate() {
            match (hpgl, i) {
                (false, 0) => out.push(format!("M{y},{x}")),
                (false, _) => out.push(format!("D{y},{x}")),
                (true, 0) => out.extend(["PU".into(), format!("PA{x},{y}"), "PD".into()]),
                (true, _) => out.push(format!("PA{x},{y}")),
            }
        }
        out
    }

    /// How long the bytes of `line` are.
    fn mm(self, line: &[Mm]) -> f64 {
        let far = |w: &[Mm]| {
            let (a, b) = (self.of(w[0]), self.of(w[1]));
            (a.0 - b.0).hypot(a.1 - b.1) / self.per_mm
        };
        line.windows(2).map(far).sum()
    }
}

fn bytes_first(e: &mut Entries, u: Units, line: &[Mm]) {
    commands(e, 0, |c| {
        let at = starts(c)[0];
        c.splice(at..at, u.cut(line));
    });
}

fn plan_first(e: &mut Entries, line: &[Mm]) {
    edit_json(e, "steps/0.plan.json", |v| {
        let paths = v["cut"]["toolpaths"].as_array_mut().unwrap();
        let um = |mm: f64| (mm * 1000.0).round() as i64;
        let mut cut = paths[0].clone();
        cut["kind"] = json!("alignment");
        cut["closed"] = json!(false);
        cut["laps"] = json!(1);
        cut["pass"] = json!(1);
        cut["lap_range"] = json!([0, line.len()]);
        cut["points"] = line.iter().map(|(x, y)| json!([um(*x), um(*y)])).collect();
        paths.insert(0, cut);
    });
}

fn card_more(e: &mut Entries, mm: f64) {
    edit_json(e, "job.json", |v| {
        let cut = &mut v["steps"][0]["summary"]["cut_mm"];
        *cut = json!(cut.as_f64().unwrap() + mm);
    });
}

/// The job begins with an alignment cut along `line`: its bytes, its plan
/// and its card say so.
fn turns_first(u: Units, line: &'static [Mm]) -> Edit {
    edit(move |e| turn_first(e, u, line))
}

fn turn_first(e: &mut Entries, u: Units, line: &[Mm]) {
    bytes_first(e, u, line);
    plan_first(e, line);
    card_more(e, u.mm(line));
}

/// Leaves no room for an alignment cut: a hidden frame round the sheet, which
/// may be cut already.
fn no_alignment(s: &mut Session) {
    // Where Layout has it, also on a roll: at the origin there is room
    // between the frame and the edge.
    s.doc_mut().document.job.start_at_origin = false;
    let frame = r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300"><path d="M0 0H300V300H0Z"/></svg>"#;
    let id = import_svg(s, "frame", frame);
    let id = flatcraft_core::document::ObjectId(id);
    s.doc_mut().document.get_mut(id).unwrap().visible = false;
}

/// A square from 40 to 60 mm both ways, cut from its corner at 40, 40 on
/// `from` with `rest`, without an alignment cut. A mirrored x cuts it from
/// 60, 60.
fn square_at_40(from: &str, rest: &str, tool: Tool) -> (Recent, String) {
    let mut b = bench();
    no_alignment(&mut b.s);
    let id = b.s.doc().document.objects[0].id;
    run(
        &mut b.s,
        "object.move",
        json!({ "ids": [id], "x_mm": 40, "y_mm": 40 }),
    );
    b.s.doc_mut().document.job.steps[0].tool = tool;
    let r = Recent::new(b);
    r.preset("File Output", from, rest);
    let entry = r.ran("File Output");
    let mut e = unpack(&std::fs::read(r.file(&entry)).unwrap());
    edit_json(&mut e, "steps/0.plan.json", |v| {
        let path = &v["cut"]["toolpaths"][0]["points"];
        let [from, to] = if rest.contains("mirror_x = true") {
            [60_000, 40_000]
        } else {
            [40_000, 60_000]
        };
        assert_eq!(path[0], json!([from, from]));
        assert_eq!(path[2], json!([to, to]));
    });
    (r, entry)
}

/// A file without a blade offset is one of an old build, and 0.25 its old
/// default: it would be read as 0.45.
const HOST: &str = "knife_compensation = { Host = { offset_mm = 0.25, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.25\n";

/// 15 mm left of [`square_at_40`].
const BESIDE: &[Mm] = &[(21.0, 40.0), (25.0, 40.0)];

/// The same end, with an arc before it: 3 mm long.
const CURVED: &[Mm] = &[
    (23.9, 38.7),
    (23.4, 39.1),
    (23.4, 39.6),
    (23.8, 40.0),
    (25.0, 40.0),
];

#[test]
fn an_alignment_cut_beside_the_design_is_in_the_box() {
    let gpgl = "file-output-gpgl-cameo2";
    let mirrored = format!("{HOST}axis = {{ mirror_x = true, mirror_y = false }}\n");
    let mirrored_units = Units {
        mirror_x: Some(6096.0),
        ..GPGL_UNITS
    };
    let mut bad = Vec::new();
    for (name, from, rest, u) in [
        ("GPGL", gpgl, HOST, GPGL_UNITS),
        ("HPGL", HPGL, HOST, HPGL_UNITS),
        ("mirrored", gpgl, &*mirrored, mirrored_units),
    ] {
        let (r, entry) = square_at_40(from, rest, Tool::Blade);
        // Turned with the square when that starts at the other corner.
        let turned = move |line: &[Mm]| -> Vec<Mm> {
            let at = |v: f64| u.mirror_x.map_or(v, |_| 100.0 - v);
            line.iter().map(|p| (at(p.0), at(p.1))).collect()
        };
        let turns_first = |u: Units, line: &[Mm]| {
            let line = turned(line);
            edit(move |e| turn_first(e, u, &line))
        };
        let got = r.each_edit(
            &entry,
            &Try::Ran,
            &[
                ("15 mm away", turns_first(u, BESIDE)),
                ("20 mm away", turns_first(u, &[(16.0, 40.0), (20.0, 40.0)])),
                ("close", turns_first(u, &[(40.0, 38.7), (44.0, 38.7)])),
                (
                    "between the units",
                    turns_first(u, &[(22.172, 37.172), (25.0, 40.0)]),
                ),
                (
                    "slower after it",
                    edit(move |e| {
                        turn_first(e, u, &turned(&[(48.0, 38.5), (52.0, 38.5)]));
                        if u.per_mm == 20.0 {
                            commands(e, 0, |c| {
                                let at = starts(c)[1];
                                c.insert(at, "!2".into());
                            });
                        }
                    }),
                ),
            ],
        );
        bad.extend(got.into_iter().map(|b| format!("{name}, {b}")));
    }
    all_good(&bad);
}

/// Only the alignment cut itself may be out there, no other byte.
#[test]
fn bytes_beyond_the_alignment_cut_are_refused() {
    let gpgl = "file-output-gpgl-cameo2";
    let mut bad = Vec::new();
    for (name, from, u) in [("GPGL", gpgl, GPGL_UNITS), ("HPGL", HPGL, HPGL_UNITS)] {
        let (r, entry) = square_at_40(from, HOST, Tool::Blade);
        // The plan has the cut of `BESIDE`, the bytes and the card another.
        let bytes = |line: &'static [Mm]| {
            edit(move |e| {
                bytes_first(e, u, line);
                plan_first(e, BESIDE);
                card_more(e, u.mm(line));
            })
        };
        // The right cut, and another line or move before the way home.
        let also = |line: &'static [Mm]| {
            edit(move |e| {
                turn_first(e, u, BESIDE);
                let more: Vec<String> = u.cut(line);
                let more: Vec<&str> = more.iter().map(String::as_str).collect();
                add_at_the_end(e, &more);
                card_more(e, u.mm(line));
            })
        };
        let got = r.each_edit(
            &entry,
            &damaged(),
            &[
                ("starts farther out", bytes(&[(20.9, 40.0), (25.0, 40.0)])),
                ("ends elsewhere", bytes(&[(21.0, 40.0), (25.0, 40.1)])),
                ("the other way round", bytes(&[(25.0, 40.0), (21.0, 40.0)])),
                (
                    "there and back",
                    bytes(&[(21.0, 40.0), (25.0, 40.0), (21.0, 40.0)]),
                ),
                (
                    "goes on",
                    bytes(&[(21.0, 40.0), (25.0, 40.0), (25.0, 40.5)]),
                ),
                ("a line farther out", also(&[(20.0, 40.0), (20.5, 40.0)])),
                // Inside the box round both, but it belongs to neither.
                ("a line in between", also(&[(30.0, 40.0), (30.5, 40.0)])),
                ("on the cut again", also(&[(21.0, 40.0), (21.5, 40.0)])),
                (
                    "at the end and not first",
                    edit(move |e| {
                        plan_first(e, BESIDE);
                        add_at_the_end(e, &u.cut(BESIDE).iter().map(|c| &**c).collect::<Vec<_>>());
                        card_more(e, 4.0);
                    }),
                ),
            ],
        );
        bad.extend(got.into_iter().map(|b| format!("{name}, {b}")));
    }
    // A move that draws nothing. HPGL has none.
    let (r, entry) = square_at_40(gpgl, HOST, Tool::Blade);
    let moves = |at: fn(&[usize]) -> usize| {
        edit(move |e| {
            turn_first(e, GPGL_UNITS, BESIDE);
            commands(e, 0, |c| {
                let at = at(&starts(c));
                c.insert(at, "M800,600".into());
            });
        })
    };
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            ("a move before the cut", moves(|s| s[0])),
            ("a move after the cut", moves(|s| s[1])),
        ],
    ));
    all_good(&bad);
}

#[test]
fn an_alignment_cut_counts_for_the_drawn_length() {
    let gpgl = "file-output-gpgl-cameo2";
    let mut bad = Vec::new();
    for (name, from, u) in [("GPGL", gpgl, GPGL_UNITS), ("HPGL", HPGL, HPGL_UNITS)] {
        let (r, entry) = square_at_40(from, HOST, Tool::Blade);
        let mut check = |want, cases: &[(&str, Edit)]| {
            let got = r.each_edit(&entry, &want, cases);
            bad.extend(got.into_iter().map(|b| format!("{name}, {b}")));
        };
        check(
            Try::Ran,
            &[
                ("in all parts, as up to 0.4.0", turns_first(u, BESIDE)),
                ("in all parts, with an arc", turns_first(u, CURVED)),
            ],
        );
        check(
            damaged(),
            &[
                (
                    "not on the card",
                    edit(move |e| {
                        bytes_first(e, u, BESIDE);
                        plan_first(e, BESIDE);
                    }),
                ),
                (
                    "not in the plan",
                    edit(move |e| {
                        bytes_first(e, u, BESIDE);
                        card_more(e, 4.0);
                    }),
                ),
                (
                    "not in the bytes",
                    edit(|e| {
                        plan_first(e, BESIDE);
                        card_more(e, 4.0);
                    }),
                ),
                (
                    "twice on the card",
                    edit(move |e| {
                        turn_first(e, u, BESIDE);
                        card_more(e, 4.0);
                    }),
                ),
            ],
        );
    }
    all_good(&bad);
}

/// All parts of the file agree, but FlatCraft makes no such alignment cut.
#[test]
fn an_alignment_cut_that_is_none_is_refused() {
    let gpgl = "file-output-gpgl-cameo2";
    let u = GPGL_UNITS;
    let mut bad = Vec::new();
    let (r, entry) = square_at_40(gpgl, HOST, Tool::Blade);
    let value = |key: &'static str, to: serde_json::Value| {
        edit(move |e| {
            turn_first(e, u, BESIDE);
            edit_json(e, "steps/0.plan.json", |v| {
                v["cut"]["toolpaths"][0][key] = to.clone();
            });
        })
    };
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            (
                "through the edge",
                turns_first(u, &[(38.0, 45.0), (42.0, 45.0)]),
            ),
            (
                "along the edge",
                turns_first(u, &[(40.0, 42.0), (40.0, 46.0)]),
            ),
            // 1 mm and the blade offset must stay free.
            (
                "1.2 mm beside it",
                turns_first(u, &[(40.0, 38.8), (44.0, 38.8)]),
            ),
            (
                "ends 1.2 mm from it",
                turns_first(u, &[(34.8, 41.0), (38.8, 41.0)]),
            ),
            ("far away", turns_first(u, &[(15.0, 40.0), (19.0, 40.0)])),
            (
                "very far away",
                turns_first(u, &[(200.0, 200.0), (204.0, 200.0)]),
            ),
            ("too long", turns_first(u, &[(20.9, 40.0), (25.0, 40.0)])),
            (
                "much too long",
                turns_first(u, &[(5.0, 40.0), (25.0, 40.0)]),
            ),
            ("no length", turns_first(u, &[(25.0, 40.0), (25.0, 40.0)])),
            // The bytes are one good cut, and only the plan has a point more.
            (
                "a point in the middle",
                edit(move |e| {
                    bytes_first(e, u, BESIDE);
                    plan_first(e, &[(21.0, 40.0), (23.0, 40.0), (25.0, 40.0)]);
                    card_more(e, u.mm(BESIDE));
                }),
            ),
            (
                "a corner in it",
                turns_first(u, &[(23.0, 38.0), (25.0, 38.0), (25.0, 40.0)]),
            ),
            // An arc cut is 3.3 mm long for this blade.
            (
                "an arc that is too long",
                turns_first(u, &[(23.4, 38.5), (23.0, 39.2), (23.4, 40.0), (25.4, 40.0)]),
            ),
            (
                "an arc through the edge",
                turns_first(u, &[(40.5, 44.2), (39.8, 44.6), (39.0, 45.0), (38.0, 45.0)]),
            ),
            // Both ends agree, and the way between them does not.
            (
                "straight in the bytes, an arc in the plan",
                edit(move |e| {
                    bytes_first(e, u, &[CURVED[0], CURVED[4]]);
                    plan_first(e, CURVED);
                    card_more(e, u.mm(&[CURVED[0], CURVED[4]]));
                }),
            ),
            (
                "an arc in the bytes, straight in the plan",
                edit(move |e| {
                    bytes_first(e, u, CURVED);
                    plan_first(e, &[CURVED[0], CURVED[4]]);
                    card_more(e, u.mm(CURVED));
                }),
            ),
            (
                "two of them",
                edit(move |e| {
                    turn_first(e, u, BESIDE);
                    turn_first(e, u, &[(21.0, 42.0), (25.0, 42.0)]);
                }),
            ),
            (
                "not the first path",
                edit(move |e| {
                    turn_first(e, u, BESIDE);
                    edit_json(e, "steps/0.plan.json", |v| {
                        v["cut"]["toolpaths"].as_array_mut().unwrap().reverse();
                    });
                }),
            ),
            ("closed", value("closed", json!(true))),
            ("the second pass", value("pass", json!(2))),
            ("two laps", value("laps", json!(2))),
        ],
    ));

    // Only FlatCraft's own compensation turns the blade first.
    for (name, from, rest, tool, u) in [
        ("a pen", gpgl, HOST, Tool::Pen, GPGL_UNITS),
        ("firmware", gpgl, "", Tool::Blade, GPGL_UNITS),
        (
            "no compensation",
            HPGL,
            "knife_compensation = \"None\"\n",
            Tool::Blade,
            HPGL_UNITS,
        ),
    ] {
        let (r, entry) = square_at_40(from, rest, tool);
        // 1.5 mm beside the design, so its box would allow it.
        let near: &[Mm] = &[(40.0, 38.5), (44.0, 38.5)];
        bad.extend(r.each_edit(&entry, &damaged(), &[(name, turns_first(u, near))]));
    }
    all_good(&bad);
}

/// The plans of the other steps are in the file: the cut keeps clear of those
/// on its sheet.
#[test]
fn an_alignment_cut_on_a_line_of_another_step_is_refused() {
    let mut bad = Vec::new();
    let (red, blue) = (Some([0xD6, 0x28, 0x28]), Some([0x25, 0x63, 0xC9]));
    for (mat_out, material, colours, want) in [
        (false, false, [None, None], damaged()),
        (true, false, [None, None], damaged()),
        (false, true, [None, None], damaged()),
        (false, false, [red, blue], damaged()),
        (true, false, [red, red], damaged()),
        (true, false, [None, blue], damaged()),
        // Only then the other step surely has a sheet of its own.
        (true, true, [None, None], Try::Ran),
        (true, false, [red, blue], Try::Ran),
    ] {
        let mut b = bench();
        no_alignment(&mut b.s);
        b.add_step(true);
        let ids: Vec<u64> = b.s.doc().document.objects.iter().map(|o| o.id.0).collect();
        // The edge of the second one runs through `BESIDE`.
        for (id, x) in [(ids[0], 40), (ids[2], 10)] {
            run(
                &mut b.s,
                "object.move",
                json!({ "ids": [id], "x_mm": x, "y_mm": 40 }),
            );
        }
        let steps = &mut b.s.doc_mut().document.job.steps;
        steps[0].mat_stays_loaded = !mat_out;
        for (step, colour) in steps.iter_mut().zip(colours) {
            step.material_colour = colour;
        }
        if material {
            steps[1].material_id = "cardstock-heavy".into();
        }
        let r = Recent::new(b);
        r.preset("File Output", "file-output-gpgl-cameo2", HOST);
        let entry = r.ran("File Output");
        let got = r.each_edit(
            &entry,
            &want,
            &[("on the other step", turns_first(GPGL_UNITS, BESIDE))],
        );
        bad.extend(
            got.into_iter()
                .map(|b| format!("mat out {mat_out}, material {material}, {colours:?}: {b}")),
        );
    }
    all_good(&bad);
}

/// Three colours over each other, split, each cut out of a sheet of its own:
/// the plan, the start check and the check of the stored job agree about it.
/// While the mat stays in they lie on one sheet, and the shapes inside the
/// big one find no spot.
#[test]
fn a_split_design_turns_the_blade_on_every_sheet() {
    use flatcraft_engine::jobs::check::{hand_actions, setup_after};
    use flatcraft_path::ToolpathKind::Alignment;
    use kurbo::Rect;
    const D: f64 = 0.45;
    let shapes = [
        Rect::new(20.0, 20.0, 120.0, 120.0),
        Rect::new(60.0, 60.0, 80.0, 80.0),
        Rect::new(100.0, 60.0, 110.0, 80.0),
    ];
    let mut body = String::new();
    for (r, fill) in shapes.iter().zip(["FFFF00", "FF0000", "0000FF"]) {
        let (x0, y0, x1, y1) = (r.x0, r.y0, r.x1, r.y1);
        body += &format!(r##"<path d="M{x0} {y0}H{x1}V{y1}H{x0}Z" fill="#{fill}"/>"##);
    }
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300">{body}</svg>"#
    );
    let host = HOST.replace("0.25", "0.45");
    for from in ["file-output-gpgl-cameo2", HPGL] {
        for mat_out in [true, false] {
            let what = format!("{from}, mat out {mat_out}");
            let mut b = bench();
            let square = b.s.doc().document.objects[0].id;
            run(&mut b.s, "object.delete", json!({ "ids": [square] }));
            let id = import_svg(&mut b.s, "logo", &svg);
            run(&mut b.s, "object.split_by_colour", json!({ "ids": [id] }));
            let steps = &mut b.s.doc_mut().document.job.steps;
            assert_eq!(steps.len(), 3);
            // At the origin of a roll there is a spot before the job.
            b.s.doc_mut().document.job.start_at_origin = false;
            let steps = &mut b.s.doc_mut().document.job.steps;
            assert!(!steps[0].mat_stays_loaded && !steps[1].mat_stays_loaded);
            for step in steps.iter_mut() {
                step.mat_stays_loaded = !mat_out;
            }
            let r = Recent::new(b);
            r.preset("File Output", from, &host);
            let first = r.send("File Output");
            let entry = r.finish(first).entry_id;
            let job = r.jobs().frozen(first).unwrap();
            for (i, step) in job.steps.iter().enumerate() {
                let (paths, _) = step.toolpaths().unwrap();
                let cut = paths.iter().find(|t| t.kind == Alignment);
                assert_eq!(cut.is_some(), mat_out || i == 0, "{what}, step {i}");
                let Some(cut) = cut else { continue };
                // Out of every piece on its sheet: its own, or all three.
                let on_sheet = if mat_out { &shapes[i..=i] } else { &shapes[..] };
                for k in 0..=80 {
                    let p = cut.points[0].lerp(cut.points[1], f64::from(k) / 80.0);
                    for piece in on_sheet {
                        let x = (piece.x0 - p.x).max(p.x - piece.x1).max(0.0);
                        let y = (piece.y0 - p.y).max(p.y - piece.y1).max(0.0);
                        assert!(x.hypot(y) >= 1.0 + D, "{what}, step {i}: {p:?}");
                    }
                    // The small ones are cut where the big one is on its own
                    // sheet: that one does not count for them.
                    assert!(i == 0 || shapes[0].contains(p), "{what}, step {i}: {p:?}");
                }
            }
            let asked = hand_actions(&setup_after(&job, 0), &job, 1);
            let line = if mat_out {
                format!(
                    "Load {0} in red instead of {0} in yellow.",
                    job.steps[1].material
                )
            } else {
                format!("The sheet is now {} in red.", job.steps[1].material)
            };
            assert_eq!(asked[0], line, "{what}");
            // Run it again, whole and one step alone.
            let sent = r.shop.sent();
            assert_eq!(sent.len(), 3, "{what}");
            for (only, want) in [(None, &sent[..]), (Some(1), &sent[1..2])] {
                r.shop.with(|s| s.sent.clear());
                let id = r
                    .run(&entry, only)
                    .unwrap_or_else(|e| panic!("{what}: {e}"));
                r.finish(id);
                assert_eq!(r.shop.sent(), want, "{what}, {only:?}");
            }
        }
    }
}

/// The check knows the rules of the planner: every spot it picks passes.
#[test]
fn every_spot_the_planner_picks_is_sound() {
    use flatcraft_path::align::place;
    use flatcraft_path::containment::{KeepMode, KeptMaterial};
    use flatcraft_path::{HostSettings, PathRef, Toolpath};
    use kurbo::{Point, Rect, Vec2};

    let mut bad = Vec::new();
    let mut found = 0;
    for (from, u) in [("file-output-gpgl-cameo2", GPGL_UNITS), (HPGL, HPGL_UNITS)] {
        for mm in [0.1, 0.25, 0.45, 1.0, 2.0] {
            for (what, make) in [
                ("mixed", mixed as fn(&mut Session)),
                ("small", small),
                ("the square", |_| {}),
            ] {
                let mut b = bench();
                make(&mut b.s);
                no_alignment(&mut b.s);
                let r = Recent::new(b);
                r.preset(
                    "File Output",
                    from,
                    &HOST.replace("0.25", &format!("{mm:?}")),
                );
                let entry = r.ran("File Output");
                let mut e = unpack(&std::fs::read(r.file(&entry)).unwrap());
                let mut paths = Vec::new();
                edit_json(&mut e, "steps/0.plan.json", |v| {
                    for t in v["cut"]["toolpaths"].as_array().unwrap() {
                        let points: Vec<[f64; 2]> =
                            serde_json::from_value(t["points"].clone()).unwrap();
                        let points = points.iter().map(|[x, y]| Point::new(x / 1e3, y / 1e3));
                        let source = PathRef {
                            object: flatcraft_core::document::ObjectId(1),
                            path_index: 0,
                        };
                        let closed = t["closed"] == true;
                        paths.push(Toolpath::new(points.collect(), closed, source));
                    }
                });
                let area = Rect::new(0.0, 0.0, 304.8, 304.8);
                let kept = KeptMaterial::from_toolpaths(&paths, |_| KeepMode::Pieces, area);
                let host = HostSettings::new(mm, 0.0);
                let ahead = Vec2::new(1.0, 0.0);
                let Some(s) = place(&paths, &kept, &[], area, &host, ahead) else {
                    continue;
                };
                found += 1;
                let end = s.start + s.length_mm * s.direction;
                let line = [(s.start.x, s.start.y), (end.x, end.y)];
                let change = edit(move |e| turn_first(e, u, &line));
                let got = r.each_edit(&entry, &Try::Ran, &[(what, change)]);
                bad.extend(got.into_iter().map(|b| format!("{from} {mm}, {b}")));
            }
        }
    }
    assert!(found >= 20, "only {found} spots");
    all_good(&bad);
}

#[test]
fn a_file_that_differs_from_its_log_entry_is_refused() {
    type Change = fn(&mut serde_json::Value);
    let mut b = bench();
    b.add_step(true);
    b.s.doc_mut().document.job.steps[0].blade_setting = None;
    let r = Recent::new(b);
    let entry = r.ran("Bench");
    let depth = r.s().cut_log().get(&entry).unwrap().steps[0].blade_depth;
    assert!(depth.is_some(), "the case below needs one");
    let other: [(&str, Change); 8] = [
        ("mat", |v| v["mat_id"] = json!("mat-12x24")),
        ("material", |v| {
            v["steps"][1]["material_id"] = json!("cardstock-heavy");
        }),
        ("blade depth", |v| v["steps"][0]["blade_depth"] = json!(9)),
        ("box", |v| v["steps"][1]["bounds"]["x1"] = json!(99.0)),
        ("cut length", |v| v["size"]["cut_mm"] = json!(1.0)),
        ("cut length of a step", |v| {
            v["steps"][0]["cut_mm"] = json!(1.0);
        }),
        ("a little less", |v| {
            let mm = v["size"]["cut_mm"].as_f64().unwrap();
            v["size"]["cut_mm"] = json!(mm - 0.1);
        }),
        ("force", |v| v["steps"][0]["force"] = json!(33)),
    ];
    let less: [(&str, Change); 5] = [
        ("nothing", |_| {}),
        ("no cut length of the steps", |v| {
            for s in v["steps"].as_array_mut().unwrap() {
                s.as_object_mut().unwrap().remove("cut_mm");
            }
        }),
        ("no box", |v| {
            for s in v["steps"].as_array_mut().unwrap() {
                s.as_object_mut().unwrap().remove("bounds");
            }
        }),
        ("no blade depth", |v| {
            for s in v["steps"].as_array_mut().unwrap() {
                s.as_object_mut().unwrap().remove("blade_depth");
            }
        }),
        ("no colour", |v| {
            for s in v["steps"].as_array_mut().unwrap() {
                s.as_object_mut().unwrap().remove("material_colour");
            }
        }),
    ];
    let mut bad = Vec::new();
    for (cases, want) in [(&other[..], damaged()), (&less[..], Try::Ran)] {
        for (what, change) in cases {
            let log = r.log_line(&entry, change);
            let got = r.attempt(&entry, None);
            r.put_log(&log);
            if got != want {
                bad.push(format!("{what}: {got:?}"));
            }
        }
    }
    all_good(&bad);
}

#[test]
fn the_design_a_repeat_names_is_the_one_of_the_log() {
    let r = fox();
    let entry = r.ran("Bench");
    let file = r.file(&entry);
    let mut e = unpack(&std::fs::read(&file).unwrap());
    edit_json(&mut e, "job.json", |v| {
        assert_eq!(v["document"], "Fox");
        assert_eq!(v["path"], "/designs/Fox.flatcraft");
        v["document"] = json!("Hound");
        v["path"] = json!("/elsewhere/Hound.flatcraft");
    });
    std::fs::write(&file, pack(&e)).unwrap();
    let new = r.finish(r.run(&entry, None).unwrap()).entry_id;
    let log = r.s().cut_log();
    let new = log.get(&new).unwrap();
    assert_eq!(new.document, "Fox");
    assert_eq!(
        new.path.as_deref(),
        Some(std::path::Path::new("/designs/Fox.flatcraft"))
    );
}

#[test]
fn no_text_promises_a_project_file() {
    // Not every job had one.
    for text in [
        DAMAGED,
        unusable(Unusable::Damaged),
        unusable(Unusable::TooBig),
    ] {
        assert!(!text.contains("project file"), "{text}");
        assert!(
            text.contains("Use these settings makes it again."),
            "{text}"
        );
    }
}

fn entry_of(e: &mut Entries, name: &str) -> Vec<u8> {
    kept::entry(e, name).clone()
}

#[test]
fn parts_that_say_otherwise_are_refused() {
    let mut bad = Vec::new();
    let r = fox();
    let entry = r.ran("Bench");
    let copy = |e: &mut Entries, from: usize, to: usize| {
        for what in ["bin", "listing.json", "plan.json"] {
            let data = entry_of(e, &format!("steps/{from}.{what}"));
            let name = format!("steps/{to}.{what}");
            match e.iter_mut().find(|(n, _)| *n == name) {
                Some((_, old)) => *old = data,
                None => e.push((name, data)),
            }
        }
    };
    let swap_data = |e: &mut Entries| {
        for what in ["bin", "listing.json", "plan.json"] {
            let [a, b] = [0, 1].map(|i| format!("steps/{i}.{what}"));
            let (x, y) = (entry_of(e, &a), entry_of(e, &b));
            *kept::entry(e, &a) = y;
            *kept::entry(e, &b) = x;
        }
    };
    let swap_steps = |e: &mut Entries| {
        edit_json(e, "job.json", |v| {
            v["steps"].as_array_mut().unwrap().swap(0, 1);
        });
    };
    let listing = |f: fn(&mut Vec<serde_json::Value>)| {
        edit(move |e| {
            edit_json(e, "steps/0.listing.json", |v| f(v.as_array_mut().unwrap()));
        })
    };
    let both_media = |at: &'static str, to: serde_json::Value| {
        edit(move |e| {
            edit_json(e, "job.json", |v| {
                for i in [0, 1] {
                    *v["steps"][i]["media"].pointer_mut(at).unwrap() = to.clone();
                }
            });
        })
    };
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            ("a listing line", listing(|l| l[3] = json!(["FX1", "x"]))),
            (
                "a listing line less",
                listing(|l| {
                    l.pop();
                }),
            ),
            (
                "a listing line more",
                listing(|l| l.push(json!(["H", "x"]))),
            ),
            ("no listing", listing(Vec::clear)),
            (
                "a step twice",
                edit(move |e| {
                    copy(e, 0, 1);
                    edit_json(e, "job.json", |v| v["steps"][1] = v["steps"][0].clone());
                }),
            ),
            (
                "a third step",
                edit(move |e| {
                    copy(e, 0, 2);
                    edit_json(e, "job.json", |v| {
                        let first = v["steps"][0].clone();
                        v["steps"].as_array_mut().unwrap().push(first);
                    });
                }),
            ),
            (
                "a third step with an id of its own",
                edit(move |e| {
                    copy(e, 0, 2);
                    edit_json(e, "job.json", |v| {
                        let mut first = v["steps"][0].clone();
                        first["step"]["id"] = json!(3);
                        v["steps"].as_array_mut().unwrap().push(first);
                    });
                }),
            ),
            ("the steps in another order", edit(swap_steps)),
            ("their data in another order", edit(swap_data)),
            (
                "both in another order",
                edit(move |e| {
                    swap_steps(e);
                    swap_data(e);
                }),
            ),
            (
                "a step less",
                edit(|e| {
                    e.retain(|(n, _)| !n.starts_with("steps/1."));
                    edit_json(e, "job.json", |v| {
                        v["steps"].as_array_mut().unwrap().pop();
                    });
                }),
            ),
            ("a medium of another id", both_media("/id", json!("mine"))),
            ("a roll", both_media("/kind", json!("Roll"))),
            ("another grid", both_media("/grid/width_mm", json!(300.0))),
            (
                "a medium of another size",
                edit(|e| {
                    for i in [0, 1] {
                        commands(e, i, |c| {
                            let z = c.iter().position(|c| c.starts_with('Z')).unwrap();
                            c[z] = "Z12700,6096".into();
                        });
                    }
                    edit_json(e, "job.json", |v| {
                        for i in [0, 1] {
                            v["steps"][i]["media"]["height_mm"] = json!(635.0);
                        }
                    });
                }),
            ),
            (
                "a mat the preset does not have",
                job_value("/mat_id", json!("mine")),
            ),
            (
                "another name for the mat",
                job_value("/mat", json!("Blue mat")),
            ),
            (
                "values nobody knows",
                job_value("/steps/0/source", json!("no_data")),
            ),
            (
                "typed, but another force",
                edit(|e| {
                    edit_json(e, "job.json", |v| {
                        v["steps"][1]["source"] = json!("no_data");
                        v["steps"][1]["step"]["force"] = json!(19);
                    });
                }),
            ),
            (
                "another machine",
                edit({
                    let id = r
                        .s()
                        .machines
                        .list
                        .iter()
                        .find(|m| m.name == "Cameo")
                        .unwrap()
                        .id
                        .0
                        .clone();
                    move |e| edit_json(e, "job.json", |v| v["machine"] = json!(id))
                }),
            ),
        ],
    ));

    // The second step cuts with a force somebody typed.
    bad.extend(r.each_edit(
        &entry,
        &Try::Ran,
        &[(
            "a typed force",
            job_value("/steps/1/source", json!("no_data")),
        )],
    ));

    // Two of a step in one file would write its layers twice.
    let entry = r.ran("Cricut");
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            ("bytes in the second step", edit(move |e| copy(e, 0, 1))),
            (
                "nothing in the first",
                edit(|e| kept::entry(e, "steps/0.bin").clear()),
            ),
            ("the bytes in the second step only", edit(swap_data)),
        ],
    ));
    all_good(&bad);
}

#[test]
fn a_mirroring_rolls_own_medium_is_checked() {
    let mut bad = Vec::new();
    let mut b = bench();
    run(&mut b.s, "job.set_plotter", json!({ "id": JINKA }));
    run(&mut b.s, "job.set_media", json!({ "id": "roll" }));
    run(&mut b.s, "job.set_roll_width", json!({ "width_mm": 200 }));
    let r = Recent::new(b);
    r.preset("File Output", JINKA, "");
    let entry = r.ran("File Output");
    let medium = |change: fn(&mut serde_json::Value)| {
        edit(move |e| {
            edit_json(e, "job.json", |v| change(&mut v["steps"][0]["media"]));
        })
    };
    bad.extend(r.each_edit(
        &entry,
        &damaged(),
        &[
            ("id", medium(|m| m["id"] = json!("mine"))),
            (
                "origin",
                medium(|m| {
                    m["width_mm"] = json!(201.0);
                    m["grid"]["origin_x_mm"] = json!(1.0);
                }),
            ),
            // As far as the box check can see, a wider and a longer roll
            // still hold the cut.
            (
                "a wider roll",
                medium(|m| {
                    m["width_mm"] = json!(201.0);
                    m["grid"]["width_mm"] = json!(201.0);
                }),
            ),
            (
                "a size that is not its grid's",
                medium(|m| m["height_mm"] = json!(400.0)),
            ),
            (
                "a length no plotter feeds",
                medium(|m| {
                    m["height_mm"] = json!(5001.0);
                    m["grid"]["height_mm"] = json!(5001.0);
                }),
            ),
        ],
    ));
    all_good(&bad);
}

#[test]
fn a_job_in_another_language_than_the_plotter_is_refused() {
    let r = Recent::new(bench());
    let entry = r.ran("File Output");
    let mut bad = Vec::new();
    for (what, from, rest) in [
        ("HPGL", HPGL, ""),
        (
            "a newer dialect",
            "file-output-gpgl-cameo2",
            "protocol = { Gpgl = { dialect = \"Cameo4Plus\" } }\n",
        ),
        ("an export", EXPORT, ""),
    ] {
        r.preset("File Output", from, rest);
        let got = r.attempt(&entry, None);
        if got != Try::Refused(OTHER_PLOTTER.into()) {
            bad.push(format!("{what}: {got:?}"));
        }
    }
    all_good(&bad);

    // Every check of a step holds without the session's look before it.
    let kept = stored::read(r.config(), &entry).unwrap();
    let today = repeat::Today {
        machine: r.s().machines.list[0].clone(),
        profile: shipped(HPGL),
        previous: Setup::default(),
        blade_cut_m: None,
        steps_cut_m: Vec::new(),
        panels: Vec::new(),
    };
    let got = repeat::rebuild(&kept, today, None);
    assert_eq!(got.map(|_| ()), refused(OTHER_PLOTTER));
}

#[test]
fn values_outside_todays_range_are_refused() {
    let mut b = bench();
    b.add_step(true);
    let steps = &mut b.s.doc_mut().document.job.steps;
    for (step, speed, force) in [(0, 5, 10), (1, 7, 20)] {
        steps[step].speed = Some(speed);
        steps[step].force = Some(force);
    }
    let r = Recent::new(b);
    let entry = r.ran("Bench");
    let out = || Try::Refused(OUT_OF_RANGE.into());
    let mut bad = Vec::new();
    for (what, rest, only, want) in [
        (
            "just in",
            "speed_range = [5, 7]\nforce_range = [10, 20]\n",
            None,
            Try::Ran,
        ),
        ("force too high", "force_range = [1, 19]\n", None, out()),
        ("force too low", "force_range = [11, 33]\n", None, out()),
        ("speed too high", "speed_range = [1, 6]\n", None, out()),
        ("speed too low", "speed_range = [6, 10]\n", None, out()),
        (
            "only the other step",
            "force_range = [1, 19]\n",
            Some(0),
            Try::Ran,
        ),
        ("this step", "force_range = [1, 19]\n", Some(1), out()),
    ] {
        r.preset("Bench", "test-machine", rest);
        let got = r.attempt(&entry, only);
        if got != want {
            bad.push(format!("{what}: {got:?}"));
        }
    }
    // A person who sees an unchanged speed on the card finds the reason.
    for text in [OUT_OF_RANGE, OUT_OF_RANGE_LATER, OUT_OF_RANGE_PAUSED] {
        assert!(text.contains("the slower speed at its corners"), "{text}");
    }

    // HPGL: the speed the bytes hold, in the cutter's range of today.
    let hpgl = |rest: &str| format!("protocol = {{ Hpgl = {{ variant = \"Plain\"{rest} }} }}\n");
    let r = Recent::on("File Output", HPGL, &hpgl(", speed = 20"));
    let entry = r.ran("File Output");
    for (what, rest, want) in [
        ("VS in range", ", vs_range = [4, 400]", Try::Ran),
        // Its corners have a fifth of the 20.
        ("a corner too slow", ", vs_range = [5, 400]", out()),
        ("VS too low", ", vs_range = [30, 400]", out()),
        ("VS too high", ", vs_range = [1, 19]", out()),
    ] {
        r.preset("File Output", HPGL, &hpgl(rest));
        let got = r.attempt(&entry, None);
        if got != want {
            bad.push(format!("{what}: {got:?}"));
        }
    }

    // A corner cut slower than the plotter goes today.
    let mut b = bench();
    b.s.doc_mut().document.job.steps[0].speed = Some(5);
    let r = Recent::new(b);
    r.preset("Bench", "test-machine", HOST);
    let entry = r.ran("Bench");
    assert_eq!(r.attempt(&entry, None), Try::Ran);
    r.preset(
        "Bench",
        "test-machine",
        &format!("{HOST}speed_range = [3, 10]\n"),
    );
    let got = r.attempt(&entry, None);
    if got != out() {
        bad.push(format!("a slow corner: {got:?}"));
    }
    all_good(&bad);
}

#[test]
fn the_card_compares_with_what_the_machine_holds_now() {
    let r = Recent::new(bench());
    let entry = r.ran("Bench");
    // FlatCraft starts again: only `machines.toml` knows what it holds.
    let hand = |tool| {
        let mut m = Machines::read(r.config()).unwrap();
        for m in &mut m.list {
            m.remembered.tool = Some(tool);
        }
        m.save(r.config()).unwrap();
        let mut s = Session::new(
            ProfileStore::load(r.config()).unwrap(),
            Preferences::default(),
            false,
            r.config().to_path_buf(),
        );
        let shop = Shop::default();
        s.use_transports(Box::new(shop.clone()));
        *shop.runner.lock().unwrap() = Some(Arc::downgrade(&s.jobs));
        shop.with(|x| x.preset = Some(shipped("test-machine")));
        let s = Mutex::new(s);
        let id = unlocked::run_again(&s, &entry, None).unwrap();
        let jobs = Arc::clone(&s.lock().unwrap().jobs);
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let JobState::Waiting(c) = jobs.get(id).unwrap().state {
                return c.hand_actions;
            }
            assert!(Instant::now() < deadline, "no check");
            std::thread::sleep(Duration::from_millis(2));
        }
    };
    let swaps = |lines: &[String]| lines.iter().any(|l| l.starts_with("Take out the pen"));
    let lines = hand(Tool::Blade);
    assert!(!swaps(&lines), "{lines:?}");
    let lines = hand(Tool::Pen);
    assert!(swaps(&lines), "{lines:?}");
}

#[test]
fn the_open_document_stays_as_it_is() {
    let r = fox();
    let entry = r.ran("File Output");
    let look = || {
        let s = r.s();
        let st = s.doc();
        (
            st.revision(),
            st.dirty,
            st.last_sent_rev(),
            st.path.clone(),
            serde_json::to_value(&st.document).unwrap(),
            s.docs.len(),
        )
    };
    let before = look();
    assert_eq!(r.attempt(&entry, None), Try::Ran);
    assert_eq!(r.attempt(&entry, Some(1)), Try::Ran);
    assert!(before == look());
    // The answer of then, not today's document's.
    r.s().doc_mut().dirty = true;
    let id = r.run(&entry, None).unwrap();
    let again = r.finish(id).entry_id;
    let log = r.s().cut_log();
    assert_eq!(
        log.get(&again).unwrap().unsaved_changes,
        log.get(&entry).unwrap().unsaved_changes
    );
}

#[test]
fn the_repeat_counts_for_the_blade_and_not_for_the_last_good_cut() {
    let r = Recent::new(bench());
    for m in &mut r.s().machines.list {
        m.new_blade_at = Some("2026-01-01T00:00:00Z".into());
    }
    store(&r.s());
    let first = r.ran("Cameo");
    let material = r.s().cut_log().get(&first).unwrap().material_id.clone();
    let good = || {
        let log = r.s().cut_log();
        log.last_good(&material).map(|e| e.id.clone())
    };
    common::rate_all(&mut r.s(), &first, true, "").unwrap();
    assert_eq!(good(), Some(first.clone()));
    let second = r.finish(r.run(&first, None).unwrap()).entry_id;
    assert_eq!(good(), Some(first.clone()));

    let log = r.s().cut_log();
    let (a, b) = (log.get(&first).unwrap(), log.get(&second).unwrap());
    let one = a.size.cut_mm / 1000.0;
    assert!(one > 0.0);
    assert_eq!(a.blade_cut_m, Some(0.0));
    assert_eq!(b.blade_cut_m, Some(one));
    let s = r.s();
    let m = s.machines.list.iter().find(|m| m.name == "Cameo").unwrap();
    let after = flatcraft_engine::machines::blade_cut_m(&log, m, None).unwrap();
    assert!((after - 2.0 * one).abs() < 1e-9, "{after}");
    drop(s);

    common::rate_all(&mut r.s(), &second, true, "").unwrap();
    assert_eq!(good(), Some(second));
}

#[test]
fn an_agent_starts_an_unchanged_repeat_only_with_the_preference() {
    let r = Recent::new(bench());
    let entry = r.ran("Bench");
    let id = r.run(&entry, None).unwrap();
    r.check(id);
    let start =
        || unlocked::execute(&r.s, "jobs.start", json!({ "id": id.0 }), Origin::Agent).map(|_| ());
    assert_eq!(start(), refused(AGENT_START_REFUSAL));
    assert!(matches!(
        r.jobs().get(id).unwrap().state,
        JobState::Waiting(_)
    ));
    std::fs::write(
        r.config().join("preferences.toml"),
        "allow_agent_cuts = true\n",
    )
    .unwrap();
    start().unwrap();
    r.until("done", id, |s| *s == JobState::Done);
}

/// An agent that reads a job sees which one it repeats.
#[test]
fn jobs_get_says_which_job_a_repeat_came_from() {
    let r = fox();
    let first = r.send("Bench");
    let entry = r.finish(first).entry_id;
    let id = r.run(&entry, None).unwrap();
    let get = |id: JobId| {
        unlocked::execute(&r.s, "jobs.get", json!({ "id": id.0 }), Origin::Agent).unwrap()
    };
    assert_eq!(get(id)["again_of"], json!(entry), "while it waits");
    r.finish(id);
    assert_eq!(get(id)["again_of"], json!(entry), "after its end");
    assert!(get(first).get("again_of").is_none(), "{}", get(first));
    let all = registry::all();
    let described = all.iter().find(|c| c.id() == "jobs.get").unwrap();
    assert!(described.description().contains("again_of"));
}

/// The bytes of a repeat are those of the preset of then; its machine has
/// the preset of today.
#[test]
fn a_job_knows_the_preset_its_bytes_were_made_for() {
    let vs = |speed: u16| {
        format!("protocol = {{ Hpgl = {{ variant = \"Plain\", speed = {speed} }} }}\n")
    };
    let r = Recent::on("File Output", HPGL, &vs(20));
    let first = r.send("File Output");
    let entry = r.finish(first).entry_id;
    r.preset("File Output", HPGL, &vs(30));
    let id = r.run(&entry, None).unwrap();
    let speed = |p: &PlotterProfile| match p.protocol {
        Protocol::Hpgl { speed, .. } => speed,
        _ => None,
    };
    let was = r.jobs().frozen(first).unwrap();
    assert_eq!(was.made_for(), &was.profile);
    let is = r.jobs().frozen(id).unwrap();
    assert_eq!(speed(is.made_for()), Some(20));
    assert_eq!(speed(&is.profile), Some(30));
    r.jobs().cancel(id);
}

#[test]
fn no_command_runs_a_job_again() {
    let named: Vec<&str> = registry::all()
        .iter()
        .map(|c| c.id())
        .filter(|id| id.contains("again") || id.contains("repeat"))
        .collect();
    assert!(named.is_empty(), "{named:?}");
    let schema = flatcraft_engine::commands::meta::schema_of("job.send").unwrap();
    let mut params: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
    params.sort();
    assert_eq!(params, ["ids", "machine_id", "name"]);
}

/// A shape of the random designs below: its box, and whether it is round.
#[derive(Debug, Clone, Copy)]
struct Piece(kurbo::Rect, bool);

impl Piece {
    /// How far `p` lies outside of it, 0 inside.
    fn room(&self, p: kurbo::Point) -> f64 {
        let Self(r, round) = *self;
        if !round {
            let x = (r.x0 - p.x).max(p.x - r.x1).max(0.0);
            return x.hypot((r.y0 - p.y).max(p.y - r.y1).max(0.0));
        }
        let (c, a, b) = (r.center(), r.width() / 2.0, r.height() / 2.0);
        if ((p.x - c.x) / a).powi(2) + ((p.y - c.y) / b).powi(2) <= 1.0 {
            return 0.0;
        }
        (0..720)
            .map(|i| f64::from(i) * std::f64::consts::PI / 360.0)
            .map(|t| (c + kurbo::Vec2::new(a * t.cos(), b * t.sin())).distance(p))
            .fold(f64::INFINITY, f64::min)
    }
}

/// Random designs on four rolls: a warm-up cut lies in the waste, inside the
/// roll and clear of every line, also the one before the job far from the
/// first shape, and every such job passes its own check.
/// `WARM_UP_DESIGNS=4000` tries more.
#[test]
fn a_warm_up_cut_is_only_in_the_waste_of_a_roll() {
    use flatcraft_engine::Session;
    use flatcraft_path::{Alignment, ToolpathKind};
    use kurbo::{Point, Rect};
    let designs = std::env::var("WARM_UP_DESIGNS")
        .ok()
        .and_then(|n| n.parse().ok())
        .unwrap_or(160);
    const D: f64 = 0.3;
    let host = format!(
        "knife_compensation = {{ Host = {{ offset_mm = {D:?}, pivot_threshold_deg = 0.0 }} }}\nblade_offset_mm = {D:?}\n"
    );
    let presets = [
        (JINKA, "roll", ""),
        ("vevor-sk-720t", "roll", ""),
        (HPGL, "roll", ""),
        (CAMEO, "no-mat", host.as_str()),
    ];
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut dice = move |from: f64, to: f64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        from + (to - from) * ((seed >> 11) as f64 / (1u64 << 53) as f64)
    };
    let mut bad = Vec::new();
    // Steps, cuts near the first shape, cuts before the job, without one,
    // too large.
    let mut n = [0usize; 5];
    let mut by_gap = std::collections::BTreeMap::<u32, [usize; 3]>::new();
    let d = dirs();
    for (id, (from, _, rest)) in ["it-0", "it-1", "it-2", "it-3"].iter().zip(presets) {
        write_preset(&d, id, from, rest);
    }
    for k in 0..designs {
        let mut s: Session = session(&d);
        let (preset, media) = (format!("it-{}", k % 4), presets[k % 4].1);
        run(&mut s, "job.set_plotter", json!({ "id": preset }));
        run(&mut s, "job.set_media", json!({ "id": media }));
        let width = dice(150.0, 300.0).round();
        run(&mut s, "job.set_roll_width", json!({ "width_mm": width }));
        let gap = [0.0, 5.0, 30.0][dice(0.0, 3.0) as usize];
        run(
            &mut s,
            "job.set_start_at_origin",
            json!({ "on": true, "distance_mm": gap }),
        );
        // Beside, above and on the roll, all of it near each other.
        let (at_x, at_y) = (dice(-900.0, 900.0), dice(-900.0, 900.0));
        let mut shapes: Vec<(u64, Piece)> = Vec::new();
        // In half of them the small ones lie deep in the first, big one.
        let deep = dice(0.0, 1.0) < 0.5;
        for i in 0..dice(1.0, 5.0) as usize {
            let size = if i == 0 { (40.0, 130.0) } else { (6.0, 60.0) };
            let (w, h) = (dice(size.0, size.1), dice(size.0, size.1));
            let (x, y) = match shapes.first() {
                Some((_, Piece(big, _))) if deep => {
                    let c = big.center();
                    (
                        c.x - w / 2.0 + dice(-9.0, 9.0),
                        c.y - h / 2.0 + dice(-9.0, 9.0),
                    )
                }
                _ => (at_x + dice(0.0, 100.0), at_y + dice(0.0, 100.0)),
            };
            let round = dice(0.0, 1.0) < 0.4;
            let kind = if round { "ellipse" } else { "rectangle" };
            let id = run(
                &mut s,
                "object.add_basic_shape",
                json!({ "kind": kind, "settings": { "width_mm": w, "height_mm": h },
                        "center_mm": [x + w / 2.0, y + h / 2.0] }),
            )["id"]
                .as_u64()
                .unwrap();
            shapes.push((id, Piece(Rect::new(x, y, x + w, y + h), round)));
        }
        let ids: Vec<u64> = shapes.iter().map(|(id, _)| *id).collect();
        if ids.len() > 1 && dice(0.0, 1.0) < 0.5 {
            let step = run(&mut s, "steps.add", json!({ "tool": "blade" }))["id"].clone();
            let half = &ids[ids.len() / 2..];
            run(
                &mut s,
                "object.set_step",
                json!({ "ids": half, "step": step }),
            );
        }
        if dice(0.0, 1.0) < 0.35 {
            // A box, lines, or both.
            let (margin, what) = (dice(1.0, 10.0), dice(0.0, 3.0) as usize);
            let lines = ["off", "both", "vertical"][what];
            run(
                &mut s,
                "job.set_weeding",
                json!({ "box": what != 1, "margin_mm": margin, "lines": lines }),
            );
        }
        // One that is left out may be cut already.
        if ids.len() > 2 && dice(0.0, 1.0) < 0.2 {
            run(
                &mut s,
                "object.set_cut",
                json!({ "ids": [ids[1]], "cut": false }),
            );
        }
        s.machines.list[0].profile_id = preset;
        let m = s.machines.list[0].clone();
        let job = match freeze(&s, s.doc().id(), &m, None, None) {
            Ok(job) => job,
            Err(CommandError::Refused(t)) if t.starts_with("The job is ") => {
                n[4] += 1;
                continue;
            }
            Err(e) => panic!("design {k}: {e}"),
        };
        for step in &job.steps {
            let r = step.result.as_deref().unwrap();
            n[0] += 1;
            let told = by_gap.entry(gap as u32).or_default();
            if r.plan.alignment != Alignment::Cut {
                n[3] += 1;
                told[2] += 1;
                continue;
            }
            let start = r.start.unwrap();
            let (cut, design) = r.plan.toolpaths.split_first().unwrap();
            assert_eq!(cut.kind, ToolpathKind::Alignment);
            let far = cut.points[1].distance(design[0].points[0]) > 20.0 + 1e-6;
            n[if far { 2 } else { 1 }] += 1;
            told[usize::from(far)] += 1;
            let sent = &cut.runs()[0].points;
            let offset = match r.built_for.knife_compensation {
                KnifeCompensation::Host { offset_mm, .. } => offset_mm,
                _ => panic!("no steered blade"),
            };
            let enough = 1.0 + offset;
            let lines: Vec<(Point, Point)> = job
                .steps
                .iter()
                .flat_map(|s| &s.result.as_deref().unwrap().plan.toolpaths)
                .filter(|t| t.kind != ToolpathKind::Alignment)
                .flat_map(|t| t.points.windows(2).map(|w| (w[0], w[1])))
                .collect();
            let roll = Rect::new(0.0, 0.0, width, start.length_mm);
            for i in 0..=40 {
                let p = sent[0].lerp(sent[1], f64::from(i) / 40.0);
                let edge = (p.x - roll.x0)
                    .min(roll.x1 - p.x)
                    .min(p.y - roll.y0)
                    .min(roll.y1 - p.y);
                if edge < enough {
                    bad.push(format!("design {k}: {p:?} is {edge} mm from the edge"));
                }
                for (_, piece) in &shapes {
                    let room = piece.room(p - start.by);
                    if room < enough {
                        bad.push(format!("design {k}: {p:?} is {room} mm from {piece:?}"));
                    }
                }
                let line = lines
                    .iter()
                    .map(|(a, b)| flatcraft_path::grid::segment_distance(p, *a, *b))
                    .fold(f64::INFINITY, f64::min);
                if line < enough {
                    bad.push(format!("design {k}: {p:?} is {line} mm from a line"));
                }
            }
        }
        if let Err(e) = through_its_file(&d, &s, &job) {
            bad.push(format!("design {k}: {e}"));
        }
    }
    println!(
        "{designs} designs: {} steps, {} cuts near the first shape, {} before the job, {} without, {} jobs too large. By distance [near, before, without]: {by_gap:?}",
        n[0], n[1], n[2], n[3], n[4]
    );
    all_good(&bad);
    assert!(n[1] > 0 && n[2] > 0, "{n:?}");
}

/// The check of a stored job takes a warm-up cut far from the first shape
/// only on a roll, and only before the job.
#[test]
fn a_far_warm_up_cut_is_sound_only_before_the_job() {
    let mut bad = Vec::new();
    for media in ["roll", "mat"] {
        let mut b = bench();
        let from = if media == "roll" {
            HPGL
        } else {
            "file-output-gpgl-cameo2"
        };
        if media == "roll" {
            file_output_writes(&mut b.s, from);
            run(&mut b.s, "job.set_plotter", json!({ "id": from }));
            run(&mut b.s, "job.set_media", json!({ "id": media }));
        }
        no_alignment(&mut b.s);
        let id = b.s.doc().document.objects[0].id;
        // From 90, 60 to 110, 80.
        run(
            &mut b.s,
            "object.move",
            json!({ "ids": [id], "x_mm": 90, "y_mm": 60 }),
        );
        let r = Recent::new(b);
        r.preset("File Output", from, HOST);
        let entry = r.ran("File Output");
        let units = if media == "roll" {
            HPGL_UNITS
        } else {
            GPGL_UNITS
        };
        let before: [(&str, Edit); 2] = [
            ("above", turns_first(units, &[(10.0, 10.0), (14.0, 10.0)])),
            ("left", turns_first(units, &[(10.0, 70.0), (10.0, 74.0)])),
        ];
        let other: [(&str, Edit); 2] = [
            ("below", turns_first(units, &[(95.0, 150.0), (99.0, 150.0)])),
            ("right", turns_first(units, &[(150.0, 65.0), (150.0, 69.0)])),
        ];
        let on_roll = if media == "roll" { Try::Ran } else { damaged() };
        for (cases, want) in [(&before[..], on_roll), (&other[..], damaged())] {
            let got = r.each_edit(&entry, &want, cases);
            bad.extend(got.into_iter().map(|b| format!("{media}, {b}")));
        }
    }
    all_good(&bad);
}

/// A job on a roll of a FlatCraft before 0.5.0 ends at the origin. It runs
/// again with that end, byte by byte; one that ends anywhere else is
/// never sent.
#[test]
fn an_old_job_on_a_roll_runs_again_with_its_old_end() {
    let end = |to: &'static str| {
        edit(move |e| {
            commands(e, 0, |c| {
                let at = end_of(c);
                c[at] = to.into();
            });
        })
    };
    let r = Recent::on("File Output", HPGL, "");
    let entry = r.ran("File Output");
    let new = r.shop.sent().pop().unwrap();
    assert!(!new.ends_with(b"PU0,0; "));
    assert_eq!(r.edited(&entry, &*end("PU0,0")), Try::Ran);
    let old = r.shop.sent().pop().unwrap();
    let body = |b: &[u8]| b[..b.windows(2).rposition(|w| w == b"PU").unwrap()].to_vec();
    assert_eq!(old, [&body(&new)[..], b"PU0,0; "].concat());
    // The file of a job with any other end is not even read.
    let file = r.file(&entry);
    let good = std::fs::read(&file).unwrap();
    for to in ["PU0,199999", "PU400,400"] {
        let mut e = unpack(&good);
        end(to)(&mut e);
        rehash(&mut e);
        std::fs::write(&file, pack(&e)).unwrap();
        assert!(stored::read(r.config(), &entry).is_err(), "{to}");
        let sent = r.shop.sent().len();
        assert!(matches!(r.attempt(&entry, None), Try::Refused(_)), "{to}");
        assert_eq!(r.shop.sent().len(), sent, "{to}");
    }
}

// --------------------------------------------- the mat lined up, then moved

/// Mat minus plotter: 0.6 to the right and 0.3 up.
const MAT_AT: [f64; 2] = [12.0, 14.5];
const PLOTTER_AT: [f64; 2] = [11.4, 14.8];

fn typed_in(at: [f64; 2]) -> flatcraft_device::OwnValue {
    flatcraft_device::OwnValue {
        at: Some(at),
        from: flatcraft_device::ValueFrom::Typed,
        on: "2026-02-03".into(),
    }
}

impl Recent {
    /// The person measured the plain mat, and the plotter "Cameo".
    fn line_up(&self, plotter: [f64; 2]) {
        let mut s = self.s();
        let mat = s.profiles.plotter(CAMEO).unwrap().media[0].clone();
        assert_eq!(mat.id, MAT);
        let zero = flatcraft_device::MatField::Zero;
        s.profiles
            .set_mat_value(&mat, zero, Some(typed_in(MAT_AT)))
            .unwrap();
        let m = s.machines.list.iter().find(|m| m.name == "Cameo").unwrap();
        let m = m.id.clone();
        let zero = flatcraft_device::PlotterZero {
            own: Some(typed_in(plotter)),
            check: None,
        };
        s.set_plotter_zero(&m, zero).unwrap();
    }

    /// Runs `entry` again: what its first check says, and what is sent.
    fn repeat(&self, entry: &str) -> (Vec<String>, Vec<Vec<u8>>) {
        self.shop.with(|s| s.sent.clear());
        let id = self.run(entry, None).unwrap();
        let says = self.check(id).changed_since;
        self.finish(id);
        (says, self.shop.sent())
    }

    fn version(&self, entry: &str) -> u64 {
        let mut entries = unpack(&std::fs::read(self.file(entry)).unwrap());
        let head: serde_json::Value =
            serde_json::from_slice(common::kept::entry(&mut entries, "head.json")).unwrap();
        head["format_version"].as_u64().unwrap()
    }
}

#[test]
fn a_lined_up_job_can_run_again() {
    let r = Recent::new(bench());
    let before = r.ran("Cameo");
    let plain = r.shop.sent();
    // 0.6.0 reads it.
    assert_eq!(r.version(&before), 1);
    r.line_up(PLOTTER_AT);
    r.shop.with(|s| s.sent.clear());
    let entry = r.ran("Cameo");
    let want = r.shop.sent();
    assert_ne!(want, plain);
    // Its mat starts above the zero of the plotter: 0.6.0 calls it newer.
    assert_eq!(r.version(&entry), 2);
    assert_eq!(r.repeat(&entry), (Vec::new(), want.clone()));

    // The plotter is measured again: the job keeps its bytes and says so.
    r.line_up(MAT_AT);
    let says = vec![AGAIN_CALIBRATED.to_string(), off("0.7")];
    assert_eq!(r.repeat(&entry), (says.clone(), want));

    // So does one of before the values, which has nothing in it that says it
    // was not lined up yet.
    assert_eq!(r.repeat(&before), (Vec::new(), plain.clone()));
    r.line_up(PLOTTER_AT);
    assert_eq!(r.repeat(&before), (says, plain));
}
