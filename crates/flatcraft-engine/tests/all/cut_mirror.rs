//! Mirror for iron-on: the material only hints (cut from the back), the
//! job holds one answer, and only the cut is flipped, at the last moment.

use crate::common;

use common::{dirs, import_svg, own_type, resolved, run, session};
use flatcraft_core::document::{Mirror, ObjectId};
use flatcraft_device::{PresetInfo, ProfileStore};
use flatcraft_engine::jobs::{CheckReason, FrozenJob, FrozenStep, Payload, Setup, check, freeze};
use flatcraft_engine::machines::{Machine, Machines, SaveTo};
use flatcraft_engine::mirror;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{CommandError, Origin, Session};
use flatcraft_engine::troubleshoot;
use flatcraft_path::ToolpathKind;
use kurbo::{Point, Rect};
use serde_json::{Value, json};

/// An L, 30 x 20 mm: not the same when flipped.
const ELL: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="30mm" height="20mm" viewBox="0 0 30 20"><path d="M0 0H10V10H30V20H0Z"/></svg>"#;

const SQUARE: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><path d="M0 0H10V10H0Z"/></svg>"#;

const BIG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="50mm" height="30mm" viewBox="0 0 50 30"><path d="M0 0H50V30H0Z"/></svg>"#;

const HTV: &str = "heat-transfer-vinyl";

fn place(s: &mut Session, name: &str, svg: &str, x: f64, y: f64) -> u64 {
    let id = import_svg(s, name, svg);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

fn material(s: &mut Session, id: &str) {
    run(s, "job.set_material", json!({ "id": id }));
}

fn set_mirror(s: &mut Session, m: Value) -> Value {
    run(s, "job.set_mirror", json!({ "mirror": m }))
}

fn add_step(s: &mut Session, ids: &[u64]) -> u64 {
    run(s, "steps.add", json!({ "ids": ids }))["id"]
        .as_u64()
        .unwrap()
}

fn machine(s: &Session, name: &str) -> Machine {
    s.machines
        .list
        .iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("no machine {name}"))
        .clone()
}

fn frozen(s: &Session) -> FrozenJob {
    freeze(s, s.doc().id(), &machine(s, "File Output"), None, None)
        .unwrap_or_else(|e| panic!("freeze failed: {e}"))
}

fn bytes(step: &FrozenStep) -> Vec<u8> {
    step.result.as_ref().unwrap().job.bytes.clone()
}

/// The cut toolpaths of a frozen step, as point lists.
fn cuts(step: &FrozenStep) -> Vec<Vec<Point>> {
    step.result
        .as_ref()
        .unwrap()
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == ToolpathKind::Cut)
        .map(|t| t.points.clone())
        .collect()
}

/// The cut toolpaths of object `id` in a frozen step.
fn cuts_of(step: &FrozenStep, id: u64) -> Vec<Vec<Point>> {
    step.result
        .as_ref()
        .unwrap()
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == ToolpathKind::Cut && t.source.object == ObjectId(id))
        .map(|t| t.points.clone())
        .collect()
}

fn bbox(paths: &[Vec<Point>]) -> Rect {
    paths
        .iter()
        .flatten()
        .map(|p| Rect::from_points(*p, *p))
        .reduce(|a, b| a.union(b))
        .unwrap()
}

fn near(a: Rect, b: Rect, tol: f64) -> bool {
    (a.x0 - b.x0).abs() <= tol
        && (a.x1 - b.x1).abs() <= tol
        && (a.y0 - b.y0).abs() <= tol
        && (a.y1 - b.y1).abs() <= tol
}

/// Twice the signed area of a closed point list.
fn signed_area(p: &[Point]) -> f64 {
    p.windows(2)
        .map(|w| w[0].x * w[1].y - w[1].x * w[0].y)
        .sum()
}

fn refusal(s: &mut Session, id: &str, params: Value) -> String {
    match s.execute(id, params, Origin::Agent) {
        Err(CommandError::Refused(m)) => m,
        other => panic!("{id}: {other:?}"),
    }
}

#[test]
fn iron_on_presets_are_cut_from_the_back() {
    let d = dirs();
    let mut s = session(&d);
    // Agents read the same fact with materials.get.
    let agent_says = |s: &mut Session, id: &str| {
        s.execute("materials.get", json!({ "id": id }), Origin::Agent)
            .unwrap()["material"]["facts"]["cut_from_back"]
            .clone()
    };
    for id in [
        "heat-transfer-vinyl",
        "heat-transfer-vinyl-glitter",
        "heat-transfer-vinyl-flock",
    ] {
        let m = resolved(&s, id);
        assert!(m.cut_from_back && troubleshoot::iron_on(&m), "{id}");
        assert_eq!(agent_says(&mut s, id), true, "{id}");
    }
    for id in [
        "adhesive-vinyl-permanent",
        "copy-paper",
        "stencil-film",
        "window-cling",
    ] {
        assert!(!resolved(&s, id).cut_from_back, "{id}");
        assert_eq!(agent_says(&mut s, id), false, "{id}");
    }
}

