//! The file a job's frozen data is kept in (`jobs::stored`): what goes in
//! comes back, and a file that was changed, cut short or blown up is
//! refused, since a job read from it can run on a real plotter.

use crate::common;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use common::kept::{Entries, edit_json, entry, pack, rehash, unpack};
use common::{Dirs, LETTER_O, dirs, import_svg, run, session};
use flatcraft_core::document::{Document, Mirror, ObjectId};
use flatcraft_core::project;
use flatcraft_device::bytelog::ByteLog;
use flatcraft_device::gpgl::CheckedJob;
use flatcraft_device::{
    HpglPacing, PlotterProfile, PresetInfo, ProfileStore, Protocol, RunControl, SendReport,
    Transport, TransportError,
};
use flatcraft_engine::calibrate;
use flatcraft_engine::cut_list::store::read_picture_at;
use flatcraft_engine::cut_list::{CutDesign, Entry, EntryId, take};
use flatcraft_engine::cutlog::{self, Calibration, CutEntry, CutLanguage, CutLog};
use flatcraft_engine::jobs::freeze::freeze_built;
use flatcraft_engine::jobs::runner::OutputFolder;
use flatcraft_engine::jobs::state::{Again, Then};
use flatcraft_engine::jobs::stored::{
    self, Logged, NoDesign, NotKept, StoredJob, Unusable, WriteError, keep_ids, look, not_kept,
    read, sweep, write,
};
use flatcraft_engine::jobs::{
    FrozenJob, FrozenStep, JobId, JobState, JobView, Payload, TransportFactory, freeze,
};
use flatcraft_engine::machines::{Machine, MachineId, Machines, SaveTo};
use flatcraft_engine::prefs::{JobsListLimit, Preferences};
use flatcraft_engine::save_file::{self, Taken};
use flatcraft_engine::session::{Origin, Session};
use flatcraft_engine::unlocked;
use flatcraft_path::Toolpath;
use kurbo::Point;
use serde_json::{Value, json};

const ID: &str = "18c2f-0";
const CAMEO: &str = "silhouette-cameo-2";
const JINKA: &str = "jinka-xl-pro-1351";
const EXPORT: &str = "cricut-design-space-svg";

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;

/// Curves with coordinates that are no whole micrometres.
const BLOB: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="21mm" height="21mm" viewBox="0 0 21 21"><path fill="red" d="M 1.23456789 10C1 4.7654321 5.1 1 10 1.00001Q20 1 20 10.3333333333T10 20ZM8 8H12V12H8Z"/></svg>"#;

/// The open document frozen for a machine with the preset `preset`.
pub(crate) fn frozen_on(s: &Session, preset: &str, only: Option<&[u64]>) -> FrozenJob {
    let mut m = s.machines.list[0].clone();
    m.profile_id = preset.into();
    let only: Option<BTreeSet<ObjectId>> =
        only.map(|ids| ids.iter().map(|i| ObjectId(*i)).collect());
    let knife = flatcraft_engine::commands::knife_for(&s.profiles, &m.profile_id);
    freeze(
        s,
        s.doc().id(),
        &m,
        None,
        only.as_ref().map(|ids| (ids, knife)),
    )
    .unwrap_or_else(|e| panic!("freeze failed: {e}"))
}

/// A blade step with a filled O and a pen step with curves, both with a
/// material colour, so both have shapes to fill.
fn two_steps(s: &mut Session) {
    import_svg(s, "o", LETTER_O);
    let blob = import_svg(s, "blob", BLOB);
    run(
        s,
        "object.move",
        json!({ "ids": [blob], "x_mm": 40, "y_mm": 30 }),
    );
    let pen = run(s, "steps.add", json!({ "tool": "pen" }))["id"]
        .as_u64()
        .unwrap();
    run(s, "object.set_step", json!({ "ids": [blob], "step": pen }));
    for step in &mut s.doc_mut().document.job.steps {
        step.material_colour = Some([10, 20, 30]);
        step.note = "Mind the cat.".into();
    }
}

/// One small square on the Cameo 2.
fn small(d: &Dirs) -> FrozenJob {
    let mut s = session(d);
    import_svg(&mut s, "square", SQUARE);
    frozen_on(&s, CAMEO, None)
}

fn logged() -> Logged<'static> {
    Logged {
        entry_id: ID,
        machine_name: "The big one",
        document: "Fox",
        path: Some(Path::new("/designs/Fox.flatcraft")),
        unsaved_changes: true,
    }
}

fn file(d: &Dirs) -> PathBuf {
    stored::path(d.config.path(), ID).unwrap()
}

/// `job` written and read back.
fn there_and_back(d: &Dirs, job: &FrozenJob) -> StoredJob {
    write(d.config.path(), job, &logged()).unwrap();
    assert_eq!(look(d.config.path(), ID), Ok(()));
    read(d.config.path(), ID).unwrap()
}

fn near(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= 0.001 && (a.y - b.y).abs() <= 0.001
}

fn assert_same_paths(was: &[Toolpath], is: &[Toolpath]) {
    assert_eq!(was.len(), is.len());
    for (a, b) in was.iter().zip(is) {
        assert_eq!(a.points.len(), b.points.len());
        assert!(a.points.iter().zip(&b.points).all(|(a, b)| near(*a, *b)));
        assert_eq!(
            (a.closed, a.source, a.pass, a.laps, a.kind, &a.lap_range),
            (b.closed, b.source, b.pass, b.laps, b.kind, &b.lap_range)
        );
        assert_eq!(b.axis, None);
    }
}

/// The job read back holds what `job` held, as the file keeps it.
fn assert_same(job: &FrozenJob, kept: &StoredJob) {
    let back = &kept.frozen;
    assert_eq!(kept.entry_id, ID);
    assert_eq!(kept.machine_name, "The big one");
    assert!(kept.unsaved_changes);
    assert_eq!(back.document, "Fox");
    assert_eq!(
        back.path.as_deref(),
        Some(Path::new("/designs/Fox.flatcraft"))
    );
    let mut profile = job.profile.clone();
    profile.notes = None;
    assert_eq!(back.profile, profile);
    assert_eq!(
        (&back.name, &back.machine, &back.mat_id, &back.mat),
        (&job.name, &job.machine, &job.mat_id, &job.mat)
    );
    assert_eq!(back.thumbnail, job.thumbnail);
    assert_eq!(back.roll_width_mm, job.roll_width_mm);
    assert_eq!(back.keep_mode, job.keep_mode);
    assert_eq!(back.mirrored_twice, job.mirrored_twice);
    assert_eq!(back.left_out, job.left_out);
    assert_eq!(back.steps.len(), job.steps.len());
    assert_eq!(kept.media.len(), job.steps.len());
    for ((a, b), media) in job.steps.iter().zip(&back.steps).zip(&kept.media) {
        assert_same_step(a, b);
        assert_eq!(media.as_ref(), a.result.as_ref().map(|r| &r.media));
    }
}

fn assert_same_step(a: &FrozenStep, b: &FrozenStep) {
    match (&a.payload, &b.payload) {
        (Payload::Commands(a), Payload::Commands(b)) => {
            assert_eq!(a.bytes, b.bytes);
            assert_eq!(a.listing, b.listing);
            assert_eq!(a.language, b.language);
        }
        (Payload::Export(a), Payload::Export(b)) => assert_eq!(a, b),
        other => panic!("another payload: {other:?}"),
    }
    assert_eq!(b.result, None);
    assert_eq!(b.stored.is_some(), a.result.is_some());
    match (a.toolpaths(), b.toolpaths()) {
        (Some((a, home)), Some((b, back))) => {
            assert_same_paths(a, b);
            assert_eq!(home, back);
        }
        (None, None) => {}
        other => panic!("another plan: {other:?}"),
    }
    assert_eq!(a.calibration(), b.calibration());
    // Everything else to the last bit, the bounds and shapes included.
    let rest = FrozenStep {
        payload: b.payload.clone(),
        result: None,
        stored: b.stored.clone(),
        // Looked up again when the job runs again, not kept.
        panel: None,
        ..a.clone()
    };
    assert_eq!(&rest, b);
}

// ------------------------------------------------------------ the archive

/// What `read` says to the written file of `job` after `change`, with the
/// hashes put right again.
fn after(d: &Dirs, change: impl FnOnce(&mut Entries)) -> Result<StoredJob, Unusable> {
    let good = std::fs::read(file(d)).unwrap();
    let mut entries = unpack(&good);
    change(&mut entries);
    rehash(&mut entries);
    std::fs::write(file(d), pack(&entries)).unwrap();
    let out = read(d.config.path(), ID);
    std::fs::write(file(d), good).unwrap();
    out
}

// ------------------------------------------------------------------ tests

#[test]
fn a_two_step_blade_and_pen_job_reads_back_the_same() {
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    let mut job = frozen_on(&s, CAMEO, None);
    job.mirrored_twice = 2;
    job.left_out = vec!["Empty".into()];
    job.steps[0].hidden = true;
    job.steps[1].mirror = Some(Mirror::EachGroup);
    assert_eq!(job.steps.len(), 2);
    assert!(!job.thumbnail.is_empty());
    assert!(job.steps.iter().all(|s| !s.shapes.is_empty()));
    let kept = there_and_back(&d, &job);
    assert_same(&job, &kept);
    assert_eq!(kept.frozen.tests_alone, []);
    // A job read back has no `result`: its medium is in `StoredJob::media`
    // only, so it is not written as it is.
    assert!(matches!(
        write(d.config.path(), &kept.frozen, &logged()),
        Err(WriteError::Io(_))
    ));
    assert_eq!(read(d.config.path(), ID), Ok(kept));
}

#[test]
fn an_hpgl_job_and_an_export_read_back_the_same() {
    // A roll that mirrors: the step's medium is not the preset's.
    let d = dirs();
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    run(&mut s, "job.set_media", json!({ "id": "roll" }));
    run(&mut s, "job.set_roll_width", json!({ "width_mm": 200 }));
    import_svg(&mut s, "blob", BLOB);
    let job = frozen_on(&s, JINKA, None);
    let kept = there_and_back(&d, &job);
    assert_same(&job, &kept);
    assert_eq!(kept.frozen.roll_width_mm, Some(200.0));
    let media = kept.media[0].as_ref().unwrap();
    assert!(!job.profile.media.contains(media), "{media:?}");
    assert!(matches!(
        kept.frozen.profile.protocol,
        Protocol::Hpgl { swap_xy: true, .. }
    ));

    // Two steps in one export file: the first carries it.
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    let job = frozen_on(&s, EXPORT, None);
    let kept = there_and_back(&d, &job);
    assert_same(&job, &kept);
    assert_eq!(kept.media, [None, None]);
    assert!(kept.frozen.steps.iter().all(|s| s.stored.is_none()));
}

#[test]
fn an_offset_series_keeps_its_calibration() {
    let d = dirs();
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("host.toml"),
        "id = \"host\"\nname = \"host\"\ninherits = \"silhouette-cameo-2\"\nknife_compensation = { Host = { offset_mm = 0.25, pivot_threshold_deg = 0.0 } }\n",
    )
    .unwrap();
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": "host" }));
    let series = calibrate::offset_series(&s, &[0.2, 0.25, 0.3]).unwrap();
    let mut m = s.machines.list[0].clone();
    m.profile_id = "host".into();
    let job = freeze_built(&s, s.doc().id(), &m, Arc::new(series), None).unwrap();
    assert!(job.thumbnail.is_empty(), "a series has no picture");
    let kept = there_and_back(&d, &job);
    assert_same(&job, &kept);
    assert_eq!(
        kept.frozen.steps[0].calibration(),
        Some(&Calibration::OffsetSeries {
            offsets_mm: vec![0.2, 0.25, 0.3]
        })
    );
}

#[test]
fn the_preset_is_kept_without_its_notes() {
    let d = dirs();
    let mut job = small(&d);
    job.profile.notes = Some("Call Marta about the blade.".into());
    let kept = there_and_back(&d, &job);
    assert_eq!(kept.frozen.profile.notes, None);
    let entries = unpack(&std::fs::read(file(&d)).unwrap());
    for (name, data) in entries {
        let text = String::from_utf8_lossy(&data);
        assert!(!text.contains("Marta"), "{name}");
    }
}

#[test]
fn the_head_comes_first_and_the_entries_are_the_known_ones() {
    let d = dirs();
    let job = small(&d);
    write(d.config.path(), &job, &logged()).unwrap();
    let mut entries = unpack(&std::fs::read(file(&d)).unwrap());
    let names: Vec<&str> = entries.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "head.json",
            "job.json",
            "steps/0.bin",
            "steps/0.listing.json",
            "steps/0.plan.json",
            "thumbnail.png"
        ]
    );
    let head: Value = serde_json::from_slice(entry(&mut entries, "head.json")).unwrap();
    assert_eq!(
        head,
        json!({ "kind": "flatcraft-recent-job", "format_version": 1, "entry_id": ID })
    );
}

#[test]
fn a_missing_a_newer_and_a_damaged_file_say_which() {
    let d = dirs();
    let c = d.config.path();
    let both = |want: Unusable| {
        assert_eq!(look(c, ID), Err(want));
        assert_eq!(read(c, ID), Err(want));
    };
    both(Unusable::Missing);
    let job = small(&d);
    write(c, &job, &logged()).unwrap();
    let good = std::fs::read(file(&d)).unwrap();

    // A newer file, with a head and a job this version does not know.
    let head = br#"{"kind":"flatcraft-recent-job","format_version":3,"entry":{"id":7}}"#;
    let newer = vec![
        ("head.json".to_string(), head.to_vec()),
        ("job.json".to_string(), b"not even json".to_vec()),
    ];
    std::fs::write(file(&d), pack(&newer)).unwrap();
    both(Unusable::Newer);

    // Cut short, no zip, another zip, another job's file, version 0.
    std::fs::write(file(&d), &good[..good.len() / 2]).unwrap();
    both(Unusable::Damaged);
    std::fs::write(file(&d), b"").unwrap();
    both(Unusable::Damaged);
    for (key, value) in [
        ("kind", json!("flatcraft-project")),
        ("format_version", json!(0)),
        ("entry_id", json!("18c2f-1")),
    ] {
        let mut entries = unpack(&good);
        edit_json(&mut entries, "head.json", |v| v[key] = value);
        std::fs::write(file(&d), pack(&entries)).unwrap();
        both(Unusable::Damaged);
    }
    std::fs::remove_file(file(&d)).unwrap();
    std::fs::create_dir(file(&d)).unwrap();
    both(Unusable::Damaged);
}

