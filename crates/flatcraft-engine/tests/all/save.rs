//! Saves run their slow write without the session lock, one at a time.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use flatcraft_core::document::ObjectId;
use flatcraft_device::ProfileStore;
use flatcraft_engine::commands::project::{SaveParams, begin_save, finish_save, save_unlocked};
use flatcraft_engine::job::JobInput;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, SaveWriteHook, Session};
use serde_json::{Value, json};

fn session(dir: &Path) -> Session {
    let profiles = ProfileStore::load(dir).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(dir.join("output")))
        .save(dir)
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, dir.to_path_buf())
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><rect x="10" y="10" width="20" height="20"/></svg>"#;

fn import(s: &mut Session) -> u64 {
    run(
        s,
        "object.import_svg",
        json!({ "svg": SQUARE, "name": "square" }),
    )["id"]
        .as_u64()
        .unwrap()
}

fn center_x(path: &Path, id: u64) -> f64 {
    let doc = flatcraft_core::project::load(path).unwrap();
    doc.get(ObjectId(id)).unwrap().transform.center_mm.x
}

/// The write step of every save stops in the hook: it says which file it
/// writes on `entered` and waits for `go` (true: it panics).
struct Hook {
    entered: Receiver<PathBuf>,
    go: Sender<bool>,
}

fn hook(s: &mut Session) -> Hook {
    let (entered_tx, entered) = channel();
    let (go, go_rx) = channel::<bool>();
    let entered_tx = Mutex::new(entered_tx);
    let go_rx = Mutex::new(go_rx);
    s.save_write_hook = Some(SaveWriteHook(Arc::new(move |p: &Path| {
        entered_tx.lock().unwrap().send(p.to_path_buf()).unwrap();
        if go_rx.lock().unwrap().recv().unwrap() {
            panic!("test: the write step panics");
        }
    })));
    Hook { entered, go }
}

fn save_in_thread(
    shared: &Arc<Mutex<Session>>,
    params: Value,
) -> std::thread::JoinHandle<Result<Value, String>> {
    let shared = Arc::clone(shared);
    std::thread::spawn(move || {
        save_unlocked(&shared, params, Origin::User).map_err(|e| e.to_string())
    })
}

/// `p` with its folder resolved, as the save writes it.
fn real(p: &Path) -> PathBuf {
    p.parent()
        .unwrap()
        .canonicalize()
        .unwrap()
        .join(p.file_name().unwrap())
}

/// The second save waits for the first: the first holds the save gate
/// while it writes (checked without waiting, so this part cannot pass by
/// luck), and nothing of the second reaches the write step meanwhile. The
/// second part can only fail, never flake: a broken wait shows up as an
/// early entry within the 200 ms.
fn assert_waits(h: &Hook, shared: &Arc<Mutex<Session>>) {
    let gate = shared.lock().unwrap().save_gate();
    assert!(gate.try_lock().is_err(), "the first save holds the gate");
    assert!(
        h.entered.recv_timeout(Duration::from_millis(200)).is_err(),
        "the second save waits"
    );
}

#[test]
fn a_nudge_back_during_the_write_keeps_the_document_dirty() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("p.flatcraft");
    let mut s = session(dir.path());
    let id = import(&mut s);
    run(&mut s, "project.save", json!({ "path": path }));
    assert!(!s.doc().dirty);
    let nudge = |s: &mut Session, dx: f64| {
        run(
            s,
            "object.move",
            json!({ "ids": [id], "dx_mm": dx, "dy_mm": 0.0, "coalesce_key": "keys" }),
        );
    };
    nudge(&mut s, 5.0);
    let params: SaveParams = serde_json::from_value(json!({})).unwrap();
    let job = begin_save(&mut s, params, Origin::User).unwrap();
    // Without the lock: the nudge goes back where the burst started.
    nudge(&mut s, -5.0);
    let written = job.write();
    finish_save(&mut s, job, written).unwrap();
    assert!(s.doc().dirty, "the file holds the nudged state");
    let now = s.doc().document.get(ObjectId(id)).unwrap().transform;
    assert!((center_x(&path, id) - now.center_mm.x - 5.0).abs() < 1e-6);
}

