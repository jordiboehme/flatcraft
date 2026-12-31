use std::fs;

use flatcraft_device::profile::{ExportFile, ExportFlavour};
use flatcraft_device::*;
use kurbo::Rect;
use tempfile::tempdir;

fn write(dir: &std::path::Path, sub: &str, id: &str, body: &str) {
    let d = dir.join(sub);
    fs::create_dir_all(&d).unwrap();
    fs::write(d.join(format!("{id}.toml")), body).unwrap();
}

fn store() -> (tempfile::TempDir, ProfileStore) {
    let d = tempdir().unwrap();
    let s = ProfileStore::load(d.path()).unwrap();
    (d, s)
}

#[test]
fn system_presets_load() {
    let (_d, s) = store();
    // 27 presets (the test machine is hidden) and a simulator for each of the 19 USB ones.
    assert_eq!(s.plotters().len(), 46);
    assert!(s.plotters().iter().all(|p| p.system));
}

#[test]
fn file_output_inherits_cameo() {
    let (_d, s) = store();
    let p = s.plotter("file-output-gpgl-cameo2").unwrap();
    assert_eq!(p.speed_range, [1, 10]);
    assert_eq!(p.knife_compensation, KnifeCompensation::Firmware { fc: 18 });
    assert_eq!(p.name, "File Output (GPGL Cameo 2)");
    assert_eq!(p.inherits.as_deref(), Some("silhouette-cameo-2"));
    assert!(matches!(p.transport, TransportSpec::File { .. }));
}

#[test]
fn user_override_merges_and_reports_modified() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "mine",
        "id = \"mine\"\nname = \"Mine\"\ninherits = \"silhouette-cameo-2\"\nscale_x = 1.002\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let p = s.plotter("mine").unwrap();
    assert_eq!(p.scale_x, 1.002);
    assert_eq!(p.scale_y, 1.0);
    assert_eq!(s.modified_plotter_fields("mine"), vec!["scale_x"]);
    assert!(s.modified_plotter_fields("silhouette-cameo-2").is_empty());
}

#[test]
fn nested_table_merges_key_by_key() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "mine",
        "id = \"mine\"\nname = \"M\"\ninherits = \"silhouette-cameo-2\"\n[axis]\nmirror_x = true\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let p = s.plotter("mine").unwrap();
    assert!(p.axis.mirror_x);
    assert!(!p.axis.mirror_y);
    assert_eq!(s.modified_plotter_fields("mine"), vec!["axis.mirror_x"]);
}

#[test]
fn old_profile_with_margins_still_loads() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "old",
        "id = \"old\"\nname = \"Old\"\ninherits = \"silhouette-cameo-2\"\n[margins]\ntop = 9.0\nright = 9.0\nbottom = 9.0\nleft = 9.0\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let p = s.plotter("old").unwrap();
    // margins are ignored: the uncalibrated mat keeps the 5 mm safety band
    let r = p.cutting_area("mat-12x12").unwrap();
    assert!((r.x0 - 5.0).abs() < 1e-9 && (r.x1 - 299.8).abs() < 1e-9);
    // the legacy key is gone, not a ghost modified field
    assert!(
        s.modified_plotter_fields("old").is_empty(),
        "{:?}",
        s.modified_plotter_fields("old")
    );
}

#[test]
fn old_media_without_grid_loads_with_defaults() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "oldmedia",
        "id = \"oldmedia\"\nname = \"O\"\ninherits = \"silhouette-cameo-2\"\n\
         media = [{ id = \"a4\", name = \"A4\", width_mm = 210.0, height_mm = 297.0 }]\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let p = s.plotter("oldmedia").unwrap();
    let m = p.media.iter().find(|m| m.id == "a4").unwrap();
    assert_eq!(m.kind, MediaKind::Mat);
    assert!(!m.calibrated);
    assert_eq!(
        m.grid,
        Grid {
            origin_x_mm: 0.0,
            origin_y_mm: 0.0,
            width_mm: 210.0,
            height_mm: 297.0
        }
    );
}

#[test]
fn builtin_mats_have_the_expected_sizes() {
    let (_d, s) = store();
    let p = s.plotter("silhouette-cameo-2").unwrap();
    let get = |id: &str| p.media.iter().find(|m| m.id == id).unwrap().clone();
    let m = get("mat-12x12");
    assert_eq!((m.width_mm, m.height_mm), (304.8, 330.2));
    assert_eq!((m.grid.width_mm, m.grid.height_mm), (304.8, 304.8));
    let m = get("mat-12x24");
    assert_eq!((m.width_mm, m.height_mm), (304.8, 635.0));
    assert_eq!((m.grid.width_mm, m.grid.height_mm), (304.8, 609.6));
    let m = get("no-mat");
    assert_eq!(m.kind, MediaKind::Roll);
    assert_eq!((m.width_mm, m.height_mm), (304.8, 3000.0));
    assert_eq!((m.grid.width_mm, m.grid.height_mm), (304.8, 3000.0));
    assert!(p.media.iter().all(|m| !m.calibrated));
}

#[test]
fn fc_value_is_zero_unless_firmware() {
    assert_eq!(KnifeCompensation::Firmware { fc: 18 }.fc_value(), 18);
    assert_eq!(
        KnifeCompensation::Host {
            offset_mm: 0.25,
            pivot_threshold_deg: 10.0
        }
        .fc_value(),
        0
    );
    assert_eq!(KnifeCompensation::None.fc_value(), 0);
}

#[test]
fn override_enum_replaces_variant() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "mine",
        "id = \"mine\"\nname = \"M\"\ninherits = \"silhouette-cameo-2\"\n\
         transport = { File = { extension = \"gpgl\" } }\n\
         knife_compensation = \"None\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let p = s.plotter("mine").unwrap();
    assert_eq!(
        p.transport,
        TransportSpec::File {
            extension: "gpgl".into()
        }
    );
    assert_eq!(p.knife_compensation, KnifeCompensation::None);
    assert_eq!(
        s.modified_plotter_fields("mine"),
        vec!["knife_compensation", "transport"]
    );
}

#[test]
fn cycle_is_an_error() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "a",
        "id = \"a\"\nname = \"A\"\ninherits = \"b\"\n",
    );
    write(
        d.path(),
        "plotters",
        "b",
        "id = \"b\"\nname = \"B\"\ninherits = \"a\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(matches!(
        s.plotter("a"),
        Err(ProfileError::Inheritance { .. })
    ));
}

#[test]
fn unknown_parent_is_an_error() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "a",
        "id = \"a\"\nname = \"A\"\ninherits = \"nope\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(matches!(
        s.plotter("a"),
        Err(ProfileError::Inheritance { .. })
    ));
    assert!(matches!(
        s.plotter("zzz"),
        Err(ProfileError::UnknownPreset { .. })
    ));
}

#[test]
fn user_preset_cannot_shadow_system() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "silhouette-cameo-2",
        "id = \"silhouette-cameo-2\"\nname = \"X\"\ninherits = \"file-output-gpgl-cameo2\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    assert_eq!(s.diagnostics().len(), 1);
    assert!(
        s.diagnostics()[0].reason.contains("built-in preset"),
        "{:?}",
        s.diagnostics()
    );
    assert!(s.plotters().iter().all(|p| p.system));
}

#[test]
fn uncalibrated_mat_keeps_safety_margin() {
    let (_d, s) = store();
    let p = s.plotter("silhouette-cameo-2").unwrap();
    let r = p.cutting_area("mat-12x12").unwrap();
    let want = Rect::new(5.0, 5.0, 299.8, 299.8);
    assert!((r.x0 - want.x0).abs() < 1e-9 && (r.y0 - want.y0).abs() < 1e-9);
    assert!((r.x1 - want.x1).abs() < 1e-9 && (r.y1 - want.y1).abs() < 1e-9);
    assert!(p.cutting_area("nope").is_none());
}

#[test]
fn calibrated_mat_uses_full_grid() {
    let (_d, s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.media[0].calibrated = true;
    let r = p.cutting_area("mat-12x12").unwrap();
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (0.0, 0.0, 304.8, 304.8));
}

#[test]
fn save_writes_only_differences_and_round_trips() {
    let (d, mut s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "tuned".into();
    p.name = "Tuned".into();
    p.scale_x = 1.002;
    p.media[0].calibrated = true;
    p.knife_compensation = KnifeCompensation::None;
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    assert_eq!(
        s.modified_plotter_fields("tuned"),
        vec!["knife_compensation", "media.mat-12x12", "scale_x"]
    );
    let text = fs::read_to_string(d.path().join("plotters/tuned.toml")).unwrap();
    assert!(text.contains("inherits = \"silhouette-cameo-2\""));
    assert!(!text.contains("speed_range"));
    let s2 = ProfileStore::load(d.path()).unwrap();
    let q = s2.plotter("tuned").unwrap();
    assert_eq!(q.scale_x, 1.002);
    assert!(q.media[0].calibrated);
    assert_eq!(q.knife_compensation, KnifeCompensation::None);
    assert_eq!(q.inherits.as_deref(), Some("silhouette-cameo-2"));
}

#[test]
fn missing_user_dir_is_fine() {
    let d = tempdir().unwrap();
    let s = ProfileStore::load(&d.path().join("nope")).unwrap();
    assert_eq!(s.plotters().len(), 46);
}

#[test]
fn save_rejects_path_like_id() {
    let (d, mut s) = store();
    for bad in ["../x", "a/b", "A b", "x.y", "", "-a", "a--b"] {
        let mut p = s.plotter("silhouette-cameo-2").unwrap();
        p.id = bad.into();
        let err = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
        assert!(matches!(err, ProfileError::Invalid { .. }), "{bad}");
    }
    assert!(!d.path().join("plotters").exists());
}

#[test]
fn load_rejects_stem_id_mismatch() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "file-name",
        "id = \"other\"\nname = \"A\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(
        s.diagnostics()[0].reason.contains("file name"),
        "{:?}",
        s.diagnostics()
    );
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "Bad Id",
        "id = \"Bad Id\"\nname = \"A\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(
        s.diagnostics()[0].reason.contains("lowercase"),
        "{:?}",
        s.diagnostics()
    );
}

