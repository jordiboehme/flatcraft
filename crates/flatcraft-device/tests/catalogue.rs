//! The Silhouette catalogue (research silhouette-gpgl.md section 1.1): one preset per model,
//! only the Cameo 2 tested, and a connected USB plotter matched to its preset.

use flatcraft_device::gpgl::*;
use flatcraft_device::presets::{PLOTTERS, preset_for};
use flatcraft_device::*;
use kurbo::Point;

fn system() -> ProfileStore {
    ProfileStore::system()
}

fn usb_ids(p: &PlotterProfile) -> Option<(u16, u16)> {
    match p.transport {
        TransportSpec::Usb { vid, pid } => Some((vid, pid)),
        _ => None,
    }
}

fn usb_presets() -> Vec<PlotterProfile> {
    let store = system();
    PLOTTERS
        .iter()
        .map(|(id, _)| store.plotter(id).unwrap())
        .filter(|p| usb_ids(p).is_some())
        .collect()
}

#[test]
fn every_usb_preset_has_a_unique_vid_pid() {
    let all = usb_presets();
    assert_eq!(all.len(), 13, "the Cameo 2 and the 12 new models");
    let mut seen = std::collections::HashMap::new();
    for p in &all {
        let ids = usb_ids(p).unwrap();
        assert!(seen.insert(ids, p.id.clone()).is_none(), "{ids:x?} twice");
    }
}

#[test]
fn only_the_cameo_2_is_tested() {
    let store = system();
    for p in usb_presets() {
        assert_eq!(p.tested, p.id == "silhouette-cameo-2", "{}", p.id);
    }
    // A preset that is not a USB plotter is not tested either.
    assert!(!store.plotter("file-output-gpgl-cameo2").unwrap().tested);
}

/// True when a grid from `origin` and `width` reaches further than the machine cuts. The table
/// says "304 mm" for the Cameo 2 and the Cameo 1, which are 12 in (304.8 mm) machines: 304.8 is
/// allowed on a row whose cell says 304, and nowhere else. Everything else is compared exactly.
fn overreach(origin: f64, width: f64, cut: f64) -> bool {
    let allowed = if cut == 304.0 { 304.8 } else { cut };
    origin + width > allowed + 1e-9
}

#[test]
fn the_overreach_guard_catches_a_grid_that_is_too_wide() {
    // Values the old 1 mm slack let through.
    assert!(overreach(0.0, 609.6, 609.0), "Pro MK-II");
    assert!(overreach(0.0, 203.2, 203.0), "Portrait 3");
    assert!(overreach(0.0, 372.9, 372.0), "Cameo 4 Plus");
    assert!(overreach(9.0, 296.0, 304.0), "Cameo 1");
    assert!(overreach(0.0, 304.9, 304.0), "a 304 cell allows 304.8 only");
    assert!(overreach(0.0, 304.9, 304.8));
    // What the presets have.
    assert!(!overreach(0.0, 304.8, 304.0));
    assert!(!overreach(9.0, 295.0, 304.0));
    assert!(!overreach(0.0, 372.0, 372.0));
    assert!(!overreach(0.0, 609.0, 609.0));
}

