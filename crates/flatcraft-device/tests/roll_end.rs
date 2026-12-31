//! The end of a job on a roll (hpgl.md section 5 and gpgl.md section 9, "The end of a job on a
//! roll"): behind the last cut with the carriage at 0, never further than the job already was,
//! and never on a mat.

use std::path::PathBuf;

use flatcraft_device::gpgl::{
    self, CheckedJob, CutSettings, EmitError, EmitPath, EmittedJob, GeometryKind, SafetyError,
    check_safe_for,
};
use flatcraft_device::hpgl;
use flatcraft_device::{
    GpglDialect, Grid, HpglVariant, JobEnd, JobFacts, JobLanguage, KnifeCompensation, Media,
    MediaKind, PlotterProfile, ProfileStore, Protocol,
};
use kurbo::Point;

const SETTINGS: CutSettings = CutSettings {
    speed: 5,
    force: 10,
    track_enhancing: false,
};

/// The end block in place of `H`, without the feed.
fn feed_block(end: u32) -> String {
    format!("L0\x03\\0,0\x03M{end},0\x03SO0\x03FN0\x03TB50,0\x03")
}

fn path(points: &[(f64, f64)]) -> EmitPath {
    EmitPath {
        points: points.iter().copied().map(Point::from).collect(),
        note: "path".into(),
        speeds: Vec::new(),
    }
}

/// Two shapes. The one that is cut last lies in the middle of the feed, so its end is neither the
/// lowest nor the furthest point; the furthest one is inside the first shape.
fn shapes() -> Vec<EmitPath> {
    vec![
        path(&[(20., 60.), (40., 90.), (60., 60.), (20., 60.)]),
        path(&[(100., 40.), (120., 30.)]),
    ]
}

fn preset(id: &str) -> PlotterProfile {
    ProfileStore::system().plotter(id).unwrap()
}

/// An HPGL machine with one 200 x 100 mm medium of `kind`.
fn hpgl_plotter(
    variant: HpglVariant,
    kind: MediaKind,
    swap_xy: bool,
    mirror: (bool, bool),
) -> PlotterProfile {
    let mut p = preset("file-output-gpgl-cameo2");
    p.protocol = Protocol::Hpgl {
        variant,
        speed: None,
        swap_xy,
        pacing: Default::default(),
        vs_range: None,
    };
    p.units_per_mm = 40.0;
    p.knife_compensation = KnifeCompensation::None;
    (p.axis.mirror_x, p.axis.mirror_y) = mirror;
    p.media = vec![Media {
        id: "m".into(),
        name: "m".into(),
        kind,
        width_mm: 200.0,
        height_mm: 100.0,
        grid: Grid {
            origin_x_mm: 0.0,
            origin_y_mm: 0.0,
            width_mm: 200.0,
            height_mm: 100.0,
        },
        calibrated: false,
        color: None,
        mat_code: None,
        free_edge_mm: None,
        lies: None,
    }];
    p
}

/// Every form with and without the swap and each mirror.
fn hpgl_machines(
    kind: MediaKind,
) -> impl Iterator<Item = (HpglVariant, bool, bool, PlotterProfile)> {
    HpglVariant::ALL.into_iter().flat_map(move |v| {
        (0..8u8).map(move |bits| {
            let (swap, mx, my) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            (v, swap, my, hpgl_plotter(v, kind, swap, (mx, my)))
        })
    })
}

fn emit_hpgl(paths: &[EmitPath], p: &PlotterProfile, end: JobEnd) -> Result<EmittedJob, EmitError> {
    hpgl::emit_job_ending(paths, GeometryKind::Tip, p, "m", end)
}

fn emit_gpgl(paths: &[EmitPath], p: &PlotterProfile, media: &str, end: JobEnd) -> EmittedJob {
    let geometry = match p.knife_compensation {
        KnifeCompensation::Host { offset_mm, .. } => GeometryKind::HostAxis { offset_mm },
        _ => GeometryKind::Tip,
    };
    gpgl::emit_job_ending(paths, geometry, p, media, &SETTINGS, end).unwrap()
}