#[test]
fn a_missing_extra_or_renamed_entry_is_damaged() {
    let d = dirs();
    let job = small(&d);
    write(d.config.path(), &job, &logged()).unwrap();
    assert!(after(&d, |_| {}).is_ok(), "packing again changes nothing");
    let names: Vec<String> = unpack(&std::fs::read(file(&d)).unwrap())
        .into_iter()
        .map(|(n, _)| n)
        .filter(|n| n != "job.json")
        .collect();
    for name in names {
        let gone = after(&d, |e| e.retain(|(n, _)| *n != name));
        assert_eq!(gone, Err(Unusable::Damaged), "without {name}");
        let renamed = after(&d, |e| {
            let i = e.iter().position(|(n, _)| *n == name).unwrap();
            e[i].0 = format!("../{name}");
        });
        assert_eq!(renamed, Err(Unusable::Damaged), "{name} renamed");
    }
    let extra = after(&d, |e| e.push(("steps/1.bin".into(), Vec::new())));
    assert_eq!(extra, Err(Unusable::Damaged));
    let none = after(&d, |e| {
        e.retain(|(n, _)| !n.starts_with("steps/"));
        edit_json(e, "job.json", |v| v["steps"] = json!([]));
    });
    assert_eq!(none, Err(Unusable::Damaged), "no steps");
}

#[test]
fn an_archive_with_too_many_entries_is_not_opened() {
    let d = dirs();
    let job = small(&d);
    write(d.config.path(), &job, &logged()).unwrap();
    let full = after(&d, |e| {
        e.extend((0..4000).map(|i| (format!("x{i}"), Vec::new())));
    });
    assert_eq!(full, Err(Unusable::Damaged));
}

#[test]
fn one_flipped_byte_anywhere_is_damaged() {
    let d = dirs();
    let job = small(&d);
    let kept = there_and_back(&d, &job);
    let good = std::fs::read(file(&d)).unwrap();
    let (mut refused, mut flipped) = (0, 0);
    for i in (0..good.len()).step_by(7) {
        let mut bad = good.clone();
        bad[i] ^= 0xff;
        flipped += 1;
        std::fs::write(file(&d), &bad).unwrap();
        match read(d.config.path(), ID) {
            Err(_) => refused += 1,
            Ok(job) => assert_eq!(job, kept, "byte {i}"),
        }
        let _ = look(d.config.path(), ID);
    }
    // What is let through is only what the zip does not use, like a date.
    assert!(refused * 10 > flipped * 9, "{refused} of {flipped}");
}

#[test]
fn a_changed_entry_with_the_old_hash_is_damaged() {
    let d = dirs();
    let job = small(&d);
    write(d.config.path(), &job, &logged()).unwrap();
    let good = std::fs::read(file(&d)).unwrap();
    for (name, _) in unpack(&good)
        .iter()
        .filter(|(n, _)| n != "head.json" && n != "job.json")
    {
        // One bit more, and one byte more.
        for longer in [false, true] {
            let mut entries = unpack(&good);
            let data = entry(&mut entries, name);
            if longer {
                data.push(b' ');
            } else {
                data[0] ^= 1;
            }
            std::fs::write(file(&d), pack(&entries)).unwrap();
            assert_eq!(read(d.config.path(), ID), Err(Unusable::Damaged), "{name}");
        }
    }
}

#[test]
fn a_forbidden_command_with_a_right_hash_is_damaged() {
    let d = dirs();
    let job = small(&d);
    write(d.config.path(), &job, &logged()).unwrap();
    let bad = after(&d, |e| {
        let bytes = entry(e, "steps/0.bin");
        let end = bytes.len() - 2;
        bytes.splice(end..end, *b"FB1\x03");
    });
    assert_eq!(bad, Err(Unusable::Damaged));
    let none = after(&d, |e| entry(e, "steps/0.bin").clear());
    assert_eq!(none, Err(Unusable::Damaged), "no bytes");
}

#[test]
fn a_payload_of_another_kind_than_the_protocol_is_damaged() {
    let d = dirs();
    let job = small(&d);
    write(d.config.path(), &job, &logged()).unwrap();
    let hpgl = Protocol::Hpgl {
        variant: flatcraft_device::HpglVariant::Plain,
        speed: None,
        swap_xy: false,
        pacing: HpglPacing::default(),
        vs_range: None,
    };
    let other = frozen_on(
        &{
            let mut s = session(&d);
            import_svg(&mut s, "square", SQUARE);
            s
        },
        EXPORT,
        None,
    );
    for (what, change) in [
        ("payload", json!("export")),
        ("payload", json!("simulate")),
        ("media", json!(null)),
        ("tool", json!({ "kind": "pen" })),
    ] {
        let r = after(&d, |e| {
            edit_json(e, "job.json", |v| v["steps"][0][what] = change);
        });
        assert_eq!(r, Err(Unusable::Damaged), "{what}");
    }
    for protocol in [
        serde_json::to_value(hpgl).unwrap(),
        serde_json::to_value(other.profile.protocol).unwrap(),
    ] {
        let r = after(&d, |e| {
            edit_json(e, "job.json", |v| {
                v["profile"]["protocol"] = protocol;
                v["profile"]["units_per_mm"] = json!(40.0);
                v["profile"]["knife_compensation"] = json!("None");
            });
        });
        assert_eq!(r, Err(Unusable::Damaged));
    }
    let r = after(&d, |e| {
        edit_json(e, "job.json", |v| {
            v["profile"]["transport"] = json!("Simulator");
        });
    });
    assert_eq!(r, Err(Unusable::Damaged), "a Simulator job is never kept");
}

#[test]
fn numbers_that_make_no_sense_are_damaged() {
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    let mut job = frozen_on(&s, CAMEO, None);
    job.profile.detail_offset_mm = Some(0.25);
    write(d.config.path(), &job, &logged()).unwrap();
    let changes: [(&str, &str, Value); 14] = [
        ("job.json", "/profile/detail_offset_mm", json!(-0.25)),
        ("job.json", "/profile/units_per_mm", json!(0.0)),
        ("job.json", "/profile/scale_x", json!(50.0)),
        ("job.json", "/profile/media/0/width_mm", json!(-1.0)),
        ("job.json", "/steps/0/media/grid/width_mm", json!(1e9)),
        ("job.json", "/steps/0/bounds/x0", json!(null)),
        ("job.json", "/steps/0/bounds/x0", json!(1e9)),
        ("job.json", "/steps/0/estimate_s", json!(-1.0)),
        ("job.json", "/steps/0/speed", json!(300)),
        ("steps/0.plan.json", "/shapes/0/place/0", json!(null)),
        (
            "steps/0.plan.json",
            "/cut/toolpaths/0/points/0/0",
            json!(3e9),
        ),
        (
            "steps/0.plan.json",
            "/cut/toolpaths/0/points/0/0",
            json!(3_000_000_000_i64),
        ),
        ("steps/0.plan.json", "/cut/toolpaths/0/laps", json!(0)),
        (
            "steps/0.plan.json",
            "/cut/toolpaths/0/lap_range",
            json!([0, 100_000]),
        ),
    ];
    for (name, at, value) in changes {
        let r = after(&d, |e| {
            edit_json(e, name, |v| {
                *v.pointer_mut(at).unwrap_or_else(|| panic!("no {at}")) = value.clone();
            });
        });
        assert_eq!(r, Err(Unusable::Damaged), "{at} {value}");
    }
    // A number too large for a float is no infinity.
    let r = after(&d, |e| {
        edit_json(e, "steps/0.plan.json", |v| {
            v["shapes"][0]["place"][0] = json!("huge");
        });
        let data = entry(e, "steps/0.plan.json");
        let text = String::from_utf8(data.clone()).unwrap();
        *data = text.replace("\"huge\"", "1e999").into_bytes();
    });
    assert_eq!(r, Err(Unusable::Damaged));
}

/// Anybody can edit the file, and a window lays its names out in every
/// frame: a long one is cut where a character ends.
#[test]
fn long_names_are_cut_when_they_are_read() {
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    let job = frozen_on(&s, CAMEO, None);
    write(d.config.path(), &job, &logged()).unwrap();
    let mat = job.profile.media.iter().position(|m| m.id == job.mat_id);
    let mat = mat.unwrap();
    let long = |of: &str| of.repeat(5000);
    let kept = after(&d, |e| {
        edit_json(e, "job.json", |v| {
            for (at, of) in [
                ("/name".to_string(), "\u{fc}"),
                ("/document".into(), "\u{1f98a}"),
                ("/machine_name".into(), "m"),
                ("/mat".into(), "\u{fc}"),
                (format!("/profile/media/{mat}/name"), "\u{fc}"),
                ("/profile/name".into(), "p"),
                ("/steps/0/step/name".into(), "\u{1f98a}"),
                ("/steps/0/material".into(), "v"),
                ("/steps/0/blade".into(), "b"),
                ("/steps/0/media/name".into(), "\u{fc}"),
                ("/steps/0/tool/setting".into(), "s"),
            ] {
                let field = v.pointer_mut(&at);
                *field.unwrap_or_else(|| panic!("no {at}")) = json!(long(of));
            }
            v["steps"][0]["step"]["note"] = json!(long("\u{fc}"));
            let mut left_out = vec![String::from("Base"); 5000];
            left_out[0] = long("\u{1f98a}");
            v["left_out"] = json!(left_out);
        });
    })
    .unwrap();
    let f = &kept.frozen;
    let step = &f.steps[0];
    let flatcraft_engine::jobs::ToolLine::Blade { setting, .. } = &step.tool else {
        panic!("{:?}", step.tool);
    };
    let mut wrong = Vec::new();
    for (what, name, of) in [
        ("job", f.name.as_str(), "\u{fc}"),
        ("document", &f.document, "\u{1f98a}"),
        ("machine", &kept.machine_name, "m"),
        ("mat", &f.mat, "\u{fc}"),
        ("mat of the preset", &f.profile.media[mat].name, "\u{fc}"),
        ("preset", &f.profile.name, "p"),
        ("step", &step.step.name, "\u{1f98a}"),
        ("material", &step.material, "v"),
        ("blade", step.blade.as_deref().unwrap_or_default(), "b"),
        ("medium", &kept.media[0].as_ref().unwrap().name, "\u{fc}"),
        ("setting", setting.as_deref().unwrap_or_default(), "s"),
    ] {
        if name != of.repeat(stored::MAX_NAME) {
            wrong.push(format!("{what}: {} characters", name.chars().count()));
        }
    }
    // A note is as long as a person or an agent can write one.
    if step.step.note != "\u{fc}".repeat(2000) {
        let n = step.step.note.chars().count();
        wrong.push(format!("note: {n} characters"));
    }
    // As many steps left out as a stored job can have.
    if f.left_out.len() != 1000 {
        wrong.push(format!("{} steps left out", f.left_out.len()));
    }
    if f.left_out[0] != "\u{1f98a}".repeat(stored::MAX_NAME) {
        let n = f.left_out[0].chars().count();
        wrong.push(format!("a step left out: {n} characters"));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    // The names of a job FlatCraft wrote stay as they are.
    assert_same(&job, &read(d.config.path(), ID).unwrap());
}

#[test]
fn a_job_with_a_number_that_does_not_fit_is_not_written() {
    let d = dirs();
    let job = small(&d);
    let refused = |job: &FrozenJob| {
        let r = write(d.config.path(), job, &logged());
        assert!(matches!(r, Err(WriteError::Io(_))), "{r:?}");
        assert!(!d.config.path().join(stored::DIR).exists());
    };
    for bad in [f64::NAN, f64::INFINITY, -3e6] {
        let mut j = job.clone();
        let mut r = (**j.steps[0].result.as_ref().unwrap()).clone();
        r.plan.toolpaths[0].points[0].x = bad;
        j.steps[0].result = Some(Arc::new(r));
        refused(&j);
    }
    let mut j = job.clone();
    j.steps[0].estimate_s = f64::NAN;
    refused(&j);
    let mut j = job.clone();
    j.steps[0].bounds.as_mut().unwrap().y1 = f64::INFINITY;
    refused(&j);
    let mut j = job.clone();
    j.profile.blade_offset_mm = f64::NAN;
    refused(&j);
    let mut j = job.clone();
    j.profile.detail_offset_mm = Some(f64::NAN);
    refused(&j);
    let mut j = job.clone();
    j.roll_width_mm = Some(f64::NAN);
    refused(&j);
    let mut j = job;
    j.steps.clear();
    refused(&j);
}

#[test]
fn a_zip_bomb_stops_at_the_limit() {
    let d = dirs();
    let job = small(&d);
    write(d.config.path(), &job, &logged()).unwrap();
    let bomb = vec![0u8; 64 * 1024 * 1024 + 1];
    // With the length it has, and with a claim that hides it.
    let r = after(&d, |e| *entry(e, "steps/0.listing.json") = bomb.clone());
    assert_eq!(r, Err(Unusable::Damaged));
    let mut entries = unpack(&std::fs::read(file(&d)).unwrap());
    *entry(&mut entries, "steps/0.listing.json") = bomb.clone();
    let packed = pack(&entries);
    assert!(packed.len() < 1024 * 1024, "it is a bomb");
    std::fs::write(file(&d), packed).unwrap();
    assert_eq!(read(d.config.path(), ID), Err(Unusable::Damaged));
    // The entries without a claimed length have a limit too.
    for name in ["head.json", "job.json"] {
        write(d.config.path(), &job, &logged()).unwrap();
        let mut entries = unpack(&std::fs::read(file(&d)).unwrap());
        *entry(&mut entries, name) = bomb.clone();
        std::fs::write(file(&d), pack(&entries)).unwrap();
        assert_eq!(read(d.config.path(), ID), Err(Unusable::Damaged), "{name}");
    }
    assert_eq!(
        look(d.config.path(), ID),
        Ok(()),
        "look reads only the head"
    );
}

#[test]
fn a_file_larger_than_any_job_is_too_big() {
    let d = dirs();
    let job = small(&d);
    write(d.config.path(), &job, &logged()).unwrap();
    // Sparse: it takes no space on the disk.
    let f = std::fs::File::options().write(true).open(file(&d)).unwrap();
    f.set_len(1024 * 1024 * 1024).unwrap();
    assert_eq!(read(d.config.path(), ID), Err(Unusable::TooBig));
    assert_eq!(look(d.config.path(), ID), Err(Unusable::TooBig));
}

#[test]
fn a_job_over_the_limit_is_not_written() {
    let d = dirs();
    let mut s = session(&d);
    import_svg(&mut s, "square", SQUARE);
    let refused = |job: &FrozenJob| {
        let r = write(d.config.path(), job, &logged());
        assert!(matches!(r, Err(WriteError::TooBig)), "{r:?}");
        // Neither the file nor a temp file.
        assert!(!d.config.path().join(stored::DIR).exists());
    };
    let mut job = frozen_on(&s, EXPORT, None);
    job.steps[0].payload = Payload::Export(vec![0; 64 * 1024 * 1024 + 1]);
    refused(&job);
    let mut job = frozen_on(&s, EXPORT, None);
    job.steps = vec![job.steps[0].clone(); 1001];
    refused(&job);
    job.steps.truncate(1000);
    write(d.config.path(), &job, &logged()).unwrap();
    assert_eq!(read(d.config.path(), ID).unwrap().frozen.steps.len(), 1000);
}

#[test]
fn an_entry_id_with_a_path_in_it_has_no_file() {
    let d = dirs();
    let job = small(&d);
    let long = "a".repeat(300);
    for id in [
        "../x", "", ".x", "..", "a/b", "a\\b", "/x", "C:x", "a\0b", "ä", "a b", &long,
    ] {
        assert_eq!(stored::path(d.config.path(), id), None, "{id:?}");
        assert_eq!(look(d.config.path(), id), Err(Unusable::Missing));
        assert_eq!(read(d.config.path(), id), Err(Unusable::Missing));
        let l = Logged {
            entry_id: id,
            ..logged()
        };
        assert!(matches!(
            write(d.config.path(), &job, &l),
            Err(WriteError::Io(_))
        ));
    }
    let id = flatcraft_engine::cutlog::new_id();
    assert_eq!(
        stored::path(d.config.path(), &id),
        Some(d.config.path().join(format!("recent-jobs/{id}.fcjob")))
    );
}

#[test]
fn ladder_test_cut_and_simulator_jobs_are_not_kept() {
    let d = dirs();
    let mut s = session(&d);
    let id = run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "force_ladder"] }),
    )["id"]
        .as_u64()
        .unwrap();
    let ladder = frozen_on(&s, CAMEO, None);
    assert_eq!(not_kept(&ladder), Some(NotKept::Ladder));
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "disable": ["force_ladder"] }),
    );
    let whole = frozen_on(&s, CAMEO, None);
    assert_eq!(not_kept(&whole), None, "a pattern in a whole job");
    let alone = frozen_on(&s, CAMEO, Some(&[id]));
    assert_eq!(not_kept(&alone), Some(NotKept::TestCut));
    let simulator = frozen_on(&s, &format!("simulator:{CAMEO}"), None);
    assert_eq!(not_kept(&simulator), Some(NotKept::Simulator));
    // Nor are they written by a caller that did not ask.
    for job in [ladder, alone, simulator] {
        assert!(matches!(
            write(d.config.path(), &job, &logged()),
            Err(WriteError::Io(_))
        ));
        assert!(!file(&d).exists());
    }
}