/// Copied from research section 1.1: id, vid:pid, dialect, holders, speed max, force max,
/// cut width (mm), left margin (mm), roll length (mm).
#[allow(clippy::type_complexity)]
const TABLE: &[(&str, (u16, u16), GpglDialect, u8, u8, u8, f64, f64, f64)] = {
    use GpglDialect::*;
    &[
        (
            "silhouette-cameo-2",
            (0x0b4d, 0x112b),
            Cameo12,
            1,
            10,
            33,
            304.0,
            0.0,
            3000.0,
        ),
        (
            "silhouette-cameo-1",
            (0x0b4d, 0x1121),
            Cameo12,
            1,
            10,
            33,
            304.0,
            9.0,
            3000.0,
        ),
        (
            "silhouette-portrait-1",
            (0x0b4d, 0x1123),
            Cameo12,
            1,
            10,
            33,
            206.0,
            0.0,
            3000.0,
        ),
        (
            "silhouette-cameo-3",
            (0x0b4d, 0x112f),
            Cameo3Plus,
            2,
            10,
            33,
            304.8,
            0.0,
            3000.0,
        ),
        (
            "silhouette-cameo-4",
            (0x0b4d, 0x1137),
            Cameo4Plus,
            2,
            30,
            33,
            304.8,
            0.0,
            3000.0,
        ),
        (
            "silhouette-cameo-4-plus",
            (0x0b4d, 0x1138),
            Cameo4Plus,
            2,
            30,
            33,
            372.0,
            0.0,
            // Not in the table: no length is given. 3000 as the Cameo 4 ("As Cameo 4 plus a
            // 15 in profile", Reason column).
            3000.0,
        ),
        (
            "silhouette-cameo-4-pro",
            (0x0b4d, 0x1139),
            Cameo4Plus,
            2,
            30,
            33,
            600.0,
            0.0,
            // Not in the table: no length is given. 3000 as the Cameo 4 ("As Cameo 4", Reason
            // column).
            3000.0,
        ),
        (
            "silhouette-cameo-5",
            (0x0b4d, 0x1140),
            Cameo4Plus,
            2,
            30,
            33,
            330.2,
            0.0,
            3000.0,
        ),
        (
            "silhouette-cameo-5-alpha",
            (0x3844, 0x0001),
            Cameo4Plus,
            1,
            30,
            40,
            330.2,
            0.0,
            3000.0,
        ),
        (
            "silhouette-cameo-5-alpha-plus",
            (0x3844, 0x0002),
            Cameo4Plus,
            1,
            30,
            40,
            372.0,
            0.0,
            3000.0,
        ),
        (
            "silhouette-cameo-pro-mk2",
            (0x0b4d, 0x1146),
            Cameo4Plus,
            2,
            30,
            33,
            609.0,
            0.0,
            18290.0,
        ),
        (
            "silhouette-portrait-3",
            (0x0b4d, 0x113a),
            Cameo4Plus,
            1,
            30,
            33,
            203.0,
            0.0,
            18290.0,
        ),
        (
            "silhouette-portrait-4",
            (0x0b4d, 0x113f),
            Cameo4Plus,
            1,
            30,
            33,
            216.0,
            0.0,
            18290.0,
        ),
    ]
};

#[test]
fn ids_match_the_research_table() {
    let store = system();
    assert_eq!(TABLE.len(), 13);
    for &(id, ids, dialect, holders, speed, force, width, margin, length) in TABLE {
        let p = store.plotter(id).unwrap();
        assert_eq!(usb_ids(&p), Some(ids), "{id} vid:pid");
        assert_eq!(p.protocol, Protocol::Gpgl { dialect }, "{id} dialect");
        assert_eq!(p.holders, holders, "{id} holders");
        assert_eq!(p.speed_range, [1, speed], "{id} speed");
        assert_eq!(p.force_range, [1, force], "{id} force");
        let roll = p.media.iter().find(|m| m.id == "no-mat").expect(id);
        assert_eq!(roll.kind, MediaKind::Roll, "{id}");
        assert_eq!(roll.grid.origin_x_mm, margin, "{id} left margin");
        // One-sided: the grid may be smaller than what the machine cuts, never larger. The
        // Cameo 1's 9 mm left margin is taken off the width.
        assert!(
            !overreach(roll.grid.origin_x_mm, roll.grid.width_mm, width),
            "{id} width {} + {} vs {width}",
            roll.grid.origin_x_mm,
            roll.grid.width_mm
        );
        // A roll is at most 10000 mm here (profile.rs MAX_SIZE_MM); the table has 18290 mm for
        // three models. The top margin (Cameo 1: 1 mm) comes off the grid, not the roll.
        assert!(
            roll.grid.height_mm + roll.grid.origin_y_mm <= length.min(10000.0) + 1e-9,
            "{id} length"
        );
        // The dialect's protocol ranges allow the preset's ranges.
        assert!(speed <= gpgl::command::speed_range(dialect)[1], "{id}");
        assert!(force <= gpgl::command::force_range(dialect)[1], "{id}");
    }
}

