//! The examples on the Start page: original designs made for FlatCraft from
//! simple geometry and IBM Plex lettering (OFL-1.1), bundled as project files
//! under MPL-2.0.
//!
//! Each example has a file of its own here, which gives its [`Design`]s: the
//! name of the sample file and the function that makes it. Every check in
//! this folder runs over all of them, on the Start page or not yet.
//!
//! `regenerate_samples` (ignored) writes the files in `assets/samples`, all
//! of them or the ones named in `FLATCRAFT_SAMPLES`:
//!
//! ```sh
//! FLATCRAFT_SAMPLES=make-something cargo nextest run --workspace --locked \
//!     -E 'test(/^samples::regenerate_samples$/)' --run-ignored only
//! ```

mod checks;
mod compare;
mod drawing;
mod drawn;
mod lettering;
mod made_up_sheets;
mod notes;
mod old_media;
mod old_samples;
mod plates;
mod real_send;
mod rules;

mod disk_labels;
mod eat_sleep_make_repeat;
mod folded_star;
mod isle_of_kerf;
mod jar_labels;
mod make_something;
mod maker_quotes;
mod parts_labels;
mod plate_3d_printing;
mod plate_cutting_plotter;
mod plate_electronics;
mod plate_screws;
mod plate_stitches;
mod plate_wood_screws;
mod solar_system;
mod space_stickers;
mod tape_labels;
mod warning_signs;

use std::collections::BTreeMap;
use std::path::PathBuf;

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::Workspace;
use flatcraft::ui::samples as cards;
use flatcraft_engine::session::Origin;
use serde_json::json;

use crate::common;
use common::{
    FakePicker, RunPlan, app, app_mut, harness_sized, harness_with, session, wait_for_source_check,
    wait_until,
};

use checks::*;
use compare::*;
use drawing::*;
use drawn::*;
use lettering::*;
use plates::*;

// ---------------------------------------------------------------- designs

type Session = flatcraft_mcp::SharedSession;

/// A design and the sample file it is written to.
struct Design {
    /// The file name in `assets/samples`, without ".flatcraft".
    id: &'static str,
    /// Makes it in a new, empty project.
    make: fn(&Session),
    /// See [`Design::with_small_letter_parts`].
    small_letter_parts: usize,
    /// See [`Design::with_narrow_spots`].
    narrow_spots: &'static [(&'static str, f64)],
}

impl Design {
    const fn new(id: &'static str, make: fn(&Session)) -> Self {
        Self {
            id,
            make,
            small_letter_parts: 0,
            narrow_spots: &[],
        }
    }

    /// A design with places narrower than its material allows, which are
    /// known and accepted: the name of the object and the width there, in mm.
    /// Every other place, and a narrower one in these objects, still fails.
    const fn with_narrow_spots(mut self, spots: &'static [(&'static str, f64)]) -> Self {
        self.narrow_spots = spots;
        self
    }

    /// `narrow` without the accepted places.
    fn not_accepted(&self, mut narrow: Narrow) -> Narrow {
        for &(name, width) in self.narrow_spots {
            if narrow.get(name).is_some_and(|n| n.0 >= width - 0.01) {
                narrow.remove(name);
            }
        }
        narrow
    }

    /// A design whose outlined lettering has `n` parts too small to weed,
    /// like the dot of an i: a check cannot tell them from a star. A text
    /// object does not need it, and nothing but a letter may use it.
    const fn with_small_letter_parts(mut self, n: usize) -> Self {
        self.small_letter_parts = n;
        self
    }
}

/// The designs of every file of this folder.
const DESIGNS: [&[Design]; 18] = [
    make_something::DESIGNS,
    folded_star::DESIGNS,
    warning_signs::DESIGNS,
    isle_of_kerf::DESIGNS,
    solar_system::DESIGNS,
    jar_labels::DESIGNS,
    space_stickers::DESIGNS,
    parts_labels::DESIGNS,
    tape_labels::DESIGNS,
    disk_labels::DESIGNS,
    eat_sleep_make_repeat::DESIGNS,
    maker_quotes::DESIGNS,
    plate_screws::DESIGNS,
    plate_wood_screws::DESIGNS,
    plate_3d_printing::DESIGNS,
    plate_cutting_plotter::DESIGNS,
    plate_stitches::DESIGNS,
    plate_electronics::DESIGNS,
];

