//! The Cameo3+ and Cameo4+ job bytes (docs/protocol/gpgl.md section 10).

use flatcraft_device::gpgl::*;
use flatcraft_device::*;
use kurbo::Point;

/// The section 10 test input as fixed values: the File Output (GPGL Cameo 2) plotter with its Mat
/// 12x12 (physical 304.8 x 330.2 mm, grid 304.8 x 304.8 mm at 0,0), firmware blade offset FC18,
/// speed 1-10 and force 1-33. Fixed here, so an edit of a shipped preset cannot change the golden
/// bytes while section 10 stays the same.
const SECTION_10_PLOTTER: &str = r#"id = "section-10"
name = "Section 10 test input"
vendor = "Silhouette"
model = "Cameo 2"
protocol = { Gpgl = { dialect = "Cameo12" } }
transport = { File = { extension = "gpgl" } }
units_per_mm = 20.0
scale_x = 1.0
scale_y = 1.0
knife_compensation = { Firmware = { fc = 18 } }
ring_direction = "ccw"
blade_offset_mm = 0.25
material_machine = "silhouette-cameo-2"
speed_range = [1, 10]
force_range = [1, 33]
passes_range = [1, 20]
flatten_tolerance_mm = 0.01
media = [
  { id = "mat-12x12", name = "Mat 12x12", kind = "Mat", width_mm = 304.8, height_mm = 330.2, calibrated = false, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 304.8 } },
  { id = "mat-12x24", name = "Mat 12x24", kind = "Mat", width_mm = 304.8, height_mm = 635.0, calibrated = false, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 609.6 } },
  { id = "no-mat", name = "No mat", kind = "NoMat", width_mm = 304.8, height_mm = 3000.0, calibrated = false, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 3000.0 } },
]

[axis]
mirror_x = false
mirror_y = false

[capabilities]
track_enhancing = true
registration_marks = false
auto_blade = false
"#;

/// The section 10 test input with `dialect` and two tool holders.
fn plotter(dialect: GpglDialect) -> PlotterProfile {
    let mut p: PlotterProfile = toml::from_str(SECTION_10_PLOTTER).unwrap();
    p.protocol = Protocol::Gpgl { dialect };
    p.holders = 2;
    p
}

fn settings() -> CutSettings {
    CutSettings {
        speed: 5,
        force: 10,
        track_enhancing: false,
    }
}

/// The 20 mm square of section 10.
fn square() -> Vec<EmitPath> {
    vec![EmitPath {
        points: [(10., 10.), (30., 10.), (30., 30.), (10., 30.), (10., 10.)]
            .into_iter()
            .map(Point::from)
            .collect(),
        note: "square".into(),
        speeds: Vec::new(),
    }]
}

fn emit(p: &PlotterProfile, media: &str, s: &CutSettings) -> Result<EmittedJob, EmitError> {
    emit_job(&square(), GeometryKind::Tip, p, media, s)
}

fn text(job: &EmittedJob) -> String {
    String::from_utf8(job.bytes.clone()).unwrap()
}

// PROVISIONAL golden (docs/protocol/gpgl.md section 10): re-check against
// captures of the vendor software
#[test]
fn cameo3plus_job_bytes_match_section_10() {
    let job = emit(&plotter(GpglDialect::Cameo3Plus), "mat-12x12", &settings()).unwrap();
    assert_eq!(
        text(&job),
        "\x1b\x04TG1\x03FN0\x03TB50,0\x03\\0,0\x03Z6604,6096\x03J1\x03!5,1\x03FX10,1\x03FE0,1\x03FF0,0,1\x03FF0,0,1\x03FC0,1,1\x03FC18,1,1\x03L0\x03M200,200\x03D200,600,600,600,600,200,200,200\x03H\x03"
    );
    assert_eq!(job.language, JobLanguage::Gpgl(GpglDialect::Cameo3Plus));
    assert_eq!(job.listing.len(), 18);
    CheckedJob::check(job).unwrap();
}