#[test]
fn every_medium_of_every_preset_emits_a_job() {
    let square = vec![EmitPath {
        points: [(10., 10.), (30., 10.), (30., 30.), (10., 30.), (10., 10.)]
            .into_iter()
            .map(Point::from)
            .collect(),
        note: "square".into(),
    }];
    for p in usb_presets() {
        let settings = CutSettings {
            speed: 5,
            force: 10,
            track_enhancing: false,
        };
        for m in &p.media {
            let job = emit_job(&square, GeometryKind::Tip, &p, &m.id, &settings)
                .unwrap_or_else(|e| panic!("{} {}: {e}", p.id, m.id));
            CheckedJob::check(job).unwrap_or_else(|e| panic!("{} {}: {e:?}", p.id, m.id));
        }
        assert!(p.media.iter().any(|m| m.id == "no-mat"), "{}", p.id);
        p.validate_values().unwrap();
        for m in &p.media {
            m.validate().unwrap();
        }
    }
}

/// The Cameo 2 preset exactly as shipped in 0.1.0 (no `holders`, no `tested`).
const CAMEO2_0_1_0: &str = r#"id = "silhouette-cameo-2"
name = "Silhouette Cameo 2"
vendor = "Silhouette"
model = "Cameo 2"
protocol = { Gpgl = { dialect = "Cameo12" } }
transport = { Usb = { vid = 0x0b4d, pid = 0x112b } }
units_per_mm = 20.0
ring_direction = "ccw"
media = [
  { id = "mat-12x12", name = "Mat 12x12", kind = "Mat", width_mm = 304.8, height_mm = 330.2, calibrated = false, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 304.8 } },
]
"#;

#[test]
fn a_0_1_0_preset_without_tested_loads_as_untested() {
    let p: PlotterProfile = toml::from_str(CAMEO2_0_1_0).unwrap();
    assert!(!p.tested);
}

fn store_with(files: &[(&str, String)]) -> (tempfile::TempDir, ProfileStore) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("plotters")).unwrap();
    for (name, text) in files {
        std::fs::write(d.path().join("plotters").join(name), text).unwrap();
    }
    let s = ProfileStore::load(d.path()).unwrap();
    (d, s)
}

#[test]
fn a_user_copy_of_the_cameo_2_stays_tested() {
    // A 0.1.0 user preset inherits the shipped one and has no `tested` key.
    let (_d, s) = store_with(&[(
        "mine.toml",
        "id = \"mine\"\nname = \"Mine\"\ninherits = \"silhouette-cameo-2\"\nblade_offset_mm = 0.3\n"
            .into(),
    )]);
    assert!(s.plotter("mine").unwrap().tested);
    // A copy of a copy too.
    let (_d, s) = store_with(&[
        (
            "a.toml",
            "id = \"a\"\nname = \"A\"\ninherits = \"silhouette-cameo-2\"\n".into(),
        ),
        (
            "b.toml",
            "id = \"b\"\nname = \"B\"\ninherits = \"a\"\n".into(),
        ),
    ]);
    assert!(s.plotter("b").unwrap().tested);
}

#[test]
fn a_user_file_cannot_make_a_model_tested() {
    // Inheriting an untested model with `tested = true`.
    let (_d, s) = store_with(&[(
        "liar.toml",
        "id = \"liar\"\nname = \"Liar\"\ninherits = \"silhouette-cameo-4\"\ntested = true\n".into(),
    )]);
    assert!(!s.plotter("liar").unwrap().tested);
    // A whole file with no parent, copied from an untested preset's text.
    let src = PLOTTERS
        .iter()
        .find(|(id, _)| *id == "silhouette-cameo-4")
        .unwrap()
        .1
        .replace("id = \"silhouette-cameo-4\"", "id = \"full\"")
        .replace("tested = false", "tested = true");
    assert!(src.contains("tested = true"));
    let (_d, s) = store_with(&[("full.toml", src)]);
    assert!(!s.plotter("full").unwrap().tested);
    // And a Cameo 2 copy that says `tested = false` is still the Cameo 2's value.
    let (_d, s) = store_with(&[(
        "c2.toml",
        "id = \"c2\"\nname = \"C2\"\ninherits = \"silhouette-cameo-2\"\ntested = false\n".into(),
    )]);
    assert!(s.plotter("c2").unwrap().tested);
}

