//! The samples on Home: original designs made for FlatCraft from simple
//! geometry and IBM Plex lettering (OFL-1.1, outlined here), bundled as
//! project files under MPL-2.0.
//!
//! `regenerate_samples` (ignored) writes them to `assets/samples`:
//! `cargo nextest run --workspace --locked -E 'test(/^samples::regenerate_samples$/)' --run-ignored only`.

mod checks;
mod compare;
mod drawing;
mod gift_tags;
mod iron_on_shirt;
mod lettering;
mod make_something;
mod maker_quotes;
mod pantry_labels;
mod stencil;
mod window_star;

use crate::common;
use common::RunPlan;

use common::{
    FakePicker, app, app_mut, harness_sized, harness_with, session, wait_for_source_check,
    wait_until,
};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;
use flatcraft::ui::home::SAMPLES;
use flatcraft_engine::session::Origin;
use serde_json::json;

use checks::*;
use compare::*;
use drawing::*;
use lettering::*;

// ---------------------------------------------------------------- designs

type Session = flatcraft_mcp::SharedSession;

fn import(s: &Session, name: &str, body: &str) -> u64 {
    let r = s
        .lock()
        .unwrap()
        .execute(
            "object.import_svg",
            json!({ "svg": svg(body), "name": name }),
            Origin::User,
        )
        .unwrap();
    r["id"].as_u64().unwrap()
}

fn run(s: &Session, command: &str, params: serde_json::Value) -> serde_json::Value {
    s.lock()
        .unwrap()
        .execute(command, params, Origin::User)
        .unwrap_or_else(|e| panic!("{command}: {e}"))
}

/// The box of object `id` on the mat: (x0, y0, x1, y1) in mm.
fn bounds(s: &Session, id: u64) -> (f64, f64, f64, f64) {
    let state = run(s, "document.state", json!({}));
    let o = state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == id)
        .unwrap()
        .clone();
    let f = |k: &str| o["bounds_mm"][k].as_f64().unwrap();
    (f("x0"), f("y0"), f("x1"), f("y1"))
}

fn build(name: &str) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    match name {
        "make-something" => make_something::make_something(&s),
        "pantry-labels" => pantry_labels::pantry_labels(&s),
        "iron-on-shirt" => iron_on_shirt::iron_on_shirt(&s),
        "maker-quotes" => maker_quotes::maker_quotes(&s),
        "stencil" => stencil::stencil(&s),
        "gift-tags" => gift_tags::gift_tags(&s),
        "window-star" => window_star::window_star(&s),
        other => panic!("no sample {other}"),
    }
    (dir, s)
}

#[test]
#[ignore = "writes assets/samples; run it after changing a design"]
fn regenerate_samples() {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/samples");
    std::fs::create_dir_all(&out).unwrap();
    for sample in &SAMPLES {
        let (_dir, s) = build(sample.id);
        let doc = s.lock().unwrap().doc().document.clone();
        let profiles = s.lock().unwrap().profiles.clone();
        let thumbnail = flatcraft_engine::commands::project::thumbnail_png(
            &profiles,
            &doc,
            flatcraft_device::DEFAULT_MAT_COLOR_LIGHT,
        );
        assert!(thumbnail.is_some(), "{} has a picture", sample.id);
        let bytes = flatcraft_core::project::to_archive(&doc, thumbnail.as_deref())
            .unwrap()
            .to_bytes()
            .unwrap();
        std::fs::write(out.join(format!("{}.flatcraft", sample.id)), bytes).unwrap();
    }
}

#[test]
fn the_bundled_samples_are_the_designs_of_this_file() {
    for sample in &SAMPLES {
        let (_dir, s) = build(sample.id);
        let doc = s.lock().unwrap().doc().document.clone();
        let ours = flatcraft_core::project::to_archive(&doc, None).unwrap();
        let bundled = flatcraft_core::project::Archive::from_bytes(sample.bytes).unwrap();
        if let Some(d) = differs(&ours.project, &bundled.project, sample.id) {
            panic!("{d}: run regenerate_samples");
        }
        // A source file is named by the hash of its text, and the last
        // written digit of a coordinate (sin, cos, font outlines) can differ
        // between the maths libraries of two systems. So the texts are
        // compared, with numbers within 0.002.
        let (mut a, mut b) = (Vec::new(), Vec::new());
        svg_files(&ours.project, &mut a);
        svg_files(&bundled.project, &mut b);
        assert_eq!(a.len(), b.len(), "{}: sources", sample.id);
        for (x, y) in a.iter().zip(&b) {
            let x = std::str::from_utf8(&ours.sources[x]).unwrap();
            let y = std::str::from_utf8(&bundled.sources[y]).unwrap();
            assert!(
                same_svg(x, y),
                "{}: {x} differs from {y}: run regenerate_samples",
                sample.id
            );
        }
    }
}