#[test]
fn an_own_material_follows_its_cut_from_back_field() {
    let d = dirs();
    // An own copy of the glitter type, and an own vinyl named like iron-on.
    own_type(
        d.config.path(),
        "heat-transfer-vinyl-glitter",
        "own-sparkle-0001",
        "My sparkle",
        |t| t,
    );
    own_type(
        d.config.path(),
        "adhesive-vinyl-permanent",
        "own-htv-look-0002",
        "Heat transfer look (HTV)",
        |t| t,
    );
    let mut s = session(&d);
    // The name says nothing: the field is the truth.
    assert!(resolved(&s, "own-sparkle-0001").cut_from_back);
    let id = place(&mut s, "a", ELL, 10.0, 10.0);
    material(&mut s, "own-sparkle-0001");
    assert_eq!(refusal(&mut s, "job.send", json!({})), mirror::CHOOSE_FIRST);
    // A name that sounds like iron-on is nothing without the field.
    material(&mut s, "own-htv-look-0002");
    assert!(!troubleshoot::iron_on(&resolved(&s, "own-htv-look-0002")));
    run(&mut s, "job.send", json!({}));
    let _ = id;
}

#[test]
fn unanswered_mirror_blocks_send_and_start_check() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "a", ELL, 10.0, 10.0);
    material(&mut s, HTV);
    assert_eq!(s.doc().document.job.mirror, None);
    // The agent reads the refusal and the open question.
    assert_eq!(
        refusal(&mut s, "job.send", json!({})),
        "Choose how to mirror first."
    );
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["mirror"], Value::Null, "{p}");
    // Send selected only waits too.
    let id = s.doc().document.objects[0].id.0;
    assert_eq!(
        refusal(&mut s, "job.send", json!({ "ids": [id] })),
        mirror::CHOOSE_FIRST
    );
    // The answer, in one undo step.
    let before = s.doc().undo.undo_len();
    let r = set_mirror(&mut s, json!("layout"));
    assert_eq!(r["mirror"], "layout", "{r}");
    assert_eq!(r["asks"], false, "{r}");
    assert_eq!(s.doc().undo.undo_len(), before + 1);
    assert_eq!(s.doc().document.job.mirror, Some(Mirror::Layout));
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["mirror"], "layout", "{p}");
    let sent = run(&mut s, "job.send", json!({}));
    assert_eq!(sent["state"], "done", "{sent}");
    let job = run(
        &mut s,
        "jobs.get",
        json!({ "id": sent["job_id"].as_u64().unwrap() }),
    );
    assert_eq!(job["steps"][0]["mirror"], "layout", "{job}");
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.job.mirror, None);
    // null takes the answer back.
    set_mirror(&mut s, json!("each_group"));
    let r = set_mirror(&mut s, Value::Null);
    assert_eq!(r["mirror"], Value::Null);
    assert_eq!(r["asks"], true);
}

#[test]
fn other_materials_never_ask() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "a", ELL, 10.0, 10.0);
    material(&mut s, "adhesive-vinyl-permanent");
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["mirror"], "off", "{p}");
    let job = frozen(&s);
    assert_eq!(job.steps[0].mirror, None);
    let sent = run(&mut s, "job.send", json!({}));
    assert_eq!(sent["state"], "done", "{sent}");
    // Chosen for vinyl all the same: it flips every step.
    let plain = bytes(&frozen(&s).steps[0]);
    let r = set_mirror(&mut s, json!("layout"));
    assert_eq!(r["steps"], json!([1]), "{r}");
    let flipped = frozen(&s);
    assert_eq!(flipped.steps[0].mirror, Some(Mirror::Layout));
    assert_ne!(bytes(&flipped.steps[0]), plain);
}

/// A plotter preset that inherits File Output and steers the blade on
/// the host: an arc at every corner.
const HOST_PLOTTER: &str = "host-steer";

/// A session on `d`, on [`HOST_PLOTTER`] when `host`.
fn session_on(d: &common::Dirs, host: bool) -> Session {
    if !host {
        return session(d);
    }
    let plotters = d.config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join(format!("{HOST_PLOTTER}.toml")),
        format!(
            "id = \"{HOST_PLOTTER}\"\nname = \"Host steer\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = {{ Host = {{ offset_mm = 0.25, pivot_threshold_deg = 0.0 }} }}\n"
        ),
    )
    .unwrap();
    let mut s = session(d);
    run(&mut s, "job.set_plotter", json!({ "id": HOST_PLOTTER }));
    s
}

/// [`frozen`] on File Output, with the host preset when `host`.
fn frozen_on(s: &Session, host: bool) -> FrozenJob {
    let mut m = machine(s, "File Output");
    if host {
        m.profile_id = HOST_PLOTTER.into();
    }
    freeze(s, s.doc().id(), &m, None, None).unwrap_or_else(|e| panic!("freeze failed: {e}"))
}

/// The cut of `mirror` and the cut of the same design mirrored by hand
/// with `about`: the same bytes, so blade compensation (the firmware's,
/// and with `host` the host's arcs at every corner), the ring direction
/// and the cut order all follow the flipped geometry.
fn same_as_by_hand(
    build: impl Fn(&mut Session) -> Vec<u64>,
    mirror: &str,
    about: &str,
    host: bool,
) {
    let d = dirs();
    let mut s = session_on(&d, host);
    build(&mut s);
    material(&mut s, HTV);
    set_mirror(&mut s, json!(mirror));
    let cut = frozen_on(&s, host);

    let d2 = dirs();
    let mut hand = session_on(&d2, host);
    let ids = build(&mut hand);
    material(&mut hand, HTV);
    set_mirror(&mut hand, json!("off"));
    run(
        &mut hand,
        "object.mirror",
        json!({ "ids": ids, "axis": "horizontal", "about": about }),
    );
    let by_hand = frozen_on(&hand, host);
    assert_eq!(
        cut.steps[0].mirror,
        Some(if mirror == "layout" {
            Mirror::Layout
        } else {
            Mirror::EachGroup
        })
    );
    assert_eq!(by_hand.steps[0].mirror, None);
    if host {
        assert!(
            !cut.steps[0]
                .result
                .as_ref()
                .unwrap()
                .plan
                .toolpaths
                .is_empty(),
            "planned on the host"
        );
    }
    assert_eq!(
        String::from_utf8_lossy(&bytes(&cut.steps[0])),
        String::from_utf8_lossy(&bytes(&by_hand.steps[0]))
    );
}