// PROVISIONAL golden (docs/protocol/gpgl.md section 10): re-check against
// captures of the vendor software
#[test]
fn cameo4plus_job_bytes_match_section_10() {
    let job = emit(&plotter(GpglDialect::Cameo4Plus), "mat-12x12", &settings()).unwrap();
    assert_eq!(
        text(&job),
        "\x1b\x04TG1\x03FN0\x03TB50,0\x03\\0,0\x03Z6604,6096\x03J1\x03FX10,1\x03TJ0\x03!5,1\x03FC0,1,1\x03FE0,1\x03FF0,0,1\x03FF0,0,1\x03FX10,1\x03TJ3\x03FC18,1,1\x03L0\x03M200,200\x03D200,600,600,600,600,200,200,200\x03H\x03"
    );
    assert_eq!(job.language, JobLanguage::Gpgl(GpglDialect::Cameo4Plus));
    assert_eq!(job.listing.len(), 21);
    CheckedJob::check(job).unwrap();
}

#[test]
fn one_holder_has_no_j1() {
    for d in [GpglDialect::Cameo3Plus, GpglDialect::Cameo4Plus] {
        let mut p = plotter(d);
        let two = text(&emit(&p, "mat-12x12", &settings()).unwrap());
        p.holders = 1;
        let job = emit(&p, "mat-12x12", &settings()).unwrap();
        let one = text(&job);
        assert!(
            !one.split('\x03').any(|c| c.starts_with('J')),
            "{d:?}: {one:?}"
        );
        assert_eq!(one, two.replace("J1\x03", ""), "{d:?}");
        CheckedJob::check(job).unwrap();
    }
}

#[test]
fn holders_other_than_one_or_two_are_refused() {
    for d in [
        GpglDialect::Cameo12,
        GpglDialect::Cameo3Plus,
        GpglDialect::Cameo4Plus,
    ] {
        for h in [0, 3, 255] {
            let mut p = plotter(d);
            p.holders = h;
            let err = emit(&p, "mat-12x12", &settings()).unwrap_err();
            assert!(
                matches!(err, EmitError::InvalidProfile { .. }),
                "{d:?} {h}: {err:?}"
            );
        }
    }
}

#[test]
fn track_enhancing_sends_fy0_and_never_fy1() {
    for d in [GpglDialect::Cameo3Plus, GpglDialect::Cameo4Plus] {
        let p = plotter(d);
        let off = text(&emit(&p, "mat-12x12", &settings()).unwrap());
        assert!(!off.contains("FY"), "{d:?}: {off:?}");
        let on = CutSettings {
            track_enhancing: true,
            ..settings()
        };
        let job = emit(&p, "mat-12x12", &on).unwrap();
        assert_eq!(
            text(&job),
            off.replace("L0\x03", "FY0\x03L0\x03"),
            "{d:?}: FY0 right before L0"
        );
        CheckedJob::check(job).unwrap();
        assert_eq!(
            GpglCommand::TrackEnhancing(false).to_bytes(d),
            Err(EmitError::DialectNotSupported),
            "{d:?}: FY1 is never built"
        );
    }
}

/// A mat with a grid of `w` x `h` mm at 0,0.
fn mat(id: &str, w: f64, h: f64) -> Media {
    Media {
        id: id.into(),
        name: id.into(),
        kind: MediaKind::Mat,
        width_mm: w,
        height_mm: h + 25.4,
        grid: Grid {
            origin_x_mm: 0.0,
            origin_y_mm: 0.0,
            width_mm: w,
            height_mm: h,
        },
        calibrated: false,
        color: None,
        mat_code: None,
        free_edge_mm: None,
        lies: None,
    }
}

fn tg(job: &EmittedJob) -> String {
    let t = text(job);
    let start = t.find("TG").unwrap();
    t[start..start + t[start..].find('\x03').unwrap()].to_string()
}

