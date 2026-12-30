//! The pictures of jobs, large enough to know the job by: the picture of a
//! job without a plan in Jobs, the fit of a plan to the mat and to the
//! job, and the card that shows a thumbnail of the Journal large.

use crate::common;

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use common::jobs::step_until;
use common::prepare::drag;
use common::{AppHarness, RunPlan as _, app, app_mut, double_click_at, harness_sized, session};
use egui::accesskit::Role;
use egui::{Rect, Vec2, vec2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::jobs::{self as jb, preview};
use flatcraft::ui::{Workspace, job_picture};
use flatcraft_engine::cutlog::{self, CutEntry};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

// ---------------------------------------------------------------- helpers

/// A cut of FlatCraft 0.3.0 without data to run it again.
const LINE: &str = r#"{"kind":"cut","id":"e","date":"2026-12-10T10:00:00Z","document":"Bee","plotter_id":"file-output-gpgl-cameo2","plotter":"File Output (GPGL, Cameo 2)","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Mat 12x12","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":1200,"toolpaths":3,"cut_mm":400.0,"travel_mm":120.0},"target":{"kind":"usb"},"machine_id":"m-0123456789abcdef","machine":"Attic","end":{"state":"done"}}"#;

const LARGE_WINDOW: [f32; 2] = [1600.0, 1000.0];

fn png(w: u32, h: u32) -> Vec<u8> {
    let mut p = tiny_skia::Pixmap::new(w, h).unwrap();
    p.fill(tiny_skia::Color::from_rgba8(200, 60, 40, 255));
    p.encode_png().unwrap()
}

/// Logs a job named `document` as job `i`, a later one with a higher `i`,
/// with `picture` as its picture.
fn log(dir: &tempfile::TempDir, i: usize, document: &str, picture: Option<&[u8]>) {
    let mut e: CutEntry = serde_json::from_str(LINE).unwrap();
    e.id = format!("e{i:03}");
    e.document = document.into();
    e.date = jiff::Timestamp::from_second(1_765_000_000 + 60 * i as i64)
        .unwrap()
        .to_string();
    e.thumbnail = picture.map(|p| cutlog::write_thumbnail(dir.path(), &e.id, p).unwrap());
    cutlog::append(dir.path(), &e).unwrap();
}

fn window(dir: &tempfile::TempDir, size: [f32; 2]) -> AppHarness {
    let mut h = harness_sized(dir, session(dir), size, 8, |a| a);
    h.run_plan();
    h
}

fn to_jobs(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Jobs;
    h.run_plan();
    h.run_plan();
}

/// Jobs in a window of `size` with one old job "Bee" and its `w` x `h`
/// picture.
fn old_job(size: [f32; 2], w: u32, h: u32) -> (tempfile::TempDir, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, 1, "Bee", Some(&png(w, h)));
    let mut win = window(&dir, size);
    to_jobs(&mut win);
    (dir, win)
}

/// Where the picture in Jobs shows.
fn picture(h: &AppHarness) -> Rect {
    h.get_by_role_and_label(Role::Image, preview::PICTURE_NAME)
        .rect()
}

fn text(h: &AppHarness, label: &str) -> Rect {
    h.query_all_by_label(label)
        .find(|n| n.accesskit_node().role() == Role::Label)
        .unwrap_or_else(|| panic!("no {label:?}"))
        .rect()
}

fn area(h: &AppHarness) -> Rect {
    app(h).ui.jobs.preview.rect.unwrap()
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.5
}

/// Double-clicks at `at`, once the clicks before are too old to count.
fn double_click(h: &mut AppHarness, at: egui::Pos2) {
    h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    for _ in 0..12 {
        h.step();
    }
    double_click_at(h, at);
    h.run_plan();
}

/// Turns the mouse wheel by `lines` over the middle of the preview.
fn wheel(h: &mut AppHarness, lines: f32) {
    let at = area(h).center();
    h.hover_at(at);
    h.event(egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(0.0, lines),
        phase: egui::TouchPhase::Move,
        source: egui::MouseWheelSource::Wheel,
        modifiers: egui::Modifiers::NONE,
    });
    h.run_plan();
}

const LABEL: &str = "Attic · Mat 12x12";