#[test]
fn layout_flips_across_the_box_and_stays_in_place() {
    let build = |s: &mut Session| {
        let a = place(s, "ell", ELL, 10.0, 10.0);
        let b = place(s, "dot", SQUARE, 60.0, 15.0);
        vec![a, b]
    };
    let d = dirs();
    let mut s = session(&d);
    let ids = build(&mut s);
    material(&mut s, HTV);
    set_mirror(&mut s, json!("off"));
    let off = frozen(&s);
    set_mirror(&mut s, json!("layout"));
    let on = frozen(&s);
    // The layout stays on the same part of the mat.
    let (b_off, b_on) = (bbox(&cuts(&off.steps[0])), bbox(&cuts(&on.steps[0])));
    assert!(near(b_off, b_on, 1e-6), "{b_off:?} vs {b_on:?}");
    // The dot swapped sides: x reversed across the middle of the box.
    let mid = b_off.center().x;
    let (d_off, d_on) = (
        bbox(&cuts_of(&off.steps[0], ids[1])),
        bbox(&cuts_of(&on.steps[0], ids[1])),
    );
    let want = Rect::new(
        2.0 * mid - d_off.x1,
        d_off.y0,
        2.0 * mid - d_off.x0,
        d_off.y1,
    );
    assert!(near(d_on, want, 1e-6), "{d_on:?} vs {want:?}");
    assert!(d_on.x0 < 20.0, "{d_on:?}");
    // Closed rings keep the plotter's direction after the flip.
    for (a, b) in cuts(&off.steps[0]).iter().zip(cuts(&on.steps[0]).iter()) {
        assert_eq!(signed_area(a) > 0.0, signed_area(b) > 0.0);
    }
    // And the bytes are those of the same layout mirrored by hand.
    same_as_by_hand(build, "layout", "group", false);
    same_as_by_hand(build, "layout", "group", true);
    // The document and its canvas stay the right way round.
    assert!(s.doc().document.objects.iter().all(|o| !o.transform.mirror));
}

#[test]
fn each_group_flips_in_place() {
    let build = |s: &mut Session| {
        let a = place(s, "ell", ELL, 10.0, 10.0);
        let b = place(s, "dot", SQUARE, 45.0, 15.0);
        let g = run(s, "object.group", json!({ "ids": [a, b] }))["group_id"]
            .as_u64()
            .unwrap();
        let c = place(s, "ell 2", ELL, 120.0, 10.0);
        vec![g, c]
    };
    let d = dirs();
    let mut s = session(&d);
    let units = build(&mut s);
    material(&mut s, HTV);
    set_mirror(&mut s, json!("off"));
    let off = frozen(&s);
    set_mirror(&mut s, json!("each_group"));
    let on = frozen(&s);
    let doc = &s.doc().document;
    let members = |unit: u64| -> Vec<u64> {
        doc.tree()
            .expand(&[ObjectId(unit)])
            .into_iter()
            .map(|i| i.0)
            .collect()
    };
    // Each group and each loose object keeps its box.
    for unit in &units {
        let box_of = |step: &FrozenStep| {
            let paths: Vec<Vec<Point>> = members(*unit)
                .iter()
                .flat_map(|id| cuts_of(step, *id))
                .collect();
            bbox(&paths)
        };
        let (a, b) = (box_of(&off.steps[0]), box_of(&on.steps[0]));
        assert!(near(a, b, 1e-6), "{unit}: {a:?} vs {b:?}");
    }
    same_as_by_hand(build, "each_group", "each", false);
    same_as_by_hand(build, "each_group", "each", true);
}

#[test]
fn one_answer_for_every_step_cut_from_the_back() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, "base", ELL, 10.0, 10.0);
    let b = place(&mut s, "vinyl", SQUARE, 60.0, 60.0);
    let c = place(&mut s, "glitter", ELL, 100.0, 10.0);
    material(&mut s, HTV);
    let two = add_step(&mut s, &[b]);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent", "step": two }),
    );
    let three = run(&mut s, "steps.add", json!({ "ids": [c], "after": two }))["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "heat-transfer-vinyl-glitter", "step": three }),
    );
    assert_eq!(refusal(&mut s, "job.send", json!({})), mirror::CHOOSE_FIRST);
    let r = set_mirror(&mut s, json!("layout"));
    assert_eq!(r["steps"], json!([1, three]), "{r}");
    set_mirror(&mut s, json!("off"));
    let off = frozen(&s);
    set_mirror(&mut s, json!("layout"));
    let on = frozen(&s);
    let got: Vec<Option<Mirror>> = on.steps.iter().map(|st| st.mirror).collect();
    assert_eq!(got, [Some(Mirror::Layout), None, Some(Mirror::Layout)]);
    // The vinyl step is cut the right way round.
    assert_eq!(bytes(&off.steps[1]), bytes(&on.steps[1]));
    assert_ne!(bytes(&off.steps[0]), bytes(&on.steps[0]));
    assert_ne!(bytes(&off.steps[2]), bytes(&on.steps[2]));
    let _ = a;
}