#[test]
fn preset_for_finds_the_cameo_2() {
    assert_eq!(preset_for(0x0b4d, 0x112b), Some("silhouette-cameo-2"));
}

#[test]
fn preset_for_finds_every_preset_and_nothing_else() {
    for p in usb_presets() {
        let (v, pid) = usb_ids(&p).unwrap();
        assert_eq!(preset_for(v, pid), Some(p.id.as_str()));
    }
    // The Portrait 4 is also seen as 113b (research 1.1).
    assert_eq!(preset_for(0x0b4d, 0x113b), Some("silhouette-portrait-4"));
    assert_eq!(preset_for(0x0b4d, 0xffff), None);
    assert_eq!(preset_for(0x1234, 0x112b), None);
    // The Cameo 5 Plus has no preset yet.
    assert_eq!(preset_for(0x0b4d, 0x1141), None);
}

#[test]
fn no_medium_has_a_grid_wider_than_the_model_cuts() {
    for &(id, _, _, _, _, _, width, _, _) in TABLE {
        let p = system().plotter(id).unwrap();
        for m in &p.media {
            assert!(
                !overreach(m.grid.origin_x_mm, m.grid.width_mm, width),
                "{id} {}: grid {} + {} vs {width}",
                m.id,
                m.grid.origin_x_mm,
                m.grid.width_mm
            );
        }
    }
}

#[test]
fn a_mat_of_15_or_24_inches_carries_its_mat_code() {
    let store = system();
    for (id, mat, code) in [
        ("silhouette-cameo-4-plus", "mat-15x15", 8),
        ("silhouette-cameo-5-alpha-plus", "mat-15x15", 8),
        ("silhouette-cameo-4-pro", "mat-24x24", 9),
        ("silhouette-cameo-pro-mk2", "mat-24x24", 9),
    ] {
        let p = store.plotter(id).unwrap();
        let m = p.media.iter().find(|m| m.id == mat).unwrap();
        assert_eq!(m.mat_code, Some(code), "{id}");
    }
}

/// A media entry of 0.1.0 (no `mat_code`) still loads.
#[test]
fn a_0_1_0_media_entry_has_no_mat_code() {
    let m: Media = toml::from_str(
        r#"id = "mat-12x12"
name = "Mat 12x12"
kind = "Mat"
width_mm = 304.8
height_mm = 330.2
calibrated = false
grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 304.8, height_mm = 304.8 }
"#,
    )
    .unwrap();
    assert_eq!(m.mat_code, None);
}

fn mat_with(code: Option<u8>, kind: MediaKind) -> Media {
    let mut m: Media = toml::from_str(
        r#"id = "m"
name = "M"
kind = "Mat"
width_mm = 381.0
height_mm = 381.0
grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 372.0, height_mm = 381.0 }
"#,
    )
    .unwrap();
    m.mat_code = code;
    m.kind = kind;
    m
}