/// The picture stands between the machine and mat and the line that says
/// why there is no plan, inside the preview, as large as fits.
#[track_caller]
fn is_fitted(h: &AppHarness, proportion: f32) {
    let (at, area) = (picture(h), area(h));
    let (label, note) = (text(h, LABEL), text(h, preview::NO_PLAN_LOGGED));
    assert!(area.contains_rect(label) && area.contains_rect(note));
    assert!(area.contains_rect(at), "{at:?} in {area:?}");
    assert!(label.bottom() <= at.top(), "{label:?} above {at:?}");
    assert!(at.bottom() <= note.top(), "{note:?} under {at:?}");
    assert!(near(at.width() / at.height() * 100.0, proportion * 100.0));
    assert!(near(at.center().x, area.center().x));
    // One of the two sides is used up: 48 points from the top and 12 above
    // the note, or 24 on the left and the right.
    let room = vec2(area.width() - 48.0, note.top() - 12.0 - area.top() - 48.0);
    assert!(
        near(at.width(), room.x) || near(at.height(), room.y),
        "{at:?} in {room:?}"
    );
}

// ---------------------------------------------------------------- the picture in Jobs

#[test]
fn an_old_picture_fills_the_room_of_a_large_window() {
    let (_d, h) = old_job(LARGE_WINDOW, 320, 320);
    is_fitted(&h, 1.0);
    let at = picture(&h);
    assert!(at.height() > 700.0, "{at:?}: more than twice its pixels");
    // A wide and a high one, and the size of today.
    for (w, ht) in [(320, 80), (100, 320), (1024, 1024)] {
        let (_d, h) = old_job(LARGE_WINDOW, w, ht);
        is_fitted(&h, w as f32 / ht as f32);
    }
}

#[test]
fn a_small_window_shows_the_label_the_picture_and_the_note() {
    let (_d, h) = old_job([900.0, 600.0], 320, 320);
    is_fitted(&h, 1.0);
    assert!(picture(&h).height() > 200.0);
}

#[test]
fn the_picture_pans_and_zooms_and_stays_off_the_texts() {
    let (_d, mut h) = old_job(LARGE_WINDOW, 320, 320);
    let fitted = app(&h).ui.jobs.preview.view;
    let (label, note) = (text(&h, LABEL), text(&h, preview::NO_PLAN_LOGGED));
    wheel(&mut h, 5.0);
    let zoomed = app(&h).ui.jobs.preview.view;
    assert!(zoomed.px_per_mm > fitted.px_per_mm * 1.3, "{zoomed:?}");
    // Larger than its room, it is cut off there.
    let at = picture(&h);
    assert!(label.bottom() <= at.top() && at.bottom() <= note.top());
    let drawn: Vec<Rect> = clipped_images(&h, at.center());
    assert!(!drawn.is_empty());
    for r in drawn {
        assert!(
            label.bottom() <= r.top() && r.bottom() <= note.top(),
            "{r:?} over {label:?} or {note:?}"
        );
    }
    assert_eq!(text(&h, LABEL), label, "the texts stay in place");
    assert_eq!(text(&h, preview::NO_PLAN_LOGGED), note);
    // A drag moves it.
    let from = area(&h).center();
    drag(&mut h, from, from + vec2(60.0, 40.0));
    let moved = app(&h).ui.jobs.preview.view;
    assert!(
        (moved.offset - zoomed.offset - vec2(60.0, 40.0)).length() < 1.0,
        "{zoomed:?} -> {moved:?}"
    );
    // A double-click and the button show it whole again.
    double_click(&mut h, from);
    assert_eq!(app(&h).ui.jobs.preview.view, fitted);
    wheel(&mut h, 5.0);
    h.get_by_label(preview::ZOOM_TO_FIT).click();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.preview.view, fitted);
    is_fitted(&h, 1.0);
}

/// The visible parts of the images painted over `at`.
fn clipped_images(h: &AppHarness, at: egui::Pos2) -> Vec<Rect> {
    // output: the shapes, painted again in every frame
    h.output()
        .shapes
        .iter()
        .filter_map(|c| {
            let r = c.shape.visual_bounding_rect().intersect(c.clip_rect);
            let image = match &c.shape {
                egui::Shape::Mesh(m) => m.texture_id != egui::TextureId::default(),
                egui::Shape::Rect(r) => r.brush.is_some(),
                _ => false,
            };
            (image && r.contains(at)).then_some(r)
        })
        .collect()
}

