//! The Silhouette catalogue (research silhouette-gpgl.md section 1.1): one preset per model,
//! only the Cameo 2 tested, and a connected USB plotter matched to its preset. The HPGL
//! printer-class cutters (research hpgl.md section 1.8, hpgl.md section 10): only the Jinkas
//! tested, several presets on one USB id.

use flatcraft_device::gpgl::*;
use flatcraft_device::presets::{
    Connection, PLOTTERS, PresetSummary, preset_for, presets_for, summaries,
};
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

/// The Silhouette (GPGL) presets over USB. The HPGL ones share ids and have [`HPGL_TABLE`].
fn gpgl_usb_presets() -> Vec<PlotterProfile> {
    usb_presets()
        .into_iter()
        .filter(|p| matches!(p.protocol, Protocol::Gpgl { .. }))
        .collect()
}

#[test]
fn every_gpgl_usb_preset_has_a_unique_vid_pid() {
    let all = gpgl_usb_presets();
    assert_eq!(all.len(), 13, "the Cameo 2 and the 12 new models");
    let mut seen = std::collections::HashMap::new();
    for p in &all {
        let ids = usb_ids(p).unwrap();
        assert!(seen.insert(ids, p.id.clone()).is_none(), "{ids:x?} twice");
    }
}

#[test]
fn only_these_are_tested() {
    let store = system();
    assert_eq!(usb_presets().len(), 13 + 6, "the GPGL and the HPGL presets");
    for p in usb_presets() {
        let tested = [
            "silhouette-cameo-2",
            "jinka-xl-pro-721",
            "jinka-xl-pro-1351",
        ];
        assert_eq!(p.tested, tested.contains(&p.id.as_str()), "{}", p.id);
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
        speeds: Vec::new(),
    }];
    for p in gpgl_usb_presets() {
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
fn a_user_copy_of_a_tested_preset_stays_tested() {
    // A 0.1.0 user preset inherits the shipped one and has no `tested` key.
    let (_d, s) = store_with(&[(
        "mine.toml",
        "id = \"mine\"\nname = \"Mine\"\ninherits = \"silhouette-cameo-2\"\nblade_offset_mm = 0.3\n"
            .into(),
    )]);
    assert!(s.plotter("mine").unwrap().tested);
    for jinka in ["jinka-xl-pro-721", "jinka-xl-pro-1351"] {
        let (_d, s) = store_with(&[(
            "mine.toml",
            format!(
                "id = \"mine\"\nname = \"Mine\"\ninherits = \"{jinka}\"\nblade_offset_mm = 0.3\n"
            ),
        )]);
        assert!(s.plotter("mine").unwrap().tested, "{jinka}");
    }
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
    for p in gpgl_usb_presets() {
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

#[test]
fn shared_ids_have_no_single_preset() {
    assert_eq!(
        presets_for(0x0483, 0x5750),
        [
            "jinka-xl-pro-721",
            "jinka-xl-pro-1351",
            "skycut-makercraft",
            "vevor-eh-720ts",
            "vevor-sk-720t",
        ]
    );
    assert_eq!(preset_for(0x0483, 0x5750), None);
    assert_eq!(presets_for(0x7447, 0x5419), ["uscutter-mh-mk2"]);
    assert_eq!(preset_for(0x7447, 0x5419), Some("uscutter-mh-mk2"));
    assert_eq!(preset_for(0x0b4d, 0x112b), Some("silhouette-cameo-2"));
    // The alias of the Portrait 4 is one preset too.
    assert_eq!(presets_for(0x0b4d, 0x113b), ["silhouette-portrait-4"]);
    assert!(presets_for(0x0483, 0x5740).is_empty());
}

/// One row of [`HPGL_TABLE`]: id, name, vendor, model, vid:pid, form, `swap_xy`, pacing
/// (`max_write`, `pause_ms`), `vs_range`, blade offset (mm), rolls (name, width mm).
type HpglRow = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    (u16, u16),
    HpglVariant,
    bool,
    (u16, u16),
    Option<[u16; 2]>,
    f64,
    &'static [(&'static str, f64)],
);