#[test]
fn layered_steps_flip_across_one_common_line() {
    let d = dirs();
    let mut s = session(&d);
    // A base colour 10..60 and letters on top at 20..30.
    place(&mut s, "base", BIG, 10.0, 10.0);
    let top = place(&mut s, "letter", SQUARE, 20.0, 20.0);
    material(&mut s, HTV);
    add_step(&mut s, &[top]);
    set_mirror(&mut s, json!("layout"));
    let job = frozen(&s);
    let base = bbox(&cuts(&job.steps[0]));
    let letter = bbox(&cuts(&job.steps[1]));
    assert!(
        near(base, Rect::new(10.0, 10.0, 60.0, 40.0), 1e-3),
        "{base:?}"
    );
    // Across the middle of both (35), not of its own step: 20..30 -> 40..50.
    assert!(
        near(letter, Rect::new(40.0, 20.0, 50.0, 30.0), 1e-3),
        "{letter:?}"
    );
}

#[test]
fn test_pattern_is_never_flipped() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, "ell", ELL, 10.0, 10.0);
    let pattern = run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel"], "width_mm": 60 }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &mut s,
        "object.move",
        json!({ "ids": [pattern], "x_mm": 100, "y_mm": 100 }),
    );
    material(&mut s, HTV);
    set_mirror(&mut s, json!("off"));
    let off = frozen(&s);
    set_mirror(&mut s, json!("layout"));
    let on = frozen(&s);
    assert_eq!(
        cuts_of(&off.steps[0], pattern),
        cuts_of(&on.steps[0], pattern)
    );
    // Not part of the box: the L flips in its own place.
    let (l_off, l_on) = (
        bbox(&cuts_of(&off.steps[0], a)),
        bbox(&cuts_of(&on.steps[0], a)),
    );
    assert!(near(l_off, l_on, 1e-6), "{l_off:?} vs {l_on:?}");
    assert_ne!(cuts_of(&off.steps[0], a), cuts_of(&on.steps[0], a));
}

#[test]
fn mirrored_twice_is_an_info_line() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, "a", ELL, 10.0, 10.0);
    place(&mut s, "b", ELL, 60.0, 10.0);
    material(&mut s, HTV);
    set_mirror(&mut s, json!("layout"));
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [a], "axis": "horizontal" }),
    );
    let job = frozen(&s);
    assert_eq!(job.mirrored_twice, 1);
    let c = check::build(
        CheckReason::Start,
        &job,
        "File Output",
        true,
        0,
        &Setup::default(),
    );
    assert!(c.info.contains(&mirror::twice_line(1)), "{:?}", c.info);
    // An info line, not a block: the job is sent.
    assert_eq!(run(&mut s, "job.send", json!({}))["state"], "done");
    // The troubleshooter says the same, and its fix turns it back.
    let list: troubleshoot::Checklist = serde_json::from_value(run(
        &mut s,
        "job.troubleshoot",
        json!({ "symptom": "wrong_place_or_size" }),
    ))
    .unwrap();
    let it = list
        .items
        .iter()
        .find(|i| i.check == troubleshoot::Check::Mirror)
        .unwrap();
    assert!(it.likely && it.message == mirror::twice_line(1), "{it:?}");
    assert_eq!(list.items[0].check, troubleshoot::Check::Mirror);
    assert_eq!(it.object_ids, [a]);
    let fix = &it.fixes[0];
    s.execute(&fix.command, fix.args.clone(), Origin::Agent)
        .unwrap();
    assert!(s.doc().document.objects.iter().all(|o| !o.transform.mirror));
    assert_eq!(frozen(&s).mirrored_twice, 0);
}

#[test]
fn pause_card_says_cut_mirrored() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "base", BIG, 10.0, 10.0);
    let top = place(&mut s, "letter", SQUARE, 20.0, 20.0);
    material(&mut s, HTV);
    add_step(&mut s, &[top]);
    for (m, line) in [
        ("layout", "Cut mirrored (whole layout)."),
        ("each_group", "Cut mirrored (each group in place)."),
    ] {
        set_mirror(&mut s, json!(m));
        let job = frozen(&s);
        for i in 0..2 {
            let c = check::build(
                CheckReason::NextStep,
                &job,
                "File Output",
                true,
                i,
                &Setup::default(),
            );
            assert_eq!(mirror::line(c.mirror), Some(line), "{m} {i}");
        }
    }
    set_mirror(&mut s, json!("off"));
    let job = frozen(&s);
    let c = check::build(
        CheckReason::Start,
        &job,
        "File Output",
        true,
        0,
        &Setup::default(),
    );
    assert_eq!(c.mirror, None);
}

fn export_session(d: &common::Dirs) -> Session {
    let mut m = Machines::seeded(Some(d.out.path().to_path_buf()));
    let cricut = m.add(
        &PresetInfo {
            id: "cricut-design-space-svg".into(),
            name: "Cricut".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        },
        true,
    );
    m.list.iter_mut().find(|m| m.id == cricut).unwrap().save_to =
        Some(SaveTo::Remember(Some(d.out.path().to_path_buf())));
    m.save(d.config.path()).unwrap();
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    Session::new(
        profiles,
        Preferences::default(),
        false,
        d.config.path().to_path_buf(),
    )
}