#[test]
fn save_refuses_clearing_inherited_value() {
    let (d, mut s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    assert!(p.material_machine.is_some());
    p.id = "my-cameo".into();
    p.material_machine = None;
    let err = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
    assert!(err.to_string().contains(
        "Clearing the inherited value 'material_machine' is not supported yet. Set a value instead."
    ));
    assert!(!d.path().join("plotters/my-cameo.toml").exists());
}

#[test]
fn save_refuses_parent_cycle() {
    let (_d, mut s) = store();
    let mut a = s.plotter("silhouette-cameo-2").unwrap();
    a.id = "a".into();
    s.save_user_plotter(&a, "silhouette-cameo-2").unwrap();
    let mut b = a.clone();
    b.id = "b".into();
    s.save_user_plotter(&b, "a").unwrap();
    let mut a2 = a.clone();
    a2.scale_x = 1.5;
    assert!(matches!(
        s.save_user_plotter(&a2, "b"),
        Err(ProfileError::Inheritance { .. })
    ));
}

fn mat(id: &str) -> Media {
    Media {
        id: id.into(),
        name: id.into(),
        kind: MediaKind::Mat,
        width_mm: 300.0,
        height_mm: 300.0,
        grid: Grid {
            origin_x_mm: 0.0,
            origin_y_mm: 0.0,
            width_mm: 300.0,
            height_mm: 300.0,
        },
        calibrated: false,
        color: None,
        mat_code: None,
        free_edge_mm: None,
        lies: None,
    }
}

#[test]
fn media_validate_refuses_bad_values() {
    assert!(mat("a").validate().is_ok());
    type Case = (&'static str, Box<dyn Fn(&mut Media)>);
    let cases: Vec<Case> = vec![
        ("nan width", Box::new(|m| m.width_mm = f64::NAN)),
        ("inf height", Box::new(|m| m.height_mm = f64::INFINITY)),
        ("zero width", Box::new(|m| m.width_mm = 0.0)),
        ("negative height", Box::new(|m| m.height_mm = -1.0)),
        ("nan origin", Box::new(|m| m.grid.origin_x_mm = f64::NAN)),
        ("negative origin x", Box::new(|m| m.grid.origin_x_mm = -0.1)),
        ("negative origin y", Box::new(|m| m.grid.origin_y_mm = -0.1)),
        ("zero grid width", Box::new(|m| m.grid.width_mm = 0.0)),
        ("zero grid height", Box::new(|m| m.grid.height_mm = 0.0)),
        ("inf grid", Box::new(|m| m.grid.width_mm = f64::INFINITY)),
        (
            "grid sticks out right",
            Box::new(|m| m.grid.origin_x_mm = 10.0),
        ),
        (
            "grid sticks out bottom",
            Box::new(|m| m.grid.origin_y_mm = 0.5),
        ),
    ];
    for (name, f) in cases {
        let mut m = mat("a");
        f(&mut m);
        assert!(m.validate().is_err(), "{name} should be refused");
    }
}

#[test]
fn invalid_media_is_refused_on_load_and_save() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "bad",
        "id = \"bad\"\nname = \"B\"\ninherits = \"silhouette-cameo-2\"\n\
         media = [{ id = \"m\", name = \"M\", width_mm = 100.0, height_mm = 100.0, \
         grid = { origin_x_mm = 60.0, origin_y_mm = 0.0, width_mm = 50.0, height_mm = 50.0 } }]\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(matches!(
        s.plotter("bad"),
        Err(ProfileError::Invalid { .. })
    ));

    let (_d, mut s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "mine".into();
    p.media[0].grid.width_mm = 0.0;
    assert!(matches!(
        s.save_user_plotter(&p, "silhouette-cameo-2"),
        Err(ProfileError::Invalid { .. })
    ));
}

#[test]
fn user_media_merge_by_id() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "mine",
        "id = \"mine\"\nname = \"M\"\ninherits = \"silhouette-cameo-2\"\n\
         media = [\n\
         { id = \"mat-12x12\", name = \"My mat\", width_mm = 304.8, height_mm = 330.2, calibrated = true, \
         grid = { origin_x_mm = 3.0, origin_y_mm = 4.0, width_mm = 300.0, height_mm = 300.0 } },\n\
         { id = \"mat-12x24\", hidden = true },\n\
         { id = \"a4\", name = \"A4\", width_mm = 210.0, height_mm = 297.0 },\n\
         ]\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let p = s.plotter("mine").unwrap();
    let ids: Vec<&str> = p.media.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["mat-12x12", "no-mat", "a4"]);
    assert_eq!(p.media[0].name, "My mat");
    assert!(p.media[0].calibrated);
    assert_eq!(p.media[1].name, "Roll");
    assert_eq!(
        s.modified_plotter_fields("mine"),
        vec!["media.a4", "media.mat-12x12", "media.mat-12x24"]
    );
    // the parent is untouched
    assert_eq!(s.plotter("silhouette-cameo-2").unwrap().media.len(), 3);
}

#[test]
fn save_writes_only_changed_and_new_mats() {
    let (d, mut s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "tuned".into();
    p.name = "Tuned".into();
    p.media[0].calibrated = true;
    p.media.remove(1); // hide the 12x24
    p.media.push(mat("extra"));
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    assert_eq!(
        s.modified_plotter_fields("tuned"),
        vec!["media.extra", "media.mat-12x12", "media.mat-12x24"]
    );
    let text = fs::read_to_string(d.path().join("plotters/tuned.toml")).unwrap();
    assert!(!text.contains("no-mat"), "{text}");
    assert!(text.contains("hidden = true"), "{text}");
    let s2 = ProfileStore::load(d.path()).unwrap();
    let q = s2.plotter("tuned").unwrap();
    let ids: Vec<&str> = q.media.iter().map(|m| m.id.as_str()).collect();
    assert_eq!(ids, vec!["mat-12x12", "no-mat", "extra"]);
    assert!(q.media[0].calibrated);
}

#[test]
fn mat_color_defaults_roundtrips_and_validates() {
    let (_d, s) = store();
    let p = s.plotter("silhouette-cameo-2").unwrap();
    assert_eq!(p.media[0].color, None);
    assert_eq!(p.media[2].color, None);

    // old files without color get the default of their kind
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "oldmedia",
        "id = \"oldmedia\"\nname = \"O\"\ninherits = \"silhouette-cameo-2\"\n\
         media = [{ id = \"a\", name = \"A\", width_mm = 10.0, height_mm = 10.0 },\n\
         { id = \"b\", name = \"B\", kind = \"NoMat\", width_mm = 10.0, height_mm = 10.0 }]\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let o = s.plotter("oldmedia").unwrap();
    let get = |id: &str| o.media.iter().find(|m| m.id == id).unwrap().color;
    assert_eq!(get("a"), None);
    assert_eq!(get("b"), None);

    // save writes a changed colour as #RRGGBB and it comes back
    let (d, mut s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "tuned".into();
    p.media[0].color = Some([0x12, 0xAB, 0xEF]);
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    let text = fs::read_to_string(d.path().join("plotters/tuned.toml")).unwrap();
    assert!(text.contains("#12ABEF"), "{text}");
    let s2 = ProfileStore::load(d.path()).unwrap();
    assert_eq!(
        s2.plotter("tuned").unwrap().media[0].color,
        Some([0x12, 0xAB, 0xEF])
    );
}

#[test]
fn invalid_mat_color_is_refused() {
    for bad in ["red", "#12345", "#GGGGGG", "123456"] {
        let d = tempdir().unwrap();
        write(
            d.path(),
            "plotters",
            "bad",
            &format!(
                "id = \"bad\"\nname = \"B\"\ninherits = \"silhouette-cameo-2\"\n\
                 media = [{{ id = \"a\", name = \"A\", width_mm = 10.0, height_mm = 10.0, color = \"{bad}\" }}]\n"
            ),
        );
        let s = ProfileStore::load(d.path()).unwrap();
        assert!(
            matches!(s.plotter("bad"), Err(ProfileError::Invalid { .. })),
            "{bad}"
        );
    }
}

#[test]
fn duplicate_mat_ids_are_refused() {
    let (_d, mut s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "dup".into();
    p.media.push(p.media[0].clone());
    let err = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
    assert!(err.to_string().contains("mat-12x12"), "{err}");
    assert!(matches!(err, ProfileError::Invalid { .. }));
}

#[test]
fn mat_sizes_have_an_upper_bound() {
    let mut m = mat("a");
    m.width_mm = 10_001.0;
    m.grid.width_mm = 10_001.0;
    assert!(m.validate().is_err());
    let mut m = mat("a");
    m.width_mm = 10_000.0;
    m.grid.width_mm = 10_000.0;
    assert!(m.validate().is_ok());
}

#[test]
fn hiding_a_mat_that_does_not_exist_is_a_clear_error() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "ghost",
        "id = \"ghost\"\nname = \"G\"\ninherits = \"silhouette-cameo-2\"\n\
         media = [{ id = \"nope\", hidden = true }]\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let err = s.plotter("ghost").unwrap_err();
    assert!(matches!(err, ProfileError::Invalid { .. }), "{err:?}");
    assert!(
        err.to_string()
            .contains("Mat 'nope' is hidden, but there is no built-in mat with that id to hide."),
        "{err}"
    );
}

#[test]
fn duplicate_ids_in_a_user_media_list_are_reported_on_load() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "twice",
        "id = \"twice\"\nname = \"T\"\ninherits = \"silhouette-cameo-2\"\n\
         media = [{ id = \"a\", name = \"A\", width_mm = 10.0, height_mm = 10.0 },\n\
         { id = \"a\", name = \"A2\", width_mm = 20.0, height_mm = 20.0 }]\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let err = s.plotter("twice").unwrap_err();
    assert!(matches!(err, ProfileError::Invalid { .. }), "{err:?}");
    assert!(err.to_string().contains("'a'"), "{err}");
}

#[test]
fn hidden_mat_without_a_parent_is_a_clear_error() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "orphan",
        "id = \"orphan\"\nname = \"O\"\nvendor = \"v\"\nmodel = \"m\"\n\
         protocol = { Gpgl = { dialect = \"Cameo12\" } }\n\
         transport = { File = { extension = \"gpgl\" } }\n\
         media = [{ id = \"nope\", hidden = true }]\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let err = s.plotter("orphan").unwrap_err();
    assert!(
        err.to_string()
            .contains("Mat 'nope' is hidden, but there is no built-in mat with that id to hide."),
        "{err}"
    );
}

