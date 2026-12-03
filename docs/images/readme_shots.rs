//! The README screenshots in `docs/images/` and the website's in
//! `site/assets/shots/`. Not built with the workspace:
//! `cargo xtask readme-shots` copies this file into `crates/flatcraft/tests/`,
//! runs it with the `wgpu` feature of egui_kittest switched on from the
//! command line (no Cargo file changes) and removes the copy again. See
//! `docs/images/README.md`.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::held::{self, Hold, LetGo};
use common::{AppHarness, app, app_mut, harness_sized, session, settle, wait_until};
use flatcraft::ui::{Action, Workspace, start_check};
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::machines::SaveTo;
use flatcraft_engine::prefs::Theme;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

/// The window in points, like a laptop screen. The harness frames the app
/// with an 8 point margin, which is cut off again.
const WINDOW: [f32; 2] = [1440.0, 900.0];
const MARGIN: u32 = 8;

/// A host compensated plotter, so the simulation has a grade.
const HOST_PRESET: &str = "id = \"host\"\nname = \"Host steering (File Output)\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = { Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.3\n";

/// A rocket to trace: black on white, with a round window and a flame. The
/// blur softens every corner, so the traced outline has no curve tighter
/// than the blade can cut.
const ROCKET_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="840" height="840" viewBox="0 0 100 100">
<defs><filter id="soft"><feGaussianBlur stdDeviation="1.2"/></filter></defs>
<rect width="100" height="100" fill="white"/>
<g filter="url(#soft)">
<path fill-rule="evenodd" d="M50 6 C64 18 69 40 67 66 L33 66 C31 40 36 18 50 6 Z M50 30 A8 8 0 1 0 50.01 30 Z"/>
<path d="M33 46 L17 72 L33 68 Z M67 46 L83 72 L67 68 Z"/>
<path d="M40 70 L60 70 C60 80 54 88 50 96 C46 88 40 80 40 70 Z"/>
</g>
</svg>"#;

fn out_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/images")
}

fn site_dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/assets/shots")
}