#[test]
fn a_mat_code_must_be_a_mat_code() {
    // Valid: none, 1, 2, 8, 9 on a mat.
    for c in [None, Some(1), Some(2), Some(8), Some(9)] {
        mat_with(c, MediaKind::Mat).validate().unwrap();
    }
    // 0 is the roll's code, 3 is no code at all.
    for c in [0, 3, 4, 10, 255] {
        let e = mat_with(Some(c), MediaKind::Mat).validate().unwrap_err();
        assert_eq!(e.field, MediaField::MatCode, "{c}");
    }
    // The same at load, from a file.
    for (c, ok) in [(8, true), (9, true), (0, false), (3, false)] {
        let text = format!(
            "id = \"m\"\nname = \"M\"\nkind = \"Mat\"\nwidth_mm = 381.0\nheight_mm = 381.0\nmat_code = {c}\n"
        );
        assert_eq!(toml::from_str::<Media>(&text).is_ok(), ok, "{c}");
    }
    // A user preset with a bad code is refused when it is saved.
    let d = tempfile::tempdir().unwrap();
    let mut s = ProfileStore::load(d.path()).unwrap();
    let mut p = s.plotter("silhouette-cameo-4-plus").unwrap();
    p.id = "mine".into();
    p.name = "Mine".into();
    p.media
        .iter_mut()
        .find(|m| m.id == "mat-15x15")
        .unwrap()
        .mat_code = Some(0);
    assert!(s.save_user_plotter(&p, "silhouette-cameo-4-plus").is_err());
}

#[test]
fn a_user_copy_keeps_its_mat_code_through_the_store() {
    let d = tempfile::tempdir().unwrap();
    let mut s = ProfileStore::load(d.path()).unwrap();
    let mut p = s.plotter("silhouette-cameo-4-plus").unwrap();
    p.id = "mine".into();
    p.name = "Mine".into();
    p.scale_x = 1.01;
    s.save_user_plotter(&p, "silhouette-cameo-4-plus").unwrap();
    let again = ProfileStore::load(d.path()).unwrap();
    let q = again.plotter("mine").unwrap();
    let m = q.media.iter().find(|m| m.id == "mat-15x15").unwrap();
    assert_eq!(m.mat_code, Some(8));
    assert_eq!(m.grid.width_mm, 372.0);
    // A copy whose own mat entry carries the code keeps it too.
    p.id = "mine2".into();
    p.media
        .iter_mut()
        .find(|m| m.id == "mat-15x15")
        .unwrap()
        .name = "Renamed".into();
    s.save_user_plotter(&p, "silhouette-cameo-4-plus").unwrap();
    let again = ProfileStore::load(d.path()).unwrap();
    let m = again
        .plotter("mine2")
        .unwrap()
        .media
        .into_iter()
        .find(|m| m.id == "mat-15x15")
        .unwrap();
    assert_eq!((m.name.as_str(), m.mat_code), ("Renamed", Some(8)));
}

#[test]
fn a_copy_is_tested_only_with_the_protocol_and_transport_of_the_cameo_2() {
    let files = |extra: &str| {
        store_with(&[(
            "mine.toml",
            format!("id = \"mine\"\nname = \"Mine\"\ninherits = \"silhouette-cameo-2\"\n{extra}"),
        )])
    };
    let (_d, s) = files("blade_offset_mm = 0.3\n");
    assert!(
        s.plotter("mine").unwrap().tested,
        "other fields do not matter"
    );
    let (_d, s) = files("transport = { Usb = { vid = 0x0b4d, pid = 0x1121 } }\n");
    assert!(!s.plotter("mine").unwrap().tested, "another USB id");
    let (_d, s) = files("transport = { File = { extension = \"gpgl\" } }\n");
    assert!(!s.plotter("mine").unwrap().tested, "another transport");
    let (_d, s) = files("protocol = { Gpgl = { dialect = \"Cameo4Plus\" } }\n");
    assert!(!s.plotter("mine").unwrap().tested, "another protocol");
    // A copy of a copy, with the change one level down.
    let (_d, s) = store_with(&[
        ("a.toml", "id = \"a\"\nname = \"A\"\ninherits = \"silhouette-cameo-2\"\ntransport = { Usb = { vid = 0x0b4d, pid = 0x1121 } }\n".into()),
        ("b.toml", "id = \"b\"\nname = \"B\"\ninherits = \"a\"\n".into()),
    ]);
    assert!(!s.plotter("b").unwrap().tested);
}