/// From research hpgl.md section 1.8 and hpgl.md sections 2 and 10 (the plan's table).
const HPGL_TABLE: &[HpglRow] = {
    use HpglVariant::*;
    &[
        (
            "jinka-xl-pro-721",
            "Jinka XL Pro 721",
            "Jinka",
            "XL Pro 721",
            (0x0483, 0x5750),
            JinkaPage,
            true,
            (64, 0),
            None,
            0.23,
            &[("Roll", 580.0)],
        ),
        (
            "jinka-xl-pro-1351",
            "Jinka XL Pro 1351",
            "Jinka",
            "XL Pro 1351",
            (0x0483, 0x5750),
            JinkaPage,
            true,
            (64, 0),
            None,
            0.23,
            &[("Roll", 1210.0)],
        ),
        (
            "skycut-makercraft",
            "Skycut / Monoprice MakerCraft",
            "Skycut",
            "C16, C24, D24, MakerCraft",
            (0x0483, 0x5750),
            Plain,
            false,
            (64, 0),
            None,
            0.25,
            &[("Roll", 200.0)],
        ),
        (
            "vevor-eh-720ts",
            "Vevor EH-720TS",
            "Vevor",
            "EH-720TS",
            (0x0483, 0x5750),
            LinePerCommandPadded,
            true,
            (64, 0),
            Some([20, 400]),
            0.25,
            &[("Roll", 720.0)],
        ),
        (
            "vevor-sk-720t",
            "Vevor SK-720T",
            "Vevor",
            "SK-720T",
            (0x0483, 0x5750),
            LinePerCommandCrLf,
            true,
            (16, 10),
            None,
            0.25,
            &[("Roll", 720.0)],
        ),
        (
            "uscutter-mh-mk2",
            "USCutter MH MK2",
            "USCutter",
            "MH-365, MH-721, MH-871 MK2",
            (0x7447, 0x5419),
            LinePerCommand,
            false,
            (64, 0),
            None,
            0.25,
            &[
                ("Roll 14 in (MH-365)", 355.6),
                ("Roll 28 in (MH-721)", 711.2),
                ("Roll 34 in (MH-871)", 863.6),
            ],
        ),
    ]
};

#[test]
fn hpgl_presets_match_the_table() {
    let store = system();
    let hpgl_usb: Vec<String> = usb_presets()
        .into_iter()
        .filter(|p| p.is_send_only())
        .map(|p| p.id)
        .collect();
    let table: Vec<&str> = HPGL_TABLE.iter().map(|r| r.0).collect();
    assert_eq!(hpgl_usb, table, "every HPGL USB preset has a row");
    for &(id, name, vendor, model, ids, variant, swap_xy, pacing, vs_range, offset, rolls) in
        HPGL_TABLE
    {
        let p = store.plotter(id).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(
            (p.name.as_str(), p.vendor.as_str(), p.model.as_str()),
            (name, vendor, model),
            "{id}"
        );
        assert_eq!(usb_ids(&p), Some(ids), "{id} vid:pid");
        assert_eq!(
            p.protocol,
            Protocol::Hpgl {
                variant,
                speed: None,
                swap_xy,
                pacing: HpglPacing {
                    max_write: pacing.0,
                    pause_ms: pacing.1,
                },
                vs_range,
            },
            "{id} protocol"
        );
        assert!(p.is_send_only(), "{id}");
        assert_eq!(p.tested, id.starts_with("jinka-"), "{id}");
        assert_eq!(p.units_per_mm, 40.0, "{id}");
        assert_eq!((p.scale_x, p.scale_y), (1.0, 1.0), "{id}");
        assert_eq!(
            p.knife_compensation,
            KnifeCompensation::Host {
                offset_mm: offset,
                pivot_threshold_deg: 0.0
            },
            "{id}"
        );
        assert_eq!(p.blade_offset_mm, offset, "{id}");
        assert_eq!(p.ring_direction, RingDirection::Ccw, "{id}");
        assert_eq!(
            (p.speed_range, p.force_range, p.passes_range),
            ([1, 10], [1, 33], [1, 20]),
            "{id}"
        );
        assert_eq!(p.flatten_tolerance_mm, 0.01, "{id}");
        assert_eq!(p.material_machine, None, "{id}");
        // The Jinka origin is at the front right and its vinyl feeds to the
        // front: both axes mirror (hpgl.md section 2, issue #53).
        let jinka = id.starts_with("jinka-");
        assert_eq!((p.axis.mirror_x, p.axis.mirror_y), (jinka, jinka), "{id}");
        assert_eq!(p.holders, 1, "{id}");
        let got: Vec<(&str, f64)> = p
            .media
            .iter()
            .map(|m| (m.name.as_str(), m.width_mm))
            .collect();
        assert_eq!(got, rolls, "{id} rolls");
        for m in &p.media {
            assert_eq!(m.kind, MediaKind::Roll, "{id} {}", m.id);
            assert_eq!(m.height_mm, 5000.0, "{id} {}", m.id);
            assert!(!m.calibrated, "{id} {}", m.id);
            assert_eq!(
                (
                    m.grid.origin_x_mm,
                    m.grid.origin_y_mm,
                    m.grid.width_mm,
                    m.grid.height_mm
                ),
                (0.0, 0.0, m.width_mm, m.height_mm),
                "{id} {} grid",
                m.id
            );
            m.validate().unwrap();
        }
        p.validate_values().unwrap();
    }
}

#[test]
fn hpgl_presets_say_what_they_rest_on() {
    for &(id, ..) in HPGL_TABLE {
        let src = PLOTTERS.iter().find(|(p, _)| *p == id).unwrap().1;
        let (first, tested) = if id.starts_with("jinka-") {
            (
                "# Confirmed by a test cut with FlatCraft 0.3.1 (issue #53). Language from the research (docs/protocol/research/hpgl.md).",
                "tested = true",
            )
        } else {
            (
                "# Provisional: from the research (docs/protocol/research/hpgl.md), not cut on hardware.",
                "tested = false",
            )
        };
        assert_eq!(src.lines().next(), Some(first), "{id}");
        assert!(src.contains(tested), "{id}");
        assert!(!src.contains("material_machine"), "{id}");
    }
}