#[test]
fn delete_user_preset_removes_file_and_entry() {
    let (d, mut s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "my-cameo".into();
    p.name = "My Cameo".into();
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    let file = d.path().join("plotters/my-cameo.toml");
    assert!(file.exists());
    s.delete_user_plotter("my-cameo").unwrap();
    assert!(!file.exists());
    assert!(s.plotter("my-cameo").is_err());
}

#[test]
fn delete_refuses_system_and_parents() {
    let (_d, mut s) = store();
    assert!(matches!(
        s.delete_user_plotter("silhouette-cameo-2"),
        Err(ProfileError::Invalid { .. })
    ));
    assert!(matches!(
        s.delete_user_plotter("nope"),
        Err(ProfileError::UnknownPreset { .. })
    ));
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "base".into();
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    p.id = "child".into();
    s.save_user_plotter(&p, "base").unwrap();
    let e = s.delete_user_plotter("base").unwrap_err().to_string();
    assert!(e.contains("child"), "{e}");
    assert!(s.plotter("base").is_ok());
}

#[test]
fn save_leaves_no_temp_file() {
    let (d, mut s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "my-cameo".into();
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    let names: Vec<String> = fs::read_dir(d.path().join("plotters"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["my-cameo.toml"]);
}

#[test]
fn validate_media_is_public() {
    let (_d, s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    assert!(flatcraft_device::store::validate_media(&p.id.clone(), &p).is_ok());
    p.media[0].grid.origin_y_mm = 100.0;
    assert!(flatcraft_device::store::validate_media(&p.id.clone(), &p).is_err());
}

#[test]
fn media_errors_name_their_field() {
    use flatcraft_device::MediaField as F;
    type Case = (F, Box<dyn Fn(&mut Media)>);
    let cases: Vec<Case> = vec![
        (F::Width, Box::new(|m| m.width_mm = -1.0)),
        (F::Height, Box::new(|m| m.height_mm = f64::NAN)),
        (F::OriginX, Box::new(|m| m.grid.origin_x_mm = -0.1)),
        (F::OriginY, Box::new(|m| m.grid.origin_y_mm = -0.1)),
        (F::GridWidth, Box::new(|m| m.grid.width_mm = 0.0)),
        (F::GridHeight, Box::new(|m| m.grid.height_mm = 20_000.0)),
        (F::GridWidth, Box::new(|m| m.grid.origin_x_mm = 10.0)),
        (F::GridHeight, Box::new(|m| m.grid.origin_y_mm = 0.5)),
    ];
    for (field, f) in cases {
        let mut m = mat("a");
        f(&mut m);
        let e = m.validate().unwrap_err();
        assert_eq!(e.field, field, "{e}");
        assert!(e.to_string().starts_with("mat 'a': "), "{e}");
        assert!(!e.reason.starts_with("mat"), "{}", e.reason);
    }
}

#[test]
fn write_atomic_replaces_and_leaves_no_temp() {
    let d = tempdir().unwrap();
    let path = d.path().join("a.toml");
    flatcraft_device::fsio::write_atomic(&path, b"one").unwrap();
    flatcraft_device::fsio::write_atomic(&path, b"two").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    let names: Vec<_> = fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names, ["a.toml"]);
    // A path in a missing folder fails and leaves nothing behind.
    assert!(flatcraft_device::fsio::write_atomic(&d.path().join("no/a.toml"), b"x").is_err());
}

#[test]
fn a_broken_user_preset_is_skipped_with_a_diagnostic() {
    let d = tempdir().unwrap();
    write(d.path(), "plotters", "broken", "id = \"broken\"\nname = [");
    write(d.path(), "plotters", "no-id", "name = \"No id\"\n");
    write(
        d.path(),
        "plotters",
        "fine",
        "id = \"fine\"\nname = \"Fine\"\ninherits = \"silhouette-cameo-2\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(s.plotter("fine").is_ok());
    assert!(s.plotter("broken").is_err());
    let diags = s.diagnostics();
    assert_eq!(diags.len(), 2, "{diags:?}");
    let broken = diags
        .iter()
        .find(|x| x.path.ends_with("broken.toml"))
        .unwrap();
    assert!(broken.reason.contains("parse"), "{}", broken.reason);
    assert!(
        diags
            .iter()
            .any(|x| x.path.ends_with("no-id.toml") && x.reason.contains("no id"))
    );
}

#[test]
fn replace_keys_apply_only_at_the_top_level() {
    let t = |s: &str| s.parse::<toml::Table>().unwrap();
    let base = t("[a.protocol]\nx = 1\ny = 2\n[protocol]\nx = 1\ny = 2\n");
    let over = t("[a.protocol]\nx = 3\n[protocol]\nx = 3\n");
    let m = store::merge_tables(&base, &over, &["protocol"]);
    assert_eq!(
        m["protocol"],
        t("x = 3").into(),
        "the top-level key is replaced whole"
    );
    assert_eq!(
        m["a"]["protocol"],
        t("x = 3\ny = 2").into(),
        "a nested key merges"
    );
}

#[test]
fn tolerances_have_sane_maxima() {
    let (_d, mut s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "wild".into();
    p.flatten_tolerance_mm = 50.0;
    let e = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
    assert!(e.to_string().contains("flatten tolerance"), "{e}");
    p.flatten_tolerance_mm = 0.01;
    p.knife_compensation = KnifeCompensation::Host {
        offset_mm: 0.25,
        pivot_threshold_deg: 400.0,
    };
    let e = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
    assert!(e.to_string().contains("pivot threshold"), "{e}");
    // A hand-edited file is refused when it is used.
    write(
        _d.path(),
        "plotters",
        "edited",
        "id = \"edited\"\nname = \"E\"\ninherits = \"silhouette-cameo-2\"\nflatten_tolerance_mm = 50.0\n",
    );
    let s = ProfileStore::load(_d.path()).unwrap();
    assert!(matches!(
        s.plotter("edited"),
        Err(ProfileError::Invalid { .. })
    ));
}

#[test]
fn units_and_scale_are_validated() {
    let (d, mut s) = store();
    let base = s.plotter("silhouette-cameo-2").unwrap();
    let mut p = base.clone();
    p.id = "wild".into();
    for units in [0.0, -20.0, f64::NAN, f64::INFINITY] {
        p.units_per_mm = units;
        let e = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
        assert!(e.to_string().contains("units per mm"), "{e}");
    }
    p.units_per_mm = 20.0;
    for scale in [0.0, 0.49, 2.01, f64::NAN] {
        p.scale_x = scale;
        let e = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
        assert!(e.to_string().contains("x scale"), "{e}");
        p.scale_x = 1.0;
        p.scale_y = scale;
        let e = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
        assert!(e.to_string().contains("y scale"), "{e}");
        p.scale_y = 1.0;
    }
    p.scale_x = 0.5;
    p.scale_y = 2.0;
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    // A hand-edited file is refused when it is used.
    write(
        d.path(),
        "plotters",
        "edited",
        "id = \"edited\"\nname = \"E\"\ninherits = \"silhouette-cameo-2\"\nunits_per_mm = 0.0\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(matches!(
        s.plotter("edited"),
        Err(ProfileError::Invalid { .. })
    ));
}

#[test]
fn a_save_never_overwrites_an_unreadable_preset_file() {
    let d = tempdir().unwrap();
    write(d.path(), "plotters", "mine", "id = \"mine\"\nname = [");
    let before = fs::read(d.path().join("plotters/mine.toml")).unwrap();
    let mut s = ProfileStore::load(d.path()).unwrap();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "mine".into();
    p.name = "Mine".into();
    let e = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
    assert!(
        e.to_string()
            .contains("A preset file with this name exists but can't be read"),
        "{e}"
    );
    assert_eq!(
        fs::read(d.path().join("plotters/mine.toml")).unwrap(),
        before
    );
    assert_eq!(s.diagnostics().len(), 1, "the diagnostic stays");
    assert!(s.broken_plotter_file("mine").is_some());
}

#[test]
fn write_atomic_leaves_other_writers_temp_files_alone() {
    let d = tempdir().unwrap();
    let path = d.path().join("a.toml");
    let theirs = d.path().join("a.toml.tmp");
    fs::write(&theirs, "theirs").unwrap();
    flatcraft_device::fsio::write_atomic(&path, b"mine").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "mine");
    assert_eq!(fs::read_to_string(&theirs).unwrap(), "theirs");
    let names: Vec<String> = fs::read_dir(d.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names.len(), 2, "no temp file of ours is left: {names:?}");
}

#[test]
fn a_save_never_replaces_a_file_that_differs_only_in_case() {
    let d = tempdir().unwrap();
    write(d.path(), "plotters", "Mine", "anything the user keeps here");
    let file = d.path().join("plotters/Mine.toml");
    let mut s = ProfileStore::load(d.path()).unwrap();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "mine".into();
    p.name = "Mine".into();
    let e = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
    assert!(
        e.to_string().contains(
            "A file named Mine.toml already exists in your presets folder. Rename or remove it first."
        ),
        "{e}"
    );
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "anything the user keeps here"
    );
    // A loaded user preset with exactly that id is saved over as usual.
    p.id = "ours".into();
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    p.scale_x = 1.01;
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    assert_eq!(s.plotter("ours").unwrap().scale_x, 1.01);
}

#[test]
fn the_device_home_is_the_media_corner_in_app_coordinates() {
    let (_d, s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    let mut m = p.media[0].clone();
    m.grid.origin_x_mm = 10.0;
    m.grid.origin_y_mm = 20.0;
    assert_eq!(p.home_mm(&m), kurbo::Point::new(-10.0, -20.0));
    // A mirrored axis homes at the far edge of the media.
    p.axis.mirror_x = true;
    let home = p.home_mm(&m);
    assert_eq!(home, kurbo::Point::new(m.width_mm - 10.0, -20.0));
    let dev = flatcraft_device::gpgl::quantize::to_device(home, &p, &m);
    assert_eq!((dev.x, dev.y), (0, 0));
}

#[test]
fn built_in_mats_have_no_colour() {
    let (_d, s) = store();
    for info in s.plotters() {
        let p = s.plotter(&info.id).unwrap();
        for m in &p.media {
            assert_eq!(m.color, None, "{} / {}", p.id, m.id);
        }
    }
}

#[test]
fn a_stored_colour_is_custom_and_a_missing_one_is_default() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "mine",
        "id = \"mine\"\nname = \"M\"\ninherits = \"silhouette-cameo-2\"\n\
         media = [\n\
         { id = \"a\", name = \"A\", width_mm = 10.0, height_mm = 10.0, color = \"#FBF4E4\" },\n\
         { id = \"b\", name = \"B\", width_mm = 10.0, height_mm = 10.0 }]\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let p = s.plotter("mine").unwrap();
    let get = |id: &str| p.media.iter().find(|m| m.id == id).unwrap().color;
    assert_eq!(get("a"), Some([0xFB, 0xF4, 0xE4]));
    assert_eq!(get("b"), None);
}

#[test]
fn a_user_plotter_that_inherits_follows_the_built_in_mat_colour() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "child",
        "id = \"child\"\nname = \"Child\"\ninherits = \"silhouette-cameo-2\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let parent = s.plotter("silhouette-cameo-2").unwrap();
    let child = s.plotter("child").unwrap();
    let colours = |p: &PlotterProfile| p.media.iter().map(|m| m.color).collect::<Vec<_>>();
    assert_eq!(colours(&child), colours(&parent));
    assert!(colours(&child).iter().all(Option::is_none));
}

#[test]
fn a_plotter_file_names_its_ring_direction() {
    let d = tempdir().unwrap();
    // A full plotter file without ring_direction: there is no default to
    // fall back to, so it is skipped with a reason that names the key.
    let cameo = presets::PLOTTERS
        .iter()
        .find(|(id, _)| *id == "silhouette-cameo-2")
        .unwrap()
        .1
        .lines()
        .filter(|l| !l.starts_with("ring_direction") && !l.contains("counter-clockwise"))
        .collect::<Vec<_>>()
        .join("\n")
        .replace("silhouette-cameo-2", "no-direction");
    assert!(!cameo.contains("ring_direction"));
    write(d.path(), "plotters", "no-direction", &cameo);
    let s = ProfileStore::load(d.path()).unwrap();
    let e = s.plotter("no-direction").unwrap_err().to_string();
    assert!(e.contains("ring_direction"), "{e}");
    assert_eq!(
        s.plotter("silhouette-cameo-2").unwrap().ring_direction,
        RingDirection::Ccw
    );
    // A user preset can turn it round.
    write(
        d.path(),
        "plotters",
        "clockwise",
        "id = \"clockwise\"\nname = \"C\"\ninherits = \"silhouette-cameo-2\"\nring_direction = \"cw\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    assert_eq!(
        s.plotter("clockwise").unwrap().ring_direction,
        RingDirection::Cw
    );
    assert_eq!(
        s.modified_plotter_fields("clockwise"),
        vec!["ring_direction"]
    );
}

#[test]
fn host_values_are_checked_on_save() {
    let (_d, mut s) = store();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "host".into();
    for (offset, pivot, word) in [
        (0.0, 0.0, "offset"),
        (2.5, 0.0, "offset"),
        (f64::NAN, 0.0, "offset"),
        (0.25, 91.0, "pivot threshold"),
    ] {
        p.knife_compensation = KnifeCompensation::Host {
            offset_mm: offset,
            pivot_threshold_deg: pivot,
        };
        let e = s.save_user_plotter(&p, "silhouette-cameo-2").unwrap_err();
        assert!(e.to_string().contains(word), "{offset} {pivot}: {e}");
    }
    p.knife_compensation = KnifeCompensation::Host {
        offset_mm: 0.3,
        pivot_threshold_deg: 0.0,
    };
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
}

#[test]
fn store_revision_bumps_on_save() {
    let (_d, mut s) = store();
    let r0 = s.revision();
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.id = "mine".into();
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    let r1 = s.revision();
    assert!(r1 > r0);
    s.set_plotter_notes("silhouette-cameo-2", "sharp blade")
        .unwrap();
    let r2 = s.revision();
    assert!(r2 > r1, "notes are a save too");
    s.delete_user_plotter("mine").unwrap();
    assert!(s.revision() > r2);
    // A failed save changes nothing.
    let r5 = s.revision();
    let mut bad = s.plotter("silhouette-cameo-2").unwrap();
    bad.id = "bad".into();
    bad.flatten_tolerance_mm = 99.0;
    assert!(s.save_user_plotter(&bad, "silhouette-cameo-2").is_err());
    assert_eq!(s.revision(), r5);
}

#[test]
fn simulator_ids_name_the_plotter_they_imitate() {
    assert_eq!(SIMULATOR_PREFIX, "simulator:");
    assert_eq!(
        simulator_id("silhouette-cameo-2"),
        "simulator:silhouette-cameo-2"
    );
    assert_eq!(
        imitated("simulator:silhouette-cameo-2"),
        Some("silhouette-cameo-2")
    );
    assert_eq!(imitated("silhouette-cameo-2"), None);
    assert_eq!(imitated("simulator:"), None);
}

#[test]
fn simulator_entry_mirrors_its_plotter() {
    let (_d, s) = store();
    let real = s.plotter("silhouette-cameo-2").unwrap();
    let sim = s.plotter("simulator:silhouette-cameo-2").unwrap();
    assert_eq!(sim.id, "simulator:silhouette-cameo-2");
    assert_eq!(sim.name, "Simulator (Silhouette Cameo 2)");
    assert_eq!(sim.transport, TransportSpec::Simulator);
    assert_eq!(sim.speed_range, real.speed_range);
    assert_eq!(sim.force_range, real.force_range);
    assert_eq!(sim.passes_range, real.passes_range);
    assert_eq!(sim.capabilities, real.capabilities);
    assert_eq!(sim.knife_compensation, real.knife_compensation);
    // Everything else is the imitated plotter's.
    let mut back = sim.clone();
    back.id = real.id.clone();
    back.name = real.name.clone();
    back.transport = real.transport.clone();
    assert_eq!(back, real);
}

#[test]
fn simulator_entries_follow_real_plotters_in_the_list() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "mine",
        "id = \"mine\"\nname = \"Mine\"\ninherits = \"silhouette-cameo-2\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    let list = s.plotters();
    let ids: Vec<&str> = list.iter().map(|p| p.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "brother-scanncut-svg",
            "cricut-design-space-svg",
            "file-output-gpgl-cameo2",
            // Sorted by name: "(HPGL with pen select)", "(HPGL)", "(HPGL, one ...)".
            "file-output-hpgl-pen-select",
            "file-output-hpgl",
            "file-output-hpgl-lines",
            // Sorted by name: "Jinka XL Pro 1351" before "Jinka XL Pro 721".
            "jinka-xl-pro-1351",
            "simulator:jinka-xl-pro-1351",
            "jinka-xl-pro-721",
            "simulator:jinka-xl-pro-721",
            "silhouette-cameo-1",
            "simulator:silhouette-cameo-1",
            "silhouette-cameo-2",
            "simulator:silhouette-cameo-2",
            "silhouette-cameo-3",
            "simulator:silhouette-cameo-3",
            "silhouette-cameo-4",
            "simulator:silhouette-cameo-4",
            "silhouette-cameo-4-plus",
            "simulator:silhouette-cameo-4-plus",
            "silhouette-cameo-4-pro",
            "simulator:silhouette-cameo-4-pro",
            "silhouette-cameo-5",
            "simulator:silhouette-cameo-5",
            "silhouette-cameo-5-alpha",
            "simulator:silhouette-cameo-5-alpha",
            "silhouette-cameo-5-alpha-plus",
            "simulator:silhouette-cameo-5-alpha-plus",
            "silhouette-cameo-pro-mk2",
            "simulator:silhouette-cameo-pro-mk2",
            "silhouette-portrait-1",
            "simulator:silhouette-portrait-1",
            "silhouette-portrait-3",
            "simulator:silhouette-portrait-3",
            "silhouette-portrait-4",
            "simulator:silhouette-portrait-4",
            "silhouette-studio-basic-dxf",
            "silhouette-studio-designer-svg",
            "skycut-makercraft",
            "simulator:skycut-makercraft",
            "uscutter-mh-mk2",
            "simulator:uscutter-mh-mk2",
            "vevor-eh-720ts",
            "simulator:vevor-eh-720ts",
            "vevor-sk-720t",
            "simulator:vevor-sk-720t",
            "mine",
            "simulator:mine",
        ]
    );
    let sim = list
        .iter()
        .find(|p| p.id == "simulator:silhouette-cameo-2")
        .unwrap();
    assert_eq!(sim.name, "Simulator (Silhouette Cameo 2)");
    assert!(sim.system && sim.simulator);
    assert!(
        list.iter()
            .filter(|p| !p.id.starts_with("simulator:"))
            .all(|p| !p.simulator)
    );
    // No entry for File Output, none for a simulator itself.
    assert!(s.plotter("simulator:file-output-gpgl-cameo2").is_err());
    assert!(s.plotter("simulator:simulator:silhouette-cameo-2").is_err());
    assert!(s.plotter("simulator:nope").is_err());
}