#[test]
fn every_sample_names_a_shipped_material() {
    let shipped = flatcraft_materials::Database::shipped();
    for sample in &SAMPLES {
        let (_dir, s) = open(sample.id);
        let st = s.lock().unwrap();
        for step in &st.doc().document.job.steps {
            let id = &step.material_id;
            assert!(
                shipped.types.contains_key(id) || shipped.products.contains_key(id),
                "{}: {id} is no shipped material",
                sample.id
            );
            assert!(
                shipped.types.contains_key(&step.material_type),
                "{}: {id} has no type ({:?})",
                sample.id,
                step.material_type
            );
            assert!(!step.material_name.is_empty(), "{}: {id}", sample.id);
        }
    }
}

#[test]
fn every_sample_loads_plans_without_warnings_and_fits_the_default_mat() {
    for sample in &SAMPLES {
        let text = project_json(sample).to_string();
        assert!(!text.contains("/Users"), "{}", sample.id);
        assert!(!text.contains("\"link\""), "{} has a file link", sample.id);
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let mut st = s.lock().unwrap();
        let r =
            flatcraft_engine::commands::project::open_bytes(&mut st, sample.bytes, sample.title)
                .unwrap();
        assert_eq!(r["warnings"], json!([]), "{}", sample.id);
        assert!(st.doc().path.is_none());
        let state = st
            .execute("document.state", json!({}), Origin::User)
            .unwrap();
        let area = &state["cutting_area_mm"];
        let (ax0, ay0, ax1, ay1) = (
            area["x0"].as_f64().unwrap(),
            area["y0"].as_f64().unwrap(),
            area["x1"].as_f64().unwrap(),
            area["y1"].as_f64().unwrap(),
        );
        for o in state["objects"].as_array().unwrap() {
            let b = &o["bounds_mm"];
            assert!(
                b["x0"].as_f64().unwrap() >= ax0
                    && b["y0"].as_f64().unwrap() >= ay0
                    && b["x1"].as_f64().unwrap() <= ax1
                    && b["y1"].as_f64().unwrap() <= ay1,
                "{}: {} at {b} is outside {area}",
                sample.id,
                o["name"]
            );
        }
        let job = flatcraft_engine::job::build(&st).unwrap();
        assert!(!job.plan.toolpaths.is_empty());
        assert!(job.warnings.is_empty(), "{}: {:?}", sample.id, job.warnings);
    }
}

#[test]
fn the_patterns_are_linked_copies() {
    for (id, n) in [("pantry-labels", 12), ("gift-tags", 6)] {
        let sample = SAMPLES.iter().find(|x| x.id == id).unwrap();
        let (doc, _) = flatcraft_core::project::load_report_bytes(sample.bytes).unwrap();
        assert_eq!(doc.objects.len(), n, "{id}");
        let group = doc.objects[0].link_group;
        assert!(group.is_some(), "{id}");
        assert!(doc.objects.iter().all(|o| o.link_group == group), "{id}");
    }
}

/// A bundled sample, opened as the app opens it.
fn open(id: &str) -> (tempfile::TempDir, Session) {
    let sample = SAMPLES.iter().find(|x| x.id == id).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    flatcraft_engine::commands::project::open_bytes(&mut s.lock().unwrap(), sample.bytes, id)
        .unwrap();
    (dir, s)
}

/// Every cut stroke and every gap is at least 1 mm wide, so the pieces
/// weed on adhesive vinyl and iron-on.
#[test]
fn every_cut_stroke_and_gap_is_at_least_1_mm() {
    for sample in &SAMPLES {
        let (_dir, s) = open(sample.id);
        let narrow = narrow_places(&cut_lines(&s.lock().unwrap().doc().document));
        assert!(narrow.is_empty(), "{}: {narrow:#?}", sample.id);
    }
}

#[test]
fn the_narrow_place_check_finds_a_thin_stroke_and_a_tight_gap() {
    // The narrowest place of `body`, or None when all is 1 mm or more.
    let narrowest = |body: &str| {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import(&s, "Shapes", body);
        let doc = s.lock().unwrap().doc().document.clone();
        narrow_places(&cut_lines(&doc)).get("Shapes").map(|n| n.0)
    };
    let wide_bar = r#"<rect x="80" y="20" width="1.2" height="30"/>"#;
    let squares = r#"<rect x="40" y="20" width="10" height="10"/><rect x="50.9" y="20" width="10" height="10"/>"#;
    let thin_bar = r#"<rect x="20" y="20" width="0.8" height="30"/>"#;
    assert_eq!(narrowest(wide_bar), None);
    let gap = narrowest(&format!("{wide_bar}{squares}")).unwrap();
    assert!((gap - 0.9).abs() < 0.05, "{gap}");
    let stroke = narrowest(&format!("{wide_bar}{thin_bar}")).unwrap();
    assert!((stroke - 0.8).abs() < 0.05, "{stroke}");
    // Inside one line: a short 0.8 x 1.5 mm spur on a square, and two
    // squares joined by a 0.8 x 3 mm neck.
    let spur = poly(&[
        (20.0, 30.0),
        (20.0, 20.0),
        (24.6, 20.0),
        (24.6, 18.5),
        (25.4, 18.5),
        (25.4, 20.0),
        (30.0, 20.0),
        (30.0, 30.0),
    ]);
    let spur = narrowest(&spur).unwrap();
    assert!((spur - 0.8).abs() < 0.05, "{spur}");
    let neck = poly(&[
        (40.0, 20.0),
        (50.0, 20.0),
        (50.0, 24.6),
        (53.0, 24.6),
        (53.0, 20.0),
        (63.0, 20.0),
        (63.0, 30.0),
        (53.0, 30.0),
        (53.0, 25.4),
        (50.0, 25.4),
        (50.0, 30.0),
        (40.0, 30.0),
    ]);
    let neck = narrowest(&neck).unwrap();
    assert!((neck - 0.8).abs() < 0.05, "{neck}");
    // A sharp point of 30 degrees and a notch of 30 degrees are fine.
    let point = poly(&[(80.0, 40.0), (74.64, 20.0), (85.36, 20.0)]);
    assert_eq!(narrowest(&point), None);
    let notch = poly(&[
        (100.0, 20.0),
        (104.64, 20.0),
        (110.0, 40.0),
        (115.36, 20.0),
        (120.0, 20.0),
        (120.0, 50.0),
        (100.0, 50.0),
    ]);
    assert_eq!(narrowest(&notch), None);
}