#[test]
fn export_is_written_the_right_way_round_with_a_note() {
    let d = dirs();
    let mut s = export_session(&d);
    place(&mut s, "ell", ELL, 10.0, 10.0);
    material(&mut s, HTV);
    let file = |s: &Session| {
        let job = freeze(s, s.doc().id(), &machine(s, "Cricut"), None, None).unwrap();
        let Payload::Export(svg) = &job.steps[0].payload else {
            panic!("not an export");
        };
        (svg.clone(), job)
    };
    set_mirror(&mut s, json!("off"));
    let (plain, job) = file(&s);
    let c = check::build(
        CheckReason::Start,
        &job,
        "Cricut",
        true,
        0,
        &Setup::default(),
    );
    assert!(!c.info.contains(&mirror::EXPORT_LINE.to_string()));
    set_mirror(&mut s, json!("layout"));
    let (svg, job) = file(&s);
    assert_eq!(svg, plain, "the export is not flipped");
    let c = check::build(
        CheckReason::Start,
        &job,
        "Cricut",
        true,
        0,
        &Setup::default(),
    );
    assert!(
        c.info.contains(&mirror::EXPORT_LINE.to_string()),
        "{:?}",
        c.info
    );
    assert!(!mirror::EXPORT_LINE.contains('\u{2014}'));
}

#[test]
fn file_output_is_flipped() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "ell", ELL, 10.0, 10.0);
    material(&mut s, HTV);
    let written = |s: &mut Session, name: &str| -> Vec<u8> {
        let sent = run(s, "job.send", json!({ "name": name }));
        let f = sent["files"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f.as_str().unwrap().to_string())
            .find(|f| f.ends_with(".gpgl") || (!f.ends_with(".txt") && !f.ends_with(".jsonl")))
            .unwrap();
        std::fs::read(f).unwrap()
    };
    set_mirror(&mut s, json!("off"));
    let plain = written(&mut s, "plain");
    set_mirror(&mut s, json!("layout"));
    let flipped = written(&mut s, "flipped");
    assert_ne!(plain, flipped);
    assert_eq!(flipped, bytes(&frozen(&s).steps[0]));
}

#[test]
fn old_reminder_is_gone() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "a", ELL, 10.0, 10.0);
    material(&mut s, HTV);
    let mirror_item = |s: &mut Session| {
        let list: troubleshoot::Checklist = serde_json::from_value(run(
            s,
            "job.troubleshoot",
            json!({ "symptom": "wrong_place_or_size" }),
        ))
        .unwrap();
        list.items
            .into_iter()
            .find(|i| i.check == troubleshoot::Check::Mirror)
            .unwrap()
    };
    // Unanswered: the fix answers the question, it never flips the design.
    let it = mirror_item(&mut s);
    assert!(it.likely, "{it:?}");
    assert_eq!(it.fixes[0].command, "job.set_mirror");
    assert_eq!(it.fixes[0].args, json!({ "mirror": "layout" }));
    assert!(it.fixes.iter().all(|f| f.command != "object.mirror"));
    s.execute(
        &it.fixes[0].command,
        it.fixes[0].args.clone(),
        Origin::Agent,
    )
    .unwrap();
    // Answered, nothing mirrored by hand: nothing to remind.
    let it = mirror_item(&mut s);
    assert!(!it.likely && it.fixes.is_empty(), "{it:?}");
    assert!(s.doc().document.objects.iter().all(|o| !o.transform.mirror));
    // Off on iron-on: it comes out backwards.
    set_mirror(&mut s, json!("off"));
    let it = mirror_item(&mut s);
    assert!(
        it.likely && it.fixes[0].command == "job.set_mirror",
        "{it:?}"
    );
}

#[test]
fn the_answer_is_saved_with_the_project() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "a", ELL, 10.0, 10.0);
    let path = d.out.path().join("shirt.flatcraft");
    let job = serde_json::to_value(&s.doc().document.job).unwrap();
    assert!(job.get("mirror").is_none(), "no key while unset: {job}");
    set_mirror(&mut s, json!("each_group"));
    run(&mut s, "project.save", json!({ "path": path }));
    run(&mut s, "project.open", json!({ "path": path }));
    assert_eq!(s.doc().document.job.mirror, Some(Mirror::EachGroup));
}

/// [`frozen`] of a one-off send of `ids` (Send selected only).
fn frozen_only(s: &Session, ids: &[u64]) -> FrozenJob {
    let only: std::collections::BTreeSet<ObjectId> = ids.iter().map(|i| ObjectId(*i)).collect();
    let m = machine(s, "File Output");
    let knife = flatcraft_engine::commands::knife_for(&s.profiles, &m.profile_id);
    freeze(s, s.doc().id(), &m, None, Some((&only, knife)))
        .unwrap_or_else(|e| panic!("freeze failed: {e}"))
}

#[test]
fn cut_selected_only_flips_across_the_jobs_line() {
    for (mirror, grouped) in [("layout", false), ("each_group", true)] {
        let d = dirs();
        let mut s = session(&d);
        let a = place(&mut s, "ell", ELL, 10.0, 10.0);
        let b = place(&mut s, "dot", SQUARE, 60.0, 15.0);
        if grouped {
            run(&mut s, "object.group", json!({ "ids": [a, b] }));
        }
        material(&mut s, HTV);
        set_mirror(&mut s, json!(mirror));
        let whole = frozen(&s);
        // A recut of one part lands where the whole cut put it: the line
        // is the job's (or its group's), not the part's own.
        let one = frozen_only(&s, &[b]);
        let (in_whole, alone) = (
            bbox(&cuts_of(&whole.steps[0], b)),
            bbox(&cuts_of(&one.steps[0], b)),
        );
        assert!(
            near(in_whole, alone, 1e-3),
            "{mirror}: {in_whole:?} vs {alone:?}"
        );
        // And it is not where the right-way-round cut puts it.
        let plain = bbox(&cuts_of(
            &{
                set_mirror(&mut s, json!("off"));
                frozen(&s)
            }
            .steps[0],
            b,
        ));
        assert!(!near(plain, alone, 1.0), "{mirror}: it flipped");
        assert_eq!(
            one.steps[0].mirror.map(|m| m.key()),
            Some(mirror),
            "{mirror}"
        );
    }
}