/// Refused, and long before a path that never ends would be.
#[test]
fn svg_path_text_is_never_parsed() {
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    write(d.config.path(), &frozen_on(&s, CAMEO, None), &logged()).unwrap();
    // The first gives over a million elements in kurbo, the second two.
    let arc = "M0 0A1e36 1e36 0 1 1 1e32 0".to_string();
    let closes = format!("M0 0{}", "z".repeat(1024 * 1024));
    for text in [arc, closes] {
        for key in ["path", "ops"] {
            let r = after(&d, |e| {
                edit_json(e, "steps/0.plan.json", |v| {
                    v["shapes"][0]["paths"][0][key] = json!(text);
                });
            });
            // An unknown key beside the real ones is no path of this file.
            match (key, r) {
                ("path", Ok(kept)) => assert_eq!(kept, read(d.config.path(), ID).unwrap()),
                (_, r) => assert_eq!(r, Err(Unusable::Damaged), "{key}"),
            }
        }
    }
}

#[test]
fn a_shape_path_that_is_none_is_damaged() {
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    write(d.config.path(), &frozen_on(&s, CAMEO, None), &logged()).unwrap();
    let with = |ops: &str, points: Value| {
        after(&d, |e| {
            edit_json(e, "steps/0.plan.json", |v| {
                v["shapes"][0]["paths"][0]["ops"] = json!(ops);
                v["shapes"][0]["paths"][0]["points"] = points;
            });
        })
    };
    let p = json!([1.0, 2.0]);
    assert!(with("MLZ", json!([p, p])).is_ok());
    assert!(with("MQC", json!([p, p, p, p, p, p])).is_ok());
    for (ops, n) in [
        ("L", 1),
        ("Z", 0),
        ("MZZ", 1),
        ("MA", 2),
        ("ML", 1),
        ("ML", 3),
        ("mL", 2),
        ("MC", 3),
    ] {
        let r = with(ops, json!(vec![p.clone(); n]));
        assert_eq!(r, Err(Unusable::Damaged), "{ops} with {n} points");
    }
    let far = with("ML", json!([p, [1e8, 0.0]]));
    assert_eq!(far, Err(Unusable::Damaged), "off every mat");
}

#[test]
fn a_shape_with_an_odd_path_is_not_written() {
    use kurbo::BezPath;
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    let job = frozen_on(&s, CAMEO, None);
    let with = |path: BezPath| {
        let mut j = job.clone();
        let shape = &mut j.steps[0].shapes[0];
        let mut paths = (*shape.paths).clone();
        paths[0].path = path;
        shape.paths = Arc::new(paths);
        write(d.config.path(), &j, &logged())
    };
    let mut nan = BezPath::new();
    nan.move_to((f64::NAN, 0.0));
    assert!(matches!(with(nan), Err(WriteError::Io(_))));
    // More elements than a step may have.
    let mut long = BezPath::new();
    long.move_to((0.0, 0.0));
    for i in 0..1_000_000 {
        long.line_to((f64::from(i % 7), 1.0));
    }
    assert!(matches!(with(long), Err(WriteError::TooBig)));
    assert!(!file(&d).exists());
}

#[test]
fn more_listing_lines_than_bytes_are_damaged() {
    let d = dirs();
    let job = small(&d);
    write(d.config.path(), &job, &logged()).unwrap();
    let Payload::Commands(c) = &job.steps[0].payload else {
        panic!("no commands");
    };
    let lines = |n: usize| {
        after(&d, |e| {
            *entry(e, "steps/0.listing.json") = serde_json::to_vec(&vec![["", ""]; n]).unwrap();
        })
    };
    assert!(lines(c.bytes.len()).is_ok());
    assert_eq!(lines(c.bytes.len() + 1), Err(Unusable::Damaged));
}

#[test]
fn numbers_no_real_job_has_are_damaged() {
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    write(d.config.path(), &frozen_on(&s, CAMEO, None), &logged()).unwrap();
    for (name, at, value) in [
        ("job.json", "/roll_width_mm", json!(1e6)),
        ("job.json", "/roll_width_mm", json!(-1.0)),
        ("job.json", "/steps/0/bounds/x1", json!(1e6)),
        ("job.json", "/steps/0/bounds/y0", json!(-1e6)),
        ("job.json", "/steps/0/estimate_s", json!(1e12)),
        ("job.json", "/steps/0/passes", json!(1_000_000)),
        ("job.json", "/steps/0/summary/passes", json!(1_000_000)),
        ("steps/0.plan.json", "/cut/home/0", json!(1e6)),
        (
            "steps/0.plan.json",
            "/cut/toolpaths/0/laps",
            json!(1_000_000),
        ),
        (
            "steps/0.plan.json",
            "/cut/toolpaths/0/pass",
            json!(1_000_000),
        ),
        (
            "steps/0.plan.json",
            "/cut/toolpaths/0/points/0/0",
            json!(1_000_000_000),
        ),
        ("steps/0.plan.json", "/shapes/0/place/0", json!(1e12)),
        ("steps/0.plan.json", "/shapes/0/place/4", json!(1e6)),
    ] {
        let r = after(&d, |e| {
            edit_json(e, name, |v| {
                *v.pointer_mut(at).unwrap_or_else(|| panic!("no {at}")) = value.clone();
            });
        });
        assert_eq!(r, Err(Unusable::Damaged), "{at} {value}");
    }
}

#[test]
fn a_job_of_every_preset_is_kept() {
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    let presets: Vec<String> = s.profiles.plotters().into_iter().map(|p| p.id).collect();
    assert!(presets.len() > 20);
    for preset in presets.iter().filter(|p| !p.starts_with("simulator:")) {
        let job = frozen_on(&s, preset, None);
        let kept = there_and_back(&d, &job);
        assert_same(&job, &kept);
    }
}

#[test]
fn the_same_job_gives_the_same_bytes() {
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    let job = frozen_on(&s, CAMEO, None);
    write(d.config.path(), &job, &logged()).unwrap();
    let first = std::fs::read(file(&d)).unwrap();
    std::fs::remove_file(file(&d)).unwrap();
    write(d.config.path(), &job, &logged()).unwrap();
    assert_eq!(std::fs::read(file(&d)).unwrap(), first);
}

#[test]
fn an_unknown_field_does_not_stop_a_read() {
    let d = dirs();
    let job = small(&d);
    let kept = there_and_back(&d, &job);
    let r = after(&d, |e| {
        edit_json(e, "job.json", |v| {
            v["later"] = json!({ "a": [1, 2] });
            v["steps"][0]["later"] = json!("x");
        });
        edit_json(e, "steps/0.plan.json", |v| v["later"] = json!(1));
    });
    assert_eq!(r, Ok(kept));
}

/// Such a job was cut at one speed, whatever its preset says today.
#[test]
fn a_job_stored_before_corner_speed_loads() {
    use flatcraft_device::KnifeCompensation;
    let d = dirs();
    let mut job = small(&d);
    job.profile.corner_speed = true;
    // The offsets of its time, which no preset of today changes.
    job.profile.knife_compensation = KnifeCompensation::Host {
        offset_mm: 0.25,
        pivot_threshold_deg: 0.0,
    };
    job.profile.blade_offset_mm = 0.25;
    job.profile.detail_offset_mm = Some(0.25);
    let kept = there_and_back(&d, &job);
    assert_eq!(kept.frozen.profile, job.profile);
    let old = after(&d, |e| {
        edit_json(e, "job.json", |v| {
            let profile = v["profile"].as_object_mut().unwrap();
            for key in ["corner_speed", "detail_offset_mm"] {
                assert!(profile.remove(key).is_some(), "{key}");
            }
        });
    });
    let mut want = kept;
    let profile = &mut Arc::make_mut(&mut want.frozen).profile;
    profile.corner_speed = false;
    profile.detail_offset_mm = None;
    assert_eq!(old, Ok(want));
}

// -------------------------------------------------------------- version 1

/// `job.json` of version 1 as 0.4.0 writes it. Never change this text: it
/// stands for the files on people's disks. `rehash` fills in `entries`.
const V1_JOB: &str = r##"{
  "entries": {},
  "name": "Fox - Kiss",
  "document": "Fox",
  "path": "/designs/Fox.flatcraft",
  "unsaved_changes": true,
  "machine": "m-0011223344556677",
  "machine_name": "The big one",
  "profile": {
    "id": "my-cameo", "name": "My Cameo", "vendor": "Silhouette", "model": "Cameo 2",
    "protocol": { "Gpgl": { "dialect": "Cameo12" } },
    "transport": { "Usb": { "vid": 2915, "pid": 4395 } },
    "media": [],
    "units_per_mm": 20.0,
    "axis": { "mirror_x": true, "mirror_y": false },
    "scale_x": 1.01, "scale_y": 0.99,
    "knife_compensation": { "Host": { "offset_mm": 0.4, "pivot_threshold_deg": 5.0 } },
    "ring_direction": "cw",
    "blade_offset_mm": 0.4,
    "speed_range": [1, 10], "force_range": [1, 33], "holders": 1, "passes_range": [1, 20],
    "capabilities": { "track_enhancing": true, "registration_marks": false, "auto_blade": false },
    "flatten_tolerance_mm": 0.02
  },
  "mat_id": "roll", "mat": "Roll",
  "roll_width_mm": 200.5,
  "keep_mode": "pieces",
  "mirrored_twice": 3,
  "left_out": ["Empty step"],
  "steps": [{
    "payload": "commands",
    "step": {
      "id": 7, "name": "Kiss", "tool": "blade", "material_id": "vinyl",
      "speed": 5, "force": 12, "passes": 2, "strategy": "outlines_last",
      "note": "Mind the cat.", "blade_setting": 3
    },
    "material": "Vinyl (permanent)",
    "speed": 5, "force": 12, "passes": 2,
    "source": "setting",
    "blade": "std", "blade_depth": 4, "cut_intent": "kiss",
    "tool": { "kind": "blade", "setting": "3" },
    "summary": { "toolpaths": 9, "cut_mm": 80.5, "travel_mm": 14.25,
                 "warnings": ["Mind the edge."], "speed": 6, "force": 13, "passes": 3 },
    "estimate_s": 12.5,
    "hidden": true,
    "mirror": "layout",
    "bounds": { "x0": 1.0, "y0": 2.0, "x1": 21.0, "y1": 22.0 },
    "media": { "id": "roll", "name": "Roll", "kind": "Roll", "width_mm": 200.0, "height_mm": 95.0,
               "grid": { "origin_x_mm": 1.5, "origin_y_mm": 2.5, "width_mm": 190.0, "height_mm": 90.0 },
               "calibrated": true },
    "calibration": { "kind": "offset_series", "offsets_mm": [0.2, 0.3] }
  }]
}"##;