fn designs() -> impl Iterator<Item = &'static Design> {
    DESIGNS.into_iter().flatten()
}

/// Runs `check` for every design, a few at a time. When one fails, the
/// others are still checked, so one run names all that need work.
fn each_design(check: impl Fn(&Design) + Sync) {
    let all: Vec<&Design> = designs().collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let failed = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                while let Some(design) =
                    all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let one = std::panic::AssertUnwindSafe(|| check(design));
                    if std::panic::catch_unwind(one).is_err() {
                        failed.lock().unwrap().push(design.id);
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap();
    assert!(failed.is_empty(), "see above: {failed:?}");
}

fn import(s: &Session, name: &str, body: &str) -> u64 {
    let r = run(
        s,
        "object.import_svg",
        json!({ "svg": svg(body), "name": name }),
    );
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

/// The design `name`, made in a new project.
fn build(name: &str) -> (tempfile::TempDir, Session) {
    let design = designs()
        .find(|d| d.id == name)
        .unwrap_or_else(|| panic!("no sample {name}"));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    (design.make)(&s);
    // The files are from before a handwriting kept its hand: it is found by
    // the model in the lines.
    for o in &mut s.lock().unwrap().doc_mut().document.objects {
        if let Some(h) = &mut o.handwriting {
            h.hand = None;
        }
    }
    (dir, s)
}

/// Where the file of the sample `id` is.
fn file_of(id: &str) -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/samples")
        .join(format!("{id}.flatcraft"))
}

/// The bytes of the sample `id`.
fn bytes_of(id: &str) -> Vec<u8> {
    let file = file_of(id);
    std::fs::read(&file)
        .unwrap_or_else(|e| panic!("{}: {e}: run regenerate_samples", file.display()))
}

/// A project file, opened as the app opens a sample.
fn open_file(bytes: &[u8], title: &str) -> (tempfile::TempDir, Session) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let r = flatcraft_engine::commands::project::open_bytes(&mut s.lock().unwrap(), bytes, title)
        .unwrap();
    assert_eq!(r["warnings"], json!([]), "{title}");
    (dir, s)
}

/// The file of the sample `id`, opened as the app opens it.
fn open(id: &str) -> (tempfile::TempDir, Session) {
    open_file(&bytes_of(id), id)
}

#[test]
#[ignore = "writes assets/samples; run it after changing a design"]
fn regenerate_samples() {
    let wanted = std::env::var("FLATCRAFT_SAMPLES").unwrap_or_default();
    let wanted: Vec<&str> = wanted.split_whitespace().collect();
    for name in &wanted {
        assert!(designs().any(|d| d.id == *name), "no sample {name}");
    }
    for design in designs().filter(|d| wanted.is_empty() || wanted.contains(&d.id)) {
        let (_dir, s) = build(design.id);
        let doc = s.lock().unwrap().doc().document.clone();
        let profiles = s.lock().unwrap().profiles.clone();
        // Only the file a card shows needs a picture. A copy that somebody
        // saves gets one of its own.
        let shown = cards::all().any(|x| x.files[0].id == design.id);
        let pen = cards::ROWS[1].samples.iter();
        let pen = pen.flat_map(|x| x.files).any(|f| f.id == design.id);
        let thumbnail = shown.then(|| {
            let sheet = if pen { A4_MM } else { SHEET_MM };
            smaller(&sheet_of(&profiles, &doc, sheet, pen))
        });
        let bytes = flatcraft_core::project::to_archive(&doc, thumbnail.as_deref())
            .unwrap()
            .to_bytes()
            .unwrap();
        std::fs::write(file_of(design.id), bytes).unwrap();
    }
}

/// A sheet of A4 paper: width and height in mm.
const A4_MM: (f64, f64) = (210.0, 297.0);
/// A sheet for the blade, 12 x 12 inch.
const SHEET_MM: (f64, f64) = (304.8, 304.8);