fn run(s: &SharedSession, id: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// A session in `theme`, with the host preset in its config dir.
fn shot_session(dir: &tempfile::TempDir, theme: Theme) -> SharedSession {
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(plotters.join("host.toml"), HOST_PRESET).unwrap();
    let s = session(dir);
    {
        // Snapping starts on, as in a new install; the app reads it when it is built.
        let mut g = s.lock().unwrap();
        g.prefs.theme = theme;
        g.prefs.snap.on = true;
    }
    s
}

fn open_sample(s: &SharedSession, id: &str) {
    let sample = flatcraft::ui::home::SAMPLES
        .iter()
        .find(|x| x.id == id)
        .unwrap();
    let mut st = s.lock().unwrap();
    flatcraft_engine::commands::project::open_bytes(&mut st, sample.bytes, sample.title).unwrap();
}

/// The rocket (71 mm at 300 dpi), traced from a PNG and placed at `x`, `y`.
/// The link to the temp file is dropped, so no path shows anywhere.
fn add_rocket(dir: &tempfile::TempDir, s: &SharedSession, x: f64, y: f64) -> u64 {
    let tree = usvg::Tree::from_str(ROCKET_SVG, &usvg::Options::default()).unwrap();
    let mut pixmap = tiny_skia::Pixmap::new(840, 840).unwrap();
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    let png = dir.path().join("Rocket.png");
    pixmap.save_png(&png).unwrap();
    let id = run(s, "object.import", json!({ "path": png }))["id"].clone();
    run(s, "object.unlink", json!({ "ids": [id] }));
    run(
        s,
        "object.move",
        json!({ "ids": [id], "x_mm": x, "y_mm": y }),
    );
    run(s, "object.select", json!({ "ids": [] }));
    id.as_u64().unwrap()
}

/// The window's clock, fixed: the time left and every "ago" stay the same
/// from run to run.
type Clock = Arc<Mutex<Instant>>;

fn harness(dir: &tempfile::TempDir, s: SharedSession) -> AppHarness {
    harness_clocked(dir, s, &Arc::new(Mutex::new(Instant::now())))
}

fn harness_clocked(dir: &tempfile::TempDir, s: SharedSession, clock: &Clock) -> AppHarness {
    let size = [
        WINDOW[0] + 2.0 * MARGIN as f32,
        WINDOW[1] + 2.0 * MARGIN as f32,
    ];
    let c = clock.clone();
    harness_sized(dir, s, size, 8, move |a| {
        a.with_clock(move || *c.lock().unwrap())
    })
}

/// A frame once the window settled and a later frame shows the same: a
/// result that lands a frame after the window looked settled (the waste
/// hatching of the kept mask, say) is in the picture.
fn steady(h: &mut AppHarness) -> (u32, u32, Vec<u8>) {
    let mut last = None;
    for _ in 0..10 {
        settle(h);
        let img = h
            .render()
            .expect("rendering needs the wgpu feature: run `cargo xtask readme-shots`");
        let img = (img.width(), img.height(), img.into_raw());
        if last.as_ref() == Some(&img) {
            return img;
        }
        last = Some(img);
        for _ in 0..3 {
            h.step();
        }
    }
    panic!("the window never held still");
}

/// Renders the window without the harness margin to `docs/images/<name>.png`.
fn save(h: &mut AppHarness, name: &str) {
    save_to(h, &out_dir(), name);
}

/// Renders the window to `site/assets/shots/<name>-<theme>.png`.
fn save_site(h: &mut AppHarness, name: &str, theme: Theme) {
    let theme = match theme {
        Theme::Dark => "dark",
        _ => "light",
    };
    save_to(h, &site_dir(), &format!("{name}-{theme}"));
}

fn save_to(h: &mut AppHarness, dir: &std::path::Path, name: &str) {
    let (w, ht, raw) = steady(h);
    let (cw, ch) = (w - 2 * MARGIN, ht - 2 * MARGIN);
    let mut data = Vec::with_capacity((cw * ch * 4) as usize);
    for y in MARGIN..ht - MARGIN {
        let start = ((y * w + MARGIN) * 4) as usize;
        data.extend_from_slice(&raw[start..start + (cw * 4) as usize]);
    }
    let size = tiny_skia::IntSize::from_wh(cw, ch).unwrap();
    let pixmap = tiny_skia::Pixmap::from_vec(data, size).unwrap();
    std::fs::create_dir_all(dir).unwrap();
    pixmap.save_png(dir.join(format!("{name}.png"))).unwrap();
}

/// The gift tags sample with a traced rocket in the middle, on `plotter`
/// (or the default), saved as "Rocket tags" in the temp dir so the tab has
/// a name.
fn rocket_tags(dir: &tempfile::TempDir, s: &SharedSession, plotter: Option<&str>) {
    open_sample(s, "gift-tags");
    add_rocket(dir, s, 128.0, 120.0);
    if let Some(id) = plotter {
        run(s, "job.set_plotter", json!({ "id": id }));
    }
    let path = dir.path().join("Rocket tags.flatcraft");
    run(s, "project.save", json!({ "path": path }));
}

/// Where a shot goes: a README picture, or a website slot in a theme.
#[derive(Clone, Copy)]
enum Out {
    Readme(&'static str),
    Site(&'static str),
}

fn put(h: &mut AppHarness, out: Out, theme: Theme) {
    match out {
        Out::Readme(name) => save(h, name),
        Out::Site(name) => save_site(h, name, theme),
    }
}

/// File Output asks where to save in the shots, so no temp folder shows.
fn file_output_asks(s: &SharedSession) {
    let mut g = s.lock().unwrap();
    let dir = g.config_dir.clone();
    let (fresh, written) = flatcraft_engine::machines::Machines::update(&dir, &g.machines, |m| {
        for machine in &mut m.list {
            if machine.profile_id == "file-output-gpgl-cameo2" {
                machine.save_to = Some(SaveTo::Ask);
            }
        }
    });
    written.unwrap();
    g.machines = fresh;
}

/// The rocket of the gift tags gets a 3 mm outline, the project is saved
/// again and nothing is selected. Gives the outline's id. Only the Prepare
/// shots use it: Cut, simulation, machines, trace and materials keep the
/// rocket as it is.
fn rocket_outline(dir: &tempfile::TempDir, s: &SharedSession) -> u64 {
    let st = run(s, "document.state", json!({}));
    let rocket = st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == "Rocket")
        .expect("the traced rocket")["id"]
        .clone();
    let made = run(
        s,
        "object.offset",
        json!({ "ids": [rocket], "distance_mm": 3 }),
    );
    run(s, "object.select", json!({ "ids": [] }));
    let path = dir.path().join("Rocket tags.flatcraft");
    run(s, "project.save", json!({ "path": path }));
    made["created"][0].as_u64().expect("the outline")
}

/// Prepare: the gift tags and a traced rocket with its outline on the mat.
fn prepare(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    rocket_tags(&dir, &s, None);
    rocket_outline(&dir, &s);
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    put(&mut h, out, theme);
}

/// Prepare with the rocket's outline selected: the rocket greyed out
/// inside it, and the Outline section in the inspector.
fn offset_shot(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    rocket_tags(&dir, &s, None);
    let outline = rocket_outline(&dir, &s);
    run(&s, "object.select", json!({ "ids": [outline] }));
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    put(&mut h, out, theme);
}

/// Cut: the same job with its planned path, order numbers and travel.
fn cut(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    rocket_tags(&dir, &s, None);
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    put(&mut h, out, theme);
}

/// The simulation on the host plotter: the grade, the worst spots and the
/// three cut orders side by side.
fn simulation(theme: Theme, name: &str) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    rocket_tags(&dir, &s, Some("host"));
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    settle(&mut h);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::ShowSimulation]);
    wait_until(&mut h, |a| a.ui.cut.sim.busy());
    app_mut(&mut h).ui.cut.sim.request_compare();
    wait_until(&mut h, |a| a.ui.cut.sim.busy());
    save(&mut h, name);
}