#[test]
fn the_picture_follows_the_window_until_the_person_moves_it() {
    let (_d, mut h) = old_job([1200.0, 800.0], 320, 320);
    let small = picture(&h);
    h.set_size(Vec2::from(LARGE_WINDOW));
    h.run_plan();
    is_fitted(&h, 1.0);
    assert!(picture(&h).height() > small.height() + 150.0);
    wheel(&mut h, 3.0);
    let mine = app(&h).ui.jobs.preview.view;
    h.set_size(vec2(1200.0, 800.0));
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.preview.view, mine);
}

#[test]
fn a_new_pick_fits_its_picture() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, 1, "Bee", Some(&png(320, 320)));
    log(&dir, 2, "Fox", Some(&png(1024, 512)));
    let mut h = window(&dir, LARGE_WINDOW);
    to_jobs(&mut h);
    is_fitted(&h, 2.0);
    wheel(&mut h, 4.0);
    for (name, proportion) in [("Bee", 1.0), ("Fox", 2.0)] {
        h.get_by_role_and_label(Role::ListItem, name).click();
        h.run_plan();
        h.run_plan();
        is_fitted(&h, proportion);
    }
}

#[test]
fn a_job_without_a_picture_says_so_in_the_middle() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, 1, "Bee", None);
    let mut h = window(&dir, LARGE_WINDOW);
    to_jobs(&mut h);
    let note = text(&h, preview::NO_PLAN_LOGGED);
    assert!((note.center().y - area(&h).center().y).abs() < 40.0);
    assert!(h.query_by_label(preview::ZOOM_TO_FIT).is_none());
}

// ---------------------------------------------------------------- the design on the picture

/// A job picture as FlatCraft draws it: a circle of `mm` millimetres at
/// the middle `at` of a mat of 305 x 330 mm. `old`: as up to 0.3.1, with
/// 320 pixels and without a word where the design is. With it, the
/// smallest box (in shares of the picture) that holds the circle.
fn drawn(mm: f64, at: [f64; 2], old: bool) -> (Vec<u8>, Rect) {
    use flatcraft_engine::preview;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut s = s.lock().unwrap();
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300"><circle cx="{}" cy="{}" r="{}" fill="none" stroke="#222"/></svg>"##,
        at[0],
        at[1],
        mm / 2.0
    );
    s.execute(
        "object.import_svg",
        json!({ "svg": svg, "name": "circle" }),
        Origin::User,
    )
    .unwrap();
    let doc = s.doc().document.clone();
    let plotter = s.profiles.plotter(&doc.job.plotter_id).unwrap();
    let cut = preview::document_cut_geometry(&plotter, &doc, None);
    let white = [255; 3];
    let png = if old {
        preview::render_document_png_cut(&plotter, &doc, &cut, 320, white)
    } else {
        preview::render_job_png(&plotter, &doc, &cut, 1024, white, None)
    };
    let m = plotter.media_or_first(&doc.job.media_id).unwrap().0;
    let on = |x: f64, y: f64| {
        egui::pos2(
            ((x + m.grid.origin_x_mm) / m.width_mm) as f32,
            ((y + m.grid.origin_y_mm) / m.height_mm) as f32,
        )
    };
    let r = mm / 2.0;
    let on = Rect::from_min_max(on(at[0] - r, at[1] - r), on(at[0] + r, at[1] + r));
    (png.unwrap(), on)
}

/// The box of the ink (nearly black) on `image`, in shares of it.
fn ink(image: &egui::ColorImage) -> Rect {
    let mut b = Rect::NOTHING;
    for (i, c) in image.pixels().iter().enumerate() {
        if c.r().max(c.g()).max(c.b()) < 0x50 {
            let (x, y) = (i % image.width(), i / image.width());
            b.extend_with(egui::pos2(
                x as f32 / image.width() as f32,
                y as f32 / image.height() as f32,
            ));
        }
    }
    b
}