/// The sheet of `size` that lies at the 0,0 of the mat: on the whole mat the
/// designs would be small and look alike. A design to cut is only outlines,
/// so its lines are as wide as in the picture of a job; the many lines of a
/// drawing with a `pen` would run into each other.
fn sheet_of(
    profiles: &flatcraft_device::ProfileStore,
    doc: &flatcraft_core::document::Document,
    size: (f64, f64),
    pen: bool,
) -> Vec<u8> {
    use flatcraft_engine::preview;
    let plotter = &profiles.plotter(&doc.job.plotter_id).unwrap();
    let light = flatcraft_device::DEFAULT_MAT_COLOR_LIGHT;
    let px = 2 * cards::PICTURE_PX as u32;
    let png = if pen {
        preview::render_document_png(plotter, doc, px, light)
    } else {
        let cut = preview::document_cut_geometry(plotter, doc, None);
        preview::render_job_png(plotter, doc, &cut, px, light, None)
    };
    let mat = image::load_from_memory(&png.unwrap()).unwrap();
    let (media, _) = flatcraft_engine::commands::effective_media(plotter, &doc.job).unwrap();
    let scale = f64::from(mat.height()) / media.height_mm;
    let px = |mm: f64| (mm * scale).round() as u32;
    let (x, y) = (px(media.grid.origin_x_mm), px(media.grid.origin_y_mm));
    let sheet = mat.crop_imm(x, y, px(size.0), px(size.1));
    let mut png = std::io::Cursor::new(Vec::new());
    sheet.write_to(&mut png, image::ImageFormat::Png).unwrap();
    png.into_inner()
}

/// The picture `png` as large as a card shows it, with 16 colours and packed
/// as small as it gets. Every copy of FlatCraft carries the samples.
fn smaller(png: &[u8]) -> Vec<u8> {
    let side = cards::PICTURE_PX as u32;
    let picture = image::load_from_memory(png)
        .unwrap()
        .resize(side, side, image::imageops::FilterType::Triangle)
        .to_rgb8();
    let mut count: BTreeMap<[u8; 3], f64> = BTreeMap::new();
    for p in picture.pixels() {
        *count.entry(p.0).or_default() += 1.0;
    }
    let far = |a: &[u8; 3], b: &[u8; 3]| -> f64 {
        let d = a.iter().zip(b).map(|(a, b)| f64::from(a.abs_diff(*b)));
        d.map(|d| d * d).sum()
    };
    // The most common colour, then always the one the picture would miss most.
    let mut colours: Vec<[u8; 3]> = Vec::new();
    while colours.len() < count.len().min(16) {
        let missed = |c: &[u8; 3], n: f64| match colours.iter().map(|k| far(c, k)).reduce(f64::min)
        {
            Some(d) => d * n.sqrt(),
            None => n,
        };
        let next = count
            .iter()
            .max_by(|a, b| missed(a.0, *a.1).total_cmp(&missed(b.0, *b.1)));
        colours.push(*next.unwrap().0);
    }
    let nearest = |p: &[u8; 3]| -> u8 {
        let all = 0..colours.len();
        all.min_by(|&a, &b| far(p, &colours[a]).total_cmp(&far(p, &colours[b])))
            .unwrap() as u8
    };
    let nearest: BTreeMap<[u8; 3], u8> = count.keys().map(|c| (*c, nearest(c))).collect();

    let (wide, high) = picture.dimensions();
    let mut pixels = Vec::new();
    for row in picture.rows() {
        let row: Vec<u8> = row.map(|p| nearest[&p.0]).collect();
        let two = |p: &[u8]| p[0] << 4 | p.get(1).unwrap_or(&0);
        pixels.extend(row.chunks(2).map(two));
    }
    let mut out = Vec::new();
    let mut file = png::Encoder::new(&mut out, wide, high);
    file.set_color(png::ColorType::Indexed);
    file.set_depth(png::BitDepth::Four);
    file.set_palette(colours.concat());
    file.set_compression(png::Compression::High);
    file.set_filter(png::Filter::NoFilter);
    let mut file = file.write_header().unwrap();
    file.write_image_data(&pixels).unwrap();
    file.finish().unwrap();
    out
}

// ---------------------------------------------------------------- all designs

/// What is built into the app is what lies in `assets/samples`.
fn the_bundled_files_are_untouched() {
    for file in cards::all().flat_map(|x| x.files) {
        assert_eq!(bytes_of(file.id), file.bytes, "{}", file.id);
    }
}