const V1_LISTING: &str = r#"[["<ESC><0x04>", "start"], ["H", "home"]]"#;

const V1_PLAN: &str = r#"{
  "cut": {
    "home": [-1.5, -2.5],
    "toolpaths": [
      { "points": [[1000, 2000], [21000, 2000], [21000, 22001], [1000, 2000]], "closed": true,
        "kind": "cut", "pass": 2, "laps": 3, "lap_range": [1, 4], "object": 42, "path_index": 5 },
      { "points": [], "closed": false,
        "kind": "alignment", "pass": 1, "laps": 1, "lap_range": [0, 0], "object": 0, "path_index": 0 },
      { "points": [], "closed": false,
        "kind": "weed", "pass": 1, "laps": 1, "lap_range": [0, 0], "object": 0, "path_index": 0 }
    ]
  },
  "shapes": [{
    "object": 42,
    "paths": [{
      "ops": "MLQCZ",
      "points": [[0.0, 0.0], [1.0, 0.125], [2.0, 0.0], [3.0, 0.0],
                 [4.0, 0.0], [5.0, 0.0], [6.0, -0.5]],
      "color": [255, 0, 16], "label": "fox",
      "paint": { "fill": "even_odd",
                 "stroke": { "width_mm": 0.5, "join": { "miter": { "limit": 4.0 } }, "cap": "round" } }
    }],
    "place": [1.0, 0.0, 0.0, -1.0, 10.0, 20.0]
  }]
}"#;

/// The entries of a version 1 file with the job text `job` and, for each
/// step, `bin`, `listing` and `plan`.
fn v1(job: &Value, bin: &[u8], listing: &str, plan: &str) -> Entries {
    let head = format!(r#"{{"kind":"flatcraft-recent-job","format_version":1,"entry_id":"{ID}"}}"#);
    let mut e = vec![
        ("head.json".to_string(), head.into_bytes()),
        ("job.json".to_string(), job.to_string().into_bytes()),
    ];
    for i in 0..job["steps"].as_array().unwrap().len() {
        e.push((format!("steps/{i}.bin"), bin.to_vec()));
        e.push((format!("steps/{i}.listing.json"), listing.into()));
        e.push((format!("steps/{i}.plan.json"), plan.into()));
    }
    e.push(("thumbnail.png".into(), b"a picture".to_vec()));
    rehash(&mut e);
    e
}

fn read_v1(d: &Dirs, entries: &Entries) -> StoredJob {
    std::fs::create_dir_all(d.config.path().join(stored::DIR)).unwrap();
    std::fs::write(file(d), pack(entries)).unwrap();
    assert_eq!(look(d.config.path(), ID), Ok(()));
    read(d.config.path(), ID).unwrap()
}

#[test]
fn a_version_1_file_reads_to_the_same_values_forever() {
    use flatcraft_core::document::{CutStrategy, Step, StepId, Tool};
    use flatcraft_core::geometry::{Cap, CutPath, FillRule, Join, Paint, StrokeInfo};
    use flatcraft_device::gpgl::{CheckedJob, EmittedJob};
    use flatcraft_device::job::ListingLine;
    use flatcraft_device::profile::{AxisMapping, Capabilities, Grid, MediaKind};
    use flatcraft_device::{
        GpglDialect, JobLanguage, KnifeCompensation, Media, PlotterProfile, RingDirection,
        TransportSpec,
    };
    use flatcraft_engine::jobs::state::StepShape;
    use flatcraft_engine::jobs::{Bounds, StoredPlan, ToolLine};
    use flatcraft_engine::machines::MachineId;
    use flatcraft_engine::session::JobSummary;
    use flatcraft_materials::ValueSource;
    use flatcraft_materials::facts::CutIntent;
    use flatcraft_path::{PathRef, ToolpathKind};

    let d = dirs();
    let mut text: Value = serde_json::from_str(V1_JOB).unwrap();
    // The first step is the text as it is; one more for every other name.
    let first = text["steps"][0].clone();
    for (source, tool, intent, mirror) in [
        ("suggestion", "blade", "through", "each_group"),
        ("override", "pen", "kiss", "off"),
        ("no_machine", "blade", "kiss", "off"),
        ("no_data", "blade", "kiss", "off"),
    ] {
        let mut step = first.clone();
        step["source"] = json!(source);
        step["cut_intent"] = json!(intent);
        step["mirror"] = json!(mirror);
        step["step"]["tool"] = json!(tool);
        step["tool"] = json!({ "kind": tool });
        if tool == "blade" {
            step["tool"]["setting"] = json!(null);
        }
        text["steps"].as_array_mut().unwrap().push(step);
    }
    let bin = b"\x1b\x04H\x03";
    let kept = read_v1(&d, &v1(&text, bin, V1_LISTING, V1_PLAN));

    assert_eq!(kept.entry_id, ID);
    assert_eq!(kept.machine_name, "The big one");
    assert!(kept.unsaved_changes);
    let media = Media {
        id: "roll".into(),
        name: "Roll".into(),
        kind: MediaKind::Roll,
        width_mm: 200.0,
        height_mm: 95.0,
        grid: Grid {
            origin_x_mm: 1.5,
            origin_y_mm: 2.5,
            width_mm: 190.0,
            height_mm: 90.0,
        },
        calibrated: true,
        color: None,
        mat_code: None,
        free_edge_mm: None,
        lies: None,
    };
    assert_eq!(kept.media, vec![Some(media.clone()); 5]);
    let job = &kept.frozen;
    assert_eq!(
        (&*job.name, &*job.document, &*job.mat_id, &*job.mat),
        ("Fox - Kiss", "Fox", "roll", "Roll")
    );
    assert_eq!(
        job.path.as_deref(),
        Some(Path::new("/designs/Fox.flatcraft"))
    );
    assert_eq!(job.machine, MachineId("m-0011223344556677".into()));
    assert_eq!(*job.thumbnail, b"a picture");
    assert_eq!(job.roll_width_mm, Some(200.5));
    assert_eq!(job.keep_mode.as_deref(), Some("pieces"));
    assert_eq!(job.mirrored_twice, 3);
    assert_eq!(job.left_out, ["Empty step"]);
    assert_eq!(
        job.profile,
        PlotterProfile {
            id: "my-cameo".into(),
            name: "My Cameo".into(),
            vendor: "Silhouette".into(),
            model: "Cameo 2".into(),
            inherits: None,
            protocol: Protocol::Gpgl {
                dialect: GpglDialect::Cameo12
            },
            transport: TransportSpec::Usb {
                vid: 2915,
                pid: 4395
            },
            media: vec![],
            units_per_mm: 20.0,
            axis: AxisMapping {
                mirror_x: true,
                mirror_y: false
            },
            scale_x: 1.01,
            scale_y: 0.99,
            knife_compensation: KnifeCompensation::Host {
                offset_mm: 0.4,
                pivot_threshold_deg: 5.0
            },
            corner_speed: false,
            ring_direction: RingDirection::Cw,
            blade_offset_mm: 0.4,
            detail_offset_mm: None,
            speed_range: [1, 10],
            force_range: [1, 33],
            tested: false,
            holders: 1,
            passes_range: [1, 20],
            capabilities: Capabilities {
                track_enhancing: true,
                ..Capabilities::default()
            },
            flatten_tolerance_mm: 0.02,
            import_hint: None,
            material_machine: None,
            notes: None,
        }
    );

    let mut step = Step::new(StepId(7), "Kiss", "vinyl");
    step.speed = Some(5);
    step.force = Some(12);
    step.passes = Some(2);
    step.strategy = CutStrategy::OutlinesLast;
    step.note = "Mind the cat.".into();
    step.blade_setting = Some(3);
    let line = |command: &str, note: &str| ListingLine {
        command: command.into(),
        note: note.into(),
    };
    let payload = CheckedJob::check(EmittedJob {
        bytes: bin.to_vec(),
        listing: vec![line("<ESC><0x04>", "start"), line("H", "home")],
        collapsed: vec![],
        language: JobLanguage::Gpgl(GpglDialect::Cameo12),
    })
    .unwrap();
    let toolpath = |points, kind| {
        let source = PathRef {
            object: ObjectId(0),
            path_index: 0,
        };
        Toolpath {
            kind,
            ..Toolpath::new(points, false, source)
        }
    };
    let ring = Toolpath {
        closed: true,
        source: PathRef {
            object: ObjectId(42),
            path_index: 5,
        },
        pass: 2,
        laps: 3,
        lap_range: 1..4,
        ..toolpath(
            vec![
                Point::new(1.0, 2.0),
                Point::new(21.0, 2.0),
                Point::new(21.0, 22.001),
                Point::new(1.0, 2.0),
            ],
            ToolpathKind::Cut,
        )
    };
    let mut path = kurbo::BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((1.0, 0.125));
    path.quad_to((2.0, 0.0), (3.0, 0.0));
    path.curve_to((4.0, 0.0), (5.0, 0.0), (6.0, -0.5));
    path.close_path();
    let expected = FrozenStep {
        step,
        material: "Vinyl (permanent)".into(),
        speed: 5,
        force: 12,
        passes: 2,
        source: ValueSource::Setting,
        blade: Some("std".into()),
        blade_depth: Some(4),
        cut_intent: Some(CutIntent::Kiss),
        tool: ToolLine::Blade {
            setting: Some("3".into()),
            name: None,
        },
        tool_id: None,
        offset_mm: None,
        values_note: None,
        tool_note: None,
        panel: None,
        pen_values: false,
        blade_cut_m: None,
        payload: Payload::Commands(payload),
        summary: JobSummary {
            toolpaths: 9,
            cut_mm: 80.5,
            travel_mm: 14.25,
            warnings: vec!["Mind the edge.".into()],
            speed: 6,
            force: 13,
            passes: 3,
        },
        estimate_s: 12.5,
        result: None,
        stored: Some(Arc::new(StoredPlan {
            toolpaths: vec![
                ring,
                toolpath(vec![], ToolpathKind::Alignment),
                toolpath(vec![], ToolpathKind::Weed),
            ],
            home: Point::new(-1.5, -2.5),
            calibration: Some(Calibration::OffsetSeries {
                offsets_mm: vec![0.2, 0.3],
            }),
            media: Some(media),
        })),
        hidden: true,
        ladder: None,
        ladder_of: None,
        sim: None,
        sim_error: None,
        mirror: Some(Mirror::Layout),
        bounds: Some(Bounds {
            x0: 1.0,
            y0: 2.0,
            x1: 21.0,
            y1: 22.0,
        }),
        shapes: vec![StepShape {
            object: ObjectId(42),
            paths: Arc::new(vec![CutPath {
                path,
                color: Some([255, 0, 16]),
                label: Some("fox".into()),
                paint: Paint {
                    fill: Some(FillRule::EvenOdd),
                    stroke: Some(StrokeInfo {
                        width_mm: 0.5,
                        join: Join::Miter { limit: 4.0 },
                        cap: Cap::Round,
                    }),
                },
            }]),
            place: kurbo::Affine::new([1.0, 0.0, 0.0, -1.0, 10.0, 20.0]),
            // The file is older than this.
            cut: flatcraft_engine::line_styles::CutAs::default(),
        }],
    };
    assert_eq!(job.steps[0], expected);
    let rest: Vec<_> = job.steps[1..]
        .iter()
        .map(|s| {
            (
                s.source,
                s.step.tool,
                s.cut_intent.unwrap(),
                s.mirror.unwrap(),
            )
        })
        .collect();
    assert_eq!(
        rest,
        [
            (
                ValueSource::Suggestion,
                Tool::Blade,
                CutIntent::Through,
                Mirror::EachGroup
            ),
            (
                ValueSource::Override,
                Tool::Pen,
                CutIntent::Kiss,
                Mirror::Off
            ),
            (
                ValueSource::NoMachine,
                Tool::Blade,
                CutIntent::Kiss,
                Mirror::Off
            ),
            (
                ValueSource::NoData,
                Tool::Blade,
                CutIntent::Kiss,
                Mirror::Off
            ),
        ]
    );
    assert_eq!(
        job.steps[1].tool,
        ToolLine::Blade {
            setting: None,
            name: None
        }
    );
    assert_eq!(job.steps[2].tool, ToolLine::Pen { name: None });
}

#[test]
fn a_version_1_export_reads_forever() {
    let d = dirs();
    let mut text: Value = serde_json::from_str(V1_JOB).unwrap();
    text["profile"]["protocol"] =
        json!({ "Export": { "format": "Svg", "flavour": "FilledShapes" } });
    text["profile"]["transport"] = json!({ "File": { "extension": "svg" } });
    text["steps"][0]["payload"] = json!("export");
    text["steps"][0]["media"] = json!(null);
    text["steps"][0]["calibration"] = json!(null);
    let kept = read_v1(
        &d,
        &v1(&text, b"<svg/>", "[]", r#"{ "cut": null, "shapes": [] }"#),
    );
    assert_eq!(kept.media, [None]);
    let step = &kept.frozen.steps[0];
    assert_eq!(step.payload, Payload::Export(b"<svg/>".to_vec()));
    assert_eq!(step.stored, None);
    assert_eq!(step.shapes, []);
}

/// What is written today has the names the version 1 text has, so a name
/// that changes on both sides at once is seen from here too.
#[test]
fn a_written_file_has_the_names_of_version_1() {
    fn names(v: &Value, at: &str, out: &mut BTreeSet<String>) {
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    out.insert(format!("{at}/{k}"));
                    names(v, &format!("{at}/{k}"), out);
                }
            }
            Value::Array(a) => a.iter().for_each(|v| names(v, at, out)),
            _ => {}
        }
    }
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    write(d.config.path(), &frozen_on(&s, CAMEO, None), &logged()).unwrap();
    let mut entries = unpack(&std::fs::read(file(&d)).unwrap());
    for (name, text) in [("job.json", V1_JOB), ("steps/0.plan.json", V1_PLAN)] {
        let mut old: Value = serde_json::from_str(text).unwrap();
        let mut new: Value = serde_json::from_slice(entry(&mut entries, name)).unwrap();
        // These are other files' shapes, and these vary from job to job.
        for v in [&mut old, &mut new] {
            if name == "job.json" {
                for key in ["entries", "profile"] {
                    v[key] = json!(null);
                }
                for step in v["steps"].as_array_mut().unwrap() {
                    for key in ["step", "media", "calibration", "mirror"] {
                        step[key] = json!(null);
                    }
                }
            } else {
                for shape in v["shapes"].as_array_mut().unwrap() {
                    for path in shape["paths"].as_array_mut().unwrap() {
                        path["paint"] = json!(null);
                    }
                }
            }
        }
        let (mut a, mut b) = (BTreeSet::new(), BTreeSet::new());
        names(&old, "", &mut a);
        names(&new, "", &mut b);
        assert_eq!(a, b, "{name}");
    }
}