/// Hovers the one job of a journal with the picture `png` and gives the
/// card's rect and the ink on its picture.
fn card_of(png: &[u8]) -> (Rect, Rect) {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, 1, "Bee", Some(png));
    let mut h = window(&dir, [1400.0, 900.0]);
    open(&mut h);
    rest_on(&mut h, "Bee");
    let r = card_is_right(&h, "Bee");
    let image = job_picture::for_card(png).unwrap();
    let (_, held) = app(&h).ui.journal.large_held().unwrap();
    assert_eq!(held, [image.width(), image.height()], "the same picture");
    (r, ink(&image))
}

/// A person looks for the bee, not for the mat: a small design in the
/// corner of a large mat fills the card, on a new picture and on an old
/// one.
#[test]
fn the_card_shows_the_design_and_not_the_mat() {
    for old in [false, true] {
        let (png, _) = drawn(60.0, [45.0, 50.0], old);
        let (card, ink) = card_of(&png);
        assert!(near(card.width(), 320.0) && near(card.height(), 320.0));
        assert!(ink.width() > 0.7 && ink.height() > 0.7, "{old}: {ink:?}");
        // There is a little of the mat around it.
        assert!(ink.min.x > 0.02 && ink.max.x < 0.98, "{old}: {ink:?}");
        assert!(ink.min.y > 0.02 && ink.max.y < 0.98, "{old}: {ink:?}");
    }
}

#[test]
fn a_tiny_design_is_not_blown_up_without_limit() {
    // 6 mm are 6 pixels of an old picture: at most 4 points for each.
    let (png, _) = drawn(6.0, [150.0, 150.0], true);
    let (_, ink) = card_of(&png);
    assert!((0.05..0.15).contains(&ink.width()), "{ink:?}");
}

#[test]
fn a_design_as_large_as_the_mat_shows_whole() {
    for old in [false, true] {
        let (png, _) = drawn(280.0, [150.0, 150.0], old);
        let (card, _) = card_of(&png);
        // The whole mat is higher than wide; a part would be square.
        let p = tiny_skia::Pixmap::decode_png(&png).unwrap();
        let want = p.width() as f32 / p.height() as f32;
        assert!(want < 0.95);
        let is = card.width() / card.height();
        assert!((is - want).abs() < 0.01, "{old}: {is} not {want}");
    }
}

/// "Zoom to the job" and the double-click show the design on the picture
/// of a job without a plan, and the whole picture again.
#[test]
fn the_picture_in_jobs_fits_the_design_too() {
    for old in [false, true] {
        let (png, on) = drawn(40.0, [60.0, 230.0], old);
        let dir = tempfile::tempdir().unwrap();
        log(&dir, 1, "Bee", Some(&png));
        let mut h = window(&dir, LARGE_WINDOW);
        to_jobs(&mut h);
        let middle = area(&h).center();
        let whole = app(&h).ui.jobs.preview.view;
        let first = picture(&h);
        assert!(first.height() > 700.0, "the whole picture comes first");
        let button = h.get_by_label(preview::ZOOM_TO_JOB);
        assert!(!button.accesskit_node().is_disabled());
        button.click();
        h.run_plan();
        let job = app(&h).ui.jobs.preview.view;
        // The box of the design on the screen, from the fitted picture.
        let zoom = job.px_per_mm / whole.px_per_mm;
        let to = |p: egui::Pos2| {
            let on_whole = first.min + p.to_vec2() * first.size();
            job.offset.to_pos2() + (on_whole - whole.offset.to_pos2()) * zoom
        };
        let at = Rect::from_min_max(to(on.min), to(on.max));
        let room = Rect::from_min_max(
            egui::pos2(area(&h).left(), text(&h, LABEL).bottom()),
            egui::pos2(area(&h).right(), text(&h, preview::NO_PLAN_LOGGED).top()),
        );
        assert!(room.contains_rect(at), "{at:?} in {room:?}");
        assert!(at.height() > 0.4 * room.height(), "{at:?} in {room:?}");
        double_click(&mut h, middle);
        assert_eq!(app(&h).ui.jobs.preview.view, whole);
        double_click(&mut h, middle);
        assert_eq!(app(&h).ui.jobs.preview.view, job);
    }
}

