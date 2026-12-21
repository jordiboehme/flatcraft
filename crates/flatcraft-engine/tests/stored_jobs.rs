//! The file a job's frozen data is kept in (`jobs::stored`): what goes in
//! comes back, and a file that was changed, cut short or blown up is
//! refused, since a job read from it can run on a real plotter.

mod common;

use std::collections::BTreeSet;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use common::{Dirs, LETTER_O, dirs, import_svg, run, session};
use flatcraft_core::document::{Mirror, ObjectId};
use flatcraft_device::{HpglPacing, Protocol};
use flatcraft_engine::calibrate;
use flatcraft_engine::cutlog::Calibration;
use flatcraft_engine::jobs::freeze::freeze_built;
use flatcraft_engine::jobs::stored::{
    self, Logged, NotKept, StoredJob, Unusable, WriteError, look, not_kept, read, write,
};
use flatcraft_engine::jobs::{FrozenJob, FrozenStep, Payload, freeze};
use flatcraft_engine::session::Session;
use flatcraft_path::Toolpath;
use kurbo::Point;
use serde_json::{Value, json};
use sha2::Digest;

const ID: &str = "18c2f-0";
const CAMEO: &str = "silhouette-cameo-2";
const JINKA: &str = "jinka-xl-pro-1351";
const EXPORT: &str = "cricut-design-space-svg";

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z"/></svg>"#;

/// Curves with coordinates that are no whole micrometres.
const BLOB: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="21mm" height="21mm" viewBox="0 0 21 21"><path fill="red" d="M 1.23456789 10C1 4.7654321 5.1 1 10 1.00001Q20 1 20 10.3333333333T10 20ZM8 8H12V12H8Z"/></svg>"#;

/// The open document frozen for a machine with the preset `preset`.
fn frozen_on(s: &Session, preset: &str, only: Option<&[u64]>) -> FrozenJob {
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
        ..a.clone()
    };
    assert_eq!(&rest, b);
}

// ------------------------------------------------------------ the archive

type Entries = Vec<(String, Vec<u8>)>;

fn unpack(bytes: &[u8]) -> Entries {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut data = Vec::new();
            f.read_to_end(&mut data).unwrap();
            (f.name().unwrap().into_owned(), data)
        })
        .collect()
}

fn pack(entries: &Entries) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        z.start_file(name.as_str(), zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn entry<'a>(entries: &'a mut Entries, name: &str) -> &'a mut Vec<u8> {
    &mut entries
        .iter_mut()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .1
}

/// Changes the JSON entry `name`.
fn edit_json(entries: &mut Entries, name: &str, change: impl FnOnce(&mut Value)) {
    let data = entry(entries, name);
    let mut v: Value = serde_json::from_slice(data).unwrap();
    change(&mut v);
    *data = serde_json::to_vec(&v).unwrap();
}

/// Writes the right lengths and hashes into `job.json`, as somebody who
/// changes a file on purpose would.
fn rehash(entries: &mut Entries) {
    let sums: serde_json::Map<String, Value> = entries
        .iter()
        .filter(|(n, _)| n != "head.json" && n != "job.json")
        .map(|(n, data)| {
            let hex: String = sha2::Sha256::digest(data)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect();
            (n.clone(), json!({ "len": data.len(), "sha256": hex }))
        })
        .collect();
    edit_json(entries, "job.json", |v| v["entries"] = sums.into());
}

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
    let head = br#"{"kind":"flatcraft-recent-job","format_version":2,"entry":{"id":7}}"#;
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
    let mut refused = 0;
    for i in (0..good.len()).step_by(7) {
        let mut bad = good.clone();
        bad[i] ^= 0xff;
        std::fs::write(file(&d), &bad).unwrap();
        match read(d.config.path(), ID) {
            Err(_) => refused += 1,
            Ok(job) => assert_eq!(job, kept, "byte {i}"),
        }
        let _ = look(d.config.path(), ID);
    }
    assert!(refused > 0);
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
    let job = frozen_on(&s, CAMEO, None);
    write(d.config.path(), &job, &logged()).unwrap();
    let changes: [(&str, &str, Value); 13] = [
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