#[test]
fn a_step_cut_from_the_back_with_nothing_to_cut_never_asks() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "ell", ELL, 10.0, 10.0);
    // Step 2 on iron-on, empty: nothing in it is mirrored.
    let two = add_step(&mut s, &[]);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": HTV, "step": two }),
    );
    let facts = mirror::MirrorFacts::from_session(&s.doc().document, &s);
    assert!(!facts.asks());
    // Step 2 is cut from the back by its material, but holds nothing to ask for.
    assert!(facts.asking.is_empty());
    let sent = run(&mut s, "job.send", json!({}));
    assert_eq!(sent["state"], "done", "{sent}");
}

#[test]
fn test_patterns_alone_never_ask_or_say_mirrored() {
    let d = dirs();
    let mut s = session(&d);
    let pattern = run(
        &mut s,
        "tools.test_patterns",
        json!({ "tests": ["peel", "force_ladder"] }),
    )["id"]
        .as_u64()
        .unwrap();
    material(&mut s, HTV);
    // Only test patterns: nothing to mirror, nothing asked.
    let facts = mirror::MirrorFacts::from_session(&s.doc().document, &s);
    assert!(!facts.asks());
    // With a design, the job asks; a test cut on its own still does not.
    place(&mut s, "ell", ELL, 150.0, 10.0);
    assert_eq!(refusal(&mut s, "job.send", json!({})), mirror::CHOOSE_FIRST);
    let one = frozen_only(&s, &[pattern]);
    assert!(one.steps.iter().all(|st| st.mirror.is_none()));
    let sent = run(&mut s, "job.send", json!({ "ids": [pattern] }));
    assert_ne!(sent["state"], Value::Null, "{sent}");
    // Cut on its own, it is left out until it is put back.
    run(&mut s, "job.put_back", json!({}));
    // A mirrored job: the ladder runs are cut the right way round and
    // their checks say nothing of mirroring.
    set_mirror(&mut s, json!("layout"));
    let job = frozen(&s);
    let ladder: Vec<&FrozenStep> = job.steps.iter().filter(|st| st.ladder.is_some()).collect();
    assert!(!ladder.is_empty(), "the force ladder runs");
    assert!(ladder.iter().all(|st| st.mirror.is_none()));
    for (i, st) in job.steps.iter().enumerate() {
        let c = check::build(
            CheckReason::Start,
            &job,
            "File Output",
            true,
            i,
            &Setup::default(),
        );
        assert_eq!(c.mirror.is_some(), st.ladder.is_none(), "{}", st.step.name);
    }
}

#[test]
fn a_plain_step_stays_unflipped_when_the_iron_on_step_is_skipped() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, "iron-on", ELL, 10.0, 10.0);
    let b = place(&mut s, "vinyl", ELL, 80.0, 10.0);
    material(&mut s, HTV);
    let two = add_step(&mut s, &[b]);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent", "step": two }),
    );
    let step_two = |job: &FrozenJob| -> (Option<Mirror>, Vec<u8>) {
        let st = job
            .steps
            .iter()
            .find(|st| u64::from(st.step.id.0) == two)
            .expect("step 2 is cut");
        (st.mirror, bytes(st))
    };
    set_mirror(&mut s, json!("off"));
    let (_, plain) = step_two(&frozen(&s));
    set_mirror(&mut s, json!("layout"));
    // Only the vinyl is cut: the iron-on step holds nothing to cut now.
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [a], "cut": false }),
    );
    let facts = mirror::MirrorFacts::from_session(&s.doc().document, &s);
    assert!(
        !facts
            .mirrored()
            .contains(&flatcraft_core::document::StepId(two as u32))
    );
    let (flip, cut) = step_two(&frozen(&s));
    assert_eq!(flip, None);
    assert_eq!(cut, plain, "the vinyl is cut the right way round");
    let r = run(&mut s, "job.preview", json!({ "step": two }));
    assert_eq!(r["mirror"], "off", "{r}");
}

#[test]
fn the_answer_is_forgotten_when_the_steps_cut_from_the_back_change() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "a", ELL, 10.0, 10.0);
    material(&mut s, HTV);
    set_mirror(&mut s, json!("layout"));
    // Vinyl now: nothing is cut from the back, so nothing is mirrored and
    // nothing is asked.
    material(&mut s, "adhesive-vinyl-permanent");
    assert_eq!(s.doc().document.job.mirror, None);
    let facts = mirror::MirrorFacts::from_session(&s.doc().document, &s);
    assert!(!facts.asks());
    assert!(facts.mirrored().is_empty());
    assert_eq!(frozen(&s).steps[0].mirror, None);
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["mirror"], "off", "{p}");
    // The material and the answer come back in one undo step.
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.job.mirror, Some(Mirror::Layout));
    run(&mut s, "edit.redo", json!({}));
    assert_eq!(s.doc().document.job.mirror, None);
    // Back to iron-on: the question comes again.
    material(&mut s, HTV);
    assert_eq!(refusal(&mut s, "job.send", json!({})), mirror::CHOOSE_FIRST);
}