#[test]
fn a_simulator_is_never_saved() {
    let (d, mut s) = store();
    let sim = s.plotter("simulator:silhouette-cameo-2").unwrap();
    assert!(s.save_user_plotter(&sim, "silhouette-cameo-2").is_err());
    let mut p = sim.clone();
    p.id = "my-sim".into();
    p.name = "My sim".into();
    assert!(s.save_user_plotter(&p, "silhouette-cameo-2").is_err());
    assert!(!d.path().join("plotters").exists());
    assert!(
        s.delete_user_plotter("simulator:silhouette-cameo-2")
            .is_err()
    );
    assert!(
        s.set_plotter_notes("simulator:silhouette-cameo-2", "x")
            .is_err()
    );
}

#[test]
fn a_preset_file_cannot_claim_the_simulator_transport() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "fake",
        "id = \"fake\"\nname = \"Fake\"\ninherits = \"silhouette-cameo-2\"\ntransport = \"Simulator\"\n",
    );
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(s.plotter("fake").is_err());
}

#[test]
fn the_store_holds_plotters_only() {
    // Material presets of an older version are no longer read: the store
    // neither lists them, nor reports them.
    let d = tempdir().unwrap();
    let plain = ProfileStore::load(d.path()).unwrap().plotters();
    write(
        d.path(),
        "materials",
        "vinyl",
        "id = \"vinyl\"\nname = \"Vinyl\"\nspeed = 5\nforce = 8\n",
    );
    write(d.path(), "materials", "broken", "id = [");
    fs::write(
        d.path().join(PRESET_NOTES_FILE),
        "[materials]\nvinyl = \"old note\"\n",
    )
    .unwrap();
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(s.diagnostics().is_empty(), "{:?}", s.diagnostics());
    assert_eq!(s.plotters(), plain);
}