// ---------------------------------------------------------------- the plan in Jobs

/// Jobs with a job of a 40 x 30 mm rectangle that went to a file.
fn planned_job(size: [f32; 2]) -> (tempfile::TempDir, AppHarness) {
    const RECT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="40" height="30"/></svg>"#;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let run = |s: &SharedSession, id: &str, params| {
        s.lock().unwrap().execute(id, params, Origin::User).unwrap();
    };
    run(
        &s,
        "object.import_svg",
        json!({ "svg": RECT, "name": "rect" }),
    );
    let machine = common::jobs::test_machine(&s);
    common::held::send(&s, &machine);
    let mut h = harness_sized(&dir, s, size, 8, |a| a);
    h.run_plan();
    to_jobs(&mut h);
    (dir, h)
}

/// Where the 40 x 30 mm rectangle shows.
fn job_box(h: &AppHarness) -> Rect {
    app(h)
        .ui
        .jobs
        .preview
        .view
        .rect_to_screen(kurbo::Rect::new(20.0, 20.0, 60.0, 50.0))
}

#[test]
fn a_plan_fits_the_job_and_the_mat_again() {
    let (_d, mut h) = planned_job(LARGE_WINDOW);
    let mat = app(&h).ui.jobs.preview.view;
    let empty = area(&h).center();
    assert!(job_box(&h).width() < 150.0, "the whole mat comes first");
    double_click(&mut h, empty);
    let job = app(&h).ui.jobs.preview.view;
    let at = job_box(&h);
    let area = area(&h);
    assert!(area.contains_rect(at), "{at:?} in {area:?}");
    assert!(at.height() > 0.75 * area.height(), "{at:?} in {area:?}");
    // The arrows' texts and the machine and mat have room beside it.
    let label = h
        .query_all_by_label_contains(" · Mat 12x12")
        .find(|n| area.contains_rect(n.rect()))
        .expect("the machine and mat")
        .rect();
    for r in ["40 mm", "30 mm"].map(|l| text(&h, l)) {
        assert!(area.contains_rect(r), "{r:?} in {area:?}");
        assert!(!r.intersects(label), "{r:?} over {label:?}");
        for b in [preview::ZOOM_TO_FIT, preview::ZOOM_TO_JOB] {
            let b = h.get_by_label(b).rect();
            assert!(!r.intersects(b), "{r:?} over {b:?}");
        }
    }
    // Over the mat the machine and mat stand on a plate of the panel's
    // colour, to be read on any mat.
    let panel = app(&h).tokens.panel;
    assert!(
        common::painted(&h).iter().any(|s| match s {
            egui::Shape::Rect(r) => {
                r.fill == panel
                    && r.rect.height() < 2.0 * label.height()
                    && r.rect.contains_rect(label.shrink(1.0))
            }
            _ => false,
        }),
        "no plate under {label:?}"
    );
    double_click(&mut h, empty);
    assert_eq!(app(&h).ui.jobs.preview.view, mat);
    // The buttons do the same, also after a zoom of the person.
    h.get_by_label(preview::ZOOM_TO_JOB).click();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.preview.view, job);
    wheel(&mut h, 2.0);
    assert_ne!(app(&h).ui.jobs.preview.view, job);
    h.get_by_label(preview::ZOOM_TO_FIT).click();
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.preview.view, mat);
}

#[test]
fn a_plan_follows_the_window_until_the_person_moves_it() {
    let (_d, mut h) = planned_job([1200.0, 800.0]);
    let small = job_box(&h).width();
    h.set_size(Vec2::from(LARGE_WINDOW));
    h.run_plan();
    assert!(job_box(&h).width() > small * 1.2);
    wheel(&mut h, 3.0);
    let mine = app(&h).ui.jobs.preview.view;
    h.set_size(vec2(1200.0, 800.0));
    h.run_plan();
    assert_eq!(app(&h).ui.jobs.preview.view, mine);
}