fn text(job: &EmittedJob) -> String {
    String::from_utf8(job.bytes.clone()).unwrap()
}

fn facts(bytes: &[u8], language: JobLanguage, swap_xy: bool) -> Option<JobFacts> {
    CheckedJob::check(EmittedJob {
        bytes: bytes.to_vec(),
        listing: vec![],
        collapsed: vec![],
        language,
    })
    .unwrap_or_else(|e| panic!("{:?}: {e}", String::from_utf8_lossy(bytes)))
    .facts(swap_xy)
}

#[test]
fn every_hpgl_form_on_a_roll_ends_at_the_furthest_feed() {
    let mut ran = 0;
    for (v, swap, mirror_y, p) in hpgl_machines(MediaKind::Roll) {
        let name = format!("{v:?}, swap {swap}, {:?}", p.axis);
        let before = emit_hpgl(&shapes(), &p, JobEnd::Origin).unwrap();
        let job = emit_hpgl(&shapes(), &p, JobEnd::BehindLastCut).unwrap();
        // Without a mirror the furthest point is y = 90, with it the one at y = 30.
        let feed = if mirror_y { 70 * 40 } else { 90 * 40 };
        let end = if swap {
            format!("PU{feed},0;")
        } else {
            format!("PU0,{feed};")
        };
        // Nothing but the end changed.
        let want = text(&before).replace("PU0,0;", &end);
        assert_ne!(want, text(&before));
        assert_eq!(text(&job), want, "{name}");
        assert_eq!(hpgl::check_safe(&job.bytes, v), Ok(()), "{name}");
        // The listing shows it, and says what it does.
        let line = job
            .listing
            .iter()
            .find(|l| l.command == end.trim_end_matches(';'))
            .unwrap_or_else(|| panic!("{name}: not in the listing"));
        assert_eq!(line.note, "Lift and stop behind the last cut", "{name}");
        assert_eq!(job.listing.len(), before.listing.len());
        // The way there is no part of the job's box.
        let of = |j: &EmittedJob| facts(&j.bytes, j.language, swap).unwrap();
        assert_eq!(of(&job), of(&before), "{name}");
        assert_eq!(of(&job).y[1], feed, "{name}");
        ran += 1;
    }
    assert_eq!(ran, 48);
}

#[test]
fn on_a_mat_no_byte_changes() {
    for (v, swap, _, p) in hpgl_machines(MediaKind::Mat) {
        assert_eq!(
            emit_hpgl(&shapes(), &p, JobEnd::BehindLastCut),
            hpgl::emit_job(&shapes(), GeometryKind::Tip, &p, "m"),
            "{v:?} {swap}"
        );
    }
    let mut mats = 0;
    for id in [
        "silhouette-cameo-2",
        "silhouette-cameo-3",
        "silhouette-cameo-4",
    ] {
        let p = preset(id);
        for m in p.media.iter().filter(|m| m.kind == MediaKind::Mat) {
            let job = emit_gpgl(&shapes(), &p, &m.id, JobEnd::BehindLastCut);
            assert_eq!(job, emit_gpgl(&shapes(), &p, &m.id, JobEnd::Origin), "{id}");
            assert!(job.bytes.ends_with(b"\x03H\x03"), "{id} {}", m.id);
            mats += 1;
        }
    }
    assert!(mats >= 3);
}