#[test]
fn no_built_in_id_starts_like_a_user_preset() {
    // "Save as user preset" makes ids that start with "user-"; a built-in
    // preset with such an id could hide one of them.
    for (id, _) in flatcraft_device::presets::PLOTTERS {
        assert!(!id.starts_with("user-"), "{id}");
    }
}

#[test]
fn a_0_1_0_no_mat_preset_loads_as_a_roll() {
    let d = tempdir().unwrap();
    write(
        d.path(),
        "plotters",
        "oldroll",
        "id = \"oldroll\"\nname = \"O\"\ninherits = \"silhouette-cameo-2\"\n\
         media = [{ id = \"r\", name = \"R\", kind = \"NoMat\", width_mm = 300.0, height_mm = 2000.0 }]\n",
    );
    let mut s = ProfileStore::load(d.path()).unwrap();
    let p = s.plotter("oldroll").unwrap();
    let m = p.media.iter().find(|m| m.id == "r").unwrap();
    assert_eq!(m.kind, MediaKind::Roll);
    assert!(m.is_roll());
    s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
    let text = fs::read_to_string(d.path().join("plotters/oldroll.toml")).unwrap();
    assert!(text.contains("\"Roll\""), "{text}");
    assert!(!text.contains("NoMat"), "{text}");
}

#[test]
fn a_roll_area_takes_the_job_width() {
    let (_d, s) = store();
    let p = s.plotter("silhouette-cameo-2").unwrap();
    let r = p.cutting_area_for("no-mat", Some(200.0)).unwrap();
    assert_eq!(r, Rect::new(5.0, 5.0, 195.0, 2995.0));
}

#[test]
fn a_roll_width_is_clamped_to_the_machine() {
    let (_d, s) = store();
    let p = s.plotter("silhouette-cameo-2").unwrap();
    let x1 = |w| p.cutting_area_for("no-mat", w).unwrap().x1;
    assert!((x1(Some(500.0)) - 299.8).abs() < 1e-9);
    assert!((x1(Some(2.0)) - (ROLL_MIN_WIDTH_MM - 5.0)).abs() < 1e-9);
    assert!((x1(None) - 299.8).abs() < 1e-9);
}

#[test]
fn a_mat_ignores_the_roll_width() {
    let (_d, s) = store();
    let p = s.plotter("silhouette-cameo-2").unwrap();
    assert_eq!(
        p.cutting_area_for("mat-12x12", Some(100.0)),
        p.cutting_area("mat-12x12")
    );
}

#[test]
fn holders_outside_one_or_two_are_refused_on_load() {
    let d = tempdir().unwrap();
    for (id, holders) in [("h0", 0), ("h2", 2), ("h3", 3)] {
        write(
            d.path(),
            "plotters",
            id,
            &format!(
                "id = \"{id}\"\nname = \"{id}\"\ninherits = \"silhouette-cameo-2\"\nholders = {holders}\n"
            ),
        );
    }
    let s = ProfileStore::load(d.path()).unwrap();
    assert_eq!(s.plotter("h2").unwrap().holders, 2);
    for id in ["h0", "h3"] {
        assert!(
            matches!(s.plotter(id), Err(ProfileError::Invalid { .. })),
            "{id}: {:?}",
            s.plotter(id)
        );
    }
    let mut p = s.plotter("silhouette-cameo-2").unwrap();
    p.holders = 3;
    let reason = p.validate_values().unwrap_err();
    assert!(reason.contains("tool holders"), "{reason}");
}

const HPGL_BODY: &str = r#"
id = "my-hpgl"
name = "My HPGL"
vendor = "Generic"
model = "HPGL"
protocol = { Hpgl = { variant = "PenSelect", speed = 20 } }
transport = { File = { extension = "plt" } }
units_per_mm = 40.0
scale_x = 1.0
scale_y = 1.0
knife_compensation = { Host = { offset_mm = 0.25, pivot_threshold_deg = 0.0 } }
ring_direction = "ccw"
blade_offset_mm = 0.25
speed_range = [1, 10]
force_range = [1, 33]
passes_range = [1, 20]
flatten_tolerance_mm = 0.01
media = [ { id = "roll", name = "Roll", kind = "Roll", width_mm = 1200.0, height_mm = 5000.0, calibrated = false, grid = { origin_x_mm = 0.0, origin_y_mm = 0.0, width_mm = 1200.0, height_mm = 5000.0 } } ]
[axis]
mirror_x = false
mirror_y = false
[capabilities]
track_enhancing = false
registration_marks = false
auto_blade = false
"#;