#[test]
fn the_zoom_buttons_say_what_they_do_and_why_one_is_dimmed() {
    assert_eq!(
        preview::ZOOM_TO_FIT,
        flatcraft::ui::tools::by_id("zoom.fit").unwrap().title,
        "the same name as in Layout"
    );
    for (mut h, _d, name, card) in [
        {
            let (d, h) = planned_job(LARGE_WINDOW);
            (h, d, preview::ZOOM_TO_JOB, preview::ZOOM_TO_JOB_CARD)
        },
        {
            let (d, h) = planned_job(LARGE_WINDOW);
            (h, d, preview::ZOOM_TO_FIT, preview::ZOOM_TO_FIT_CARD)
        },
        {
            let (d, h) = old_job(LARGE_WINDOW, 320, 320);
            (h, d, preview::ZOOM_TO_JOB, preview::NO_PART)
        },
        {
            let (d, h) = old_job(LARGE_WINDOW, 320, 320);
            (
                h,
                d,
                preview::ZOOM_TO_FIT,
                preview::ZOOM_TO_FIT_PICTURE_CARD,
            )
        },
    ] {
        h.ctx
            .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
        let dimmed = h.get_by_label(name).accesskit_node().is_disabled();
        assert_eq!(dimmed, card == preview::NO_PART, "{name}");
        h.get_by_label(name).hover();
        h.run_plan();
        h.run_plan();
        let shown = flatcraft::ui::groups::full(card);
        assert!(h.query_all_by_label(&shown).next().is_some(), "{card}");
    }
}

// ---------------------------------------------------------------- the card in the Journal

/// The Journal over `n` jobs "Job <i>", each with its own picture of
/// `picture` pixels.
fn journal(size: [f32; 2], n: usize, picture: (u32, u32)) -> (tempfile::TempDir, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let bytes = png(picture.0, picture.1);
    for i in 0..n {
        log(&dir, i, &format!("Job {i}"), Some(&bytes));
    }
    let mut h = window(&dir, size);
    open(&mut h);
    (dir, h)
}

fn open(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Journal;
    h.step();
    step_until(h, "the journal is read", |h| !app(h).ui.journal.loading());
    h.run_plan();
    h.run_plan();
}

/// The thumbnail of the job `name` in the list.
fn thumb(h: &AppHarness, name: &str) -> Rect {
    images(h, name)
        .into_iter()
        .find(|r| near(r.width(), jb::THUMB) && near(r.height(), jb::THUMB))
        .unwrap_or_else(|| panic!("no thumbnail of {name}"))
}

fn images(h: &AppHarness, name: &str) -> Vec<Rect> {
    h.query_all_by_role_and_label(Role::Image, &job_picture::picture_name(name))
        .map(|n| n.rect())
        .collect()
}

/// The large picture of the job `name` in its hover card.
fn card(h: &AppHarness, name: &str) -> Option<Rect> {
    images(h, name)
        .into_iter()
        .find(|r| r.width().max(r.height()) > 2.0 * jb::THUMB)
}

/// Rests the mouse on the thumbnail of `name` until its card shows.
fn rest_on(h: &mut AppHarness, name: &str) {
    let at = thumb(h, name).center();
    h.hover_at(at);
    let what = format!("the card of {name}");
    step_until(h, &what, |h| card(h, name).is_some());
    h.run_plan();
}

/// The picture of `name` is `side` points on its larger side, inside the
/// window with its name under it, and leaves its row free.
#[track_caller]
fn card_is_right(h: &AppHarness, name: &str) -> Rect {
    let r = card(h, name).unwrap_or_else(|| panic!("no card of {name}"));
    let window = h.ctx.content_rect();
    assert!(window.contains_rect(r), "{r:?} in {window:?}");
    let row = thumb(h, name);
    let row = Rect::from_center_size(row.center(), vec2(2000.0, jb::ROW_H));
    assert!(!r.intersects(row), "{r:?} covers its row {row:?}");
    let caption = h
        .query_all_by_label(name)
        .map(|n| n.rect())
        .find(|t| t.top() >= r.bottom() && t.top() < r.bottom() + 12.0)
        .unwrap_or_else(|| panic!("no name under the picture {r:?}"));
    assert!(window.contains_rect(caption), "{caption:?}");
    assert!(!caption.intersects(row), "{caption:?} covers its row");
    r
}