/// Home, with its samples.
fn home(theme: Theme, name: &str) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    save(&mut h, name);
}

/// A window with the test machine held at 42%: the developer switch is on
/// in the shot's own temp config, the steps never end until the shot is
/// done, and the clock stands still.
struct Workshop {
    _dir: tempfile::TempDir,
    s: SharedSession,
    h: AppHarness,
    clock: Clock,
    machine: flatcraft_engine::machines::MachineId,
    _go: LetGo,
}

fn workshop(theme: Theme) -> Workshop {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    rocket_tags(&dir, &s, None);
    file_output_asks(&s);
    held::add_machine(&s, "silhouette-cameo-2", "Cameo 2", None);
    held::add_machine(&s, "cricut-design-space-svg", "Cricut", None);
    let machine = held::test_machine(&s);
    let path = dir.path().join("Rocket tags.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let hold = Hold::default();
    s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let mut h = harness_clocked(&dir, s.clone(), &clock);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    settle(&mut h);
    Workshop {
        _dir: dir,
        s,
        h,
        clock,
        machine,
        _go: LetGo(hold),
    }
}

impl Workshop {
    /// Steps past the start check's quiet moment.
    fn past_quiet(&mut self) {
        *self.clock.lock().unwrap() += start_check::QUIET + Duration::from_millis(1);
        settle(&mut self.h);
    }
}

/// The Machines panel: the test machine cutting at 42% with a job queued
/// behind it, a Cameo 2 that is not connected, File Output and a Cricut
/// export machine.
fn machines(theme: Theme, out: Out) {
    let mut w = workshop(theme);
    let id = held::send(&w.s, &w.machine);
    held::step_until(&mut w.h, "the start check opens", |h| {
        app(h).ui.start_check.open.is_some()
    });
    w.past_quiet();
    held::runner(&w.s).start(id, Origin::User, false).unwrap();
    let s = w.s.clone();
    held::step_until(
        &mut w.h,
        "the job runs at 42%",
        |_| matches!(held::job(&s, id).state, JobState::Running { progress, .. } if progress > 0.4),
    );
    held::send(&w.s, &w.machine);
    settle(&mut w.h);
    app_mut(&mut w.h).ui.machines.open = true;
    put(&mut w.h, out, theme);
}

/// The start check of a job on the test machine.
fn start_check_shot(theme: Theme, out: Out) {
    let mut w = workshop(theme);
    held::send(&w.s, &w.machine);
    held::step_until(&mut w.h, "the start check opens", |h| {
        app(h).ui.start_check.open.is_some()
    });
    w.past_quiet();
    put(&mut w.h, out, theme);
}

/// A bundled sample, saved under its title in the temp dir so the tab
/// has its name.
fn saved_sample(dir: &tempfile::TempDir, s: &SharedSession, id: &str) {
    open_sample(s, id);
    let title = flatcraft::ui::home::SAMPLES
        .iter()
        .find(|x| x.id == id)
        .unwrap()
        .title;
    run(s, "object.select", json!({ "ids": [] }));
    let path = dir.path().join(format!("{title}.flatcraft"));
    run(s, "project.save", json!({ "path": path }));
}

/// A bundled sample on the mat in Prepare.
fn sample(theme: Theme, id: &str, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    saved_sample(&dir, &s, id);
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    put(&mut h, out, theme);
}

/// The iron-on sample in Cut, with a weed box and weed lines.
fn weeding(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    open_sample(&s, "iron-on-shirt");
    run(
        &s,
        "job.set_weeding",
        json!({ "box": true, "margin_mm": 4, "lines": "both", "spacing_mm": 20 }),
    );
    let path = dir.path().join("Iron-on shirt motif.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    put(&mut h, out, theme);
}

/// The Trace dialog on the rocket, with its preview.
fn trace(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    rocket_tags(&dir, &s, None);
    let (doc_id, id) = {
        let g = s.lock().unwrap();
        let doc = g.doc();
        let id = doc
            .document
            .objects
            .iter()
            .find(|o| matches!(o.source, flatcraft_core::document::Source::Raster { .. }))
            .map(|o| o.id.0)
            .expect("the traced rocket");
        (doc.id(), id)
    };
    run(&s, "object.select", json!({ "ids": [id] }));
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    settle(&mut h);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::TraceDialog { doc_id, id }]);
    let start = Instant::now();
    while !app(&h)
        .ui
        .trace
        .as_ref()
        .is_some_and(|d| d.preview.is_some() && !d.busy())
    {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "no trace preview"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    put(&mut h, out, theme);
}

/// The material database: the Materials page of Settings over Prepare.
fn materials(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    rocket_tags(&dir, &s, None);
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    settle(&mut h);
    app_mut(&mut h).ui.settings.page = flatcraft::ui::settings_window::Page::Materials;
    app_mut(&mut h).ui.show_settings = true;
    put(&mut h, out, theme);
}

/// The test pattern in Cut: with `guide` the reading guide in the Cut panel,
/// else the pattern up close with every test's number.
fn test_strip(theme: Theme, out: Out, guide: bool) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    run(&s, "tools.test_patterns", json!({ "preset": "quick_check", "width_mm": 130.0 }));
    let path = dir.path().join("Test pattern.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    settle(&mut h);
    if !guide {
        // The pattern up close, without the panel: every test and its number.
        app_mut(&mut h)
            .ui
            .prepare
            .panels
            .set_collapsed(flatcraft::ui::rails::SidePanel::Cut, true);
        settle(&mut h);
        let at = egui::pos2(MARGIN as f32 + 600.0, MARGIN as f32 + 200.0);
        h.event(egui::Event::PointerMoved(at));
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 3.4),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        });
        settle(&mut h);
        // The pointer leaves, so no hover card shows.
        h.event(egui::Event::PointerGone);
        settle(&mut h);
    }
    put(&mut h, out, theme);
}