#[test]
fn a_layered_job_keeps_its_answer_while_a_step_is_cut_from_the_back() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "a", ELL, 10.0, 10.0);
    let b = place(&mut s, "b", SQUARE, 80.0, 10.0);
    material(&mut s, HTV);
    set_mirror(&mut s, json!("layout"));
    // A second iron-on step: still a job cut from the back, the answer stays.
    let two = add_step(&mut s, &[b]);
    assert_eq!(s.doc().document.job.mirror, Some(Mirror::Layout));
    let facts = mirror::MirrorFacts::from_session(&s.doc().document, &s);
    assert_eq!(facts.mirrored().len(), 2);
    // A pen in step 2: step 1 is still cut from the back.
    run(&mut s, "steps.set", json!({ "id": two, "tool": "pen" }));
    assert_eq!(s.doc().document.job.mirror, Some(Mirror::Layout));
    run(
        &mut s,
        "steps.remove",
        json!({ "id": two, "objects": "move" }),
    );
    assert_eq!(s.doc().document.job.mirror, Some(Mirror::Layout));
    // The last step cut from the back turns plain: the answer goes.
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(s.doc().document.job.mirror, None);
}

#[test]
fn an_answer_for_iron_on_never_mirrors_a_material_turned_plain() {
    let d = dirs();
    const MINE: &str = "own-my-htv-0003";
    own_type(d.config.path(), HTV, MINE, "My iron-on", |t| t);
    let mut s = session(&d);
    place(&mut s, "a", ELL, 10.0, 10.0);
    material(&mut s, MINE);
    set_mirror(&mut s, json!("layout"));
    assert_eq!(frozen(&s).steps[0].mirror, Some(Mirror::Layout));
    // Its own file turned plain: no document change, but the answer was
    // given for material cut from the back.
    own_type(d.config.path(), HTV, MINE, "My iron-on", |t| {
        t.replace("cut_from_back = true", "cut_from_back = false")
    });
    s.reload_materials();
    assert!(!resolved(&s, MINE).cut_from_back);
    let facts = mirror::MirrorFacts::from_session(&s.doc().document, &s);
    assert!(facts.mirrored().is_empty());
    assert_eq!(facts.pressed(), Some(Mirror::Off));
    assert_eq!(frozen(&s).steps[0].mirror, None);
    let p = run(&mut s, "job.preview", json!({}));
    assert_eq!(p["mirror"], "off", "{p}");
}

#[test]
fn a_mirror_chosen_for_plain_material_stays_between_plain_materials() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "a", ELL, 10.0, 10.0);
    material(&mut s, "adhesive-vinyl-permanent");
    set_mirror(&mut s, json!("layout"));
    material(&mut s, "copy-paper");
    assert_eq!(s.doc().document.job.mirror, Some(Mirror::Layout));
    assert_eq!(frozen(&s).steps[0].mirror, Some(Mirror::Layout));
}

// ------------------------------------------- pairs that meet only as they are cut

/// The pairs that `reply` says overlap or are close, without the hidden ones.
fn met(reply: &Value) -> Vec<(String, Value)> {
    let all = reply["issues"].as_array().unwrap().iter();
    let own = all.filter(|i| {
        let code = i["code"].as_str().unwrap();
        code.starts_with("objects_") && i["hidden"] != json!(true)
    });
    own.map(|i| {
        let code = i["code"].as_str().unwrap().to_string();
        (code, i["object_ids"].clone())
    })
    .collect()
}

fn checked(s: &mut Session) -> Value {
    run(s, "document.check", json!({}))
}

fn planned(s: &mut Session) -> Value {
    run(s, "job.preview", json!({}))
}

/// The square lies in the free corner of the L. As each is cut in its place,
/// the upright of the L is where the square is.
#[test]
fn pieces_that_cross_when_each_flips_in_place_are_named() {
    let d = dirs();
    let mut s = session(&d);
    let l = place(&mut s, "ell", ELL, 40.0, 40.0);
    let q = place(&mut s, "square", SQUARE, 56.0, 36.0);
    material(&mut s, HTV);
    for m in [json!(null), json!("off"), json!("layout")] {
        set_mirror(&mut s, m.clone());
        assert_eq!(met(&checked(&mut s)), [], "{m}");
        assert_eq!(met(&planned(&mut s)), [], "{m}");
    }
    set_mirror(&mut s, json!("each_group"));
    let pair = [("objects_overlap".to_string(), json!([l, q]))];
    let (check, plan) = (checked(&mut s), planned(&mut s));
    assert_eq!(met(&check), pair, "{check}");
    assert_eq!(met(&plan), pair, "{plan}");
    let only = run(&mut s, "document.check", json!({ "ids": [q] }));
    assert_eq!(met(&only), pair, "{only}");
    let issue = check["issues"].as_array().unwrap().iter();
    let issue = issue.last().unwrap();
    assert_eq!(issue["severity"], "warning");
    let text = issue["message"].as_str().unwrap();
    assert!(text.contains("flipped in its place"), "{text}");
    // Hidden for the design it is no news, and here it is.
    let hide = json!({ "code": "objects_overlap", "object_ids": [l, q] });
    run(&mut s, "document.ignore_issue", hide);
    assert_eq!(met(&checked(&mut s)), pair);
    assert_eq!(met(&planned(&mut s)), pair);
    let fix = &issue["fixes"][0];
    assert_eq!(fix["label"], "Mirror the whole sheet");
    run(
        &mut s,
        fix["command"].as_str().unwrap(),
        fix["args"].clone(),
    );
    assert_eq!(s.doc().document.job.mirror, Some(Mirror::Layout));
    assert_eq!(met(&checked(&mut s)), []);
    assert_eq!(met(&planned(&mut s)), []);
}