#[test]
fn the_end_stands_where_the_old_one_did() {
    // The last `VS` before it, `SP0;` and the padding after it.
    let mut p = hpgl_plotter(
        HpglVariant::PenSelect,
        MediaKind::Roll,
        false,
        (false, false),
    );
    p.protocol = Protocol::Hpgl {
        variant: HpglVariant::PenSelect,
        speed: Some(20),
        swap_xy: false,
        pacing: Default::default(),
        vs_range: None,
    };
    p.knife_compensation = KnifeCompensation::Host {
        offset_mm: 0.25,
        pivot_threshold_deg: 0.0,
    };
    let slow = EmitPath {
        speeds: vec![5, 5],
        ..path(&[(10., 10.), (20., 50.)])
    };
    let geometry = GeometryKind::HostAxis { offset_mm: 0.25 };
    let job = hpgl::emit_job_ending(&[slow], geometry, &p, "m", JobEnd::BehindLastCut).unwrap();
    assert_eq!(
        text(&job),
        "IN;SP1;VS20;VS5;PU;PA400,400;PD;PA800,2000;VS20;PU0,2000;SP0; "
    );
    assert_eq!(hpgl::check_safe(&job.bytes, HpglVariant::PenSelect), Ok(()));
}

#[test]
fn a_path_that_is_left_out_does_not_count() {
    let p = hpgl_plotter(HpglVariant::Plain, MediaKind::Roll, false, (false, false));
    // The second path rounds to one point, far behind the first.
    let paths = [
        path(&[(10., 10.), (20., 10.)]),
        path(&[(50., 95.), (50.001, 95.)]),
    ];
    let job = emit_hpgl(&paths, &p, JobEnd::BehindLastCut).unwrap();
    assert_eq!(job.collapsed, [1]);
    assert!(text(&job).ends_with("PU0,400; "), "{}", text(&job));
}

#[test]
fn a_job_with_nothing_to_cut_stays_an_error() {
    let p = hpgl_plotter(HpglVariant::Plain, MediaKind::Roll, false, (false, false));
    assert_eq!(
        emit_hpgl(&[], &p, JobEnd::BehindLastCut),
        Err(EmitError::EmptyJob)
    );
    assert_eq!(
        gpgl::emit_job_ending(
            &[],
            GeometryKind::Tip,
            &preset("silhouette-cameo-2"),
            "no-mat",
            &SETTINGS,
            JobEnd::BehindLastCut
        ),
        Err(EmitError::EmptyJob)
    );
}

#[test]
fn a_cut_on_the_edge_ends_on_the_edge() {
    // The furthest point the medium allows is the end, not one unit more.
    for (v, swap, my, p) in hpgl_machines(MediaKind::Roll) {
        let edge = path(&[(0., 0.), (200., 100.)]);
        let job = emit_hpgl(&[edge], &p, JobEnd::BehindLastCut).unwrap();
        let end = if swap { "PU4000,0;" } else { "PU0,4000;" };
        assert!(
            text(&job).contains(end),
            "{v:?} {swap} {my}: {}",
            text(&job)
        );
        // A line at the origin has nowhere else to go.
        let y = if my { 100. } else { 0. };
        let job = emit_hpgl(&[path(&[(10., y), (50., y)])], &p, JobEnd::BehindLastCut).unwrap();
        assert!(
            text(&job).contains("PU0,0;"),
            "{v:?} {swap}: {}",
            text(&job)
        );
        assert_eq!(hpgl::check_safe(&job.bytes, v), Ok(()));
        assert!(facts(&job.bytes, job.language, swap).is_some());
    }
}

/// The five PA forms and the Jinka form, as a job of one line from (10, 20) to (30, 40) that ends
/// with `end`.
fn job_ending(v: HpglVariant, end: &str) -> Vec<u8> {
    let (sep, trailer) = match v {
        HpglVariant::Plain | HpglVariant::PenSelect => ("", " ".to_string()),
        HpglVariant::JinkaPage => ("", "\r\n".into()),
        HpglVariant::LinePerCommand => ("\n", " ".into()),
        HpglVariant::LinePerCommandCrLf => ("\r\n", " ".into()),
        HpglVariant::LinePerCommandPadded => ("\n", format!("@ @{}", " ".repeat(101))),
    };
    let commands = match v {
        HpglVariant::JinkaPage => format!("IN PU10,20 PD30,40 {end} PG"),
        HpglVariant::PenSelect => format!("IN SP1 PU PA10,20 PD PA30,40 {end} SP0"),
        _ => format!("IN PU PA10,20 PD PA30,40 {end}"),
    };
    let mut out = String::new();
    for c in commands.split(' ') {
        out += c;
        out += ";";
        out += sep;
    }
    (out + &trailer).into_bytes()
}

