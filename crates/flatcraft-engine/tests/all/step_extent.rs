//! Every step knows its size: a frozen step keeps the box of its cut in
//! mat coordinates (mm), and the cut log keeps it with each logged step,
//! so the Jobs list can show a job's size after a restart. Cut logs of
//! 0.1.0 and 0.3.0 have no box and load all the same.

use crate::common;

use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_device::PresetInfo;
use flatcraft_engine::cutlog;
use flatcraft_engine::jobs::{Bounds, FrozenJob, freeze};
use flatcraft_engine::machines::{Machine, Machines};
use flatcraft_engine::session::Session;
use serde_json::json;

/// A 40 x 30 mm rectangle.
const RECT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="30mm" viewBox="0 0 40 30"><path d="M0 0H40V30H0Z"/></svg>"#;

/// A session on File Output and vinyl, force 12, with nothing on the mat.
fn ready(d: &Dirs) -> Session {
    let mut s = session(d);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    run(&mut s, "job.set_overrides", json!({ "force": 12 }));
    s
}

/// Places the rectangle with its top left corner at `x`, `y`.
fn place(s: &mut Session, x: f64, y: f64) -> u64 {
    let id = import_svg(s, "rect", RECT);
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    id
}

fn machine(s: &Session, name: &str) -> Machine {
    s.machines
        .list
        .iter()
        .find(|m| m.name == name)
        .unwrap_or_else(|| panic!("no machine {name}"))
        .clone()
}