/// Two closes in a row say no more than one, so a real path with them is
/// kept; the reader still refuses them.
#[test]
fn closes_in_a_row_are_kept_as_one() {
    let d = dirs();
    let mut s = session(&d);
    two_steps(&mut s);
    let mut job = frozen_on(&s, CAMEO, None);
    let mut path = kurbo::BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((5.0, 0.0));
    path.line_to((5.0, 5.0));
    path.close_path();
    let once = path.clone();
    path.close_path();
    path.close_path();
    let put = |job: &mut FrozenJob, path: &kurbo::BezPath| {
        let shape = &mut job.steps[0].shapes[0];
        let mut paths = (*shape.paths).clone();
        paths[0].path = path.clone();
        shape.paths = Arc::new(paths);
    };
    put(&mut job, &path);
    let kept = there_and_back(&d, &job);
    put(&mut job, &once);
    assert_same(&job, &kept);
}

// ------------------------------------------------------------- run again

/// `kept` run again under the preset `today`.
fn again(kept: &StoredJob, today: PlotterProfile) -> FrozenJob {
    FrozenJob {
        profile: today,
        again: Some(Again {
            of: kept.entry_id.clone(),
            unsaved_changes: kept.unsaved_changes,
            then: Then {
                profile: kept.frozen.profile.clone(),
                media: kept.media.clone(),
            },
        }),
        ..(*kept.frozen).clone()
    }
}

#[test]
fn a_job_run_again_is_kept_with_the_preset_and_media_of_then() {
    // A roll that mirrors: the step's medium is not the preset's.
    let d = dirs();
    let mut s = session(&d);
    run(&mut s, "job.set_plotter", json!({ "id": JINKA }));
    run(&mut s, "job.set_media", json!({ "id": "roll" }));
    import_svg(&mut s, "blob", BLOB);
    let roll = frozen_on(&s, JINKA, None);
    let mut s = session(&d);
    two_steps(&mut s);
    let two = frozen_on(&s, CAMEO, None);
    let export = frozen_on(&s, EXPORT, None);
    for job in [roll, two, export] {
        let first = there_and_back(&d, &job);
        // The preset was changed since: the bytes were not made for it.
        let mut today = job.profile.clone();
        today.name = "Changed since".into();
        today.scale_x = 1.02;
        today.media.clear();
        let second = there_and_back(&d, &again(&first, today.clone()));
        assert_eq!(second, first);
        let third = there_and_back(&d, &again(&second, today.clone()));
        assert_eq!(third, first, "a repeat of a repeat");

        // Media that do not fit the steps are no job.
        let mut bad = again(&first, today);
        bad.again.as_mut().unwrap().then.media.clear();
        if first.media[0].is_some() {
            assert!(matches!(
                write(d.config.path(), &bad, &logged()),
                Err(WriteError::Io(_))
            ));
        }
    }
}

// ------------------------------------------------------ what a run leaves

/// Transports that end each step as told, in order; done when nothing is
/// left to tell. The second is the preset the machines use now.
#[derive(Clone, Default)]
pub(crate) struct Ends(
    Arc<Mutex<Vec<Result<(), TransportError>>>>,
    Arc<Mutex<Option<PlotterProfile>>>,
);

impl Ends {
    pub(crate) fn next(&self, ends: impl IntoIterator<Item = Result<(), TransportError>>) {
        *self.0.lock().unwrap() = ends.into_iter().collect();
    }

    /// The preset the machine has now, for a job that is run again.
    pub(crate) fn has(&self, profile: PlotterProfile) {
        *self.1.lock().unwrap() = Some(profile);
    }
}

impl Transport for Ends {
    fn send_job(
        &mut self,
        job: &CheckedJob,
        _name: &str,
        _log: &mut ByteLog,
        _ctl: &mut dyn RunControl,
    ) -> Result<SendReport, TransportError> {
        let mut ends = self.0.lock().unwrap();
        if !ends.is_empty() {
            ends.remove(0)?;
        }
        Ok(SendReport {
            files: Vec::new(),
            bytes_sent: job.bytes.len(),
            end_confirmed: true,
        })
    }
}

impl TransportFactory for Ends {
    fn open(
        &self,
        _machine: &Machine,
        _profile: &PlotterProfile,
        _folder: Option<OutputFolder>,
        _estimate_s: f64,
    ) -> Result<Box<dyn Transport + Send>, TransportError> {
        Ok(Box::new(self.clone()))
    }

    fn profile_now(&self, _machine: &MachineId) -> Option<PlotterProfile> {
        self.1.lock().unwrap().clone()
    }
}

/// A session with the machines File Output, "Bench" (a test machine),
/// "Cameo" (USB) and "Cricut" (export) on scripted transports, and a
/// blade and a pen step on the mat.
pub(crate) fn workshop(d: &Dirs) -> (Session, Ends) {
    let out = d.out.path().to_path_buf();
    let mut m = Machines::seeded(Some(out.clone()));
    for (id, name) in [
        ("test-machine", "Bench"),
        (CAMEO, "Cameo"),
        (EXPORT, "Cricut"),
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
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    let config = d.config.path().to_path_buf();
    let mut s = Session::new(profiles, Preferences::default(), false, config);
    let ends = Ends::default();
    s.use_transports(Box::new(ends.clone()));
    two_steps(&mut s);
    (s, ends)
}

pub(crate) fn frozen_for(s: &Session, machine: &str) -> FrozenJob {
    let m = machine_named(s, machine);
    freeze(s, s.doc().id(), &m, None, None).unwrap_or_else(|e| panic!("freeze failed: {e}"))
}

fn machine_named(s: &Session, name: &str) -> Machine {
    let named = s.machines.list.iter().find(|m| m.name == name);
    named.unwrap().clone()
}

/// Polls `done` for at most ten seconds.
pub(crate) fn until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < deadline, "{what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// The job once it ended; the person confirms every check.
pub(crate) fn finished(s: &Session, id: JobId) -> JobView {
    until("the job never ended", || {
        let state = s.jobs.get(id).unwrap().state;
        if matches!(state, JobState::Waiting(_)) {
            let _ = s.jobs.start(id, Origin::User, false);
        }
        !state.is_active()
    });
    s.jobs.get(id).unwrap()
}

fn bytes_of(job: &FrozenJob) -> Vec<Vec<u8>> {
    job.steps
        .iter()
        .map(|s| match &s.payload {
            Payload::Commands(c) => c.bytes.clone(),
            Payload::Export(b) => b.clone(),
            Payload::Simulate(_) => panic!("a Simulator step"),
        })
        .collect()
}

#[test]
fn an_ended_job_is_on_disk_under_its_entry_id() {
    let d = dirs();
    let (s, ends) = workshop(&d);
    let io = || TransportError::Io("The cable is out.".into());
    let failed = JobState::Failed("The cable is out.".into());
    for (machine, script, state) in [
        ("Bench", vec![], JobState::Done),
        ("File Output", vec![], JobState::Done),
        ("Cricut", vec![], JobState::Done),
        ("Bench", vec![Ok(()), Err(io())], failed),
        (
            "File Output",
            vec![Err(TransportError::Stopped)],
            JobState::Stopped,
        ),
        (
            "Cameo",
            vec![Err(TransportError::CancelledAtPlotter)],
            JobState::CancelledAtPlotter,
        ),
    ] {
        ends.next(script);
        let job = frozen_for(&s, machine);
        let view = finished(&s, s.jobs.submit(job.clone()));
        assert_eq!(view.state, state, "{machine}");
        assert_eq!(view.not_stored, None);
        assert_eq!(view.cut_log_entry.as_ref(), Some(&view.entry_id));
        let kept = read(d.config.path(), &view.entry_id).unwrap();
        assert_eq!(bytes_of(&kept.frozen), bytes_of(&job), "{machine}");
        let log = cutlog::read(d.config.path());
        let e = log.get(&view.entry_id).unwrap();
        assert_eq!(kept.frozen.document, e.document);
        assert_eq!(kept.frozen.path, e.path);
        assert_eq!(Some(&kept.frozen.machine), e.machine_id.as_ref());
        assert_eq!(Some(&kept.machine_name), e.machine.as_ref());
        assert_eq!(kept.unsaved_changes, e.unsaved_changes);
        assert_eq!((&e.again_of, e.test_cut), (&None, false));
    }
}

#[test]
fn a_job_that_never_ran_leaves_no_file() {
    let d = dirs();
    let (s, _) = workshop(&d);
    // Cancelled at its start check, and stopped there.
    let id = s.jobs.submit(frozen_for(&s, "Bench"));
    s.jobs.wait_settled(id).unwrap();
    s.jobs.cancel(id);
    assert_eq!(finished(&s, id).state, JobState::Cancelled);
    let id = s.jobs.submit(frozen_for(&s, "Bench"));
    s.jobs.wait_settled(id).unwrap();
    s.jobs.stop(id);
    assert_eq!(finished(&s, id).state, JobState::Stopped);
    // Sent to a machine that was removed meanwhile.
    let mut job = frozen_for(&s, "Bench");
    job.machine = flatcraft_engine::machines::MachineId("m-gone".into());
    let view = finished(&s, s.jobs.submit(job));
    assert!(matches!(view.state, JobState::Failed(_)));
    assert_eq!(view.not_stored, None);
    assert!(!d.config.path().join(stored::DIR).exists());
}

#[test]
fn a_ladder_and_a_test_cut_are_logged_but_not_kept() {
    let d = dirs();
    let mut s = session(&d);
    s.use_transports(Box::new(Ends::default()));
    let id = run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "force_ladder"] }),
    )["id"]
        .as_u64()
        .unwrap();
    let preset = s.machines.list[0].profile_id.clone();
    let ladder = frozen_on(&s, &preset, None);
    assert_eq!(not_kept(&ladder), Some(NotKept::Ladder));
    let both = frozen_on(&s, &preset, Some(&[id]));
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "disable": ["force_ladder"] }),
    );
    let alone = frozen_on(&s, &preset, Some(&[id]));
    assert_eq!(not_kept(&alone), Some(NotKept::TestCut));
    for (job, test_cut) in [(ladder, false), (both, true), (alone, true)] {
        let view = finished(&s, s.jobs.submit(job));
        assert_eq!(view.state, JobState::Done);
        assert_eq!(view.not_stored, None, "it is no failure");
        let log = cutlog::read(d.config.path());
        assert_eq!(log.get(&view.entry_id).unwrap().test_cut, test_cut);
        assert_eq!(
            look(d.config.path(), &view.entry_id),
            Err(Unusable::Missing)
        );
    }
}

#[test]
fn a_job_that_cannot_be_stored_ends_as_it_ended() {
    let d = dirs();
    let (mut s, _) = workshop(&d);
    let folder = d.config.path().join(stored::DIR);
    let ended = |s: &Session, job: FrozenJob| {
        let view = finished(s, s.jobs.submit(job));
        assert_eq!(view.state, JobState::Done);
        assert_eq!(view.cut_log_entry.as_ref(), Some(&view.entry_id));
        assert_eq!(view.cut_log_error, None);
        let why = view.not_stored.expect("it says why");
        assert!(!why.contains('\u{2014}'), "{why}");
        assert!(look(d.config.path(), &view.entry_id).is_err());
        (view.entry_id, why)
    };
    // The folder's name is taken by a file.
    std::fs::write(&folder, b"mine").unwrap();
    let (entry, _) = ended(&s, frozen_for(&s, "Cameo"));
    assert_eq!(std::fs::read(&folder).unwrap(), b"mine");
    // The job is rated like any other.
    common::rate_all(&mut s, &entry, true, "").unwrap();
    assert!(s.cut_log().get(&entry).unwrap().rating.is_some());
    std::fs::remove_file(&folder).unwrap();

    // A shape far off every mat, and a job over the limit.
    let mut job = frozen_for(&s, "Bench");
    job.steps[0].shapes[0].place = kurbo::Affine::translate((2e5, 0.0));
    ended(&s, job);
    let mut job = frozen_for(&s, "Cricut");
    job.steps[1].payload = Payload::Export(vec![0; 64 * 1024 * 1024 + 1]);
    let (_, why) = ended(&s, job);
    assert!(why.contains("too big"), "{why}");
}