#[test]
fn every_medium_of_every_hpgl_preset_emits_a_safe_job() {
    let store = system();
    for &(id, ..) in HPGL_TABLE {
        let p = store.plotter(id).unwrap();
        let KnifeCompensation::Host { offset_mm, .. } = p.knife_compensation else {
            panic!("{id}: host compensation");
        };
        for m in &p.media {
            let square = vec![EmitPath {
                points: [(10., 10.), (30., 10.), (30., 30.), (10., 30.), (10., 10.)]
                    .into_iter()
                    .map(Point::from)
                    .collect(),
                note: "square".into(),
                speeds: Vec::new(),
            }];
            let job = hpgl::emit_job(&square, GeometryKind::HostAxis { offset_mm }, &p, &m.id)
                .unwrap_or_else(|e| panic!("{id} {}: {e}", m.id));
            CheckedJob::check(job).unwrap_or_else(|e| panic!("{id} {}: {e:?}", m.id));
        }
    }
}

#[test]
fn summaries_list_every_system_preset_once() {
    let all = summaries();
    assert_eq!(all.len(), PLOTTERS.len());
    let ids: Vec<&str> = all.iter().map(|s| s.id).collect();
    let order: Vec<&str> = PLOTTERS.iter().map(|(id, _)| *id).collect();
    assert_eq!(ids, order, "in PLOTTERS order");
    let get = |id: &str| all.iter().find(|s| s.id == id).unwrap().clone();
    assert_eq!(
        get("jinka-xl-pro-721"),
        PresetSummary {
            id: "jinka-xl-pro-721",
            name: "Jinka XL Pro 721".into(),
            vendor: "Jinka".into(),
            model: "XL Pro 721".into(),
            connection: Connection::UsbHpglPrinter,
            tested: true,
            developer: false,
        }
    );
    let cameo = get("silhouette-cameo-2");
    assert_eq!(cameo.connection, Connection::UsbGpgl);
    assert!(cameo.tested && !cameo.developer);
    assert_eq!(get("silhouette-cameo-4").connection, Connection::UsbGpgl);
    assert!(!get("silhouette-cameo-4").tested);
    assert_eq!(
        get("uscutter-mh-mk2").connection,
        Connection::UsbHpglPrinter
    );
    assert_eq!(
        get("file-output-gpgl-cameo2").connection,
        Connection::GpglFile
    );
    for id in [
        "file-output-hpgl",
        "file-output-hpgl-pen-select",
        "file-output-hpgl-lines",
    ] {
        assert_eq!(get(id).connection, Connection::HpglFile, "{id}");
    }
    for id in [
        "cricut-design-space-svg",
        "silhouette-studio-basic-dxf",
        "silhouette-studio-designer-svg",
        "brother-scanncut-svg",
    ] {
        assert_eq!(get(id).connection, Connection::Export, "{id}");
    }
    let test = get("test-machine");
    assert_eq!(test.connection, Connection::Test);
    assert!(test.developer);
    assert_eq!(all.iter().filter(|s| s.developer).count(), 1);
}

// ---------------------------------------------------------------- blade offsets

/// The host offset, the blade offset and the offset the size limits count
/// from.
type Offsets = (Option<f64>, f64, f64);

/// The blade and the detail offset a preset file has.
type InFile = (Option<f64>, Option<f64>);

fn offsets(p: &PlotterProfile) -> Offsets {
    let host = match p.knife_compensation {
        KnifeCompensation::Host { offset_mm, .. } => Some(offset_mm),
        _ => None,
    };
    (host, p.blade_offset_mm, p.limit_offset_mm())
}

/// The host compensation as a preset file has it.
fn host_toml(mm: f64) -> String {
    format!("[knife_compensation.Host]\noffset_mm = {mm:?}\npivot_threshold_deg = 0.0\n")
}

/// Files `p0.toml`, `p1.toml` and so on: the first inherits `parent`, each
/// later one the file before it. Gives the id of the last one.
fn chain(parent: &str, bodies: &[String]) -> (tempfile::TempDir, ProfileStore, String) {
    let files: Vec<(String, String)> = bodies
        .iter()
        .enumerate()
        .map(|(i, body)| {
            let parent = match i {
                0 => parent.to_string(),
                _ => format!("p{}", i - 1),
            };
            (
                format!("p{i}.toml"),
                format!("id = \"p{i}\"\nname = \"P{i}\"\ninherits = \"{parent}\"\n{body}"),
            )
        })
        .collect();
    let files: Vec<(&str, String)> = files.iter().map(|(n, t)| (n.as_str(), t.clone())).collect();
    let (d, s) = store_with(&files);
    assert!(s.diagnostics().is_empty(), "{:?}", s.diagnostics());
    (d, s, format!("p{}", bodies.len() - 1))
}