/// An SVG export machine (Cricut Design Space).
fn export_machine(d: &Dirs) -> Machine {
    let mut m = Machines::load(d.config.path());
    let id = m.add(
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
    m.list.iter().find(|x| x.id == id).unwrap().clone()
}

fn frozen(s: &Session, m: &Machine) -> FrozenJob {
    freeze(s, s.doc().id(), m, None, None).unwrap_or_else(|e| panic!("freeze failed: {e}"))
}

fn near(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() < tol
}

#[test]
fn a_frozen_step_knows_the_size_of_its_cut() {
    let d = dirs();
    let mut s = ready(&d);
    place(&mut s, 20.0, 25.0);
    let job = frozen(&s, &machine(&s, "File Output"));
    assert_eq!(job.steps.len(), 1);
    let b = job.steps[0].bounds.unwrap();
    // The overcut runs on past a corner by 0.5 mm at most.
    assert!(
        near(b.width_mm(), 40.0, 0.6) && near(b.height_mm(), 30.0, 0.6),
        "{b:?}"
    );
    // Mat coordinates: where the rectangle stands on the mat.
    assert!(near(b.x0, 20.0, 0.6) && near(b.y0, 25.0, 0.6), "{b:?}");
}

#[test]
fn an_export_step_knows_its_size_too() {
    let d = dirs();
    let mut s = ready(&d);
    place(&mut s, 20.0, 25.0);
    let job = frozen(&s, &export_machine(&d));
    let b = job.steps[0].bounds.unwrap();
    assert!(
        near(b.width_mm(), 40.0, 0.6) && near(b.height_mm(), 30.0, 0.6),
        "{b:?}"
    );
    assert!(near(b.x0, 20.0, 0.6) && near(b.y0, 25.0, 0.6), "{b:?}");
}

#[test]
fn two_steps_side_by_side_make_one_wide_job() {
    let d = dirs();
    let mut s = ready(&d);
    place(&mut s, 10.0, 20.0);
    let right = place(&mut s, 110.0, 20.0);
    run(&mut s, "steps.add", json!({ "ids": [right] }));
    let job = frozen(&s, &machine(&s, "File Output"));
    assert_eq!(job.steps.len(), 2);
    let boxes: Vec<Bounds> = job.steps.iter().map(|st| st.bounds.unwrap()).collect();
    for b in &boxes {
        assert!(
            near(b.width_mm(), 40.0, 0.6) && near(b.height_mm(), 30.0, 0.6),
            "{b:?}"
        );
    }
    let all = Bounds::union(boxes[0], boxes[1]);
    assert!(
        near(all.width_mm(), 140.0, 1.2) && near(all.height_mm(), 30.0, 0.6),
        "{all:?}"
    );
    assert!(near(all.x0, 10.0, 0.6), "{all:?}");
}

#[test]
fn bounds_of_points_and_union() {
    use kurbo::Point;
    assert_eq!(Bounds::of_points(&[]), None);
    let pts = [
        Point::new(3.0, 4.0),
        Point::new(-1.0, 9.0),
        Point::new(2.0, 5.0),
    ];
    let b = Bounds::of_points(&pts).unwrap();
    assert_eq!(
        b,
        Bounds {
            x0: -1.0,
            y0: 4.0,
            x1: 3.0,
            y1: 9.0
        }
    );
    assert_eq!(b.width_mm(), 4.0);
    assert_eq!(b.height_mm(), 5.0);
    let c = Bounds {
        x0: 10.0,
        y0: 0.0,
        x1: 12.0,
        y1: 1.0,
    };
    assert_eq!(
        Bounds::union(b, c),
        Bounds {
            x0: -1.0,
            y0: 0.0,
            x1: 12.0,
            y1: 9.0
        }
    );
}

/// A done File Output cut in the old shape: no steps at all.
const LINE_NO_STEPS: &str = r#"{"kind":"cut","id":"c-0000","date":"2026-12-01T10:00:00Z","document":"Cat","plotter_id":"file-output-gpgl-cameo2","plotter":"File Output (GPGL, Cameo 2)","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":12,"passes":1,"strategy":"quality","size":{"bytes":800,"toolpaths":1,"cut_mm":140.0,"travel_mm":60.0},"target":{"kind":"file","files":["/tmp/out/Cat.gpgl"]}}"#;

/// A done File Output cut as 0.1.0 wrote it: steps without a box.
const LINE_0_1_0: &str = r#"{"kind":"cut","id":"c-0001","date":"2026-12-10T10:00:00Z","document":"Fox","plotter_id":"file-output-gpgl-cameo2","plotter":"File Output (GPGL, Cameo 2)","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":1200,"toolpaths":3,"cut_mm":400.0,"travel_mm":120.0},"target":{"kind":"file","files":["/tmp/out/Fox.gpgl"]},"machine_id":"m-0123456789abcdef","machine":"File Output","end":{"state":"done"},"steps":[{"name":"Cut","tool":"blade","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","speed":5,"force":12,"passes":1,"state":"done","blade":"silhouette-ratchet","blade_depth":2,"cut_intent":"kiss","step_id":1,"material_type":"vinyl"}],"blade":"silhouette-ratchet","blade_depth":2,"cut_intent":"kiss","blade_cut_m":1.5}"#;

/// A done HPGL cut of two steps as 0.3.0 wrote it: steps without a box.
const LINE_0_3_0: &str = r#"{"kind":"cut","id":"c-0003","date":"2026-12-18T10:00:00Z","document":"Bee","plotter_id":"file-output-hpgl","plotter":"File Output (HPGL)","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":1500,"toolpaths":4,"cut_mm":500.0,"travel_mm":140.0},"target":{"kind":"file","files":["/tmp/out/Bee.plt"]},"machine_id":"m-0123456789abcdef","machine":"File Output","end":{"state":"done"},"steps":[{"name":"Cut","tool":"blade","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","speed":5,"force":12,"passes":1,"state":"done","blade":"silhouette-ratchet","blade_depth":2,"cut_intent":"kiss","step_id":1,"material_type":"vinyl"},{"name":"Step 2","tool":"pen","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","speed":5,"force":12,"passes":1,"state":"done","step_id":2,"material_type":"vinyl"}],"blade":"silhouette-ratchet","blade_depth":2,"cut_intent":"kiss","blade_cut_m":2.0,"unsaved_changes":true,"language":"hpgl","hpgl_speed":20}"#;

#[test]
fn a_0_1_0_and_0_3_0_cut_log_load_without_extent() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join(cutlog::FILE),
        format!("{LINE_NO_STEPS}\n{LINE_0_1_0}\n{LINE_0_3_0}\n"),
    )
    .unwrap();
    let log = cutlog::read(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(log.entries.len(), 3);
    assert!(log.entries[0].steps.is_empty());
    assert_eq!(log.entries[1].steps.len(), 1);
    assert_eq!(log.entries[2].steps.len(), 2);
    // The steps the Journal builds for the old shape have no box either.
    let journal = flatcraft_engine::journal::logged_steps(&log.entries[0]);
    assert_eq!(journal.len(), 1);
    assert_eq!(journal[0].bounds, None);
    for e in &log.entries {
        assert!(e.steps.iter().all(|st| st.bounds.is_none()), "{e:?}");
        assert!(
            e.steps.iter().all(|st| st.material_colour.is_none()),
            "{e:?}"
        );
    }
    // Written again, no step gets a "bounds" key.
    let other = tempfile::tempdir().unwrap();
    for e in &log.entries {
        cutlog::append(other.path(), e).unwrap();
    }
    let text = std::fs::read_to_string(other.path().join(cutlog::FILE)).unwrap();
    assert!(!text.contains("bounds"), "{text}");
    assert!(!text.contains("material_colour"), "{text}");
    assert_eq!(cutlog::read(other.path()).entries, log.entries);
}