#[test]
fn a_sample_opens_as_an_untitled_copy() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let before: Vec<Vec<u8>> = SAMPLES.iter().map(|x| x.bytes.to_vec()).collect();
    let picker = FakePicker::default();
    let requests = picker.requests.clone();
    // Tall enough for the second row of sample cards.
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1400.0], 4, |a| {
        a.with_file_picker(picker)
    });
    h.get_by_role_and_label(Role::Button, "Gift tags").click();
    wait_for_source_check(&mut h);
    {
        let st = s.lock().unwrap();
        assert_eq!(st.docs.len(), 1, "the empty start document is used");
        assert!(st.doc().path.is_none(), "untitled");
        assert_eq!(st.doc().document.objects.len(), 6);
    }
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
    h.get_by_role_and_label(Role::Button, "Untitled 1");
    // Save asks where: the bundled file is never the target.
    let doc = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Save { doc_id: doc }]);
    assert_eq!(requests.lock().unwrap()[0].title, "Save As");
    // A second sample opens next to it.
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, "Stencil").click();
    wait_for_source_check(&mut h);
    assert_eq!(s.lock().unwrap().docs.len(), 2);
    let after: Vec<Vec<u8>> = SAMPLES.iter().map(|x| x.bytes.to_vec()).collect();
    assert_eq!(before, after);
    // Nothing was written next to the samples or in the project folder.
    let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/samples");
    for sample in &SAMPLES {
        let on_disk = std::fs::read(samples.join(format!("{}.flatcraft", sample.id))).unwrap();
        assert_eq!(on_disk, sample.bytes);
    }
}

#[test]
fn sample_pictures_come_from_the_sample_files() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s.clone(), |a| a.with_inline_pictures(false));
    wait_until(&mut h, |a| a.ui.home.busy());
    for sample in &SAMPLES {
        let id = flatcraft::ui::home::sample_id(sample);
        let (version, thumb) = app(&h).ui.home.thumbs.get(&id).unwrap();
        assert_eq!(
            *version,
            flatcraft_engine::thumbnails::bytes_version(sample.bytes)
        );
        let flatcraft::ui::home::Thumb::Ready(tex) = thumb else {
            panic!("{} has no picture: {thumb:?}", sample.id);
        };
        // The picture in the sample file: the mat's larger side is 512 px.
        let [w, h] = tex.resolution();
        assert_eq!(w.max(h), flatcraft_core::project::THUMBNAIL_PX as usize);
        assert!(
            flatcraft_core::project::thumbnail_from_bytes(sample.bytes)
                .unwrap()
                .is_some(),
            "{}",
            sample.id
        );
    }
    // Nothing is written to the config dir.
    assert!(!dir.path().join("thumbnails").exists());
}

/// Every line of lettering in the samples: after the ink-trap fill no
/// place under 1 mm is left and every counter is still there.
#[test]
fn the_ink_trap_fill_closes_the_slits_and_keeps_the_counters() {
    LETTERING.with(|l| l.borrow_mut().clear());
    for sample in &SAMPLES {
        drop(build(sample.id));
    }
    let lettering = LETTERING.with(|l| l.borrow().clone());
    // 2 lines of the showcase headline; 2 blocks on the shirt; 6 quotes,
    // 6 names and the motto.
    assert_eq!(lettering.len(), 2 + 2 + 13);
    // (narrow places, number of cut lines) of `body`.
    let check = |body: &str| {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import(&s, "Letters", body);
        let doc = s.lock().unwrap().doc().document.clone();
        let lines = cut_lines(&doc);
        (
            narrow_places(&lines).get("Letters").copied(),
            lines.contours.len(),
        )
    };
    let mut slits = 0;
    for text in &lettering {
        let (before, contours) = check(&outlined_with(text, false));
        let (after, filled) = check(&outlined(text));
        slits += usize::from(before.is_some());
        assert_eq!(after, None, "{text}");
        assert_eq!(filled, contours, "every counter stays: {text}");
    }
    assert!(slits > 0, "Plex has slits under 1 mm the fill closes");
}