#[test]
fn the_check_takes_an_end_at_the_side_inside_the_job_and_no_other() {
    for v in HpglVariant::ALL {
        for good in [
            "PU0,0", "PU10,0", "PU30,0", "PU17,0", "PU0,20", "PU0,40", "PU0,31",
        ] {
            assert_eq!(
                hpgl::check_safe(&job_ending(v, good), v),
                Ok(()),
                "{v:?} {good}"
            );
        }
        for bad in [
            "PU31,0",
            "PU9,0",
            "PU0,41",
            "PU0,19",
            "PU1,20",
            "PU30,40",
            "PU10,20",
            "PU30,1",
            "PU9999999,0",
            "PU-1,0",
            "PU30",
            "PU30,0,30,0",
            "PU",
        ] {
            let got = hpgl::check_safe(&job_ending(v, bad), v);
            assert!(got.is_err(), "{v:?} {bad}");
            assert!(
                !matches!(got, Err(SafetyError::HpglNotTerminated)),
                "{v:?} {bad}: {got:?}"
            );
        }
        // Two ends are none.
        assert!(hpgl::check_safe(&job_ending(v, "PU30,0 PU0,0"), v).is_err());
    }
    // A job without a cut can only go back.
    assert_eq!(hpgl::check_safe(b"IN;PU0,0; ", HpglVariant::Plain), Ok(()));
    assert!(hpgl::check_safe(b"IN;PU5,0; ", HpglVariant::Plain).is_err());
    assert!(hpgl::check_safe(b"IN;PU5,0;PG;\r\n", HpglVariant::JinkaPage).is_err());
}

#[test]
fn a_job_that_stops_after_the_new_end_is_not_terminated() {
    let job = job_ending(HpglVariant::LinePerCommandPadded, "PU0,40");
    for cut in [1, 50, 101, 103, 104] {
        assert_eq!(
            hpgl::check_safe(&job[..job.len() - cut], HpglVariant::LinePerCommandPadded),
            Err(SafetyError::HpglNotTerminated),
            "{cut}"
        );
    }
}

#[test]
fn an_end_with_the_carriage_out_has_no_facts() {
    // The check does not know which number is the carriage. The facts do, and a stored job without
    // facts is never sent.
    for v in HpglVariant::ALL {
        let lang = JobLanguage::Hpgl(v);
        let home = facts(&job_ending(v, "PU0,0"), lang, false).unwrap();
        assert_eq!((home.x, home.y), ([10, 30], [20, 40]));
        assert_eq!(
            facts(&job_ending(v, "PU0,40"), lang, false).as_ref(),
            Some(&home)
        );
        assert_eq!(facts(&job_ending(v, "PU30,0"), lang, false), None, "{v:?}");
        let home = facts(&job_ending(v, "PU0,0"), lang, true).unwrap();
        assert_eq!(
            facts(&job_ending(v, "PU30,0"), lang, true).as_ref(),
            Some(&home)
        );
        assert_eq!(facts(&job_ending(v, "PU0,40"), lang, true), None, "{v:?}");
    }
}

#[test]
fn the_testers_job_passes_and_its_end_is_no_part_of_the_box() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/protocol/vectors/hpgl/jinka-signmaster-250mm.plt");
    let bytes = std::fs::read(file).unwrap();
    let v = HpglVariant::JinkaPage;
    assert_eq!(hpgl::check_safe(&bytes, v), Ok(()));
    let f = facts(&bytes, JobLanguage::Hpgl(v), true).unwrap();
    assert_eq!((f.x, f.y), ([97, 10097], [81, 95]));
}