/// The error text of the HPGL preset `body` (it must be refused).
fn hpgl_refusal(body: &str) -> String {
    let d = tempdir().unwrap();
    write(d.path(), "plotters", "my-hpgl", body);
    let s = ProfileStore::load(d.path()).unwrap();
    match s.plotter("my-hpgl") {
        Ok(p) => panic!("refused nothing: {:?}", p.protocol),
        Err(e) => e.to_string(),
    }
}

#[test]
fn an_hpgl_user_preset_loads() {
    let d = tempdir().unwrap();
    write(d.path(), "plotters", "my-hpgl", HPGL_BODY);
    let s = ProfileStore::load(d.path()).unwrap();
    let p = s.plotter("my-hpgl").unwrap();
    assert_eq!(
        p.protocol,
        Protocol::Hpgl {
            variant: HpglVariant::PenSelect,
            speed: Some(20),
            swap_xy: false,
            pacing: HpglPacing::default(),
            vs_range: None,
        }
    );
    assert!(!p.is_send_only(), "a File preset is not send-only");
    assert_eq!(
        p.protocol.language(),
        Some(JobLanguage::Hpgl(HpglVariant::PenSelect))
    );
    assert_eq!(p.units_per_mm, HPGL_UNITS_PER_MM);
}

#[test]
fn protocol_language_names_the_job_language() {
    let gpgl = Protocol::Gpgl {
        dialect: GpglDialect::Cameo4Plus,
    };
    assert_eq!(
        gpgl.language(),
        Some(JobLanguage::Gpgl(GpglDialect::Cameo4Plus))
    );
    let export = Protocol::Export {
        format: flatcraft_device::profile::ExportFile::Svg,
        flavour: flatcraft_device::profile::ExportFlavour::Outlines,
    };
    assert_eq!(export.language(), None);
    assert_eq!(HPGL_SPEED_RANGE, [1, 1000]);
}

#[test]
fn hpgl_preset_with_usb_is_refused() {
    let body = HPGL_BODY.replace(
        "transport = { File = { extension = \"plt\" } }",
        "transport = { Usb = { vid = 0x0b75, pid = 0x0302 } }",
    );
    let e = hpgl_refusal(&body);
    assert!(e.contains(HPGL_USB_IDS_ONLY), "{e}");
    assert!(e.contains("HPGL") && e.contains("File"), "{e}");
}

/// `HPGL_BODY` over USB to `vid:pid`, without a speed (a USB speed needs a
/// `vs_range`, checked in `hpgl_usb_values_are_checked`).
fn hpgl_usb_body(vid: u16, pid: u16) -> String {
    HPGL_BODY
        .replace(
            "transport = { File = { extension = \"plt\" } }",
            &format!("transport = {{ Usb = {{ vid = 0x{vid:04x}, pid = 0x{pid:04x} }} }}"),
        )
        .replace(", speed = 20", "")
}

#[test]
fn a_part5_hpgl_preset_loads_with_the_new_defaults() {
    let d = tempdir().unwrap();
    write(d.path(), "plotters", "my-hpgl", HPGL_BODY);
    let s = ProfileStore::load(d.path()).unwrap();
    let p = s.plotter("my-hpgl").unwrap();
    assert_eq!(
        p.protocol,
        Protocol::Hpgl {
            variant: HpglVariant::PenSelect,
            speed: Some(20),
            swap_xy: false,
            pacing: HpglPacing {
                max_write: 64,
                pause_ms: 0
            },
            vs_range: None,
        }
    );
    assert!(HpglPacing::default().is_default());
    assert!(
        !HpglPacing {
            max_write: 16,
            pause_ms: 10
        }
        .is_default()
    );
    let back = toml::to_string(&p).unwrap();
    for key in ["swap_xy", "pacing", "vs_range"] {
        assert!(!back.contains(key), "{key} in {back}");
    }
    assert!(back.contains("PenSelect"), "{back}");
}

#[test]
fn the_usb_refusal_names_every_known_hpgl_id() {
    // The text is written by hand: it must keep up with the list of ids.
    for (vid, pid) in flatcraft_device::link::HPGL_PRINTER_IDS {
        let id = format!("{vid:04x}:{pid:04x}");
        assert!(HPGL_USB_IDS_ONLY.contains(&id), "{id}: {HPGL_USB_IDS_ONLY}");
    }
}

#[test]
fn hpgl_over_usb_only_to_the_known_ids() {
    assert_eq!(
        flatcraft_device::link::HPGL_PRINTER_IDS,
        [(0x0483, 0x5750), (0x7447, 0x5419)]
    );
    for (vid, pid) in [(0x0483, 0x5750), (0x7447, 0x5419)] {
        let d = tempdir().unwrap();
        write(d.path(), "plotters", "my-hpgl", &hpgl_usb_body(vid, pid));
        let s = ProfileStore::load(d.path()).unwrap();
        let p = s
            .plotter("my-hpgl")
            .unwrap_or_else(|e| panic!("{vid:04x}:{pid:04x}: {e}"));
        assert!(p.is_send_only(), "{vid:04x}:{pid:04x}");
    }
    for (vid, pid) in [(0x0b75, 0x0302), (0x0483, 0x5740)] {
        let e = hpgl_refusal(&hpgl_usb_body(vid, pid));
        assert!(e.contains("0483:5750"), "{vid:04x}:{pid:04x}: {e}");
    }
    // A GPGL USB preset is not send-only.
    let (_d, s) = store();
    assert!(!s.plotter("silhouette-cameo-2").unwrap().is_send_only());
}

#[test]
fn hpgl_usb_values_are_checked() {
    let usb = hpgl_usb_body(0x0483, 0x5750);
    let with = |protocol: &str| {
        usb.replace(
            "protocol = { Hpgl = { variant = \"PenSelect\" } }",
            &format!("protocol = {{ Hpgl = {{ {protocol} }} }}"),
        )
    };
    let loads = |body: &str| {
        let d = tempdir().unwrap();
        write(d.path(), "plotters", "my-hpgl", body);
        let s = ProfileStore::load(d.path()).unwrap();
        s.plotter("my-hpgl")
            .unwrap_or_else(|e| panic!("{body}: {e}"))
    };
    for max_write in [0, 4097] {
        let e = hpgl_refusal(&with(&format!(
            "variant = \"PenSelect\", pacing = {{ max_write = {max_write}, pause_ms = 0 }}"
        )));
        assert!(e.contains("1 to 4096"), "{max_write}: {e}");
    }
    let e = hpgl_refusal(&with(
        "variant = \"PenSelect\", pacing = { max_write = 16, pause_ms = 1001 }",
    ));
    assert!(e.contains("0 to 1000"), "{e}");
    let p = loads(&with(
        "variant = \"LinePerCommandCrLf\", pacing = { max_write = 16, pause_ms = 10 }",
    ));
    assert!(matches!(
        p.protocol,
        Protocol::Hpgl {
            pacing: HpglPacing {
                max_write: 16,
                pause_ms: 10
            },
            ..
        }
    ));
    // A speed over USB needs the range the cutter takes.
    let e = hpgl_refusal(&with("variant = \"PenSelect\", speed = 20"));
    assert!(e.contains("speed"), "{e}");
    let p = loads(&with(
        "variant = \"PenSelect\", speed = 20, vs_range = [20, 400]",
    ));
    assert!(matches!(
        p.protocol,
        Protocol::Hpgl {
            speed: Some(20),
            vs_range: Some([20, 400]),
            ..
        }
    ));
    let e = hpgl_refusal(&with(
        "variant = \"PenSelect\", speed = 500, vs_range = [20, 400]",
    ));
    assert!(e.contains("20 to 400"), "{e}");
    // A range must lie in 1 to 1000, low end first.
    for range in ["[0, 400]", "[20, 1001]", "[400, 20]"] {
        let e = hpgl_refusal(&with(&format!(
            "variant = \"PenSelect\", vs_range = {range}"
        )));
        assert!(e.contains("vs_range"), "{range}: {e}");
    }
    // The Jinka form takes its speed from the panel only, on any transport.
    let e = hpgl_refusal(&with(
        "variant = \"JinkaPage\", speed = 20, vs_range = [20, 400]",
    ));
    assert!(e.contains("Jinka form"), "{e}");
    let e = hpgl_refusal(&HPGL_BODY.replace("\"PenSelect\"", "\"JinkaPage\""));
    assert!(e.contains("Jinka form"), "{e}");
    loads(&with("variant = \"JinkaPage\", swap_xy = true"));
}

#[test]
fn hpgl_variants_have_labels() {
    let labels: Vec<&str> = HpglVariant::ALL.iter().map(|v| v.label()).collect();
    assert_eq!(
        labels,
        [
            "Plain",
            "With pen select",
            "One command per line",
            "Jinka form (ends with PG)",
            "One command per line, CR LF",
            "One command per line, Vevor end",
        ]
    );
}