/// On a roll the plan moves the job to its start, and the lines it flips
/// across move along.
#[test]
fn they_are_named_on_a_roll_too() {
    let d = dirs();
    let mut s = session(&d);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    run(
        &mut s,
        "job.set_media",
        json!({ "id": crate::earlier::ROLL }),
    );
    place(&mut s, "ell", ELL, 140.0, 140.0);
    place(&mut s, "square", SQUARE, 156.0, 136.0);
    // These two cross in the design and in the cut.
    place(&mut s, "ell", ELL, 140.0, 240.0);
    place(&mut s, "square", SQUARE, 150.0, 255.0);
    material(&mut s, HTV);
    set_mirror(&mut s, json!("each_group"));
    let plan = planned(&mut s);
    assert_eq!(plan["ready"], true, "{plan}");
    assert!(!plan["start_at_origin"].is_null(), "{plan}");
    let pair = [("objects_overlap".to_string(), json!([1, 2]))];
    assert_eq!(met(&plan), pair, "{plan}");
}

/// Of two that are only close, moving one apart by the fix helps the cut.
#[test]
fn a_pair_that_comes_close_in_the_cut_is_named_with_its_gap() {
    let d = dirs();
    let mut s = session(&d);
    let l = place(&mut s, "ell", ELL, 40.0, 40.0);
    // The upright is at 60 to 70 mm as it is cut.
    let q = place(&mut s, "square", SQUARE, 70.1, 36.0);
    place(&mut s, "other", ELL, 40.0, 100.0);
    set_mirror(&mut s, json!("each_group"));
    let check = checked(&mut s);
    let pair = [("objects_close".to_string(), json!([l, q]))];
    assert_eq!(met(&check), pair, "{check}");
    let fixes = check["issues"][0]["fixes"].as_array().unwrap();
    let apart = fixes.iter().find(|f| f["label"] == "Move apart").unwrap();
    run(&mut s, "object.move", apart["args"].clone());
    assert_eq!(met(&checked(&mut s)), []);
}

/// A pen cuts nothing: the words and the weight are those of two drawings
/// that overlap in the design.
#[test]
fn drawings_that_cross_when_each_flips_in_place_are_only_told() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "ell", ELL, 40.0, 40.0);
    place(&mut s, "square", SQUARE, 56.0, 36.0);
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    set_mirror(&mut s, json!("each_group"));
    let check = checked(&mut s);
    assert_eq!(met(&check).len(), 1, "{check}");
    let issue = &check["issues"][0];
    assert_eq!(issue["severity"], "info", "{issue}");
    let text = issue["message"].as_str().unwrap();
    assert!(text.ends_with("so the pen draws both, one over the other."));
    assert!(!issue.to_string().contains("knife"), "{issue}");
}

#[test]
fn pieces_that_cross_only_in_the_design_give_no_warning() {
    let d = dirs();
    let mut s = session(&d);
    place(&mut s, "ell", ELL, 40.0, 40.0);
    // On the upright, which is at the other end as it is cut.
    place(&mut s, "square", SQUARE, 36.0, 38.0);
    material(&mut s, HTV);
    set_mirror(&mut s, json!("layout"));
    assert_eq!(met(&checked(&mut s)).len(), 1);
    set_mirror(&mut s, json!("each_group"));
    assert_eq!(met(&checked(&mut s)), []);
    assert_eq!(met(&planned(&mut s)), []);
}

/// What the person hid of the design stays hidden where it is so in the cut.
#[test]
fn a_hidden_pair_that_crosses_both_ways_stays_hidden() {
    let d = dirs();
    let mut s = session(&d);
    let l = place(&mut s, "ell", ELL, 40.0, 40.0);
    // On the foot, which is there both ways.
    let q = place(&mut s, "square", SQUARE, 50.0, 55.0);
    material(&mut s, HTV);
    set_mirror(&mut s, json!("each_group"));
    let pair = [("objects_overlap".to_string(), json!([l, q]))];
    let check = checked(&mut s);
    assert_eq!(met(&check), pair);
    assert!(!check.to_string().contains("flipped in its place"));
    // The design says it, so the plan has nothing new to say.
    assert_eq!(met(&planned(&mut s)), []);
    let hide = json!({ "code": "objects_overlap", "object_ids": [l, q] });
    run(&mut s, "document.ignore_issue", hide);
    assert_eq!(met(&checked(&mut s)), []);
}

/// A check of one object reads only what is near it: also what comes near it
/// by the flip of a wide group.
#[test]
fn a_check_of_one_object_sees_what_the_flip_brings_near() {
    let d = dirs();
    let mut s = session(&d);
    let a = place(&mut s, "a", SQUARE, 10.0, 40.0);
    let b = place(&mut s, "b", SQUARE, 230.0, 90.0);
    run(&mut s, "object.group", json!({ "ids": [a, b] }));
    // As it is cut, "a" is at 230 mm.
    let q = place(&mut s, "q", SQUARE, 235.0, 45.0);
    for n in 0..4 {
        place(&mut s, "far", SQUARE, 60.0 + 30.0 * f64::from(n), 200.0);
    }
    material(&mut s, HTV);
    set_mirror(&mut s, json!("each_group"));
    let input = flatcraft_engine::job::JobInput::of(&s).unwrap();
    for id in [q, a] {
        let ids = [ObjectId(id)];
        let whole = flatcraft_engine::report::check(&input, Some(&ids));
        let (own, _) = flatcraft_engine::report::check_selection(&input, &ids);
        assert_eq!(whole.issues.len(), 1, "{whole:?}");
        assert_eq!(own, whole);
    }
}