// ------------------------------------------------------------ Silhouette

const DIALECTS: [(&str, GpglDialect); 3] = [
    ("silhouette-cameo-2", GpglDialect::Cameo12),
    ("silhouette-cameo-3", GpglDialect::Cameo3Plus),
    ("silhouette-cameo-4", GpglDialect::Cameo4Plus),
];

#[test]
fn the_feed_block_is_switched_off() {
    // On only after the bench test on the Cameo 2 (gpgl.md section 9).
    const { assert!(!gpgl::FEED_BLOCK_ON_A_ROLL) };
}

#[test]
fn a_silhouette_job_on_a_roll_ends_with_the_feed_block() {
    for (id, dialect) in DIALECTS {
        for mirror_y in [false, true] {
            let mut p = preset(id);
            p.axis.mirror_y = mirror_y;
            let roll = p.media.iter().find(|m| m.kind == MediaKind::Roll).unwrap();
            let (roll, height, origin) = (roll.id.clone(), roll.height_mm, roll.grid.origin_y_mm);
            let before = emit_gpgl(&shapes(), &p, &roll, JobEnd::Origin);
            assert!(before.bytes.ends_with(b"\x03H\x03"));
            let job = emit_gpgl(&shapes(), &p, &roll, JobEnd::BehindLastCut);
            let far = if mirror_y {
                height - 30.0 - origin
            } else {
                90.0 + origin
            };
            let end = (far * 20.0).round() as u32;
            let body = text(&before);
            let want = body.strip_suffix("H\x03").unwrap().to_owned() + &feed_block(end);
            assert_eq!(text(&job), want, "{id} {mirror_y}");
            assert_eq!(check_safe_for(&job.bytes, dialect), Ok(()), "{id}");
            // The box is that of the cuts, and everything else reads the same.
            let of = |j: &EmittedJob| facts(&j.bytes, j.language, false).unwrap();
            assert_eq!(of(&job), of(&before), "{id}");
            assert_eq!(of(&job).y[1], end, "{id}");
            // The listing says the same as the decoder.
            let decoded: Vec<_> = gpgl::decode(&job.bytes);
            assert_eq!(decoded.len(), job.listing.len());
            let last = job.listing.len() - 6;
            for (line, d) in job.listing[last..].iter().zip(&decoded[last..]) {
                assert_eq!(line.note, d.meaning, "{line:?}");
            }
            assert_eq!(job.listing[last + 3].command, "SO0");
            assert_eq!(job.listing[last + 3].note, "set origin here");
        }
    }
}

/// A valid setup and one line from feed 100 to feed 300, then `end` (commands with a space between
/// them).
fn gpgl_bytes(dialect: GpglDialect, mat_code: &str, end: &str) -> Vec<u8> {
    let setup = match dialect {
        GpglDialect::Cameo12 => {
            "!5 FX10 FC18 FY1 FN0 TB50,0 \\0,0 Z6096,6096 L0 FE0,0 FF0,0,0".to_string()
        }
        _ => {
            format!("{mat_code} FN0 TB50,0 \\0,0 Z6096,6096 !5,1 FX10,1 FE0,1 FF0,0,1 FC18,1,1 L0")
        }
    };
    let mut out = b"\x1b\x04".to_vec();
    for c in format!("{setup} M100,50 D300,70,200,90 {end}").split_whitespace() {
        out.extend_from_slice(c.as_bytes());
        out.push(3);
    }
    out
}