#[test]
fn hpgl_preset_rules_are_checked() {
    let units = hpgl_refusal(&HPGL_BODY.replace("units_per_mm = 40.0", "units_per_mm = 20.0"));
    assert!(units.contains("40"), "{units}");
    let firmware = hpgl_refusal(&HPGL_BODY.replace(
        "knife_compensation = { Host = { offset_mm = 0.25, pivot_threshold_deg = 0.0 } }",
        "knife_compensation = { Firmware = { fc = 18 } }",
    ));
    assert!(firmware.contains("host"), "{firmware}");
    for speed in ["speed = 0", "speed = 1001"] {
        let e = hpgl_refusal(&HPGL_BODY.replace("speed = 20", speed));
        assert!(e.contains("1 to 1000"), "{speed}: {e}");
    }
    let missing = hpgl_refusal(&HPGL_BODY.replace("units_per_mm = 40.0\n", ""));
    assert!(missing.contains("units_per_mm"), "{missing}");
    assert!(missing.contains("HPGL"), "{missing}");
}

#[test]
fn a_preset_with_an_unknown_protocol_is_skipped_with_a_diagnostic() {
    let d = tempdir().unwrap();
    let body = HPGL_BODY
        .replace("id = \"my-hpgl\"", "id = \"my-hpgl2\"")
        .replace("{ Hpgl = {", "{ Hpgl2 = {");
    assert!(body.contains("Hpgl2"), "{body}");
    write(d.path(), "plotters", "my-hpgl2", &body);
    write(d.path(), "plotters", "my-hpgl", HPGL_BODY);
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(s.plotter("my-hpgl").is_ok(), "the other presets still load");
    assert!(s.plotter("silhouette-cameo-2").is_ok());
    assert!(s.plotter("my-hpgl2").is_err());
    let diags = s.diagnostics();
    assert_eq!(diags.len(), 1, "{diags:?}");
    assert!(diags[0].path.ends_with("my-hpgl2.toml"), "{diags:?}");
    assert_eq!(diags[0].id.as_deref(), Some("my-hpgl2"));
    assert!(diags[0].reason.contains("Hpgl2"), "{}", diags[0].reason);
}

#[test]
fn hpgl_speed_bounds_load() {
    for speed in ["speed = 1", "speed = 1000"] {
        let d = tempdir().unwrap();
        write(
            d.path(),
            "plotters",
            "my-hpgl",
            &HPGL_BODY.replace("speed = 20", speed),
        );
        let s = ProfileStore::load(d.path()).unwrap();
        assert!(s.plotter("my-hpgl").is_ok(), "{speed}");
    }
}

#[test]
fn presets_of_0_1_0_and_0_2_0_still_load() {
    let d = tempdir().unwrap();
    // As 0.1.0 wrote a user preset.
    write(
        d.path(),
        "plotters",
        "mine",
        "id = \"mine\"\nname = \"Mine\"\ninherits = \"file-output-gpgl-cameo2\"\n",
    );
    // As 0.2.0 wrote one (with notes and holders).
    write(
        d.path(),
        "plotters",
        "mine-two",
        "id = \"mine-two\"\nname = \"Mine two\"\ninherits = \"file-output-gpgl-cameo2\"\nnotes = \"x\"\nholders = 1\n",
    );
    // User presets that carry their own `protocol`, in every form 0.1.0 (Cameo12, Cameo3Plus,
    // Export Svg and Dxf) and 0.2.0 (also Cameo4Plus) wrote. The load-time protocol check
    // must take each of them.
    let own = [
        (
            "own-c12",
            "file-output-gpgl-cameo2",
            "{ Gpgl = { dialect = \"Cameo12\" } }",
            Protocol::Gpgl {
                dialect: GpglDialect::Cameo12,
            },
        ),
        (
            "own-c3",
            "file-output-gpgl-cameo2",
            "{ Gpgl = { dialect = \"Cameo3Plus\" } }",
            Protocol::Gpgl {
                dialect: GpglDialect::Cameo3Plus,
            },
        ),
        (
            "own-c4",
            "file-output-gpgl-cameo2",
            "{ Gpgl = { dialect = \"Cameo4Plus\" } }",
            Protocol::Gpgl {
                dialect: GpglDialect::Cameo4Plus,
            },
        ),
        (
            "own-svg",
            "silhouette-studio-designer-svg",
            "{ Export = { format = \"Svg\", flavour = \"Outlines\" } }",
            Protocol::Export {
                format: ExportFile::Svg,
                flavour: ExportFlavour::Outlines,
            },
        ),
        (
            "own-svg-filled",
            "cricut-design-space-svg",
            "{ Export = { format = \"Svg\", flavour = \"FilledShapes\" } }",
            Protocol::Export {
                format: ExportFile::Svg,
                flavour: ExportFlavour::FilledShapes,
            },
        ),
        (
            "own-dxf",
            "silhouette-studio-basic-dxf",
            "{ Export = { format = \"Dxf\", flavour = \"Outlines\" } }",
            Protocol::Export {
                format: ExportFile::Dxf,
                flavour: ExportFlavour::Outlines,
            },
        ),
    ];
    for (id, parent, protocol, _) in &own {
        write(
            d.path(),
            "plotters",
            id,
            &format!(
                "id = \"{id}\"\nname = \"{id}\"\ninherits = \"{parent}\"\nprotocol = {protocol}\n"
            ),
        );
    }
    let s = ProfileStore::load(d.path()).unwrap();
    assert!(s.diagnostics().is_empty(), "{:?}", s.diagnostics());
    for id in ["mine", "mine-two"] {
        let p = s.plotter(id).unwrap();
        assert_eq!(
            p.protocol,
            Protocol::Gpgl {
                dialect: GpglDialect::Cameo12
            },
            "{id}"
        );
    }
    for (id, _, _, want) in own {
        assert_eq!(s.plotter(id).unwrap().protocol, want, "{id}");
    }
}

/// A whole preset without a parent, as 0.1.0 and 0.3.0 wrote it. `extra`
/// holds what came after 0.1.0.
fn whole_preset(id: &str, roll: &str, extra: &str) -> String {
    format!(
        r#"id = "{id}"
name = "Old"
vendor = "Silhouette"
model = "Cameo 2"
protocol = {{ Gpgl = {{ dialect = "Cameo12" }} }}
transport = {{ Usb = {{ vid = 0x0b4d, pid = 0x112b }} }}
units_per_mm = 20.0
scale_x = 1.0
scale_y = 1.0
knife_compensation = {{ Host = {{ offset_mm = 0.3, pivot_threshold_deg = 0.0 }} }}
ring_direction = "ccw"
blade_offset_mm = 0.3
speed_range = [1, 10]
force_range = [1, 33]
passes_range = [1, 20]
flatten_tolerance_mm = 0.01
media = [{{ id = "no-mat", name = "Roll", kind = "{roll}", width_mm = 304.8, height_mm = 3000.0 }}]
{extra}
[axis]
mirror_x = false
mirror_y = false
[capabilities]
track_enhancing = true
registration_marks = false
auto_blade = false
"#
    )
}