#[test]
fn resting_on_a_thumbnail_shows_it_large() {
    // The old size and the one of today give the same card.
    for px in [320, 1024] {
        let (_d, mut h) = journal([1400.0, 900.0], 5, (px, px));
        let at = thumb(&h, "Job 4").center();
        h.hover_at(at);
        h.step();
        assert!(card(&h, "Job 4").is_none(), "only after the usual delay");
        rest_on(&mut h, "Job 4");
        let r = card_is_right(&h, "Job 4");
        assert!(near(r.width(), job_picture::HOVER), "{r:?}");
        assert!(near(r.height(), job_picture::HOVER), "{r:?}");
        // Read as sharp as the file has it, at most two pixels a point.
        let (_, held) = app(&h).ui.journal.large_held().expect("the large one");
        assert_eq!(held, [px.min(640) as usize; 2]);
        // It goes with the mouse.
        h.hover_at(at + vec2(300.0, 0.0));
        h.run_plan();
        assert!(card(&h, "Job 4").is_none());
    }
}

#[test]
fn the_card_stays_inside_the_window_from_the_first_row_to_the_last() {
    for size in [[1400.0, 900.0], [900.0, 600.0]] {
        for px in [(1024, 1024), (1024, 200), (200, 1024)] {
            let (_d, mut h) = journal(size, 10, px);
            for i in [9, 5, 0] {
                let name = format!("Job {i}");
                rest_on(&mut h, &name);
                let r = card_is_right(&h, &name);
                let (is, want) = (r.width() / r.height(), px.0 as f32 / px.1 as f32);
                assert!((is / want - 1.0).abs() < 0.03, "{r:?} of {px:?}");
            }
        }
    }
}

#[test]
fn a_click_goes_through_to_the_rows() {
    let (_d, mut h) = journal([1400.0, 900.0], 8, (320, 320));
    rest_on(&mut h, "Job 7");
    let r = card(&h, "Job 7").unwrap();
    let under = thumb(&h, "Job 5");
    assert!(r.contains(under.center()), "the card is over the row");
    common::click_at(&mut h, under.center());
    h.run_plan();
    assert_eq!(app(&h).ui.journal.picked(), ["e005"]);
}

#[test]
fn a_row_without_a_picture_shows_no_card() {
    let dir = tempfile::tempdir().unwrap();
    log(&dir, 1, "None", None);
    log(&dir, 2, "Broken", Some(&png(320, 320)[..200]));
    log(&dir, 3, "Text", Some(b"not a picture"));
    log(&dir, 4, "Gone", Some(&png(320, 320)));
    std::fs::remove_file(dir.path().join(cutlog::THUMBNAIL_DIR).join("e004.png")).unwrap();
    let mut h = window(&dir, [1400.0, 900.0]);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    open(&mut h);
    for name in ["None", "Broken", "Text", "Gone"] {
        let at = thumb(&h, name).center();
        h.hover_at(at);
        h.run_plan();
        h.run_plan();
        assert!(card(&h, name).is_none(), "{name}");
        assert_eq!(images(&h, name).len(), 1, "{name}: only its thumbnail");
    }
}

/// A picture reader that counts how many read at the same time, and waits
/// for a word before each read.
struct Slow {
    go: Mutex<mpsc::Receiver<()>>,
    now: AtomicUsize,
    most: AtomicUsize,
}

fn slow() -> (mpsc::Sender<()>, Arc<Slow>, job_picture::Reader) {
    let (tx, rx) = mpsc::channel();
    let slow = Arc::new(Slow {
        go: Mutex::new(rx),
        now: AtomicUsize::new(0),
        most: AtomicUsize::new(0),
    });
    let s = Arc::clone(&slow);
    let reader = move |file: &Path| {
        let now = s.now.fetch_add(1, Ordering::SeqCst) + 1;
        s.most.fetch_max(now, Ordering::SeqCst);
        // Without a word any more it reads at once.
        let _ = s.go.lock().unwrap().recv();
        s.now.fetch_sub(1, Ordering::SeqCst);
        std::fs::read(file).ok()
    };
    (tx, slow, Arc::new(reader))
}