#[test]
fn the_check_takes_exactly_one_of_the_two_ends() {
    const BLOCK: &str = "L0 \\0,0 M300,0 SO0 FN0 TB50,0";
    for (_, d) in DIALECTS {
        let check = |end: &str| check_safe_for(&gpgl_bytes(d, "TG0", end), d);
        assert_eq!(check("H"), Ok(()));
        assert_eq!(check(BLOCK), Ok(()), "{d:?}");
        for feed in [100, 200] {
            assert_eq!(check(&BLOCK.replace("300", &feed.to_string())), Ok(()));
        }
        for bad in [
            // Both, in each order.
            &format!("H {BLOCK}"),
            &format!("{BLOCK} H"),
            // None.
            "",
            "L0 \\0,0 M300,0",
            // Outside the cuts, or with the carriage out.
            &BLOCK.replace("300", "301"),
            &BLOCK.replace("300", "99"),
            &BLOCK.replace("300", "0"),
            &BLOCK.replace("M300,0", "M300,1"),
            &BLOCK.replace("300", "0300"),
            // Not whole, or in another order.
            "M300,0 SO0",
            "M300,0 SO0 H",
            "\\0,0 M300,0 SO0 FN0 TB50,0",
            "L0 M300,0 SO0 FN0 TB50,0",
            "L0 \\0,0 SO0 FN0 TB50,0",
            "L0 \\0,0 M300,0 FN0 TB50,0",
            "L0 \\0,0 M300,0 SO0 TB50,0",
            "L0 \\0,0 M300,0 SO0 FN0",
            "L0 \\0,0 M300,0 SO0 FN0 TB50,1",
            "L0 \\0,0 M300,0 SO1 FN0 TB50,0",
            "L0 \\0,0 D300,0 SO0 FN0 TB50,0",
            "L0 \\0,1 M300,0 SO0 FN0 TB50,0",
            &format!("{BLOCK} {BLOCK}"),
            &format!("{BLOCK} M100,50 D200,70 H"),
        ] {
            assert!(check(bad).is_err(), "{d:?} {bad}");
        }
        // The last command must be closed.
        let whole = gpgl_bytes(d, "TG0", BLOCK);
        for cut in 1..=feed_block(300).len() {
            assert!(
                check_safe_for(&whole[..whole.len() - cut], d).is_err(),
                "{d:?} {cut}"
            );
        }
    }
    // Nothing was cut, so there is no place to stop at.
    let empty = format!("\x1b\x04{}", feed_block(0));
    assert!(check_safe_for(empty.as_bytes(), GpglDialect::Cameo12).is_err());
}

#[test]
fn the_feed_block_needs_the_code_of_a_roll() {
    const BLOCK: &str = "L0 \\0,0 M300,0 SO0 FN0 TB50,0";
    for d in [GpglDialect::Cameo3Plus, GpglDialect::Cameo4Plus] {
        assert_eq!(check_safe_for(&gpgl_bytes(d, "TG0", BLOCK), d), Ok(()));
        for code in ["TG1", "TG9", "TG0 TG1", ""] {
            assert!(
                check_safe_for(&gpgl_bytes(d, code, BLOCK), d).is_err(),
                "{d:?} {code}"
            );
        }
        assert_eq!(check_safe_for(&gpgl_bytes(d, "TG1", "H"), d), Ok(()));
    }
}

#[test]
fn the_shared_roll_end_vectors_hold() {
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/protocol/vectors/roll-end/gpgl-safety.json");
    let v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let cases = v["cases"].as_array().unwrap();
    for case in cases {
        let label = &case["name"];
        let dialect: GpglDialect = serde_json::from_value(case["dialect"].clone()).unwrap();
        let bytes: Vec<u8> = case["bytes"]
            .as_str()
            .unwrap()
            .chars()
            .map(|c| u8::try_from(u32::from(c)).unwrap())
            .collect();
        let got = match check_safe_for(&bytes, dialect) {
            Ok(()) => "ok",
            Err(SafetyError::Unrecognised { .. }) => "unrecognised",
            Err(SafetyError::NotTerminated) => "not_terminated",
            Err(e) => panic!("{label}: {e:?}"),
        };
        assert_eq!(got, case["result"], "{label}");
    }
    assert_eq!(cases.len(), 13);
}