#[test]
fn a_profile_without_the_fields_loads() {
    let d = tempdir().unwrap();
    let v1 = whole_preset("v1", "NoMat", "");
    let v3 = whole_preset("v3", "Roll", "holders = 1\nnotes = \"Squeaks.\"");
    write(d.path(), "plotters", "v1", &v1);
    write(d.path(), "plotters", "v3", &v3);
    let s = ProfileStore::load(d.path()).unwrap();
    let mut bad = Vec::new();
    for id in ["v1", "v3"] {
        match s.plotter(id) {
            Ok(p) => {
                let got = (p.corner_speed, p.detail_offset_mm, p.limit_offset_mm());
                if got != (false, None, 0.3) {
                    bad.push(format!("{id}: {got:?}"));
                }
            }
            Err(e) => bad.push(format!("{id}: {e}")),
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A saved copy holds only what differs from its parent, so a copy from
/// before corner speed takes the switch of the shipped preset.
#[test]
fn a_saved_copy_takes_the_switch_of_its_preset() {
    use NoCornerSpeed::FirmwareKnife;
    const HOST: &str = "[knife_compensation.Host]\noffset_mm = 0.3\npivot_threshold_deg = 0.0\n";
    const FIRMWARE: &str = "[knife_compensation.Firmware]\nfc = 20\n";
    const CAMEO: &str = "silhouette-cameo-2";
    const VS: &str = "[protocol.Hpgl]\nvariant = \"Plain\"\nspeed = 20\n";
    const VEVOR_VS: &str = "[protocol.Hpgl]\nvariant = \"LinePerCommandPadded\"\nspeed = 50\nswap_xy = true\nvs_range = [20, 400]\n";
    let v3 = |rest: &str| format!("notes = \"Squeaks.\"\nholders = 1\n{rest}");
    // id, parent, the rest of the file, the switch, why it cannot apply
    let cases = [
        ("v1-host", CAMEO, HOST.to_string(), true, None),
        (
            "v1-firmware",
            CAMEO,
            FIRMWARE.to_string(),
            true,
            Some(FirmwareKnife),
        ),
        ("v3-host", CAMEO, v3(HOST), true, None),
        (
            "v3-firmware",
            CAMEO,
            v3(FIRMWARE),
            true,
            Some(FirmwareKnife),
        ),
        ("v3-untouched", CAMEO, v3(""), true, Some(FirmwareKnife)),
        (
            "copy-of-v1-host",
            "v1-host",
            "scale_x = 1.01\n".into(),
            true,
            None,
        ),
        (
            "copy-of-v3-firmware",
            "v3-firmware",
            HOST.to_string(),
            true,
            None,
        ),
        ("hpgl", "file-output-hpgl", VS.to_string(), true, None),
        ("vevor", "vevor-eh-720ts", VEVOR_VS.to_string(), false, None),
        ("copy-of-vevor", "vevor", String::new(), false, None),
        (
            "switched-off",
            CAMEO,
            format!("corner_speed = false\n{HOST}"),
            false,
            None,
        ),
        (
            "copy-of-switched-off",
            "switched-off",
            String::new(),
            false,
            None,
        ),
    ];
    let d = tempdir().unwrap();
    for (id, parent, rest, _, _) in &cases {
        let text = format!("id = \"{id}\"\nname = \"{id}\"\ninherits = \"{parent}\"\n{rest}");
        write(d.path(), "plotters", id, &text);
    }
    let s = ProfileStore::load(d.path()).unwrap();
    let mut bad = Vec::new();
    for (id, _, _, on, why) in &cases {
        match s.plotter(id) {
            Ok(p) => {
                let got = (p.corner_speed, p.corner_speed_why());
                if got != (*on, *why) {
                    bad.push(format!("{id}: {got:?}, not {:?}", (on, why)));
                }
            }
            Err(e) => bad.push(format!("{id}: {e}")),
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Every shipped preset is in one of the two lists, so a new one has to
/// decide.
#[test]
fn presets_slow_down_where_a_speed_is_sent() {
    const ON: &[&str] = &[
        "silhouette-cameo-1",
        "silhouette-cameo-2",
        "silhouette-cameo-3",
        "silhouette-cameo-4",
        "silhouette-cameo-4-plus",
        "silhouette-cameo-4-pro",
        "silhouette-cameo-5",
        "silhouette-cameo-5-alpha",
        "silhouette-cameo-5-alpha-plus",
        "silhouette-cameo-pro-mk2",
        "silhouette-portrait-1",
        "silhouette-portrait-3",
        "silhouette-portrait-4",
        // These two inherit from the Cameo 2.
        "file-output-gpgl-cameo2",
        "test-machine",
        // HPGL forms with `VS`.
        "file-output-hpgl",
        "file-output-hpgl-lines",
        "file-output-hpgl-pen-select",
        "skycut-makercraft",
        "uscutter-mh-mk2",
        "vevor-sk-720t",
    ];
    const OFF: &[&str] = &[
        // It writes each speed it gets to its panel setting.
        "vevor-eh-720ts",
        // The Jinka page form has no `VS`.
        "jinka-xl-pro-1351",
        "jinka-xl-pro-721",
        // Files for other programs.
        "brother-scanncut-svg",
        "cricut-design-space-svg",
        "silhouette-studio-basic-dxf",
        "silhouette-studio-designer-svg",
    ];
    let s = ProfileStore::system();
    let mut bad = Vec::new();
    for (id, _) in flatcraft_device::presets::PLOTTERS {
        let is = s.plotter(id).unwrap().corner_speed;
        let want = match (ON.contains(id), OFF.contains(id)) {
            (true, false) => Some(true),
            (false, true) => Some(false),
            _ => None,
        };
        if Some(is) != want {
            bad.push(format!("{id}: {is}, listed as {want:?}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(
        ON.len() + OFF.len(),
        flatcraft_device::presets::PLOTTERS.len()
    );
}

#[test]
fn the_reason_fits_the_machine() {
    use NoCornerSpeed::*;
    let s = ProfileStore::system();
    let host = KnifeCompensation::Host {
        offset_mm: 0.25,
        pivot_threshold_deg: 0.0,
    };
    let firmware = KnifeCompensation::Firmware { fc: 18 };
    let none = KnifeCompensation::None;
    let cases = [
        ("silhouette-cameo-2", firmware, None, Some(FirmwareKnife)),
        ("silhouette-cameo-2", none, None, Some(NoKnifeCompensation)),
        ("silhouette-cameo-2", host, None, None),
        ("file-output-hpgl", host, None, Some(NoSpeedSent)),
        ("file-output-hpgl", host, Some(20), None),
        (
            "file-output-hpgl",
            none,
            Some(20),
            Some(NoKnifeCompensation),
        ),
        ("vevor-eh-720ts", host, None, Some(NoSpeedSent)),
        ("skycut-makercraft", host, None, Some(UnknownSpeedUnit)),
        ("uscutter-mh-mk2", host, None, Some(UnknownSpeedUnit)),
        ("vevor-sk-720t", host, None, Some(UnknownSpeedUnit)),
        // Host alone would not help.
        ("skycut-makercraft", none, None, Some(UnknownSpeedUnit)),
        // The switch is off there, but it can be used.
        ("vevor-eh-720ts", host, Some(50), None),
        ("jinka-xl-pro-721", host, None, Some(FixedSpeedForm)),
        // Host would not help either.
        ("jinka-xl-pro-721", none, None, Some(FixedSpeedForm)),
        ("cricut-design-space-svg", none, None, Some(Export)),
        ("cricut-design-space-svg", host, None, Some(Export)),
    ];
    let mut bad = Vec::new();
    for (id, knife, vs, want) in cases {
        let mut p = s.plotter(id).unwrap();
        p.knife_compensation = knife;
        if let Protocol::Hpgl { speed, .. } = &mut p.protocol {
            *speed = vs;
        }
        for on in [false, true] {
            p.corner_speed = on;
            let got = p.corner_speed_why();
            if got != want {
                bad.push(format!("{id} {knife:?} {vs:?} {on}: {got:?}, not {want:?}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn the_switch_survives_a_change_of_compensation() {
    let host = KnifeCompensation::Host {
        offset_mm: 0.3,
        pivot_threshold_deg: 0.0,
    };
    let mut bad = Vec::new();
    // The Cameo 2 has the switch on, "plain" has it off.
    for parent in ["silhouette-cameo-2", "plain"] {
        for choice in [false, true] {
            let d = tempdir().unwrap();
            let plain = whole_preset("plain", "Roll", "");
            write(d.path(), "plotters", "plain", &plain);
            let mut s = ProfileStore::load(d.path()).unwrap();
            let mut p = s.plotter(parent).unwrap();
            let own = p.corner_speed != choice;
            p.id = "mine".into();
            p.corner_speed = choice;
            for knife in [KnifeCompensation::Firmware { fc: 18 }, host] {
                p.knife_compensation = knife;
                s.save_user_plotter(&p, parent).unwrap();
                s = ProfileStore::load(d.path()).unwrap();
                p = s.plotter("mine").unwrap();
                if (p.corner_speed, p.knife_compensation) != (choice, knife) {
                    bad.push(format!("{parent} {choice} {knife:?}: {}", p.corner_speed));
                }
                // The file has the key only where the copy differs.
                let text = fs::read_to_string(d.path().join("plotters/mine.toml")).unwrap();
                let listed = s
                    .modified_plotter_fields("mine")
                    .contains(&"corner_speed".to_string());
                if (text.contains("corner_speed"), listed) != (own, own) {
                    bad.push(format!("{parent} {choice} {knife:?}: {listed}, {text}"));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn a_bad_detail_offset_is_refused() {
    use flatcraft_core::limits::MAX_HOST_OFFSET_MM;
    let mut bad = Vec::new();
    for id in ["silhouette-cameo-2", "cricut-design-space-svg"] {
        for mm in [-0.1, f64::NAN, f64::INFINITY, MAX_HOST_OFFSET_MM + 0.1] {
            let (d, mut s) = store();
            let mut p = s.plotter(id).unwrap();
            p.id = "mine".into();
            p.detail_offset_mm = Some(mm);
            match s.save_user_plotter(&p, id) {
                Err(e) if e.to_string().contains("detail offset") => {}
                other => bad.push(format!("save {id} {mm}: {other:?}")),
            }
            let text = format!(
                "id = \"mine\"\nname = \"M\"\ninherits = \"{id}\"\ndetail_offset_mm = {}\n",
                format!("{mm:?}").to_lowercase()
            );
            write(d.path(), "plotters", "mine", &text);
            match ProfileStore::load(d.path()).unwrap().plotter("mine") {
                Err(e) if e.to_string().contains("detail offset") => {}
                other => bad.push(format!("load {id} {mm}: {:?}", other.map(|p| p.id))),
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
    for mm in [0.0, 0.25, MAX_HOST_OFFSET_MM] {
        let (d, mut s) = store();
        let mut p = s.plotter("silhouette-cameo-2").unwrap();
        p.id = "mine".into();
        p.detail_offset_mm = Some(mm);
        s.save_user_plotter(&p, "silhouette-cameo-2").unwrap();
        let s = ProfileStore::load(d.path()).unwrap();
        assert_eq!(s.plotter("mine").unwrap().detail_offset_mm, Some(mm));
    }
}

#[test]
fn the_limits_count_from_the_detail_offset() {
    let mut p = ProfileStore::system()
        .plotter("silhouette-cameo-2")
        .unwrap();
    let mut bad = Vec::new();
    for (blade, detail, want) in [
        (0.45, None, 0.45),
        (0.45, Some(0.25), 0.25),
        // A tool without an offset has none for details either.
        (0.0, None, 0.0),
        (0.0, Some(0.25), 0.0),
    ] {
        p.blade_offset_mm = blade;
        p.detail_offset_mm = detail;
        let got = p.limit_offset_mm();
        if got != want {
            bad.push(format!("{blade} {detail:?}: {got}, not {want}"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