#[test]
fn a_job_run_again_logs_where_it_came_from() {
    let d = dirs();
    let mut s = session(&d);
    let ends = Ends::default();
    s.use_transports(Box::new(ends.clone()));
    import_svg(&mut s, "square", SQUARE);
    let mut job = frozen_on(&s, "file-output-hpgl", None);
    let speed = |p: &mut PlotterProfile, vs: Option<u16>| match &mut p.protocol {
        Protocol::Hpgl { speed, .. } => *speed = vs,
        other => panic!("{other:?}"),
    };
    let mut then = job.profile.clone();
    speed(&mut then, Some(20));
    speed(&mut job.profile, Some(30));
    job.path = Some("/designs/Fox.flatcraft".into());
    job.again = Some(Again {
        of: "18c2f-7".into(),
        unsaved_changes: true,
        then: Then {
            profile: then.clone(),
            media: vec![Some(job.steps[0].result.as_ref().unwrap().media.clone())],
        },
    });
    // Today's document says nothing about the file of then.
    job.at_click = None;
    *ends.1.lock().unwrap() = Some(job.profile.clone());
    // The speed changed since: the person runs it as then.
    let as_then = |id: JobId| {
        until("the check with the new speed", || {
            let Some(JobState::Waiting(c)) = s.jobs.get(id).map(|j| j.state) else {
                return false;
            };
            s.jobs
                .start_as_then(id, c.number, 0, &c.reason, &c.changed_since, Origin::User)
                .unwrap();
            true
        });
        finished(&s, id)
    };
    let view = as_then(s.jobs.submit(job.clone()));
    assert_eq!((&view.state, &view.not_stored), (&JobState::Done, &None));
    let log = cutlog::read(d.config.path());
    let e = log.get(&view.entry_id).unwrap();
    assert_eq!(e.again_of.as_deref(), Some("18c2f-7"));
    assert!(e.unsaved_changes);
    assert_eq!((e.language, e.hpgl_speed), (CutLanguage::Hpgl, Some(20)));
    assert_eq!(e.plotter, job.profile.name);
    let kept = read(d.config.path(), &view.entry_id).unwrap();
    then.notes = None;
    assert_eq!(kept.frozen.profile, then);
    assert!(kept.unsaved_changes);

    // And the other way round: saved then, unsaved changes now.
    let dirty = s.jobs.frozen(view.id).unwrap();
    let mut job = (*dirty).clone();
    job.again.as_mut().unwrap().unsaved_changes = false;
    job.at_click = Some(flatcraft_engine::jobs::DocAtClick {
        doc_id: 1,
        revision: 1,
        dirty: true,
    });
    let view = as_then(s.jobs.submit(job));
    let log = cutlog::read(d.config.path());
    assert!(!log.get(&view.entry_id).unwrap().unsaved_changes);
}

// --------------------------------------------------------------- the sweep

const HOUR: u64 = 3600;
/// 2026-12-20 12:00 UTC.
const NOON: i64 = 1_797_768_000;

/// A logged cut `id` that ended at the RFC 3339 time `date`.
fn logged_cut(id: &str, date: &str, test: bool) -> CutEntry {
    let target = if test { "test" } else { "usb" };
    serde_json::from_value(json!({
        "id": id, "date": date, "document": "Fox",
        "plotter_id": CAMEO, "plotter": "Cameo 2",
        "material_id": "vinyl", "material": "Vinyl", "mat_id": "m", "mat": "Mat",
        "speed": 5, "force": 10, "passes": 1, "strategy": "quality",
        "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 1.0, "travel_mm": 1.0 },
        "target": { "kind": target }, "end": { "state": "done" },
    }))
    .unwrap()
}

/// Five cuts, oldest first; "c" and "a" ran on the test machine.
fn five() -> Vec<CutEntry> {
    vec![
        logged_cut("e", "2026-12-16T12:00:00Z", false),
        logged_cut("c", "2026-12-17T12:00:00Z", true),
        logged_cut("d", "2026-12-18T12:00:00.5Z", false),
        logged_cut("a", "2026-12-19T12:00:00Z", true),
        logged_cut("b", "2026-12-20T11:00:00Z", false),
    ]
}

pub(crate) fn set_limit(d: &Dirs, limit: JobsListLimit) {
    let prefs = Preferences {
        jobs_list: limit,
        ..Preferences::default()
    };
    prefs.save(d.config.path()).unwrap();
}

/// A stand-in for the data of each of `ids`: the sweep never looks inside.
fn put_files(d: &Dirs, ids: &[&str]) {
    let dir = d.config.path().join(stored::DIR);
    std::fs::create_dir_all(&dir).unwrap();
    for id in ids {
        std::fs::write(dir.join(format!("{id}.fcjob")), b"data").unwrap();
    }
}

/// The names in the folder, sorted.
fn left(d: &Dirs) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(d.config.path().join(stored::DIR))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .map(|n| n.strip_suffix(".fcjob").map_or(n.clone(), Into::into))
        .collect();
    names.sort();
    names
}

fn later(secs: u64) -> SystemTime {
    SystemTime::now() + Duration::from_secs(secs)
}

#[test]
fn the_sweep_keeps_what_recent_shows() {
    let log = CutLog {
        entries: five(),
        ..CutLog::default()
    };
    let kept = |limit| {
        let mut ids: Vec<String> = keep_ids(&log, limit, NOON).into_iter().collect();
        ids.sort();
        ids.concat()
    };
    // The last three are b, a, d; without the test jobs b, d, e.
    assert_eq!(kept(JobsListLimit::Last(3)), "abde");
    assert_eq!(kept(JobsListLimit::Last(1)), "b");
    assert_eq!(kept(JobsListLimit::Last(0)), "b", "held in its range");
    assert_eq!(kept(JobsListLimit::Days(2)), "abd", "the edge counts");
    assert_eq!(kept(JobsListLimit::Days(365)), "abcde");
    // The order is by time, as in Recent, and a time nobody can read is
    // never a reason to let go.
    let mut entries = five();
    entries.reverse();
    entries.push(logged_cut("x", "some day", false));
    let log = CutLog {
        entries,
        ..CutLog::default()
    };
    let ids = keep_ids(&log, JobsListLimit::Last(1), NOON);
    assert_eq!(ids, ["b", "x"].map(String::from).into());

    // And the same with files.
    let d = dirs();
    for e in five() {
        cutlog::append(d.config.path(), &e).unwrap();
    }
    put_files(&d, &["a", "b", "c", "d", "e"]);
    set_limit(&d, JobsListLimit::Last(3));
    sweep(d.config.path(), SystemTime::now());
    assert_eq!(left(&d), ["a", "b", "d", "e"]);
}

#[test]
fn a_young_file_without_an_entry_stays() {
    let d = dirs();
    cutlog::append(d.config.path(), &five()[4]).unwrap();
    put_files(&d, &["b", "orphan"]);
    sweep(d.config.path(), later(HOUR / 6));
    assert_eq!(left(&d), ["b", "orphan"]);
    // Written "in the future": the clock was set back.
    sweep(
        d.config.path(),
        SystemTime::now() - Duration::from_secs(HOUR),
    );
    assert_eq!(left(&d), ["b", "orphan"]);
    sweep(d.config.path(), later(2 * HOUR));
    assert_eq!(left(&d), ["b"]);
}

#[test]
fn a_log_with_a_problem_sweeps_only_what_it_knows() {
    let removed = r#"{"kind":"entry_removed","id":"gone"}"#;
    // The log's text, the preferences' text, what is left.
    let lines = |entries: &[CutEntry]| {
        let mut text = String::new();
        for e in entries {
            let mut v = serde_json::to_value(e).unwrap();
            v["kind"] = json!("cut");
            text.push_str(&format!("{v}\n"));
        }
        text
    };
    let good = "jobs_list = { last = 1 }\n";
    let whole = format!("{}{removed}\n", lines(&five()));
    let mut wrong = Vec::new();
    for (what, log, prefs, want) in [
        ("nothing wrong", whole.clone(), good, vec!["b"]),
        // Single bad lines: a job the log knows still goes, a file it does
        // not know stays, since a line that was skipped may name it.
        (
            "a torn line",
            format!("{whole}{{\"kind\":\"cut\",\"id\":"),
            good,
            vec!["b", "orphan"],
        ),
        (
            "an old thumbs rating",
            format!("{{\"kind\":\"outcome\",\"id\":\"b\",\"outcome\":\"good\"}}\n{whole}"),
            good,
            vec!["b", "orphan"],
        ),
        (
            "a line of a newer FlatCraft",
            format!("{whole}{{\"kind\":\"hologram\",\"id\":\"orphan\"}}\n"),
            good,
            vec!["b", "orphan"],
        ),
        (
            "broken preferences",
            whole,
            "jobs_list = {{{",
            vec!["b", "e", "orphan"],
        ),
        (
            "no cut in the log",
            format!("{removed}\n"),
            good,
            vec!["b", "e", "orphan"],
        ),
    ] {
        let d = dirs();
        std::fs::write(d.config.path().join(cutlog::FILE), log).unwrap();
        std::fs::write(d.config.path().join("preferences.toml"), prefs).unwrap();
        put_files(&d, &["b", "e", "gone", "orphan"]);
        sweep(d.config.path(), later(2 * HOUR));
        if left(&d) != want {
            wrong.push((what, left(&d)));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
    // A log that cannot be read, and none at all.
    for unreadable in [true, false] {
        let d = dirs();
        if unreadable {
            std::fs::create_dir(d.config.path().join(cutlog::FILE)).unwrap();
        }
        put_files(&d, &["b", "gone"]);
        sweep(d.config.path(), later(2 * HOUR));
        assert_eq!(left(&d), ["b", "gone"]);
    }
}

#[test]
fn the_sweep_touches_nothing_else_in_the_folder() {
    let d = dirs();
    sweep(d.config.path(), SystemTime::now());
    assert!(!d.config.path().join(stored::DIR).exists(), "it makes none");
    cutlog::append(d.config.path(), &five()[4]).unwrap();
    put_files(&d, &["old", "a.b", "a b", ".x"]);
    let dir = d.config.path().join(stored::DIR);
    std::fs::write(dir.join("notes.txt"), b"mine").unwrap();
    std::fs::write(dir.join("old.fcjob.bak"), b"mine").unwrap();
    std::fs::create_dir(dir.join("x.fcjob")).unwrap();
    std::fs::write(dir.join("x.fcjob").join("old.fcjob"), b"mine").unwrap();
    let target = d.out.path().join("target.fcjob");
    std::fs::write(&target, b"mine").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&target, dir.join("link.fcjob")).unwrap();
    }
    let link = cfg!(unix).then_some("link");
    let want: Vec<&str> = [".x", "a b", "a.b"]
        .into_iter()
        .chain(link)
        .chain(["notes.txt", "old.fcjob.bak", "x"])
        .collect();
    sweep(d.config.path(), later(2 * HOUR));
    assert_eq!(left(&d), want);
    assert!(target.exists());
    assert!(dir.join("x.fcjob").join("old.fcjob").exists());

    // A link in place of the folder is not followed either.
    #[cfg(unix)]
    {
        let d = dirs();
        cutlog::append(d.config.path(), &five()[4]).unwrap();
        let theirs = d.out.path().join("old.fcjob");
        std::fs::write(&theirs, b"mine").unwrap();
        std::os::unix::fs::symlink(d.out.path(), d.config.path().join(stored::DIR)).unwrap();
        sweep(d.config.path(), later(2 * HOUR));
        assert!(theirs.exists());
    }
}

#[test]
fn a_new_job_lets_the_oldest_data_go() {
    let d = dirs();
    let (s, _) = workshop(&d);
    set_limit(&d, JobsListLimit::Last(2));
    let ids: Vec<String> = (0..4)
        .map(|_| finished(&s, s.jobs.submit(frozen_for(&s, "File Output"))).entry_id)
        .collect();
    let there = |id: &String| look(d.config.path(), id).is_ok();
    until("the older data stays", || {
        !there(&ids[0]) && !there(&ids[1])
    });
    assert!(there(&ids[2]) && there(&ids[3]));
    assert_eq!(
        cutlog::read(d.config.path()).entries.len(),
        4,
        "the journal keeps every job"
    );
}

#[test]
fn removing_a_job_deletes_its_file_and_undo_does_not_bring_it_back() {
    let d = dirs();
    let (mut s, _) = workshop(&d);
    let one = || finished(&s, s.jobs.submit(frozen_for(&s, "Bench"))).entry_id;
    let (first, second) = (one(), one());
    // An id from a log somebody edited names no file outside the folder.
    std::fs::write(d.config.path().join("mine.fcjob"), b"mine").unwrap();
    let ids = [first.clone(), "../mine".into(), "never-stored".into()];
    s.remove_cut_entries(&ids).unwrap();
    assert_eq!(look(d.config.path(), &first), Err(Unusable::Missing));
    assert_eq!(look(d.config.path(), &second), Ok(()));
    assert!(d.config.path().join("mine.fcjob").exists());
    s.restore_cut_entries(std::slice::from_ref(&first)).unwrap();
    assert!(s.cut_log().get(&first).is_some(), "the entry is back");
    assert_eq!(look(d.config.path(), &first), Err(Unusable::Missing));
}

#[test]
fn a_removal_that_cannot_be_written_keeps_the_file() {
    let d = dirs();
    let (mut s, _) = workshop(&d);
    let id = finished(&s, s.jobs.submit(frozen_for(&s, "Bench"))).entry_id;
    // The log's name is taken by a folder: no line can be written.
    let log = d.config.path().join(cutlog::FILE);
    std::fs::rename(&log, d.out.path().join("log")).unwrap();
    std::fs::create_dir(&log).unwrap();
    assert!(s.remove_cut_entries(std::slice::from_ref(&id)).is_err());
    assert_eq!(look(d.config.path(), &id), Ok(()));
}

/// A job whose log line cannot be written still ends as it ended.
#[test]
fn a_log_that_cannot_be_written_changes_nothing_but_its_own_error() {
    let d = dirs();
    let (s, _) = workshop(&d);
    std::fs::create_dir(d.config.path().join(cutlog::FILE)).unwrap();
    let view = finished(&s, s.jobs.submit(frozen_for(&s, "Bench")));
    assert_eq!(view.state, JobState::Done);
    assert_eq!(view.cut_log_entry, None);
    assert!(view.cut_log_error.is_some());
    // Its data would be a file nothing names.
    assert!(view.not_stored.is_some());
    assert!(!d.config.path().join(stored::DIR).exists());
}