#[test]
fn a_set_mat_code_wins_over_the_grid() {
    for d in [GpglDialect::Cameo3Plus, GpglDialect::Cameo4Plus] {
        let mut p = plotter(d);
        // A 15x15 inch mat whose grid is only 372 mm wide (the machine cuts 372 mm).
        let mut m = mat("m15-372", 372.0, 381.0);
        assert!(
            emit(
                &{
                    let mut q = p.clone();
                    q.media.push(m.clone());
                    q
                },
                "m15-372",
                &settings()
            )
            .is_err(),
            "no code from a 372 mm grid"
        );
        m.mat_code = Some(8);
        p.media.push(m);
        let job = emit(&p, "m15-372", &settings()).unwrap();
        assert_eq!(tg(&job), "TG8", "{d:?}");
        CheckedJob::check(job).unwrap();
        // A code that is not one of the five is refused.
        let mut bad = mat("bad", 372.0, 381.0);
        bad.mat_code = Some(3);
        p.media.push(bad);
        assert!(matches!(
            emit(&p, "bad", &settings()).unwrap_err(),
            EmitError::NoMatCode { .. }
        ));
    }
}

#[test]
fn the_mat_code_comes_from_the_grid_in_whole_inches() {
    for d in [GpglDialect::Cameo3Plus, GpglDialect::Cameo4Plus] {
        let mut p = plotter(d);
        p.media.push(mat("m15", 381.0, 381.0));
        p.media.push(mat("m24", 609.6, 609.6));
        p.media.push(mat("m12x24", 304.8, 609.6));
        for (media, want) in [
            ("mat-12x12", "TG1"),
            ("mat-12x24", "TG2"),
            ("m12x24", "TG2"),
            ("m15", "TG8"),
            ("m24", "TG9"),
            ("no-mat", "TG0"),
        ] {
            let job = emit(&p, media, &settings()).unwrap();
            assert_eq!(tg(&job), want, "{d:?} {media}");
            CheckedJob::check(job).unwrap();
        }
    }
}

#[test]
fn a_mat_without_a_code_is_refused() {
    for d in [GpglDialect::Cameo3Plus, GpglDialect::Cameo4Plus] {
        let mut p = plotter(d);
        p.media.push(mat("a4", 210.0, 297.0));
        p.media.push(mat("almost", 300.0, 300.0));
        p.media.push(mat("turned", 609.6, 304.8));
        p.media.push(mat("off", 304.8 + 0.2, 304.8));
        for media in ["a4", "almost", "turned", "off"] {
            let err = emit(&p, media, &settings()).unwrap_err();
            assert!(
                matches!(&err, EmitError::NoMatCode { id, .. } if id == media),
                "{d:?} {media}: {err:?}"
            );
            assert!(!err.to_string().contains('\u{2014}'));
        }
    }
    // Cameo12 sends no TG and takes any mat.
    let mut p = plotter(GpglDialect::Cameo12);
    p.media.push(mat("a4", 210.0, 297.0));
    assert!(emit(&p, "a4", &settings()).is_ok());
}