/// Every file, design and card belong together: no file is left over, no
/// name is there twice, and each file is on exactly one card.
#[test]
fn every_sample_file_has_one_design() {
    let mut ids: Vec<String> = designs().map(|d| d.id.to_string()).collect();
    ids.sort();
    let mut files: Vec<String> = std::fs::read_dir(file_of("x").parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter_map(|n| n.strip_suffix(".flatcraft").map(str::to_string))
        .collect();
    files.sort();
    assert_eq!(files, ids, "files and designs: run regenerate_samples");
    let mut shown: Vec<&str> = cards::all().flat_map(|x| x.files).map(|f| f.id).collect();
    shown.sort();
    assert_eq!(shown, ids, "each file is on exactly one card");
    the_bundled_files_are_untouched();
}

#[test]
fn the_bundled_samples_are_the_designs_of_this_file() {
    each_design(|design| {
        let (_dir, s) = build(design.id);
        let doc = s.lock().unwrap().doc().document.clone();
        let ours = flatcraft_core::project::to_archive(&doc, None).unwrap();
        let bundled = flatcraft_core::project::Archive::from_bytes(&bytes_of(design.id)).unwrap();
        if let Some(d) = differs(&ours.project, &bundled.project, design.id) {
            panic!("{d}: run regenerate_samples");
        }
        // A source file is named by the hash of its text, and the last
        // written digit of a coordinate (sin, cos, font outlines) can differ
        // between the maths libraries of two systems. So the texts are
        // compared, with a little room.
        let (mut a, mut b) = (Vec::new(), Vec::new());
        svg_files(&ours.project, &mut a);
        svg_files(&bundled.project, &mut b);
        assert_eq!(a.len(), b.len(), "{}: sources", design.id);
        for (x, y) in a.iter().zip(&b) {
            let x = std::str::from_utf8(&ours.sources[x]).unwrap();
            let y = std::str::from_utf8(&bundled.sources[y]).unwrap();
            assert!(
                same_svg(x, y),
                "{}: {x} differs from {y}: run regenerate_samples",
                design.id
            );
        }
    });
}

#[test]
fn every_sample_names_a_shipped_material() {
    let shipped = flatcraft_materials::Database::shipped();
    each_design(|design| {
        let (_dir, s) = open(design.id);
        let st = s.lock().unwrap();
        for step in &st.doc().document.job.steps {
            let id = &step.material_id;
            assert!(
                shipped.types.contains_key(id) || shipped.products.contains_key(id),
                "{}: {id} is no shipped material",
                design.id
            );
            assert!(
                shipped.types.contains_key(&step.material_type),
                "{}: {id} has no type ({:?})",
                design.id,
                step.material_type
            );
            assert!(!step.material_name.is_empty(), "{}: {id}", design.id);
        }
    });
}

#[test]
fn every_sample_loads_plans_without_warnings_and_fits_the_default_mat() {
    each_design(|design| {
        let id = design.id;
        let text = project_json(&bytes_of(id)).to_string();
        assert!(!text.contains("/Users"), "{id}");
        assert!(!text.contains("\"link\""), "{id} has a file link");
        let (_dir, s) = open(id);
        let mut st = s.lock().unwrap();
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
                "{id}: {} at {b} is outside {area}",
                o["name"]
            );
        }
        // Each step is a job of its own, with its own tool and material.
        let steps: Vec<_> = st.doc().document.job.steps.iter().map(|x| x.id).collect();
        for step in steps {
            let input = flatcraft_engine::job::JobInput::of_step(&st, step).unwrap();
            let job = flatcraft_engine::job::build_input(&input)
                .unwrap_or_else(|e| panic!("{id}, step {}: {e}", step.0));
            assert!(!job.plan.toolpaths.is_empty(), "{id}, step {}", step.0);
            let warnings = &job.warnings;
            assert!(warnings.is_empty(), "{id}, step {}: {warnings:?}", step.0);
        }
    });
}

/// Every cut stroke and every gap is as wide as the material needs
/// ([`limit_mm`]): 1 mm on vinyl and iron-on, less on card and paper.
#[test]
fn every_cut_stroke_and_gap_is_wide_enough_for_its_material() {
    each_design(|design| {
        let (_dir, s) = open(design.id);
        let narrow = design.not_accepted(narrow_places(&BladeLines::of(&s)));
        assert!(narrow.is_empty(), "{}: {narrow:#?}", design.id);
    });
}

/// No part of vinyl or iron-on, design or waste, is too small to hold.
#[test]
fn every_part_can_be_weeded() {
    each_design(|design| {
        let (_dir, s) = open(design.id);
        let small = small_parts(&BladeLines::of(&s));
        let known = design.small_letter_parts;
        assert_eq!(small.len(), known, "{}: {small:#?}", design.id);
    });
}