/// A crash in the middle of a write leaves its temp file.
#[test]
fn the_sweep_deletes_old_temp_files_of_its_own() {
    let d = dirs();
    let dir = d.config.path().join(stored::DIR);
    std::fs::create_dir(&dir).unwrap();
    let ours = [".18c2f-0.fcjob.4711.0.tmp", ".b_1.fcjob.1.23.tmp"];
    let others = [
        ".18c2f-0.fcjob.4711.tmp",
        ".18c2f-0.fcjob.4711.0.1.tmp",
        ".18c2f-0.fcjob.4711.x.tmp",
        ".18c2f-0.fcjob..0.tmp",
        ".18c2f-0.fcjob.4711.0.tmp.bak",
        ".18c2f-0.png.4711.0.tmp",
        "..fcjob.4711.0.tmp",
        ".a b.fcjob.4711.0.tmp",
        ".a.b.fcjob.4711.0.tmp",
        "18c2f-0.fcjob.4711.0.tmp",
        "x.18c2f-0.fcjob.4711.0.tmp",
    ];
    for name in ours.iter().chain(&others) {
        std::fs::write(dir.join(name), b"half").unwrap();
    }
    std::fs::create_dir(dir.join(".dir.fcjob.1.0.tmp")).unwrap();
    // The folder, and on Unix the link, stay too.
    let want = others.len() + if cfg!(unix) { 2 } else { 1 };
    #[cfg(unix)]
    {
        let target = d.out.path().join("mine");
        std::fs::write(&target, b"mine").unwrap();
        std::os::unix::fs::symlink(&target, dir.join(".link.fcjob.1.0.tmp")).unwrap();
    }
    let count = || std::fs::read_dir(&dir).unwrap().count();
    // Another FlatCraft may be writing it right now.
    sweep(d.config.path(), later(HOUR / 6));
    assert_eq!(count(), want + ours.len());
    // Without a log and with broken preferences: neither is asked.
    std::fs::write(d.config.path().join("preferences.toml"), "{{{").unwrap();
    sweep(d.config.path(), later(2 * HOUR));
    for name in ours {
        assert!(!dir.join(name).exists(), "{name}");
    }
    assert_eq!(count(), want);
}

/// The sweep does not follow a link, so what is written through one would
/// stay for ever.
#[cfg(unix)]
#[test]
fn nothing_is_stored_through_a_linked_folder() {
    let d = dirs();
    let (s, _) = workshop(&d);
    let theirs = d.out.path().join("theirs");
    std::fs::create_dir(&theirs).unwrap();
    std::os::unix::fs::symlink(&theirs, d.config.path().join(stored::DIR)).unwrap();
    let view = finished(&s, s.jobs.submit(frozen_for(&s, "Bench")));
    assert_eq!(view.state, JobState::Done);
    assert_eq!(view.cut_log_entry.as_ref(), Some(&view.entry_id));
    let why = view.not_stored.expect("it says why");
    assert!(why.contains("link"), "{why}");
    assert_eq!(std::fs::read_dir(&theirs).unwrap().count(), 0);
}

// ------------------------------------------------------------------ the design

fn saved_as_a_project(design: &Document) -> Value {
    project::to_value(design).unwrap()
}

fn log_entry(d: &Dirs, id: &str) -> CutEntry {
    cutlog::read(d.config.path()).get(id).unwrap().clone()
}

/// Both reasons, from the row's look and from the whole read.
fn why_none(d: &Dirs, id: &str) -> NoDesign {
    let why = stored::design(d.config.path(), id).map(|_| ()).unwrap_err();
    if let Some(entry) = cutlog::read(d.config.path()).get(id) {
        assert_eq!(stored::design_head(d.config.path(), entry), Err(why));
    }
    why
}

fn design_file(d: &Dirs, id: &str) -> PathBuf {
    stored::design_path(d.config.path(), id).unwrap()
}

#[test]
fn a_finished_job_keeps_its_design() {
    let d = dirs();
    let (mut s, _) = workshop(&d);
    let cameo = machine_named(&s, "Cameo");
    let first = s.doc().document.objects[0].id;
    for only in [None, Some(BTreeSet::from([first]))] {
        let knife = flatcraft_engine::commands::knife_for(&s.profiles, &cameo.profile_id);
        let chosen = only.as_ref().map(|ids| (ids, knife));
        let job = freeze(&s, s.doc().id(), &cameo, None, chosen).unwrap();
        let taken = take::snapshot(&s, s.doc().id(), only.clone(), Some(&cameo.id.0));
        let (want, want_design, _) = taken.unwrap().finish().unwrap();
        // The design is the one of the click.
        run(
            &mut s,
            "object.move",
            json!({ "ids": [first], "x_mm": 90, "y_mm": 90 }),
        );
        let view = finished(&s, s.jobs.submit(job));
        assert_eq!((&view.state, &view.not_stored), (&JobState::Done, &None));
        run(&mut s, "edit.undo", json!({}));

        let logged = log_entry(&d, &view.entry_id);
        let head = stored::design_head(d.config.path(), &logged).unwrap();
        let design = stored::design(d.config.path(), &view.entry_id).unwrap();
        assert_eq!(
            saved_as_a_project(&design),
            saved_as_a_project(&want_design)
        );
        assert_eq!(design.objects.len(), if only.is_some() { 1 } else { 2 });
        assert_eq!(head.job, want.job);
        assert_eq!(head.size_mm, want.size_mm);
        assert_eq!(head.machine, want.machine);
        assert_eq!(head.machine_name, "Cameo");
        assert_eq!(head.plotter_name, want.plotter_name);
        assert_eq!(head.media_name, want.media_name);
        assert!(!head.media_name.is_empty() && !head.plotter_name.is_empty());
        assert_eq!(head.id.0, view.entry_id);
        assert_eq!((&head.name, &head.date), (&logged.document, &logged.date));
        assert_eq!((head.count, head.left), (1, None));
    }
}

#[test]
fn why_there_is_none() {
    let d = dirs();
    let (s, _) = workshop(&d);
    let done = || finished(&s, s.jobs.submit(frozen_for(&s, "Cameo"))).entry_id;

    // As a job of 0.5.0: its data and no design.
    let older = done();
    std::fs::remove_file(design_file(&d, &older)).unwrap();
    assert_eq!(why_none(&d, &older), NoDesign::Missing);

    let damaged = done();
    let other = done();
    std::fs::write(design_file(&d, &damaged), b"not a zip").unwrap();
    assert_eq!(why_none(&d, &damaged), NoDesign::Damaged);
    // The design of another job under this name.
    std::fs::copy(design_file(&d, &other), design_file(&d, &damaged)).unwrap();
    assert_eq!(why_none(&d, &damaged), NoDesign::Damaged);

    // What the log says, for a job without a file.
    let mut entry = log_entry(&d, &older);
    entry.designs = vec![CutDesign {
        entry: None,
        name: "Fox".into(),
        count: 1,
    }];
    let why = stored::design_head(d.config.path(), &entry);
    assert_eq!(why, Err(NoDesign::Joined));
    entry.designs.clear();
    entry.calibration = Some(Calibration::OffsetSeries {
        offsets_mm: vec![0.4],
    });
    let why = stored::design_head(d.config.path(), &entry);
    assert_eq!(why, Err(NoDesign::NotForThisKind));

    // The simulator leaves no entry and no file.
    let mut s = session(&d);
    s.use_transports(Box::new(Ends::default()));
    import_svg(&mut s, "square", SQUARE);
    let job = frozen_on(&s, &format!("simulator:{CAMEO}"), None);
    let view = finished(&s, s.jobs.submit(job));
    assert_eq!((&view.state, &view.not_stored), (&JobState::Done, &None));
    assert!(!design_file(&d, &view.entry_id).exists());
    assert_eq!(why_none(&d, &view.entry_id), NoDesign::NotForThisKind);

    // A test cut and a force ladder.
    let id = run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "force_ladder"] }),
    )["id"]
        .as_u64()
        .unwrap();
    let preset = s.machines.list[0].profile_id.clone();
    let ladder = frozen_on(&s, &preset, None);
    run(
        &mut s,
        "object.set_test_pattern",
        json!({ "id": id, "disable": ["force_ladder"] }),
    );
    let alone = frozen_on(&s, &preset, Some(&[id]));
    for job in [ladder, alone] {
        let view = finished(&s, s.jobs.submit(job));
        assert_eq!((&view.state, &view.not_stored), (&JobState::Done, &None));
        assert!(!design_file(&d, &view.entry_id).exists());
        assert_eq!(why_none(&d, &view.entry_id), NoDesign::NotForThisKind);
    }

    assert_eq!(
        [
            NoDesign::Missing,
            NoDesign::NotForThisKind,
            NoDesign::Joined,
            NoDesign::Damaged
        ]
        .map(NoDesign::text),
        [
            "FlatCraft has no design of this job. Jobs sent before 0.6.0 and jobs with a test pattern don't keep one.",
            "FlatCraft keeps no design for this kind of job.",
            "This job was cut together. \"Run it again\" repeats the whole sheet.",
            "The design of this job can't be read any more.",
        ]
    );
}

/// The design of every job of a plotter goes where its data goes.
#[test]
fn the_design_goes_with_the_job() {
    let d = dirs();
    for e in five() {
        cutlog::append(d.config.path(), &e).unwrap();
    }
    let folder = d.config.path().join(stored::DIR);
    std::fs::create_dir_all(&folder).unwrap();
    let put = |name: &str| std::fs::write(folder.join(name), b"data").unwrap();
    for id in ["a", "b", "c", "d", "e"] {
        put(&format!("{id}.fcjob"));
        put(&format!("{id}.fcdesign"));
    }
    set_limit(&d, JobsListLimit::Last(3));
    sweep(d.config.path(), SystemTime::now());
    let names = || {
        let mut names: Vec<String> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    };
    let both = |ids: &[&str]| -> Vec<String> {
        let of = |id: &&str| [format!("{id}.fcdesign"), format!("{id}.fcjob")];
        ids.iter().flat_map(of).collect()
    };
    assert_eq!(names(), both(&["a", "b", "d", "e"]));

    // Left behind by 0.5.0, which removes the job file only, and by a
    // write that crashed.
    put("orphan.fcdesign");
    put(".b.fcdesign.12.3.tmp");
    sweep(d.config.path(), later(HOUR / 6));
    assert_eq!(names().len(), 10);
    sweep(d.config.path(), later(2 * HOUR));
    assert_eq!(names(), both(&["a", "b", "d", "e"]));
    std::fs::remove_file(folder.join("a.fcjob")).unwrap();
    let removed = r#"{"kind":"entry_removed","id":"a"}"#;
    let log = d.config.path().join(cutlog::FILE);
    let text = std::fs::read_to_string(&log).unwrap();
    std::fs::write(&log, format!("{text}{removed}\n")).unwrap();
    sweep(d.config.path(), SystemTime::now());
    assert_eq!(names(), both(&["b", "d", "e"]));

    // Removed from the journal by the person.
    let d = dirs();
    let (mut s, _) = workshop(&d);
    let id = finished(&s, s.jobs.submit(frozen_for(&s, "Bench"))).entry_id;
    assert!(design_file(&d, &id).exists());
    s.remove_cut_entries(std::slice::from_ref(&id)).unwrap();
    assert!(!design_file(&d, &id).exists());
    assert!(!stored::path(d.config.path(), &id).unwrap().exists());
}

#[test]
fn run_it_again_takes_the_design_along() {
    let d = dirs();
    let (s, ends) = workshop(&d);
    let job = frozen_for(&s, "Cameo");
    *ends.1.lock().unwrap() = Some(job.profile.clone());
    let first = finished(&s, s.jobs.submit(job)).entry_id;
    let kept = stored::design(d.config.path(), &first).unwrap();
    let file = flatcraft_engine::save_file::stored(d.config.path(), &first).unwrap();
    assert!(file.design.is_held());

    let s = Mutex::new(s);
    for only in [None, Some(1)] {
        let id = unlocked::run_again(&s, &first, only).unwrap();
        // Even when the first one is gone before this one ends.
        if only.is_some() {
            s.lock()
                .unwrap()
                .remove_cut_entries(std::slice::from_ref(&first))
                .unwrap();
        }
        let view = finished(&s.lock().unwrap(), id);
        assert_eq!((&view.state, &view.not_stored), (&JobState::Done, &None));
        let design = stored::design(d.config.path(), &view.entry_id).unwrap();
        assert_eq!(saved_as_a_project(&design), saved_as_a_project(&kept));
        let head = stored::design_head(d.config.path(), &log_entry(&d, &view.entry_id)).unwrap();
        assert_eq!(head.job.steps.len(), 2);
    }
}

/// The repeat is queued and waits at its start check: the old job and its
/// files go, and the design still comes along.
#[test]
fn a_repeat_keeps_the_design_when_the_old_job_goes_first() {
    let d = dirs();
    let (s, ends) = workshop(&d);
    let job = frozen_for(&s, "Cameo");
    *ends.1.lock().unwrap() = Some(job.profile.clone());
    let first = finished(&s, s.jobs.submit(job)).entry_id;
    let kept = stored::design(d.config.path(), &first).unwrap();

    let s = Mutex::new(s);
    let id = unlocked::run_again(&s, &first, None).unwrap();
    let mut s = s.into_inner().unwrap();
    until("the repeat never waited", || {
        matches!(s.jobs.get(id).unwrap().state, JobState::Waiting(_))
    });
    s.remove_cut_entries(std::slice::from_ref(&first)).unwrap();
    assert!(!design_file(&d, &first).exists());
    let view = finished(&s, id);
    assert_eq!(
        (&view.state, &view.not_stored, &view.design_not_kept),
        (&JobState::Done, &None, &None)
    );
    let design = stored::design(d.config.path(), &view.entry_id).unwrap();
    assert_eq!(saved_as_a_project(&design), saved_as_a_project(&kept));
}