#[test]
fn two_saves_of_one_document_end_with_the_newer_one_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("p.flatcraft");
    let mut s = session(dir.path());
    let id = import(&mut s);
    let h = hook(&mut s);
    let shared = Arc::new(Mutex::new(s));
    let a = save_in_thread(&shared, json!({ "path": path }));
    assert_eq!(h.entered.recv().unwrap(), real(&path));
    // The first save writes without the lock: commands go on.
    run(
        &mut shared.lock().unwrap(),
        "object.move",
        json!({ "ids": [id], "dx_mm": 20.0, "dy_mm": 0.0 }),
    );
    let b = save_in_thread(&shared, json!({ "path": path }));
    assert_waits(&h, &shared);
    assert!(shared.try_lock().is_ok(), "the waiting save holds no lock");
    h.go.send(false).unwrap();
    assert_eq!(h.entered.recv().unwrap(), real(&path));
    h.go.send(false).unwrap();
    a.join().unwrap().unwrap();
    b.join().unwrap().unwrap();
    let s = shared.lock().unwrap();
    let now = s.doc().document.get(ObjectId(id)).unwrap().transform;
    assert!((center_x(&path, id) - now.center_mm.x).abs() < 1e-6);
    assert!(!s.doc().dirty);
}

#[test]
fn save_as_to_two_paths_ends_with_the_last_one() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let one = out.path().join("one.flatcraft");
    let two = out.path().join("two.flatcraft");
    let mut s = session(dir.path());
    import(&mut s);
    let h = hook(&mut s);
    let shared = Arc::new(Mutex::new(s));
    let a = save_in_thread(&shared, json!({ "path": one }));
    assert_eq!(h.entered.recv().unwrap(), real(&one));
    let b = save_in_thread(&shared, json!({ "path": two }));
    assert_waits(&h, &shared);
    h.go.send(false).unwrap();
    assert_eq!(h.entered.recv().unwrap(), real(&two));
    h.go.send(false).unwrap();
    a.join().unwrap().unwrap();
    b.join().unwrap().unwrap();
    let s = shared.lock().unwrap();
    assert_eq!(s.doc().path.as_deref(), Some(two.as_path()));
    assert!(two.exists() && one.exists());
    assert!(!s.doc().dirty);
}

#[test]
fn a_failed_save_does_not_undo_the_relink_of_another() {
    let dir = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let art = base.path().join("art");
    std::fs::create_dir_all(&art).unwrap();
    let file = art.join("a.svg");
    std::fs::write(&file, SQUARE).unwrap();
    for d in ["one", "two/deeper"] {
        std::fs::create_dir_all(base.path().join(d)).unwrap();
    }
    let p1 = base.path().join("one/p.flatcraft");
    let p2 = base.path().join("two/deeper/p.flatcraft");
    let mut s = session(dir.path());
    let id = run(&mut s, "object.import", json!({ "path": file }))["id"]
        .as_u64()
        .unwrap();
    let h = hook(&mut s);
    let shared = Arc::new(Mutex::new(s));
    let a = save_in_thread(&shared, json!({ "path": p1 }));
    assert_eq!(h.entered.recv().unwrap(), real(&p1));
    let b = save_in_thread(&shared, json!({ "path": p2 }));
    assert_waits(&h, &shared);
    // The first save panics in its write step: a plain error.
    h.go.send(true).unwrap();
    assert_eq!(h.entered.recv().unwrap(), real(&p2));
    h.go.send(false).unwrap();
    let e = a.join().unwrap().unwrap_err();
    assert!(e.contains("internal error"), "{e}");
    b.join().unwrap().unwrap();
    let s = shared.lock().unwrap();
    let link = s
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .link
        .clone()
        .unwrap();
    let want = Some(PathBuf::from("../../art/a.svg"));
    assert_eq!(link.relative, want, "the second save's relink stays");
    let saved = flatcraft_core::project::load(&p2).unwrap();
    assert_eq!(
        saved
            .get(ObjectId(id))
            .unwrap()
            .link
            .as_ref()
            .unwrap()
            .relative,
        want
    );
    assert_eq!(s.doc().path.as_deref(), Some(p2.as_path()));
    assert!(!s.doc().dirty);
}