#[test]
fn silhouette_blades_trail_by_0_45() {
    let mut bad = Vec::new();
    let mut check = |p: &PlotterProfile, want: (f64, Option<f64>, f64)| {
        let got = (p.blade_offset_mm, p.detail_offset_mm, p.limit_offset_mm());
        if got != want {
            bad.push(format!("{}: {got:?}, not {want:?}", p.id));
        }
    };
    let silhouette = gpgl_usb_presets();
    assert_eq!(silhouette.len(), 13);
    for p in &silhouette {
        check(p, (0.45, Some(0.25), 0.25));
    }
    for id in ["file-output-gpgl-cameo2", "test-machine"] {
        check(&system().plotter(id).unwrap(), (0.45, Some(0.25), 0.25));
    }
    for p in usb_presets().iter().filter(|p| p.is_send_only()) {
        let mm = if p.id.starts_with("jinka-") {
            0.23
        } else {
            0.25
        };
        check(p, (mm, None, mm));
    }
    for id in [
        "file-output-hpgl",
        "file-output-hpgl-lines",
        "file-output-hpgl-pen-select",
    ] {
        check(&system().plotter(id).unwrap(), (0.25, None, 0.25));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Files as 0.1.0 to 0.3.x wrote them, without `detail_offset_mm`. A Host
/// offset of 0.25 without an own blade offset was the default of its time,
/// so it moves with the preset; every other number is the person's.
#[test]
fn profiles_of_older_builds_keep_their_offsets() {
    const CAMEO: &str = "silhouette-cameo-2";
    const FIRMWARE: &str = "[knife_compensation.Firmware]\nfc = 20\n";
    let none = String::new;
    let host = host_toml;
    // Top-level keys come before the table.
    let blade = |mm: f64, rest: &str| format!("blade_offset_mm = {mm:?}\n{rest}");
    let today = |mm: f64, rest: &str| blade(mm, &format!("detail_offset_mm = 0.25\n{rest}"));
    let cases: Vec<(&str, &str, Vec<String>, Offsets)> = vec![
        ("empty", CAMEO, vec![none()], (None, 0.45, 0.25)),
        ("firmware", CAMEO, vec![FIRMWARE.into()], (None, 0.45, 0.25)),
        (
            "no compensation",
            CAMEO,
            vec!["knife_compensation = \"None\"\n".into()],
            (None, 0.45, 0.25),
        ),
        (
            "Host .25",
            CAMEO,
            vec![host(0.25)],
            (Some(0.45), 0.45, 0.25),
        ),
        ("Host .30", CAMEO, vec![host(0.3)], (Some(0.3), 0.25, 0.25)),
        (
            "Host .45",
            CAMEO,
            vec![host(0.45)],
            (Some(0.45), 0.45, 0.25),
        ),
        ("blade .30", CAMEO, vec![blade(0.3, "")], (None, 0.3, 0.3)),
        (
            "Host .30, blade .30",
            CAMEO,
            vec![blade(0.3, &host(0.3))],
            (Some(0.3), 0.3, 0.3),
        ),
        (
            "Host .25, blade .25",
            CAMEO,
            vec![blade(0.25, &host(0.25))],
            (Some(0.25), 0.25, 0.25),
        ),
        (
            "Host .25, blade .30",
            CAMEO,
            vec![blade(0.3, &host(0.25))],
            (Some(0.25), 0.3, 0.3),
        ),
        (
            "a pen: blade 0",
            CAMEO,
            vec![blade(0.0, "knife_compensation = \"None\"\n")],
            (None, 0.0, 0.0),
        ),
        (
            "another Silhouette, Host .25",
            "silhouette-portrait-4",
            vec![host(0.25)],
            (Some(0.45), 0.45, 0.25),
        ),
        (
            "File Output, Host .25",
            "file-output-gpgl-cameo2",
            vec![host(0.25)],
            (Some(0.45), 0.45, 0.25),
        ),
        (
            "File Output, Host .30",
            "file-output-gpgl-cameo2",
            vec![host(0.3)],
            (Some(0.3), 0.25, 0.25),
        ),
        // Copies of copies.
        (
            "copy of an empty copy",
            CAMEO,
            vec![none(), none()],
            (None, 0.45, 0.25),
        ),
        (
            "copy of Host .25",
            CAMEO,
            vec![host(0.25), none()],
            (Some(0.45), 0.45, 0.25),
        ),
        (
            "copy of Host .30",
            CAMEO,
            vec![host(0.3), none()],
            (Some(0.3), 0.25, 0.25),
        ),
        (
            "copy of blade .30",
            CAMEO,
            vec![blade(0.3, ""), none()],
            (None, 0.3, 0.3),
        ),
        (
            "Host .25 on an empty copy",
            CAMEO,
            vec![none(), host(0.25)],
            (Some(0.45), 0.45, 0.25),
        ),
        (
            "Host .25 on Host .30",
            CAMEO,
            vec![host(0.3), host(0.25)],
            (Some(0.45), 0.45, 0.25),
        ),
        (
            "Host .30 on Host .25",
            CAMEO,
            vec![host(0.25), host(0.3)],
            (Some(0.3), 0.25, 0.25),
        ),
        (
            "Host .45 on Host .30",
            CAMEO,
            vec![host(0.3), host(0.45)],
            (Some(0.45), 0.45, 0.25),
        ),
        // The blade above is the person's: .25 was never its default.
        (
            "Host .25 on blade .30",
            CAMEO,
            vec![blade(0.3, ""), host(0.25)],
            (Some(0.25), 0.3, 0.3),
        ),
        (
            "Host .30 on blade .30",
            CAMEO,
            vec![blade(0.3, ""), host(0.3)],
            (Some(0.3), 0.3, 0.3),
        ),
        (
            "Host .25 on a pen",
            CAMEO,
            vec![blade(0.0, ""), host(0.25)],
            (Some(0.25), 0.0, 0.0),
        ),
        (
            "blade .30 on Host .25",
            CAMEO,
            vec![host(0.25), blade(0.3, "")],
            (Some(0.45), 0.3, 0.3),
        ),
        (
            "three levels down",
            CAMEO,
            vec![none(), host(0.3), none(), host(0.25)],
            (Some(0.45), 0.45, 0.25),
        ),
        // The copy above was saved again by this build, this one was not.
        (
            "Host .30 on both .30 of today",
            CAMEO,
            vec![today(0.3, &host(0.3)), host(0.3)],
            (Some(0.3), 0.3, 0.25),
        ),
        (
            "Host .30 on an edited blade .30",
            CAMEO,
            vec![
                blade(0.35, "detail_offset_mm = 0.3\n"),
                host(0.25),
                host(0.3),
            ],
            (Some(0.3), 0.35, 0.3),
        ),
        // The .25 that stands in for the old default is nobody's choice,
        // also with another compensation in between.
        (
            "Host .25 on firmware on Host .30",
            CAMEO,
            vec![host(0.3), FIRMWARE.into(), host(0.25)],
            (Some(0.45), 0.45, 0.25),
        ),
        (
            "Host .25 on a blade .25 set below Host .30",
            CAMEO,
            vec![host(0.3), today(0.25, FIRMWARE), host(0.25)],
            (Some(0.25), 0.25, 0.25),
        ),
        // Other makers: nothing moves.
        (
            "HPGL, Host .30",
            "file-output-hpgl",
            vec![host(0.3)],
            (Some(0.3), 0.25, 0.25),
        ),
        (
            "HPGL, Host .25 on Host .30",
            "file-output-hpgl",
            vec![host(0.3), host(0.25)],
            (Some(0.25), 0.25, 0.25),
        ),
        (
            "HPGL, blade .30",
            "skycut-makercraft",
            vec![blade(0.3, "")],
            (Some(0.25), 0.3, 0.3),
        ),
        (
            "Jinka, untouched",
            "jinka-xl-pro-721",
            vec![none()],
            (Some(0.23), 0.23, 0.23),
        ),
        (
            "Jinka, Host .25",
            "jinka-xl-pro-721",
            vec![host(0.25)],
            (Some(0.25), 0.23, 0.23),
        ),
    ];
    let mut bad = Vec::new();
    for (what, parent, bodies, want) in cases {
        let (_d, s, id) = chain(parent, &bodies);
        match s.plotter(&id) {
            Ok(p) if offsets(&p) == want => {}
            Ok(p) => bad.push(format!("{what}: {:?}, not {want:?}", offsets(&p))),
            Err(e) => bad.push(format!("{what}: {e}")),
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The old default moves, the rest of the compensation is the person's.
#[test]
fn an_old_host_offset_keeps_its_pivot_threshold() {
    let body = "[knife_compensation.Host]\noffset_mm = 0.25\npivot_threshold_deg = 7.0\n";
    let (_d, s, id) = chain("silhouette-cameo-2", &[body.into()]);
    assert_eq!(
        s.plotter(&id).unwrap().knife_compensation,
        KnifeCompensation::Host {
            offset_mm: 0.45,
            pivot_threshold_deg: 7.0
        }
    );
}

/// The keys of the offsets in the file of `id`.
fn offset_keys(s: &ProfileStore, id: &str) -> InFile {
    let path = s.user_dir().join("plotters").join(format!("{id}.toml"));
    let t: toml::Table = std::fs::read_to_string(path).unwrap().parse().unwrap();
    let mm = |k: &str| t.get(k).map(|v| v.as_float().unwrap());
    (mm("blade_offset_mm"), mm("detail_offset_mm"))
}

/// Saves a copy of `parent` with these offsets as `id`, and gives what was
/// saved and what a fresh start loads.
fn save_offsets(
    s: &mut ProfileStore,
    id: &str,
    parent: &str,
    host: Option<f64>,
    blade: f64,
) -> (PlotterProfile, PlotterProfile) {
    let mut p = s.plotter(parent).unwrap();
    p.id = id.into();
    p.name = id.into();
    p.blade_offset_mm = blade;
    if let Some(offset_mm) = host {
        p.knife_compensation = KnifeCompensation::Host {
            offset_mm,
            pivot_threshold_deg: 0.0,
        };
    }
    s.save_user_plotter(&p, parent).unwrap();
    let fresh = ProfileStore::load(s.user_dir()).unwrap();
    let loaded = fresh.plotter(id).unwrap();
    assert_eq!(loaded, s.plotter(id).unwrap(), "{id}: as in memory");
    (p, loaded)
}

#[test]
fn a_saved_profile_says_both_offsets() {
    const CAMEO: &str = "silhouette-cameo-2";
    // host, blade, the blade and the detail offset in the file, modified
    let cases: [(Option<f64>, f64, InFile, &[&str]); 7] = [
        (None, 0.45, (None, None), &[]),
        (
            Some(0.45),
            0.45,
            (Some(0.45), Some(0.25)),
            &["knife_compensation"],
        ),
        // On purpose: both stay.
        (
            Some(0.25),
            0.25,
            (Some(0.25), Some(0.25)),
            &["blade_offset_mm", "knife_compensation"],
        ),
        (
            Some(0.25),
            0.45,
            (Some(0.45), Some(0.25)),
            &["knife_compensation"],
        ),
        (
            Some(0.3),
            0.45,
            (Some(0.45), Some(0.25)),
            &["knife_compensation"],
        ),
        (None, 0.3, (Some(0.3), Some(0.25)), &["blade_offset_mm"]),
        (None, 0.0, (Some(0.0), Some(0.25)), &["blade_offset_mm"]),
    ];
    let mut bad = Vec::new();
    for (host, blade, keys, modified) in cases {
        let d = tempfile::tempdir().unwrap();
        let mut s = ProfileStore::load(d.path()).unwrap();
        let what = format!("Host {host:?}, blade {blade}");
        let (mut saved, loaded) = save_offsets(&mut s, "mine", CAMEO, host, blade);
        saved.inherits = loaded.inherits.clone();
        if loaded != saved {
            bad.push(format!("{what}: loads as {:?}", offsets(&loaded)));
        }
        if offset_keys(&s, "mine") != keys {
            bad.push(format!("{what}: file has {:?}", offset_keys(&s, "mine")));
        }
        if s.modified_plotter_fields("mine") != modified {
            bad.push(format!(
                "{what}: modified {:?}",
                s.modified_plotter_fields("mine")
            ));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Saving a profile of an older build writes down what it loaded as: its
/// numbers and those of its copies stay, and nothing new looks changed.
#[test]
fn saving_an_old_profile_again_keeps_its_offsets() {
    const CAMEO: &str = "silhouette-cameo-2";
    let blade = |mm: f64, rest: &str| format!("blade_offset_mm = {mm:?}\n{rest}");
    let both: &[&str] = &["blade_offset_mm", "knife_compensation"];
    let cases: Vec<(&str, String, &[&str])> = vec![
        ("empty", String::new(), &[]),
        ("Host .25", host_toml(0.25), &["knife_compensation"]),
        ("Host .30", host_toml(0.3), both),
        ("Host .45", host_toml(0.45), &["knife_compensation"]),
        ("blade .30", blade(0.3, ""), &["blade_offset_mm"]),
        ("both .30", blade(0.3, &host_toml(0.3)), both),
        ("a pen", blade(0.0, ""), &["blade_offset_mm"]),
    ];
    let children = [
        ("empty", String::new()),
        ("Host .25", host_toml(0.25)),
        ("Host .30", host_toml(0.3)),
        ("Host .45", host_toml(0.45)),
    ];
    let mut bad = Vec::new();
    for (what, body, modified) in &cases {
        for (child, child_body) in &children {
            let what = format!("{child} on {what}");
            let (_d, mut s, id) = chain(CAMEO, &[body.clone(), child_body.clone()]);
            let before = (
                offsets(&s.plotter("p0").unwrap()),
                offsets(&s.plotter(&id).unwrap()),
            );
            let p = s.plotter("p0").unwrap();
            if let Err(e) = s.save_user_plotter(&p, CAMEO) {
                bad.push(format!("{what}: {e}"));
                continue;
            }
            let s = ProfileStore::load(s.user_dir()).unwrap();
            let after = (
                offsets(&s.plotter("p0").unwrap()),
                offsets(&s.plotter(&id).unwrap()),
            );
            if after != before {
                bad.push(format!("{what}: {before:?} became {after:?}"));
            }
            if s.modified_plotter_fields("p0") != *modified {
                bad.push(format!(
                    "{what}: modified {:?}",
                    s.modified_plotter_fields("p0")
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A pen has no size limits. Saved again and turned into a blade, it gets
/// those of the preset, not none.
#[test]
fn a_pen_that_becomes_a_blade_has_size_limits() {
    const CAMEO: &str = "silhouette-cameo-2";
    let (_d, mut s, id) = chain(CAMEO, &["blade_offset_mm = 0.0\n".into()]);
    s.save_user_plotter(&s.plotter(&id).unwrap(), CAMEO)
        .unwrap();
    let mut p = s.plotter(&id).unwrap();
    assert_eq!(offsets(&p), (None, 0.0, 0.0));
    p.blade_offset_mm = 0.3;
    s.save_user_plotter(&p, CAMEO).unwrap();
    assert_eq!(offsets(&s.plotter(&id).unwrap()), (None, 0.3, 0.25));
}

/// A copy saved by this build keeps its offsets whatever its parent is,
/// also when it says the old default.
#[test]
fn a_copy_of_a_copy_saved_now_keeps_its_offsets() {
    let mut bad = Vec::new();
    for (parent_host, parent_blade) in [
        (None, 0.45),
        (Some(0.25), 0.25),
        (Some(0.3), 0.3),
        (Some(0.45), 0.45),
        (None, 0.0),
    ] {
        for (host, blade) in [
            (None, 0.45),
            (None, 0.3),
            (Some(0.25), 0.25),
            (Some(0.25), 0.45),
            (Some(0.3), 0.25),
            (Some(0.45), 0.45),
        ] {
            let d = tempfile::tempdir().unwrap();
            let mut s = ProfileStore::load(d.path()).unwrap();
            save_offsets(&mut s, "a", "silhouette-cameo-2", parent_host, parent_blade);
            let (saved, loaded) = save_offsets(&mut s, "b", "a", host, blade);
            if offsets(&loaded) != offsets(&saved) {
                bad.push(format!(
                    "{:?} on {parent_host:?}, {parent_blade}: loads as {:?}",
                    offsets(&saved),
                    offsets(&loaded)
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A copy of an HPGL preset gets no key it did not have before.
#[test]
fn an_hpgl_copy_is_saved_as_before() {
    let d = tempfile::tempdir().unwrap();
    let mut s = ProfileStore::load(d.path()).unwrap();
    save_offsets(&mut s, "steered", "file-output-hpgl", Some(0.3), 0.25);
    assert_eq!(offset_keys(&s, "steered"), (None, None));
    save_offsets(&mut s, "blade", "file-output-hpgl", None, 0.3);
    assert_eq!(offset_keys(&s, "blade"), (Some(0.3), None));
}

/// Nothing checks a blade offset for its size, but the detail offset has a
/// most: such a preset must still load after a save.
#[test]
fn an_old_profile_with_a_huge_blade_offset_loads_after_a_save() {
    const CAMEO: &str = "silhouette-cameo-2";
    let (_d, mut s, id) = chain(CAMEO, &["blade_offset_mm = 3.0\n".into()]);
    s.save_user_plotter(&s.plotter(&id).unwrap(), CAMEO)
        .unwrap();
    let s = ProfileStore::load(s.user_dir()).unwrap();
    assert_eq!(s.plotter(&id).unwrap().blade_offset_mm, 3.0);
}

/// An old copy with Host .25 never set it, so it takes the blade of its
/// parent. Loaded, saved in both orders and loaded: nothing moves.
#[test]
fn an_old_copy_follows_the_blade_of_its_parent() {
    const CAMEO: &str = "silhouette-cameo-2";
    let old = |mm: f64| format!("blade_offset_mm = {mm:?}\n");
    let today = |mm: f64| format!("blade_offset_mm = {mm:?}\ndetail_offset_mm = 0.25\n");
    let own = (Some(0.25), 0.25, 0.25);
    // The copies: Host .25; Host .25 and blade .25; no offsets.
    let copies = [
        host_toml(0.25),
        format!("{}{}", old(0.25), host_toml(0.25)),
        String::new(),
    ];
    let untouched = (Some(0.45), 0.45, 0.25);
    let cases: [(&str, String, [Offsets; 3]); 7] = [
        (
            "untouched",
            String::new(),
            [untouched, own, (None, 0.45, 0.25)],
        ),
        (
            ".25 set here",
            today(0.25) + &host_toml(0.25),
            [own, own, own],
        ),
        (
            ".30 set here",
            today(0.3) + &host_toml(0.3),
            [(Some(0.3), 0.3, 0.25), own, (Some(0.3), 0.3, 0.25)],
        ),
        (
            "blade .25 set here",
            today(0.25),
            [own, own, (None, 0.25, 0.25)],
        ),
        (
            "blade .30 set here",
            today(0.3),
            [(Some(0.3), 0.3, 0.25), own, (None, 0.3, 0.25)],
        ),
        (
            "old .30",
            old(0.3),
            [(Some(0.25), 0.3, 0.3), own, (None, 0.3, 0.3)],
        ),
        (
            "old Host .30",
            host_toml(0.3),
            [untouched, own, (Some(0.3), 0.25, 0.25)],
        ),
    ];
    let mut bad = Vec::new();
    for (what, body, wants) in &cases {
        for (copy, want) in copies.iter().zip(wants) {
            for order in [["p0", "p1"], ["p1", "p0"]] {
                let (_d, mut s, _) = chain(CAMEO, &[body.clone(), copy.clone()]);
                let parent = offsets(&s.plotter("p0").unwrap());
                let mut look = |s: &ProfileStore, when: &str| {
                    let got = offsets(&s.plotter("p1").unwrap());
                    if got != *want || offsets(&s.plotter("p0").unwrap()) != parent {
                        bad.push(format!("{copy:?} on {what}, {when}: {got:?}, not {want:?}"));
                    }
                };
                look(&s, "loaded");
                for id in order {
                    let p = s.plotter(id).unwrap();
                    let above = p.inherits.clone().unwrap();
                    s.save_user_plotter(&p, &above).unwrap();
                    s = ProfileStore::load(s.user_dir()).unwrap();
                    look(&s, &format!("{id} saved, order {order:?}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Typing the new blade offset into an old profile and saving it, in one
/// step, leaves the size limits where they were.
#[test]
fn a_new_blade_offset_keeps_the_limits_of_an_old_profile() {
    const CAMEO: &str = "silhouette-cameo-2";
    let old = |mm: f64, rest: &str| format!("blade_offset_mm = {mm:?}\n{rest}");
    let none = String::new;
    // The files, the blade typed into the last one, its limit after that
    let cases: Vec<(&str, Vec<String>, f64, f64)> = vec![
        ("blade .30", vec![old(0.3, "")], 0.45, 0.3),
        (
            "Host .25, blade .30",
            vec![old(0.3, &host_toml(0.25))],
            0.45,
            0.3,
        ),
        ("blade .30 to .35", vec![old(0.3, "")], 0.35, 0.3),
        ("a pen", vec![old(0.0, "")], 0.45, 0.25),
        ("empty", vec![none()], 0.5, 0.25),
        ("a copy of blade .30", vec![old(0.3, ""), none()], 0.45, 0.3),
        (
            "blade .35 on blade .30",
            vec![old(0.3, ""), old(0.35, "")],
            0.45,
            0.35,
        ),
        ("a pen on a pen", vec![old(0.0, ""), none()], 0.45, 0.25),
        // The blade of the parent: the copy has no blade key then.
        (
            "blade .30 on blade .45",
            vec![old(0.45, ""), old(0.3, "")],
            0.45,
            0.3,
        ),
    ];
    let mut bad = Vec::new();
    for (what, bodies, typed, limit) in cases {
        let (_d, mut s, id) = chain(CAMEO, &bodies);
        let mut p = s.plotter(&id).unwrap();
        let above = p.inherits.clone().unwrap();
        p.blade_offset_mm = typed;
        // Twice: the window may still hold the profile it loaded first.
        for _ in 0..2 {
            s.save_user_plotter(&p, &above).unwrap();
            let s = ProfileStore::load(s.user_dir()).unwrap();
            let got = offsets(&s.plotter(&id).unwrap());
            if (got.1, got.2) != (typed, limit) {
                bad.push(format!("{what}: {got:?}, not limit {limit}"));
            }
            let modified = s.modified_plotter_fields(&id);
            if modified.iter().any(|k| k == "detail_offset_mm") {
                bad.push(format!("{what}: modified {modified:?}"));
            }
        }
    }
    // A new copy takes the limits of the preset it is made from.
    let (_d, mut s, id) = chain(CAMEO, &[old(0.3, "")]);
    let mut copy = s.plotter(&id).unwrap();
    copy.id = "copy".into();
    copy.blade_offset_mm = 0.45;
    s.save_user_plotter(&copy, &id).unwrap();
    let got = offsets(&s.plotter("copy").unwrap());
    if got != (None, 0.45, 0.3) {
        bad.push(format!("a new copy: {got:?}"));
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// The app has no field for the detail offset, so it never counts as a
/// change of the person, whatever wrote it.
#[test]
fn the_detail_offset_is_never_listed_as_modified() {
    const CAMEO: &str = "silhouette-cameo-2";
    let (_d, mut s, id) = chain(CAMEO, &["blade_offset_mm = 0.45\n".into()]);
    s.save_user_plotter(&s.plotter(&id).unwrap(), CAMEO)
        .unwrap();
    assert_eq!(offset_keys(&s, &id), (None, Some(0.45)));
    assert_eq!(s.modified_plotter_fields(&id), [""; 0]);
    assert_eq!(offsets(&s.plotter(&id).unwrap()), (None, 0.45, 0.45));
}

/// A copy that has nothing of its own still says nothing after a save.
#[test]
fn an_empty_copy_of_an_old_profile_stays_empty() {
    let old = "blade_offset_mm = 0.3\n".to_string();
    let (_d, mut s, id) = chain("silhouette-cameo-2", &[old, String::new()]);
    s.save_user_plotter(&s.plotter(&id).unwrap(), "p0").unwrap();
    assert_eq!(offset_keys(&s, &id), (None, None));
    assert_eq!(offsets(&s.plotter(&id).unwrap()), (None, 0.3, 0.3));
}