/// An old design that cannot be read stops no repeat: the job runs, can run
/// again, and says at its end that it has no design.
#[test]
fn a_damaged_old_design_is_said_at_the_end_of_a_repeat() {
    const WHY: &str = "The design of this job could not be kept for the cut list: \
                       the old design can't be read any more";
    let d = dirs();
    let (s, ends) = workshop(&d);
    let job = frozen_for(&s, "Cameo");
    *ends.1.lock().unwrap() = Some(job.profile.clone());
    let done = || finished(&s, s.jobs.submit(frozen_for(&s, "Cameo"))).entry_id;
    let (junk, other, gone, another) = (done(), done(), done(), done());
    // Not a zip, and the design of another job under this name.
    std::fs::write(design_file(&d, &junk), b"not a zip").unwrap();
    std::fs::copy(design_file(&d, &another), design_file(&d, &other)).unwrap();
    std::fs::remove_file(design_file(&d, &gone)).unwrap();

    let s = Arc::new(Mutex::new(s));
    for (i, (first, why)) in [(junk, Some(WHY)), (other, Some(WHY)), (gone, None)]
        .into_iter()
        .enumerate()
    {
        let id = unlocked::run_again(&s, &first, None).unwrap();
        let view = finished(&s.lock().unwrap(), id);
        assert_eq!((&view.state, &view.not_stored), (&JobState::Done, &None));
        assert_eq!(view.design_not_kept.as_deref(), why);
        assert_eq!(look(d.config.path(), &view.entry_id), Ok(()));
        assert!(!design_file(&d, &view.entry_id).exists());

        let file = save_file::stored(d.config.path(), &first).unwrap();
        let to = d.out.path().join(format!("again{i}.gpgl"));
        let saved = save_file::save(&s, &file, &to, Taken::Refuse, Origin::User).unwrap();
        assert_eq!(saved.not_stored, None);
        assert_eq!(saved.design_not_kept.as_deref(), why);
    }
}

/// The runner keeps ended jobs until the app closes, but not their designs.
#[test]
fn an_ended_job_lets_go_of_its_design() {
    let d = dirs();
    let (s, ends) = workshop(&d);
    let job = frozen_for(&s, "Cameo");
    *ends.1.lock().unwrap() = Some(job.profile.clone());
    let held = |id| s.jobs.frozen(id).unwrap().design.is_held();
    let waiting = |id| {
        until("the job never waited", || {
            matches!(s.jobs.get(id).unwrap().state, JobState::Waiting(_))
        })
    };

    let id = s.jobs.submit(job.clone());
    waiting(id);
    assert!(held(id) && job.design.is_held());
    finished(&s, id);
    assert!(!held(id), "written");

    // Refused: a folder is in the way of the design's file.
    let id = s.jobs.submit(frozen_for(&s, "Cameo"));
    let entry = s.jobs.get(id).unwrap().entry_id;
    std::fs::create_dir_all(design_file(&d, &entry).join("in the way")).unwrap();
    assert!(finished(&s, id).design_not_kept.is_some());
    assert!(!held(id), "refused");

    // Never run.
    let id = s.jobs.submit(frozen_for(&s, "Cameo"));
    waiting(id);
    s.jobs.cancel(id);
    until("still held", || !held(id));
}

/// The [`workshop`] with a bridged stencil O, and a square with a linked
/// outline around it.
fn bridged_and_outlined(s: &mut Session) {
    let o = s.doc().document.objects[0].id.0;
    let square = import_svg(s, "square", SQUARE);
    for (id, x) in [(o, 20), (square, 100)] {
        run(
            s,
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": 20 }),
        );
    }
    run(
        s,
        "object.set_keep",
        json!({ "ids": [o], "keep": "stencil" }),
    );
    let bridge = json!({ "points_mm": [[16.0, 30.0], [28.0, 30.0]] });
    run(s, "object.add_bridge", bridge);
    let around = json!({ "ids": [square], "distance_mm": 3, "cut_original": true });
    run(s, "object.offset", around);
}

/// A repeat neither narrows nor measures: the saved design is taken over.
#[test]
fn a_repeat_takes_the_saved_design_over_as_it_is() {
    let d = dirs();
    let (mut s, ends) = workshop(&d);
    bridged_and_outlined(&mut s);
    let job = frozen_for(&s, "Cameo");
    *ends.1.lock().unwrap() = Some(job.profile.clone());
    let first = finished(&s, s.jobs.submit(job)).entry_id;
    let was = stored::design_head(d.config.path(), &log_entry(&d, &first)).unwrap();
    let kept = stored::design(d.config.path(), &first).unwrap();
    assert_eq!(kept.objects.len(), 5, "with the bridge and the outline");
    assert!(was.size_mm.0 > 20.0 && was.size_mm.1 > 10.0);
    let picture = |id: &str| read_picture_at(&design_file(&d, id));

    let s = Arc::new(Mutex::new(s));
    let file = save_file::stored(d.config.path(), &first).unwrap();
    let to = d.out.path().join("again.gpgl");
    let saved = save_file::save(&s, &file, &to, Taken::Refuse, Origin::User).unwrap();
    let again = |id: &str| {
        let id = unlocked::run_again(&s, id, None).unwrap();
        let view = finished(&s.lock().unwrap(), id);
        assert_eq!((&view.state, &view.not_stored), (&JobState::Done, &None));
        view.entry_id
    };
    let second = again(&first);
    let third = again(&second);
    for id in [saved.entry_id.unwrap(), second, third] {
        let entry = log_entry(&d, &id);
        let head = stored::design_head(d.config.path(), &entry).unwrap();
        assert_eq!(head.size_mm, was.size_mm);
        let design = stored::design(d.config.path(), &id).unwrap();
        assert_eq!(saved_as_a_project(&design), saved_as_a_project(&kept));
        assert_eq!(picture(&id), picture(&first));
        let want = Entry {
            id: EntryId(id),
            name: was.name.clone(),
            date: entry.date,
            ..was.clone()
        };
        assert_eq!(head, want);
    }
}

/// Test patterns belong to their project: a job that cuts one keeps no
/// design, and that is no failure.
#[test]
fn a_job_with_a_test_pattern_keeps_no_design() {
    let d = dirs();
    let (mut s, ends) = workshop(&d);
    let square = s.doc().document.objects[0].id;
    run(&mut s, "tools.test_patterns", json!({ "tests": ["peel"] }));
    let whole = frozen_for(&s, "Cameo");
    *ends.1.lock().unwrap() = Some(whole.profile.clone());
    let cameo = machine_named(&s, "Cameo");
    let knife = flatcraft_engine::commands::knife_for(&s.profiles, &cameo.profile_id);
    let only = BTreeSet::from([square]);
    let without = freeze(&s, s.doc().id(), &cameo, None, Some((&only, knife))).unwrap();

    let view = finished(&s, s.jobs.submit(without));
    assert_eq!((&view.state, &view.not_stored), (&JobState::Done, &None));
    assert!(design_file(&d, &view.entry_id).exists(), "left out");

    let first = finished(&s, s.jobs.submit(whole));
    let s = Mutex::new(s);
    let again = unlocked::run_again(&s, &first.entry_id, None).unwrap();
    let again = finished(&s.lock().unwrap(), again);
    for view in [first, again] {
        assert_eq!((&view.state, &view.not_stored), (&JobState::Done, &None));
        assert_eq!(look(d.config.path(), &view.entry_id), Ok(()));
        assert!(!design_file(&d, &view.entry_id).exists());
        assert_eq!(why_none(&d, &view.entry_id), NoDesign::Missing);
    }
}

/// An outline around an object that waits cannot be narrowed: the design is
/// refused, and nothing else of the job.
#[test]
fn a_design_that_cannot_be_kept_leaves_the_job() {
    let d = dirs();
    let mut s = session(&d);
    s.use_transports(Box::new(Ends::default()));
    let rect = |s: &mut Session, x: f64, y: f64, w: f64| {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="10mm" viewBox="0 0 {w} 10"><path d="M0 0H{w}V10H0Z"/></svg>"#
        );
        let id = import_svg(s, "r", &svg);
        run(
            s,
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": y }),
        );
        id
    };
    let c = rect(&mut s, 50.0, 10.0, 30.0);
    let a = rect(&mut s, 10.0, 10.0, 10.0);
    let b = rect(&mut s, 30.0, 10.0, 10.0);
    let lone = rect(&mut s, 120.0, 60.0, 10.0);
    let frame = json!({ "x": 10.0, "y": 10.0, "w": 27.0, "h": 11.0 });
    let group = json!({ "ids": [a, b, c], "frame": frame });
    run(&mut s, "group.auto_arrange", group);
    let around =
        json!({ "ids": [c, lone], "distance_mm": 2, "one_outline": true, "cut_original": true });
    run(&mut s, "object.offset", around);
    let preset = s.machines.list[0].profile_id.clone();
    let job = frozen_on(&s, &preset, None);
    let view = finished(&s, s.jobs.submit(job));
    assert_eq!(view.state, JobState::Done);
    assert_eq!(view.not_stored, None, "it can run again");
    let why = view.design_not_kept.expect("it says why");
    assert!(why.contains(take::OUTLINE_WAITS), "{why}");
    assert!(
        why.starts_with("The design of this job could not be kept"),
        "{why}"
    );
    assert_eq!(look(d.config.path(), &view.entry_id), Ok(()));
    assert!(cutlog::read(d.config.path()).get(&view.entry_id).is_some());
    assert!(!design_file(&d, &view.entry_id).exists());
}

/// A job of a project of format version 2 keeps the page it cuts.
#[test]
fn a_job_of_a_later_pdf_page_reads_back_the_same() {
    let d = dirs();
    let pdf = flatcraft_import::pdf::testing::pages_pdf(
        &[
            ("/MediaBox [0 0 200 200]", b"20 20 50 30 re S"),
            ("/MediaBox [0 0 200 200]", b"20 20 80 30 re S"),
        ],
        &[],
    );
    let mut doc = Document::new(flatcraft_core::document::JobSettings::single(
        "cameo2",
        "cardstock-light",
        "a4",
    ));
    let source = flatcraft_core::document::Source::Pdf {
        name: "s.pdf".into(),
        bytes: pdf.into(),
        page: 1,
        real_size: false,
    };
    let id = doc.add("second page".into(), source, vec![]);
    doc.get_mut(id).unwrap().transform.center_mm = Point::new(60.0, 60.0);
    let path = d.out.path().join("p.flatcraft");
    project::save(&doc, &path).unwrap();
    let mut s = session(&d);
    run(&mut s, "project.open", json!({ "path": path }));
    let width = s.doc().document.objects[0].local_bounds.width();
    assert!((width - 80.0 * 25.4 / 72.0).abs() < 0.01, "{width}");
    let job = frozen_on(&s, CAMEO, None);
    assert_same(&job, &there_and_back(&d, &job));
}

// ------------------------------------------------ mats that are lined up

/// Version 2 is only for a job with a mat 0.6.0 would call damaged, and what
/// it allows is no more than a mat a job can be cut on.
#[test]
fn only_a_mat_0_6_0_cannot_read_makes_a_newer_file() {
    let d = dirs();
    let job = small(&d);
    let used = job.profile.media.iter().position(|m| m.id == job.mat_id);
    let other = usize::from(used == Some(0));
    let version = |job: &FrozenJob| {
        let kept = there_and_back(&d, job);
        assert_same(job, &kept);
        let mut entries = unpack(&std::fs::read(file(&d)).unwrap());
        let head: Value = serde_json::from_slice(entry(&mut entries, "head.json")).unwrap();
        head["format_version"].as_u64().unwrap()
    };
    assert_eq!(version(&job), 1);
    // One that moved to the right is a mat of 0.6.0 too. One it does not use
    // counts as well: 0.6.0 checks all.
    let mut right = job.clone();
    right.profile.media[other].width_mm += 12.0;
    right.profile.media[other].grid.origin_x_mm = 12.0;
    assert_eq!(version(&right), 1);
    let mut above = job.clone();
    above.profile.media[other].grid.origin_y_mm = -12.0;
    assert_eq!(version(&above), 2);
    // Without room, but not the mat of the job.
    above.profile.media[other].grid.width_mm = 0.0;
    assert_eq!(version(&above), 2);

    // The mat of the job itself needs room, on write and on read.
    let mut no_room = job.clone();
    no_room.profile.media[used.unwrap()].grid.width_mm = 0.0;
    assert!(write(d.config.path(), &no_room, &logged()).is_err());
    let used = used.unwrap();
    version(&above);
    let grid = |v: &mut Value| v["profile"]["media"][used]["grid"]["width_mm"] = json!(0.0);
    let got = after(&d, |e| edit_json(e, "job.json", grid));
    assert_eq!(got, Err(Unusable::Damaged));
    // Version 1 is as strict as it was.
    let old = |v: &mut Value| v["format_version"] = json!(1);
    let got = after(&d, |e| edit_json(e, "head.json", old));
    assert_eq!(got, Err(Unusable::Damaged));
    let zero = |v: &mut Value| v["format_version"] = json!(0);
    let got = after(&d, |e| edit_json(e, "head.json", zero));
    assert_eq!(got, Err(Unusable::Damaged));
}

/// What a file of version 1 says of where the mat of the job lies is checked
/// too: it limits the area.
#[test]
fn a_version_1_file_has_a_mat_that_can_be_cut_on() {
    let d = dirs();
    let job = small(&d);
    write(d.config.path(), &job, &logged()).unwrap();
    let used = job.profile.media.iter().position(|m| m.id == job.mat_id);
    let used = used.unwrap();
    let other = usize::from(used == 0);
    let far =
        json!({ "plotter_mm": [12.0, 14.5], "mat_mm": [12.0, 14.5], "reach_mm": [9000.0, 9000.0] });
    for (key, bad) in [("free_edge_mm", json!(-1.0)), ("lies", far)] {
        let put = |at: usize| {
            let bad = bad.clone();
            move |v: &mut Value| v["profile"]["media"][at][key] = bad
        };
        let got = after(&d, |e| edit_json(e, "job.json", put(used)));
        assert_eq!(got, Err(Unusable::Damaged), "{key}");
        let of_step = |v: &mut Value| v["steps"][0]["media"][key] = bad.clone();
        let got = after(&d, |e| edit_json(e, "job.json", of_step));
        assert_eq!(got, Err(Unusable::Damaged), "{key} of the step");
        // Another mat is not looked at.
        let got = after(&d, |e| edit_json(e, "job.json", put(other)));
        assert!(got.is_ok(), "{key}");
    }
}