#[test]
fn a_logged_step_keeps_its_bounds() {
    let d = dirs();
    let mut s = ready(&d);
    place(&mut s, 20.0, 25.0);
    run(&mut s, "job.send", json!({}));
    let log = cutlog::read(d.config.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(log.entries.len(), 1);
    let b = log.entries[0].steps[0].bounds.unwrap();
    assert!(
        near(b.width_mm(), 40.0, 0.6) && near(b.height_mm(), 30.0, 0.6),
        "{b:?}"
    );
    let text = std::fs::read_to_string(d.config.path().join(cutlog::FILE)).unwrap();
    assert!(text.contains(r#""bounds":{"x0":"#), "{text}");
    // Agents get the fields they always got: no box in job.history.
    let h = run(&mut s, "job.history", json!({}));
    let step = &h["entries"][0]["steps"][0];
    assert!(step.is_object() && step.get("bounds").is_none(), "{step}");
}

#[test]
fn a_logged_step_keeps_its_material_colour() {
    let d = dirs();
    let mut s = ready(&d);
    place(&mut s, 20.0, 25.0);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "material_colour": "#D62828" }),
    );
    let m = machine(&s, "File Output");
    assert_eq!(
        frozen(&s, &m).steps[0].step.material_colour,
        Some([0xD6, 0x28, 0x28])
    );
    run(&mut s, "job.send", json!({}));
    let log = cutlog::read(d.config.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    assert_eq!(log.entries.len(), 1);
    assert_eq!(
        log.entries[0].steps[0].material_colour,
        Some([0xD6, 0x28, 0x28])
    );
    let text = std::fs::read_to_string(d.config.path().join(cutlog::FILE)).unwrap();
    assert!(text.contains(r##""material_colour":"#D62828""##), "{text}");
    // Agents get the fields they always got: no material colour in
    // job.history.
    let h = run(&mut s, "job.history", json!({}));
    let step = &h["entries"][0]["steps"][0];
    assert!(
        step.is_object() && step.get("material_colour").is_none(),
        "{step}"
    );
}

/// The box of the cut toolpaths of `step`: where its lines are drawn.
fn cut_box(step: &flatcraft_engine::jobs::FrozenStep) -> Bounds {
    let plan = &step.result.as_ref().expect("a plan").plan;
    Bounds::of_points(
        plan.toolpaths
            .iter()
            .filter(|t| t.kind == flatcraft_path::ToolpathKind::Cut)
            .flat_map(|t| t.points.iter()),
    )
    .expect("something cut")
}

fn same(a: Bounds, b: Bounds) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)]
        .iter()
        .all(|(p, q)| near(*p, *q, 1e-9))
}

#[test]
fn a_mirrored_step_knows_where_the_blade_cuts() {
    let d = dirs();
    let mut s = ready(&d);
    place(&mut s, 20.0, 25.0);
    // A second rectangle in a step of its own: the layout flips across
    // both, so the first one lands where the second stood.
    let right = place(&mut s, 100.0, 25.0);
    run(&mut s, "steps.add", json!({ "ids": [right] }));
    let plain = frozen(&s, &machine(&s, "File Output")).steps[0]
        .bounds
        .unwrap();
    run(&mut s, "job.set_mirror", json!({ "mirror": "layout" }));
    let job = frozen(&s, &machine(&s, "File Output"));
    let step = &job.steps[0];
    assert!(step.mirror.is_some());
    let b = step.bounds.unwrap();
    // The box is where the lines are drawn and the blade cuts: flipped
    // across the layout, the same size.
    assert!(same(b, cut_box(step)), "{b:?} vs {:?}", cut_box(step));
    assert!(
        near(b.width_mm(), plain.width_mm(), 1e-6) && near(b.height_mm(), plain.height_mm(), 1e-6),
        "{b:?} vs {plain:?}"
    );
    assert!(
        near(b.y0, plain.y0, 1e-6) && near(b.x0, 100.0, 0.6),
        "a mirror for iron-on flips across: {b:?} vs {plain:?}"
    );
}

/// A Jinka XL Pro 721: a roll, both axes mirrored by the plotter.
fn jinka(d: &Dirs) -> Machine {
    let mut m = Machines::load(d.config.path());
    let id = m.add(
        &PresetInfo {
            id: "jinka-xl-pro-721".into(),
            name: "Jinka".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        },
        true,
    );
    m.list.iter().find(|x| x.id == id).unwrap().clone()
}

#[test]
fn a_step_on_a_roll_that_mirrors_y_keeps_its_box_in_mat_coordinates() {
    let d = dirs();
    let mut s = ready(&d);
    let m = jinka(&d);
    run(
        &mut s,
        "job.set_plotter",
        json!({ "id": "jinka-xl-pro-721" }),
    );
    run(&mut s, "job.set_start_at_origin", json!({ "on": false }));
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    place(&mut s, 20.0, 25.0);
    let job = frozen(&s, &m);
    assert!(job.profile.axis.mirror_y && job.profile.axis.mirror_x);
    let step = &job.steps[0];
    let b = step.bounds.unwrap();
    // The plotter's mirror happens on the way to the device: the box
    // stays where the design stands on the roll, as the lines are drawn.
    assert!(same(b, cut_box(step)), "{b:?} vs {:?}", cut_box(step));
    assert!(near(b.x0, 20.0, 0.6) && near(b.y0, 25.0, 0.6), "{b:?}");
}

#[test]
fn a_frozen_job_keeps_its_roll_width() {
    let d = dirs();
    let mut s = ready(&d);
    place(&mut s, 20.0, 25.0);
    let m = machine(&s, "File Output");
    assert_eq!(frozen(&s, &m).roll_width_mm, None);
    run(&mut s, "job.set_media", json!({ "id": "no-mat" }));
    run(&mut s, "job.set_roll_width", json!({ "width_mm": 200.0 }));
    assert_eq!(frozen(&s, &m).roll_width_mm, Some(200.0));
}