#[test]
fn a_panic_in_the_write_step_is_a_plain_error() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("p.flatcraft");
    let mut s = session(dir.path());
    import(&mut s);
    let h = hook(&mut s);
    h.go.send(true).unwrap();
    let shared = Mutex::new(s);
    let e = save_unlocked(&shared, json!({ "path": path }), Origin::User).unwrap_err();
    assert!(e.to_string().contains("internal error"), "{e}");
    let s = shared.lock().unwrap();
    assert!(s.doc().dirty, "not saved");
    assert!(s.doc().path.is_none());
    assert!(!path.exists());
}

#[test]
fn the_registry_save_refuses_while_another_save_writes() {
    let dir = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    import(&mut s);
    let gate = s.save_gate();
    let _busy = gate.lock().unwrap();
    let e = s
        .execute(
            "project.save",
            json!({ "path": out.path().join("p.flatcraft") }),
            Origin::User,
        )
        .unwrap_err();
    assert!(e.to_string().contains("another save"), "{e}");
}

/// A design split by colour, saved and opened again: the same objects in
/// the same steps, and a part has nothing left to split.
#[test]
fn a_split_project_reopens_the_same() {
    const FLOWER: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M10 10h30v30h-30Z" fill="#FFFF00"/><path d="M15 15h20v20h-20Z" fill="#FF0000"/><circle cx="60" cy="25" r="10" fill="#0000FF"/></svg>"##;
    let dir = tempfile::tempdir().unwrap();
    let mut s = session(dir.path());
    let import = json!({ "svg": FLOWER, "name": "flower" });
    let id = run(&mut s, "object.import_svg", import)["id"].clone();
    run(&mut s, "object.split_by_colour", json!({ "ids": [id] }));
    let path = dir.path().join("flower.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let archive = flatcraft_core::project::Archive::read(&path).unwrap();
    assert_eq!(archive.project["format_version"], 1);

    let mut again = session(dir.path());
    let r = run(&mut again, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]));
    let (was, is) = (&s.doc().document, &again.doc().document);
    let steps: Vec<_> = is
        .job
        .steps
        .iter()
        .map(|s| (s.name.as_str(), s.material_colour))
        .collect();
    assert_eq!(
        steps,
        [
            ("Yellow", Some([0xFF, 0xFF, 0x00])),
            ("Red", Some([0xFF, 0x00, 0x00])),
            ("Blue", Some([0x00, 0x00, 0xFF])),
        ]
    );
    assert_eq!(is.job, was.job);
    assert_eq!(is.objects.len(), 3);
    for (a, b) in is.objects.iter().zip(&was.objects) {
        assert_eq!((a.id, &a.name, a.step), (b.id, &b.name, b.step));
        assert_eq!(a.geometry, b.geometry, "{}", a.name);
        assert_eq!(a.transform, b.transform, "{}", a.name);
    }
    let part = is.objects[0].id.0;
    match again.execute(
        "object.split_by_colour",
        json!({ "ids": [part] }),
        Origin::User,
    ) {
        Err(CommandError::Refused(why)) => {
            assert_eq!(why, flatcraft_engine::colours::ONE_COLOUR);
        }
        other => panic!("{other:?}"),
    }
}

// ---------------------------------------------------------------- small details

/// A session whose plotter `mine` is a copy of File Output with `body`.
fn session_on_copy(dir: &Path, body: &str) -> Session {
    std::fs::create_dir_all(dir.join("plotters")).unwrap();
    std::fs::write(
        dir.join("plotters/mine.toml"),
        format!("id = \"mine\"\nname = \"Mine\"\ninherits = \"file-output-gpgl-cameo2\"\n{body}"),
    )
    .unwrap();
    session(dir)
}