#[test]
fn protocol_ranges_follow_the_dialect() {
    let with = |d, speed: [u8; 2], force: [u8; 2]| {
        let mut p = plotter(d);
        p.speed_range = speed;
        p.force_range = force;
        p
    };
    let s = |speed, force| CutSettings {
        speed,
        force,
        track_enhancing: false,
    };
    let range_err = |r: Result<EmittedJob, EmitError>, field: &str, max: i64| match r {
        Err(EmitError::OutOfRange {
            field: f, max: m, ..
        }) => f == field && m == max,
        _ => false,
    };
    // Cameo3+: speed 1-10, force 1-33, even when the preset says more.
    let p3 = with(GpglDialect::Cameo3Plus, [1, 30], [1, 40]);
    assert!(emit(&p3, "mat-12x12", &s(10, 33)).is_ok());
    assert!(range_err(emit(&p3, "mat-12x12", &s(11, 10)), "speed", 10));
    assert!(range_err(emit(&p3, "mat-12x12", &s(5, 34)), "force", 33));
    // Cameo4+: speed 1-30, force 1-40, narrowed by the preset.
    let p4 = with(GpglDialect::Cameo4Plus, [1, 30], [1, 40]);
    let job = emit(&p4, "mat-12x12", &s(30, 40)).unwrap();
    assert!(text(&job).contains("!30,1\x03"));
    assert!(text(&job).contains("FX40,1\x03"));
    CheckedJob::check(job).unwrap();
    let p4_wide = with(GpglDialect::Cameo4Plus, [1, 99], [1, 99]);
    assert!(range_err(
        emit(&p4_wide, "mat-12x12", &s(31, 10)),
        "speed",
        30
    ));
    assert!(range_err(
        emit(&p4_wide, "mat-12x12", &s(5, 41)),
        "force",
        40
    ));
    let p4_narrow = with(GpglDialect::Cameo4Plus, [1, 10], [1, 33]);
    assert!(range_err(
        emit(&p4_narrow, "mat-12x12", &s(11, 10)),
        "speed",
        10
    ));
    assert!(range_err(
        emit(&p4_narrow, "mat-12x12", &s(5, 34)),
        "force",
        33
    ));
    // Hand-built commands are checked against the dialect too.
    assert!(
        GpglCommand::Speed(30)
            .to_bytes(GpglDialect::Cameo4Plus)
            .is_ok()
    );
    assert!(
        GpglCommand::Speed(31)
            .to_bytes(GpglDialect::Cameo4Plus)
            .is_err()
    );
    assert!(
        GpglCommand::Speed(11)
            .to_bytes(GpglDialect::Cameo3Plus)
            .is_err()
    );
    assert!(
        GpglCommand::Force(40)
            .to_bytes(GpglDialect::Cameo4Plus)
            .is_ok()
    );
    assert!(
        GpglCommand::Force(41)
            .to_bytes(GpglDialect::Cameo4Plus)
            .is_err()
    );
    assert!(
        GpglCommand::Force(34)
            .to_bytes(GpglDialect::Cameo3Plus)
            .is_err()
    );
    assert!(
        GpglCommand::Speed(11)
            .to_bytes(GpglDialect::Cameo12)
            .is_err()
    );
    assert!(
        GpglCommand::Force(34)
            .to_bytes(GpglDialect::Cameo12)
            .is_err()
    );
}

#[test]
fn host_compensation_sends_fc0_twice() {
    for d in [GpglDialect::Cameo3Plus, GpglDialect::Cameo4Plus] {
        let mut p = plotter(d);
        p.knife_compensation = KnifeCompensation::None;
        let job = emit(&p, "mat-12x12", &settings()).unwrap();
        let t = text(&job);
        assert_eq!(t.matches("FC0,1,1\x03").count(), 2, "{d:?}: {t:?}");
        assert!(!t.contains("FC18"));
        CheckedJob::check(job).unwrap();
    }
}

#[test]
fn dialect_commands_stay_in_their_dialect() {
    use GpglDialect::*;
    let only = |c: GpglCommand, ok: &[GpglDialect]| {
        for d in [Cameo12, Cameo3Plus, Cameo4Plus] {
            assert_eq!(c.to_bytes(d).is_ok(), ok.contains(&d), "{c:?} {d:?}");
        }
    };
    only(GpglCommand::MatType(1), &[Cameo3Plus, Cameo4Plus]);
    only(GpglCommand::MatType(3), &[]);
    only(GpglCommand::ToolHolder1, &[Cameo3Plus, Cameo4Plus]);
    only(GpglCommand::Acceleration(0), &[Cameo4Plus]);
    only(GpglCommand::Acceleration(3), &[Cameo4Plus]);
    only(GpglCommand::Acceleration(1), &[]);
    only(GpglCommand::TrackEnhancing(false), &[Cameo12]);
    only(
        GpglCommand::TrackEnhancing(true),
        &[Cameo12, Cameo3Plus, Cameo4Plus],
    );
    only(GpglCommand::StatusQuery, &[Cameo12, Cameo3Plus, Cameo4Plus]);
    assert_eq!(GpglCommand::Speed(5).to_bytes(Cameo12).unwrap(), b"!5\x03");
    assert_eq!(
        GpglCommand::BladeOffset(18).to_bytes(Cameo4Plus).unwrap(),
        b"FC18,1,1\x03"
    );
    assert_eq!(
        GpglCommand::LiftBetweenPaths.to_bytes(Cameo3Plus).unwrap(),
        b"FE0,1\x03"
    );
    assert_eq!(
        GpglCommand::CornerDefault.to_bytes(Cameo4Plus).unwrap(),
        b"FF0,0,1\x03"
    );
}