/// Every line of outlined lettering in the designs: the ink-trap fill leaves
/// no narrow place and keeps every counter.
#[test]
fn the_ink_trap_fill_closes_the_slits_and_keeps_the_counters() {
    // (narrow places, number of cut lines) of `body` on `material`.
    let check = |body: &str, material: &str| {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        run(&s, "job.set_material", json!({ "id": material }));
        import(&s, "Letters", body);
        let blade = BladeLines::of(&s);
        (narrow_places(&blade), blade.lines.len())
    };
    let slits = std::sync::atomic::AtomicUsize::new(0);
    each_design(|design| {
        LETTERING.with(|l| l.borrow_mut().clear());
        let (_dir, s) = build(design.id);
        // The material of the step that asks for the least: which step a
        // line of letters is in is for the check of the whole design.
        let steps = s.lock().unwrap().doc().document.job.steps.clone();
        let material = steps
            .iter()
            .map(|step| &step.material_id)
            .min_by(|a, b| limit_mm(a).total_cmp(&limit_mm(b)))
            .unwrap();
        for text in LETTERING.with(|l| l.borrow().clone()) {
            let (before, contours) = check(&outlined_with(&text, false), material);
            let (after, filled) = check(&outlined(&text), material);
            if !before.is_empty() {
                slits.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
            assert!(after.is_empty(), "{}: {text}: {after:?}", design.id);
            assert_eq!(filled, contours, "every counter stays: {text}");
        }
    });
    assert!(
        slits.into_inner() > 0,
        "Plex has slits under 1 mm the fill closes"
    );
}

#[test]
fn a_sample_opens_as_an_untitled_copy() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let [first, second, ..] = cards::ROWS[0].samples else {
        panic!("two cards at least");
    };
    let objects = {
        let (_dir, s) = open(first.files[0].id);
        let st = s.lock().unwrap();
        st.doc().document.objects.len()
    };
    let picker = FakePicker::default();
    let requests = picker.requests.clone();
    // Tall enough for the samples.
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1400.0], 4, |a| {
        a.with_file_picker(picker)
    });
    h.get_by_role_and_label(Role::Button, first.title).click();
    wait_for_source_check(&mut h);
    {
        let st = s.lock().unwrap();
        assert_eq!(st.docs.len(), 1, "the empty start document is used");
        assert!(st.doc().path.is_none(), "untitled");
        assert_eq!(st.doc().document.objects.len(), objects);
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
    h.get_by_role_and_label(Role::Button, second.title).click();
    wait_for_source_check(&mut h);
    assert_eq!(s.lock().unwrap().docs.len(), 2);
    // Nothing was written next to the samples or in the project folder.
    the_bundled_files_are_untouched();
}

#[test]
fn sample_pictures_come_from_the_sample_files() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_with(&dir, s.clone(), |a| a.with_inline_pictures(false));
    wait_until(&mut h, |a| a.ui.home.busy());
    for sample in cards::all() {
        let file = &sample.files[0];
        let (_, thumb) = &app(&h).ui.home.thumbs[&cards::picture_id(sample)];
        let flatcraft::ui::home::Thumb::Ready(tex) = thumb else {
            panic!("{} has no picture: {thumb:?}", file.id);
        };
        let png = flatcraft_core::project::thumbnail_from_bytes(file.bytes)
            .unwrap()
            .unwrap_or_else(|| panic!("{} has no picture in its file", file.id));
        let there = image::load_from_memory(&png).unwrap();
        assert_eq!(
            tex.resolution(),
            [there.width() as usize, there.height() as usize],
            "{}",
            file.id
        );
        // The picture shows the sheet, not the mat around it.
        let mut pens = cards::ROWS[1].samples.iter();
        let pen = pens.any(|x| x.title == sample.title);
        let (w, h) = if pen { A4_MM } else { SHEET_MM };
        let shape = f64::from(there.width()) / f64::from(there.height());
        assert!((shape - w / h).abs() < 0.01, "{}: {shape}", file.id);
        // No card shows the other files of a choice, so they carry none.
        for other in &sample.files[1..] {
            let png = flatcraft_core::project::thumbnail_from_bytes(other.bytes).unwrap();
            assert!(png.is_none(), "{} has a picture nobody sees", other.id);
        }
    }
    // Nothing is written to the config dir.
    assert!(!dir.path().join("thumbnails").exists());
}