#[test]
fn a_drive_that_hangs_holds_no_frame() {
    let dir = tempfile::tempdir().unwrap();
    for i in 0..30 {
        log(&dir, i, &format!("Job {i}"), Some(&png(320, 320)));
    }
    let mut h = window(&dir, [1400.0, 900.0]);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let (go, slow, reader) = slow();
    let w = std::mem::take(&mut app_mut(&mut h).ui.journal);
    app_mut(&mut h).ui.journal = w.with_picture_reader(reader);
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    // The window goes on: the rows come while no picture does.
    // Until they are drawn: a window is not visible in its first frame.
    step_until(&mut h, "the rows", |h| {
        (20..30).all(|i| !images(h, &format!("Job {i}")).is_empty())
    });
    for i in (20..30).rev() {
        let at = thumb(&h, &format!("Job {i}")).center();
        h.hover_at(at);
        h.step();
    }
    assert_eq!(app(&h).ui.journal.thumbs_held(), 0);
    // However many rows wait, one read runs.
    step_until(&mut h, "a read", |_| slow.now.load(Ordering::SeqCst) > 0);
    assert_eq!(slow.most.load(Ordering::SeqCst), 1);
    // The drive answers again: the pictures come, also the large one.
    drop(go);
    step_until(&mut h, "the row pictures", |h| {
        app(h).ui.journal.thumbs_held() > 10
    });
    rest_on(&mut h, "Job 25");
    // The rows' read and the one large picture, never more.
    assert!(slow.most.load(Ordering::SeqCst) <= 2);
}

/// The mouse goes over the rows faster than their pictures are read: each
/// card shows the picture of its own row.
#[test]
fn each_card_shows_the_picture_of_its_row() {
    let dir = tempfile::tempdir().unwrap();
    let height = |i: usize| 100 + 60 * i;
    for i in 0..8 {
        let own = png(400, height(i) as u32);
        log(&dir, i, &format!("Job {i}"), Some(&own));
    }
    let mut h = window(&dir, [1400.0, 900.0]);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    open(&mut h);
    for round in 0..3 {
        for i in 0..8 {
            let name = format!("Job {i}");
            let at = thumb(&h, &name).center();
            h.hover_at(at);
            h.step();
            if (i + round) % 3 != 0 {
                continue;
            }
            h.run_plan();
            rest_on(&mut h, &name);
            let r = card(&h, &name).unwrap();
            let want = 400.0 / height(i) as f32;
            let is = r.width() / r.height();
            assert!((is / want - 1.0).abs() < 0.03, "{name}: {r:?}");
            let (_, held) = app(&h).ui.journal.large_held().unwrap();
            assert_eq!(held, [400, height(i)], "{name}");
        }
    }
}

#[test]
fn one_large_picture_is_held_however_many_rows_the_mouse_passes() {
    let (_d, mut h) = journal([1400.0, 900.0], 12, (1024, 1024));
    for i in (0..12).rev() {
        rest_on(&mut h, &format!("Job {i}"));
        let held = app(&h).ui.journal.large_held();
        let (file, _) = held.expect("a large picture");
        assert!(file.ends_with(&format!("e{i:03}.png")), "{file}");
    }
    // The textures of the window: the large one is the only one over the
    // size of a row's.
    let large = h
        .ctx
        .tex_manager()
        .read()
        .allocated()
        .filter(|(_, t)| t.name.starts_with("flatcraft-job-picture-"))
        .filter(|(_, t)| t.resolution[0].max(t.resolution[1]) > jb::THUMB_TEXTURE_PX)
        .count();
    assert_eq!(large, 1);
}

/// A design without a file has its shown name on the picture and under the
/// large one, never the engine's.
#[test]
fn the_large_picture_names_an_unsaved_design() {
    let dir = tempfile::tempdir().unwrap();
    let own = flatcraft_engine::job::DEFAULT_NAME;
    log(&dir, 0, "Fox", Some(&png(320, 320)));
    log(&dir, 1, own, Some(&png(320, 320)));
    let mut h = window(&dir, [1400.0, 900.0]);
    open(&mut h);
    rest_on(&mut h, jb::UNSAVED);
    card_is_right(&h, jb::UNSAVED);
    assert!(h.query_by_label(own).is_none());
}