/// What a person sees of the open project: the shapes, what is cut, the
/// report, the warnings, the pictures and the bytes.
fn seen(s: &mut Session) -> Vec<(&'static str, String)> {
    let shapes: Vec<String> = s
        .doc()
        .document
        .objects
        .iter()
        .map(|o| format!("{}: {:?}", o.name, o.geometry))
        .collect();
    let input = JobInput::of(s).unwrap();
    let job = flatcraft_engine::job::build_input(&input).unwrap();
    let cut: Vec<_> = job.plan.toolpaths.iter().map(|t| &t.points).collect();
    let knife = flatcraft_engine::commands::knife_of(s);
    let png =
        flatcraft_engine::preview::document_cut_geometry(&input.plotter, &s.doc().document, None);
    vec![
        ("shapes", shapes.join("\n")),
        ("cut", format!("{cut:?}")),
        ("bytes", String::from_utf8(job.job.bytes.clone()).unwrap()),
        ("knife", format!("{knife:?}")),
        ("picture", format!("{png:?}")),
        ("check", run(s, "document.check", json!({})).to_string()),
        (
            "preview",
            run(s, "job.preview", json!({}))["warnings"].to_string(),
        ),
        (
            "troubleshoot",
            run(
                s,
                "job.troubleshoot",
                json!({ "symptom": "tore_or_dragged" }),
            )
            .to_string(),
        ),
    ]
}