/// A drag in progress on the mat: two rockets in a row and a third one
/// held by the pointer, a hair off the equal gap. The gap markers show,
/// and the guide lines of the tops and centres it lines up with.
fn mat_snap(theme: Theme, out: Out) {
    use flatcraft::ui::canvas::CanvasView;
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    // Rockets are 71 mm; a 14 mm gap between the first two.
    let first = add_rocket(&dir, &s, 30.0, 120.0);
    let second = add_rocket(&dir, &s, 115.0, 120.0);
    let third = add_rocket(&dir, &s, 214.0, 126.0);
    let path = dir.path().join("Rocket row.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = harness(&dir, s.clone());
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    settle(&mut h);
    let bounds = |s: &SharedSession, id: u64| {
        let st = run(s, "document.state", json!({}));
        let o = st["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == id)
            .unwrap()
            .clone();
        let f = |k: &str| o["bounds_mm"][k].as_f64().unwrap();
        kurbo::Rect::new(f("x0"), f("y0"), f("x1"), f("y1"))
    };
    let (a, b) = (bounds(&s, first), bounds(&s, second));
    let start = bounds(&s, third);
    // Zoom on the row.
    let rect = app(&h).ui.prepare.canvas_rect;
    let centre = kurbo::Point::new((a.x0 + start.x1) / 2.0, (a.y0 + a.y1) / 2.0);
    let px = 3.6_f32;
    let view = CanvasView {
        offset: rect.center().to_vec2() - egui::vec2(centre.x as f32, centre.y as f32) * px,
        px_per_mm: px,
    };
    let p = &mut app_mut(&mut h).ui.prepare;
    p.view = view;
    p.fit_pending = false;
    settle(&mut h);
    run(&s, "object.select", json!({ "ids": [third] }));
    settle(&mut h);
    // Drag it to 2 mm off the spot where its gap equals the first gap.
    let gap = b.x0 - a.x1;
    let want_x = b.x1 + gap;
    let dx = want_x - start.x0 + 1.5;
    let dy = a.y0 - start.y0 + 1.5;
    let from_mm = kurbo::Point::new(
        (start.x0 + start.x1) / 2.0,
        (start.y0 + start.y1) / 2.0 + 10.0,
    );
    let from = view.mm_to_screen(from_mm);
    let to = view.mm_to_screen(kurbo::Point::new(from_mm.x + dx, from_mm.y + dy));
    h.hover_at(from);
    settle(&mut h);
    h.drag_at(from);
    settle(&mut h);
    for t in [0.25, 0.5, 0.75, 1.0] {
        h.hover_at(from + (to - from) * t);
        settle(&mut h);
    }
    put(&mut h, out, theme);
}

#[test]
#[ignore = "renders the README screenshots: cargo xtask readme-shots"]
fn readme_shots() {
    prepare(Theme::Light, Out::Readme("prepare"));
    cut(Theme::Light, Out::Readme("cut"));
    simulation(Theme::Light, "simulation");
    home(Theme::Light, "home");
    cut(Theme::Dark, Out::Readme("cut-dark"));
    machines(Theme::Light, Out::Readme("machines"));
    start_check_shot(Theme::Light, Out::Readme("start-check"));
}

/// The website's slots, light and dark. The slots of features that are
/// not built yet (text, steps, auto-bridges) keep
/// their placeholder SVG; see `docs/images/README.md`.
#[test]
#[ignore = "renders the website screenshots: cargo xtask readme-shots"]
fn site_shots() {
    for theme in [Theme::Light, Theme::Dark] {
        prepare(theme, Out::Site("hero"));
        cut(theme, Out::Site("cut"));
        machines(theme, Out::Site("machines"));
        trace(theme, Out::Site("trace"));
        weeding(theme, Out::Site("weeding"));
        materials(theme, Out::Site("materials"));
        test_strip(theme, Out::Site("test-strip"), false);
        test_strip(theme, Out::Site("test-guide"), true);
        mat_snap(theme, Out::Site("mat"));
        offset_shot(theme, Out::Site("offset"));
        sample(theme, "gift-tags", Out::Site("sample-gift-tags"));
        sample(theme, "iron-on-shirt", Out::Site("sample-iron-on-shirt"));
        sample(theme, "stencil", Out::Site("sample-stencil"));
    }
}
