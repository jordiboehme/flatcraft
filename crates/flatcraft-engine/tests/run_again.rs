//! Running a job again on a machine that changed since: what differs is
//! said, and nothing is sent until the person says so at the window.

mod common;

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use common::{Dirs, dirs, import_svg, run, session};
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
use flatcraft_engine::cutlog;
use flatcraft_engine::jobs::again::{
    OTHER_PLOTTER, OTHER_PLOTTER_LATER, OTHER_PLOTTER_PAUSED, PRESET_UNREADABLE,
    PRESET_UNREADABLE_LATER, PRESET_UNREADABLE_PAUSED, compare, mat_gone, mat_gone_later,
    mat_gone_paused,
};
use flatcraft_engine::jobs::check::END_NOT_SEEN;
use flatcraft_engine::jobs::runner::{
    AGENT_START_REFUSAL, CHANGED_START, DeviceTransports, FOLDER_WAIT_START, NOT_WAITING,
    OTHER_CHECK, OutputFolder,
};
use flatcraft_engine::jobs::usb::other_preset;
use flatcraft_engine::jobs::{
    Again, Bounds, Check, CheckReason, FrozenJob, JobId, JobRunner, JobState, Payload, Setup,
    StepState, Then, TransportFactory, freeze,
};
use flatcraft_engine::machines::{Machine, MachineId, Machines, SaveTo};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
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

fn set_speed(p: &mut PlotterProfile, vs: Option<u16>) {
    match &mut p.protocol {
        Protocol::Hpgl { speed, .. } => *speed = vs,
        other => panic!("{other:?}"),
    }
}

type Change = fn(&mut PlotterProfile);

#[test]
fn the_same_preset_has_no_lines() {
    let changes: [(&str, Change); 6] = [
        ("nothing", |_| {}),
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
        let got = compare(&then_of(&then, MAT), &now, MAT, 0, Some(BOX));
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
            compensation(FC18, "FlatCraft's (0.45 mm)"),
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
            compensation("FlatCraft's (0.25 mm)", "off"),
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
            "firmware value and blade offset",
            CAMEO,
            same,
            |p| {
                p.blade_offset_mm = 0.45;
                p.knife_compensation = KnifeCompensation::Firmware { fc: 40 };
            },
            vec![
                compensation(FC18, "the plotter's own (FC 40)").remove(0),
                changed("blade offset").remove(0),
            ],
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
            same,
            |p| p.blade_offset_mm = 0.45,
            changed("blade offset"),
        ),
        (
            "HPGL speed set",
            "file-output-hpgl",
            same,
            |p| set_speed(p, Some(20)),
            vec![s(
                "The preset's speed was none and is 20 now. This job still sends none.",
            )],
        ),
        (
            "HPGL speed gone",
            "file-output-hpgl",
            |p| set_speed(p, Some(30)),
            |p| set_speed(p, None),
            vec![s(
                "The preset's speed was 30 and is none now. This job still sends 30.",
            )],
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
            same,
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
        before(&mut then);
        let mut now = then.clone();
        after(&mut now);
        let mat = then.media[0].id.clone();
        let got = compare(&then_of(&then, &mat), &now, &mat, 0, Some(BOX));
        if got.as_ref() != Ok(&want) {
            bad.push((what, got, want));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a_moved_grid_says_how_far_the_job_lands_off() {
    let then = shipped(CAMEO);
    let moved = |x: f64, y: f64, bounds| {
        let mut now = then.clone();
        now.media[0].grid.origin_x_mm = x;
        now.media[0].grid.origin_y_mm = y;
        compare(&then_of(&then, MAT), &now, MAT, 0, bounds).unwrap()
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
        let got = compare(&then_of(&then, &mat), &now, &mat, 0, Some(BOX));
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
        let got = compare(&then_of(&then, &mat.id), &now, &mat.id, 0, Some(BOX));
        if got != Err(mat_gone(&mat.name)) {
            bad.push((what, got));
        }
    }
    // A mat the preset of then does not know either.
    let p = shipped(CAMEO);
    let got = compare(&then_of(&p, MAT), &p, "no-such-mat", 0, None);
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
    let job = again(frozen_on(&s, JINKA));
    let then = &job.again.as_ref().unwrap().then;
    let own = then.media[0].as_ref().unwrap();
    assert_ne!(own, &then.profile.media[0], "the job has a roll of its own");
    let lines = |now: &PlotterProfile| {
        compare(then, now, &job.mat_id, 0, job.steps[0].bounds).expect("the same plotter")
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
    let got = compare(&plain, &job.profile, &job.mat_id, 0, job.steps[0].bounds).unwrap();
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
    let got = compare(&then_of(&then, MAT), &now, MAT, 0, Some(BOX));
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
        self.s
            .jobs
            .start_as_then(id, c.step_index, &c.reason, &c.changed_since, Origin::User)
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
                ("start_if", r.start_if(id, 0, &c.reason, origin, allow)),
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
        r.start_as_then(id, step, reason, l, Origin::User)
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
                r.start_if(id, step, reason, Origin::Agent, true),
            ),
            (
                "start_as_then",
                r.start_as_then(id, step, reason, lines, Origin::Agent),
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

/// What does not fit any more, with its text for a later step and for a
/// paused job.
fn misfits() -> [(ShopChange, String, String); 3] {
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