/// A project from the time of the 0.25 mm blade looks, reports and cuts the
/// same on the 0.45 mm preset: the size limits still count from 0.25.
#[test]
fn small_details_survive_the_new_offset() {
    // In it: a traced picture with a 1.8 mm detail (limit 1.5 mm), a strip
    // 0.2 mm wide (0.125 mm), a 2 mm pen line (cut as an outline from
    // 1.5 mm on), a circle of radius 0.35 mm (tight below 0.25 mm) and a
    // fold line with cuts of 1.2 mm (at least 1 mm).
    const ART: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="60" width="30" height="0.2"/><path d="M20 80 L60 80" stroke="#000" stroke-width="2" fill="none"/><circle cx="80" cy="80" r="0.35"/></svg>"##;
    let old_dir = tempfile::tempdir().unwrap();
    let new_dir = tempfile::tempdir().unwrap();
    let picture = old_dir.path().join("picture.png");
    let mut img = image::GrayImage::from_pixel(300, 300, image::Luma([255]));
    for (x0, y0, size) in [(20, 20, 120), (200, 40, 21)] {
        for y in y0..y0 + size {
            for x in x0..x0 + size {
                img.put_pixel(x, y, image::Luma([0]));
            }
        }
    }
    img.save(&picture).unwrap();

    let mut old = session_on_copy(old_dir.path(), "blade_offset_mm = 0.25\n");
    run(&mut old, "job.set_plotter", json!({ "id": "mine" }));
    let traced = run(&mut old, "object.import", json!({ "path": picture }))["id"].clone();
    run(
        &mut old,
        "object.import_svg",
        json!({ "svg": ART, "name": "art" }),
    );
    let fold = import(&mut old);
    run(
        &mut old,
        "object.set_line_style",
        json!({ "ids": [fold], "style": "fold", "cut_mm": 1.2, "gap_mm": 2.0 }),
    );
    run(
        &mut old,
        "object.move",
        json!({ "ids": [fold], "x_mm": 120.0, "y_mm": 120.0 }),
    );
    let project = old_dir.path().join("p.flatcraft");
    run(&mut old, "project.save", json!({ "path": project }));

    let mut new = session_on_copy(new_dir.path(), "");
    let same = |step: &str, old: &mut Session, new: &mut Session, bad: &mut Vec<String>| {
        for ((what, a), (_, b)) in seen(old).into_iter().zip(seen(new)) {
            if a != b {
                let clip = |s: &str| s.chars().take(300).collect::<String>();
                bad.push(format!("{step}, {what}:\n  {}\n  {}", clip(&a), clip(&b)));
            }
        }
    };
    let mut bad = Vec::new();
    let mut opened = Vec::new();
    for s in [&mut old, &mut new] {
        opened.push(run(s, "project.open", json!({ "path": project }))["warnings"].clone());
        let blade = s.profiles.plotter("mine").unwrap().blade_offset_mm;
        opened.push(json!(blade));
    }
    assert_eq!(opened[0], opened[2], "warnings of project.open");
    assert_eq!((&opened[1], &opened[3]), (&json!(0.25), &json!(0.45)));
    same("opened", &mut old, &mut new, &mut bad);
    // Nothing is left out: both squares of the picture are there.
    let shapes = |s: &Session| {
        let id = ObjectId(traced.as_u64().unwrap());
        s.doc().document.get(id).unwrap().geometry.len()
    };
    assert_eq!(shapes(&old), 2);

    // A new trace, a reload and a new picture keep the detail as well.
    for (id, params) in [
        (
            "object.retrace",
            json!({ "id": traced, "settings": { "smoothing": 3 } }),
        ),
        ("object.import", json!({ "path": picture })),
    ] {
        for s in [&mut old, &mut new] {
            run(s, id, params.clone());
        }
        same(id, &mut old, &mut new, &mut bad);
    }
    img.put_pixel(299, 299, image::Luma([254]));
    img.save(&picture).unwrap();
    for s in [&mut old, &mut new] {
        run(s, "object.reload", json!({}));
    }
    same("object.reload", &mut old, &mut new, &mut bad);
    // The picture of a project file on the Home page.
    let thumb = |s: &Session| {
        let doc = flatcraft_engine::commands::project::load_rebuilt(&s.profiles, &project).unwrap();
        format!(
            "{:?}",
            doc.objects.iter().map(|o| &o.geometry).collect::<Vec<_>>()
        )
    };
    if thumb(&old) != thumb(&new) {
        bad.push("Home page: other shapes".into());
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// The new blade offset typed into an old profile with a blade of 0.30 mm:
/// details of 2.1 and 2.6 mm stay (limit 1.8 mm, 2.7 mm would drop them).
#[test]
fn a_new_blade_offset_in_an_old_profile_keeps_small_details() {
    let dir = tempfile::tempdir().unwrap();
    let picture = dir.path().join("picture.png");
    let mut img = image::GrayImage::from_pixel(300, 300, image::Luma([255]));
    for (x0, y0, size) in [(20, 20, 120), (200, 40, 25), (200, 100, 31)] {
        for y in y0..y0 + size {
            for x in x0..x0 + size {
                img.put_pixel(x, y, image::Luma([0]));
            }
        }
    }
    img.save(&picture).unwrap();
    let mut s = session_on_copy(dir.path(), "blade_offset_mm = 0.3\n");
    run(&mut s, "job.set_plotter", json!({ "id": "mine" }));
    let id = run(&mut s, "object.import", json!({ "path": picture }))["id"].clone();
    let project = dir.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": project }));
    let before = seen(&mut s);

    let mut mine = s.profiles.plotter("mine").unwrap();
    mine.blade_offset_mm = 0.45;
    s.profiles
        .save_user_plotter(&mine, "file-output-gpgl-cameo2")
        .unwrap();
    let mut s = session(dir.path());
    assert_eq!(s.profiles.plotter("mine").unwrap().blade_offset_mm, 0.45);
    run(&mut s, "project.open", json!({ "path": project }));
    let shapes = |s: &Session| {
        let id = ObjectId(id.as_u64().unwrap());
        s.doc().document.get(id).unwrap().geometry.len()
    };
    assert_eq!(shapes(&s), 3);
    for ((what, a), (_, b)) in before.iter().zip(seen(&mut s)) {
        assert!(*a == b, "{what} changed");
    }
    run(
        &mut s,
        "object.retrace",
        json!({ "id": id, "settings": {} }),
    );
    assert_eq!(shapes(&s), 3, "traced again");
}
