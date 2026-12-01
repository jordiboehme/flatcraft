//! The README screenshots in `docs/images/`. Not built with the workspace:
//! `cargo xtask readme-shots` copies this file into `crates/flatcraft/tests/`,
//! runs it with the `wgpu` feature of egui_kittest switched on from the
//! command line (no Cargo file changes) and removes the copy again. See
//! `docs/images/README.md`.

mod common;

use common::{AppHarness, app_mut, harness_sized, session, settle, wait_until};
use flatcraft::ui::{Action, Workspace};
use flatcraft_engine::prefs::Theme;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

/// The window in points, like a laptop screen. The harness frames the app
/// with an 8 point margin, which is cut off again.
const WINDOW: [f32; 2] = [1440.0, 900.0];
const MARGIN: u32 = 8;

/// A host compensated plotter, so the simulation has a grade.
const HOST_PRESET: &str = "id = \"host\"\nname = \"File Output (FlatCraft steers the blade)\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = { Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.3\n";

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
    s.lock().unwrap().prefs.theme = theme;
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
fn add_rocket(dir: &tempfile::TempDir, s: &SharedSession, x: f64, y: f64) {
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
}

fn harness(dir: &tempfile::TempDir, s: SharedSession) -> AppHarness {
    let size = [
        WINDOW[0] + 2.0 * MARGIN as f32,
        WINDOW[1] + 2.0 * MARGIN as f32,
    ];
    harness_sized(dir, s, size, 8, |a| a)
}

/// Renders the window without the harness margin to `docs/images/<name>.png`.
fn save(h: &mut AppHarness, name: &str) {
    settle(h);
    let img = h
        .render()
        .expect("rendering needs the wgpu feature: run `cargo xtask readme-shots`");
    let (w, ht) = (img.width(), img.height());
    let (cw, ch) = (w - 2 * MARGIN, ht - 2 * MARGIN);
    let raw = img.as_raw();
    let mut data = Vec::with_capacity((cw * ch * 4) as usize);
    for y in MARGIN..ht - MARGIN {
        let start = ((y * w + MARGIN) * 4) as usize;
        data.extend_from_slice(&raw[start..start + (cw * 4) as usize]);
    }
    let size = tiny_skia::IntSize::from_wh(cw, ch).unwrap();
    let pixmap = tiny_skia::Pixmap::from_vec(data, size).unwrap();
    std::fs::create_dir_all(out_dir()).unwrap();
    pixmap
        .save_png(out_dir().join(format!("{name}.png")))
        .unwrap();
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

/// Prepare: the gift tags and a traced rocket on the mat.
fn prepare(theme: Theme, name: &str) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    rocket_tags(&dir, &s, None);
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    save(&mut h, name);
}

/// Cut: the same job with its planned path, order numbers and travel.
fn cut(theme: Theme, name: &str) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    rocket_tags(&dir, &s, None);
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    save(&mut h, name);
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

#[test]
#[ignore = "renders the README screenshots: cargo xtask readme-shots"]
fn readme_shots() {
    prepare(Theme::Light, "prepare");
    cut(Theme::Light, "cut");
    simulation(Theme::Light, "simulation");
    home(Theme::Light, "home");
    cut(Theme::Dark, "cut-dark");
}