/// The Cameo 2 preset exactly as shipped in 0.1.0
/// (`git show v0.1.0:crates/flatcraft-device/presets/silhouette-cameo-2.toml`),
/// which has no `holders` key.
const CAMEO2_0_1_0: &str = r#"id = "silhouette-cameo-2"
name = "Silhouette Cameo 2"
vendor = "Silhouette"
model = "Cameo 2"
protocol = { Gpgl = { dialect = "Cameo12" } }
transport = { Usb = { vid = 0x0b4d, pid = 0x112b } }
units_per_mm = 20.0
scale_x = 1.0
scale_y = 1.0
knife_compensation = { Firmware = { fc = 18 } }
# Closed shapes are cut counter-clockwise, as seen on the canvas.
ring_direction = "ccw"
blade_offset_mm = 0.25
material_machine = "silhouette-cameo-2"
speed_range = [1, 10]
force_range = [1, 33]
passes_range = [1, 20]
flatten_tolerance_mm = 0.01
media = [
  { id = "mat-12x12", name = "Mat 12x12", kind = "Mat", width_mm = 304.8, height_mm = 330.2, calibrated = false, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 304.8 } },
  { id = "mat-12x24", name = "Mat 12x24", kind = "Mat", width_mm = 304.8, height_mm = 635.0, calibrated = false, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 609.6 } },
  { id = "no-mat", name = "No mat", kind = "NoMat", width_mm = 304.8, height_mm = 3000.0, calibrated = false, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 3000.0 } },
]

[axis]
mirror_x = false
mirror_y = false

[capabilities]
track_enhancing = true
registration_marks = false
auto_blade = false
"#;

#[test]
fn a_0_1_0_profile_without_holders_has_one() {
    let p: PlotterProfile = toml::from_str(CAMEO2_0_1_0).unwrap();
    assert_eq!(p.holders, 1);
    // A user preset of 0.1.0 (no `holders`) loads through the store too.
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("plotters")).unwrap();
    std::fs::write(
        d.path().join("plotters/old.toml"),
        "id = \"old\"\nname = \"Old\"\ninherits = \"silhouette-cameo-2\"\n",
    )
    .unwrap();
    let s = ProfileStore::load(d.path()).unwrap();
    assert_eq!(s.plotter("old").unwrap().holders, 1);
    assert_eq!(s.plotter("silhouette-cameo-2").unwrap().holders, 1);
}

#[test]
fn the_decoder_names_tg_j_and_tj_as_the_listing_does() {
    let job = emit(&plotter(GpglDialect::Cameo4Plus), "mat-12x12", &settings()).unwrap();
    let decoded = decode::decode(&job.bytes);
    assert_eq!(decoded.len(), job.listing.len());
    let mut seen = Vec::new();
    for (d, l) in decoded.iter().zip(&job.listing) {
        assert_eq!(d.raw, l.command);
        if ["TG", "J", "TJ"].iter().any(|p| l.command.starts_with(p)) {
            assert_eq!(d.meaning, l.note, "{}", l.command);
            seen.push(l.command.clone());
        }
    }
    assert_eq!(seen, ["TG1", "J1", "TJ0", "TJ3"]);
}

#[test]
fn the_decoder_and_the_listing_agree_on_every_setup_command() {
    // M and D lines carry the path note in the listing, so they are left out.
    for dialect in [GpglDialect::Cameo3Plus, GpglDialect::Cameo4Plus] {
        let job = emit(&plotter(dialect), "mat-12x12", &settings()).unwrap();
        for (d, l) in decode::decode(&job.bytes).iter().zip(&job.listing) {
            if l.command.starts_with('M') || l.command.starts_with('D') {
                continue;
            }
            assert_eq!(d.meaning, l.note, "{dialect:?} {}", l.command);
        }
    }
    let job = emit(&plotter(GpglDialect::Cameo4Plus), "mat-12x12", &settings()).unwrap();
    let notes: Vec<&str> = job.listing.iter().map(|l| l.note.as_str()).collect();
    for want in [
        "speed 5, tool 1",
        "force 10, tool 1",
        "blade offset 0 (no firmware compensation), second value 1, tool 1",
        "blade offset 18 (firmware compensation), second value 1, tool 1",
    ] {
        assert!(notes.contains(&want), "{want} missing in {notes:?}");
    }
}
