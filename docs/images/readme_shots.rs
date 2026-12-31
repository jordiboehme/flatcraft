//! The README screenshots in `docs/images/` and the website's in
//! `site/assets/shots/`. Not built with the workspace:
//! `cargo xtask readme-shots` copies this file into `crates/flatcraft/tests/`,
//! runs it with the `wgpu` feature of egui_kittest switched on from the
//! command line (no Cargo file changes) and removes the copy again. See
//! `docs/images/README.md`.

// It uses only some of the helpers.
#[allow(dead_code)]
#[path = "all/common/mod.rs"]
mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::held;
use common::{AppHarness, app, app_mut, harness_sized, session, settle, wait_until};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::inspector::handwriting as section;
use flatcraft::ui::materials_window::{self as mw, text as mw_text};
use flatcraft::ui::outcome::{self, RatingDialog};
use flatcraft::ui::{Action, Workspace};
use flatcraft_core::test_pattern::{LADDER_AVAILABLE, PatternTest, Preset};
use flatcraft_engine::handwriting::{Handwriter, LineWriter};
use flatcraft_engine::jobs::state::JobState;
use flatcraft_engine::machines::{MachineId, Machines, SaveTo};
use flatcraft_engine::materials::{CutValues, SaveFrom};
use flatcraft_engine::prefs::Theme;
use flatcraft_engine::session::Origin;
use flatcraft_import::text::library::FontLibrary;
use flatcraft_import::text::testing;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

/// The window in points, like a laptop screen. The harness frames the app
/// with an 8 point margin, which is cut off again.
const WINDOW: [f32; 2] = [1440.0, 900.0];
const MARGIN: u32 = 8;

/// A Cameo 2 whose blade FlatCraft steers, so the simulation has a grade.
const HOST_PRESET: &str = "id = \"host\"\nname = \"Cameo 2\"\ninherits = \"silhouette-cameo-2\"\nknife_compensation = { Host = { offset_mm = 0.45, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.45\n";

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

/// A session in `theme`.
fn shot_session(dir: &tempfile::TempDir, theme: Theme) -> SharedSession {
    shot_session_on(dir, theme, None)
}

/// [`shot_session`] on the fake USB bus `bus` (an empty one without it;
/// never the real ports).
fn shot_session_on(
    dir: &tempfile::TempDir,
    theme: Theme,
    bus: Option<Arc<dyn flatcraft_device::link::Finder>>,
) -> SharedSession {
    let s = match bus {
        Some(bus) => common::session_on(dir, bus),
        None => session(dir),
    };
    {
        // Snapping starts on, as in a new install; the app reads it when it is built.
        let mut g = s.lock().unwrap();
        g.prefs.theme = theme;
        g.prefs.snap.on = true;
        // The panels' sections as a new install opens them (the window
        // tests open Cut values and Order to type into them).
        g.prefs.panel_sections.clear();
        // The Machines panel folded: the film window is wider than
        // `rails::MACHINES_BELOW`, and the crops keep their framing.
        g.prefs.panel_machines = flatcraft_engine::prefs::PanelUser::Collapsed;
        // The shipped fonts and one test font, never this computer's: no
        // shot shows a font only this machine has.
        g.set_fonts(FontLibrary::fixed(vec![testing::fixture_font(
            "IBMPlexSansHebrew-Regular.ttf",
        )]));
        // A hand is there, as in a release, so Handwriting is not dimmed.
        g.set_handwriter(idle_hand());
    }
    s
}

/// A hand for the shots in which nothing is written. It has the name of the
/// model that wrote the lines in the shots, so their Hand is Built-in.
fn idle_hand() -> Handwriter {
    Handwriter::made_up(
        "ductus-base",
        Arc::new(|_, _, _, _| unreachable!("nothing writes")),
    )
}

/// Opens the bundled sample `id`, or the one of FlatCraft 0.4.0 with this
/// name: some shots show designs that are no longer on the Start page.
fn open_sample(s: &SharedSession, id: &str) {
    let bytes = match flatcraft::ui::samples::file(id) {
        Some((_, file)) => file.bytes.to_vec(),
        None => {
            let old = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/samples-0.4.0")
                .join(format!("{id}.flatcraft"));
            std::fs::read(&old).unwrap_or_else(|e| panic!("{}: {e}", old.display()))
        }
    };
    let mut st = s.lock().unwrap();
    flatcraft_engine::commands::project::open_bytes(&mut st, &bytes, id).unwrap();
}

/// The rocket (71 mm at 300 dpi), traced from a PNG and placed at `x`, `y`.
/// The link to the temp file is dropped, so no path shows anywhere.
fn add_rocket(dir: &tempfile::TempDir, s: &SharedSession, x: f64, y: f64) -> u64 {
    let tree = usvg::Tree::from_str(
        ROCKET_SVG,
        &usvg::Options::default(),
        &usvg::Resolvers::default(),
    )
    .unwrap();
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
    let frame = steady(h);
    save_raw(frame, dir, name);
}

/// Saves a rendered window without the harness margin.
fn save_raw((w, ht, raw): (u32, u32, Vec<u8>), dir: &std::path::Path, name: &str) {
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

/// The gift tags sample with a traced rocket in the middle, on kraft paper
/// on the Cameo 2, saved as "Rocket tags" in the temp dir so the tab has a
/// name.
fn rocket_tags(dir: &tempfile::TempDir, s: &SharedSession) {
    open_sample(s, "gift-tags");
    add_rocket(dir, s, 128.0, 120.0);
    run(s, "job.set_plotter", json!({ "id": CAMEO.0.0 }));
    sheet(s, "kraft-paper");
    save_as(dir, s, "Rocket tags");
}

/// Puts `material` on the active step.
fn sheet(s: &SharedSession, material: &str) {
    run(s, "job.set_material", json!({ "id": material }));
}

/// Saves the open design as `name` in the temp dir.
fn save_as(dir: &tempfile::TempDir, s: &SharedSession, name: &str) {
    let path = dir.path().join(format!("{name}.flatcraft"));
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
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
        for machine in &mut m.list {
            if machine.profile_id == "file-output-gpgl-cameo2" {
                machine.save_to = Some(SaveTo::Ask);
            }
        }
    });
    written.unwrap();
    g.machines = fresh;
}

/// Layout: the bundled showcase "Make something" on the mat, nothing
/// selected, on a Cameo 2. Its light cardstock has a saved setting, so the
/// Job card shows your setting and FlatCraft's suggestion under it.
fn layout(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    open_sample(&s, "make-something");
    run(&s, "object.select", json!({ "ids": [] }));
    run(&s, "job.set_plotter", json!({ "id": CAMEO.0.0 }));
    save_as(&dir, &s, "Make something");
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    put(&mut h, out, theme);
}

/// Prepare: "Moon shot" in its three colours of vinyl, with the planned
/// path of the yellow step, its order numbers and travel, ready to send to a
/// Cameo 2.
fn prepare(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    moon_shot(&dir, &s);
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    put(&mut h, out, theme);
}

/// The simulation on a Cameo 2, which steers the knife itself, so "Your
/// plotter: Not graded" and the grade with FlatCraft's correction, and
/// the three cut orders side by side.
fn simulation(theme: Theme, name: &str) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    rocket_tags(&dir, &s);
    // Hints folded, so all three cut orders show whole.
    s.lock()
        .unwrap()
        .prefs
        .panel_sections
        .insert(flatcraft::ui::simulate::HINTS.into(), false);
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    settle(&mut h);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::ShowSimulation]);
    wait_until(&mut h, |a| a.ui.cut.sim.busy());
    app_mut(&mut h).ui.cut.sim.request_compare();
    wait_until(&mut h, |a| a.ui.cut.sim.busy());
    save(&mut h, name);
}

/// How much sharper Home is drawn for its sample pictures.
const FINE: u32 = 4;

/// Home, with its samples. The app draws the pictures of the samples small
/// from mipmaps, which the renderer of the shots does not have, so their
/// places are drawn [`FINE`] times as sharp and averaged down.
fn home(theme: Theme, name: &str) {
    let window = |ppp: f32| {
        let dir = tempfile::tempdir().unwrap();
        let s = shot_session(&dir, theme);
        let mut h = harness(&dir, s);
        app_mut(&mut h).ui.workspace = Workspace::Home;
        sharper(&mut h, ppp);
        (dir, h)
    };
    let (_dir, mut h) = window(1.0);
    let (w, ht, mut raw) = steady(&mut h);
    let cards: Vec<egui::Rect> = flatcraft::ui::samples::all()
        .filter_map(|x| h.query_by_role_and_label(Role::Button, x.title))
        .map(|n| n.rect())
        .collect();
    // The rows of samples are as wide as the cards under "New", and cut
    // their cards off there.
    let edge = |name| h.get_by_role_and_label(Role::Button, name).rect();
    let row = egui::Rect::from_x_y_ranges(
        edge("New project").left()..=edge("Test patterns").right(),
        0.0..=ht as f32,
    );
    let cards: Vec<egui::Rect> = cards
        .into_iter()
        .map(|c| c.intersect(row))
        .filter(|c| c.width() > 8.0 && c.height() > 8.0)
        .collect();
    assert!(cards.len() >= 3, "the samples show: {cards:?}");
    let (_fine_dir, mut fine) = window(FINE as f32);
    let (fw, _, fine) = steady(&mut fine);
    assert_eq!(fw, w * FINE);
    for card in cards {
        // Inside the card's edge, above the line under its picture.
        let x = card.left() as u32 + 3..card.right() as u32 - 3;
        let y = card.top() as u32 + 3..((card.top() as u32) + 168).min(ht);
        for (x, y) in y.flat_map(|y| x.clone().map(move |x| (x, y))) {
            for c in 0..4 {
                let sum: u32 = (0..FINE * FINE)
                    .map(|k| {
                        let at = (y * FINE + k / FINE) * fw + x * FINE + k % FINE;
                        u32::from(fine[(at * 4 + c) as usize])
                    })
                    .sum();
                raw[((y * w + x) * 4 + c) as usize] = (sum / (FINE * FINE)) as u8;
            }
        }
    }
    save_raw((w, ht, raw), &out_dir(), name);
}

/// A plotter on the fake USB bus: its preset, its name and its USB ids.
type OnUsb = ((&'static str, &'static str), (u16, u16));

/// A session with `plotters` on a fake USB bus, each as a machine, first
/// in the list and in this order: no shot lists the real USB ports. They
/// say they are ready to every question. Gives the machines too.
fn usb_session(
    dir: &tempfile::TempDir,
    theme: Theme,
    plotters: &[OnUsb],
) -> (SharedSession, Vec<MachineId>) {
    use flatcraft_device::link::Found;
    use flatcraft_device::link::fake::{FakeEvent, FakeFinder};
    let serial = |k: usize| SERIALS[k].to_string();
    let found = plotters.iter().enumerate().map(|(k, (_, (vid, pid)))| {
        let found = Found {
            vid: *vid,
            pid: *pid,
            serial: Some(serial(k)),
            port: format!("usb-shot-{k}"),
            strings: Default::default(),
        };
        (found, vec![FakeEvent::status("0"); 64])
    });
    let bus: Arc<dyn flatcraft_device::link::Finder> = Arc::new(FakeFinder::new(found.collect()));
    let s = shot_session_on(dir, theme, Some(bus));
    let mut added = Vec::new();
    {
        let mut g = s.lock().unwrap();
        // The watch after a job does not sleep between its questions.
        g.set_usb_sleep(Arc::new(|_| {}));
        let config = g.config_dir.clone();
        let (fresh, written) = Machines::update(&config, &g.machines, |m| {
            added.clear();
            for (k, ((preset, name), _)) in plotters.iter().enumerate() {
                let info = flatcraft_device::PresetInfo {
                    id: (*preset).into(),
                    name: (*name).into(),
                    system: true,
                    inherits: None,
                    simulator: false,
                    developer: false,
                    import_hint: None,
                };
                let id = m.add_with_serial(&info, false, Some(serial(k)));
                // First in the list, as the plotter a person adds first.
                let at = m.list.iter().position(|x| x.id == id).unwrap();
                let machine = m.list.remove(at);
                m.list.insert(k, machine);
                added.push(id);
            }
        });
        written.unwrap();
        g.machines = fresh;
        // The question which blade is in was answered long ago.
        for id in &added {
            g.leave_blade_question(id).unwrap();
        }
    }
    (s, added)
}

/// The bench most shots show: a maker with a Cameo 2 on USB who cut kraft
/// paper, light cardstock, vinyl and iron-on before, so each has their
/// setting and Prepare does not ask for a first test cut.
fn maker_session(dir: &tempfile::TempDir, theme: Theme) -> (SharedSession, MachineId) {
    let (s, ids) = usb_session(dir, theme, &[CAMEO]);
    good_cuts(&s, &ids[0]);
    (s, ids[0].clone())
}

/// Cuts that worked on `machine`, as its settings.
fn good_cuts(s: &SharedSession, machine: &MachineId) {
    for (material, speed, force, blade) in [
        ("kraft-paper", 3, 20, 3),
        ("cardstock-light", 3, 12, 3),
        ("adhesive-vinyl-permanent", 5, 9, 1),
        ("heat-transfer-vinyl", 5, 5, 2),
        ("stencil-film", 5, 5, 1),
    ] {
        s.lock()
            .unwrap()
            .save_as_my_setting(
                material,
                machine,
                CutValues {
                    speed,
                    force,
                    passes: 1,
                    blade_depth: Some(blade),
                },
                SaveFrom::Job { force_typed: true },
            )
            .unwrap();
    }
    common::materials::pin_days(s);
}

/// The window polls the fake bus, so its plotters show connected.
fn on_the_bus(h: &mut AppHarness) {
    app_mut(h).devices.mode = flatcraft::ui::devices::Polling::Inline;
}

/// Cuts the open design on `machine`, every step past its start check,
/// until the job ended.
fn cut_on(s: &SharedSession, machine: &MachineId) {
    let job = held::send(s, machine);
    let runner = held::runner(s);
    while runner.wait_settled(job).unwrap().state.is_active() {
        // Refused for the moment in which the last start is taken up.
        let _ = runner.start(job, Origin::User, false);
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The made-up serial numbers of the plotters on the fake bus.
const SERIALS: [&str; 2] = ["K2-1986", "J7-2042"];
const CAMEO: OnUsb = (("silhouette-cameo-2", "Cameo 2"), (0x0b4d, 0x112b));
const JINKA: OnUsb = (("jinka-xl-pro-721", "Jinka XL Pro 721"), (0x0483, 0x5750));

/// The workspace Machines: a Cameo 2 and a Jinka XL Pro 721 on USB, both
/// connected, File Output, which asks where to save each file, and a
/// Cricut export machine. The tab Presets shows the Cameo 2's plotter
/// preset with a new blade offset, so "Save for Cameo 2" is there.
fn machines(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let (s, ids) = usb_session(&dir, theme, &[CAMEO, JINKA]);
    good_cuts(&s, &ids[0]);
    rocket_tags(&dir, &s);
    file_output_asks(&s);
    held::add_machine(&s, "cricut-design-space-svg", "Cricut", None);
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Machines;
    settle(&mut h);
    h.get_by_role_and_label(Role::Tab, "Presets").click();
    settle(&mut h);
    // A new blade offset, typed: the whole field first, then the value.
    h.get_by_label("Blade offset (mm)").click();
    settle(&mut h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.step();
    h.event(egui::Event::Text("0.5".into()));
    h.step();
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    h.event(egui::Event::PointerGone);
    put(&mut h, out, theme);
}

/// Three colours of vinyl, drawn here: a yellow planet, stars and a
/// flame, a red rocket and moon, a turquoise ring and fins. The ring lies
/// over the planet.
const MOON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="260mm" height="240mm" viewBox="0 0 260 240">
<circle cx="200" cy="74" r="36" fill="#F4C430"/>
<path d="M34 34 Q38 52 56 56 Q38 60 34 78 Q30 60 12 56 Q30 52 34 34Z M236 136 Q239 149 252 152 Q239 155 236 168 Q233 155 220 152 Q233 149 236 136Z M118 10 Q120.5 20.5 131 23 Q120.5 25.5 118 36 Q115.5 25.5 105 23 Q115.5 20.5 118 10Z" fill="#F4C430"/>
<g transform="translate(96 140) rotate(30)">
<path d="M-15 40 L15 40 C15 58 7 70 0 86 C-7 70 -15 58 -15 40Z" fill="#F4C430"/>
<path fill-rule="evenodd" d="M0 -80 C24 -56 30 -10 23 35 L-23 35 C-30 -10 -24 -56 0 -80Z M0 -32 A12 12 0 1 0 0.01 -32Z" fill="#D62828"/>
<path d="M-31 0 L-58 46 L-29 37Z M31 0 L58 46 L29 37Z" fill="#1E9E94"/>
</g>
<path d="M186 172 A28 28 0 1 0 214 210 A24 24 0 0 1 186 172Z" fill="#D62828"/>
<path fill-rule="evenodd" transform="rotate(-18 200 74)" d="M140 74 A60 16 0 1 0 260 74 A60 16 0 1 0 140 74Z M150 74 A50 9 0 1 0 250 74 A50 9 0 1 0 150 74Z" fill="#1E9E94"/>
</svg>"##;

/// "Moon shot": one step for each colour, made by Split by colour, in
/// permanent vinyl on the Cameo 2.
fn moon_shot(dir: &tempfile::TempDir, s: &SharedSession) {
    run(s, "job.set_plotter", json!({ "id": CAMEO.0.0 }));
    run(
        s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    let id = run(
        s,
        "object.import_svg",
        json!({ "svg": MOON_SVG, "name": "Moon shot" }),
    )["id"]
        .clone();
    run(
        s,
        "object.move",
        json!({ "ids": [id], "center_mm": [150.0, 150.0] }),
    );
    let split = run(s, "object.split_by_colour", json!({ "ids": [id] }));
    assert_eq!(split["steps"].as_array().unwrap().len(), 3, "{split}");
    run(s, "object.select", json!({ "ids": [] }));
    save_as(dir, s, "Moon shot");
}

/// Jobs: a design in three colours of vinyl on a Cameo 2 (a fake one). Its
/// first colour is cut, and the red one waits at its start check. Two jobs
/// are under Recent.
fn jobs(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let (s, cameo) = maker_session(&dir, theme);
    for id in ["stencil", "make-something"] {
        saved_sample(&dir, &s, id);
        run(&s, "job.send", json!({}));
    }
    file_output_asks(&s);
    run(&s, "document.new", json!({}));
    moon_shot(&dir, &s);
    common::materials::pin_days(&s);
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let mut h = harness_clocked(&dir, s.clone(), &clock);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    settle(&mut h);
    let job = held::send(&s, &cameo);
    let runner = held::runner(&s);
    runner.wait_settled(job);
    runner.start(job, Origin::User, false).unwrap();
    held::step_until(&mut h, "the start check of the red step", |h| {
        let red = matches!(&runner.get(job).unwrap().state,
            JobState::Waiting(c) if c.step_index == 1);
        red && !app(h).ui.start_check.cards.is_empty()
    });
    // Only now, so Jobs picks the job that waits and not the latest one.
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    // Past the moment in which a card that just opened takes no click.
    settle(&mut h);
    *clock.lock().unwrap() += flatcraft::ui::start_check::QUIET + Duration::from_millis(1);
    h.event(egui::Event::PointerGone);
    put(&mut h, out, theme);
    // Nothing waits for an answer when the shot is done.
    runner.cancel(job);
}

/// A rocket for the cut list, in three parts that stay together.
const LIST_ROCKET_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="80mm" viewBox="0 0 100 100"><path fill-rule="evenodd" d="M50 4C66 18 70 42 68 66L32 66C30 42 34 18 50 4Z M50 30A9 9 0 1 0 50.01 30Z"/><path d="M30 46L12 74L30 69Z M70 46L88 74L70 69Z"/><path d="M40 71L60 71C60 82 54 90 50 98C46 90 40 82 40 71Z"/></svg>"#;

/// A star for the cut list.
const STAR_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="58mm" height="58mm" viewBox="0 0 100 100"><path d="M50 4L62 36L96 38L69 59L79 92L50 73L21 92L31 59L4 38L38 36Z"/></svg>"#;

/// A name tag with a hole for the string, for another material.
const TAG_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="40mm" viewBox="0 0 80 40"><path fill-rule="evenodd" d="M16 0H80V40H16L0 26V14Z M12 17A3 3 0 1 0 12.01 17Z"/></svg>"#;

/// Waits for the plan of the packed sheet. It starts after a pause of the
/// window's clock, which stands still in the shots.
fn sheet_planned(h: &mut AppHarness, clock: &Clock) {
    use flatcraft::ui::jobs::together::{PAUSE, PLANNING};
    *clock.lock().unwrap() += PAUSE + Duration::from_millis(1);
    let start = Instant::now();
    settle(h);
    while h.query_by_label(PLANNING).is_some() {
        assert!(start.elapsed() < Duration::from_secs(60), "no plan");
        std::thread::sleep(Duration::from_millis(20));
        settle(h);
    }
}

/// Jobs with a cut list for a roll of a Jinka XL Pro 721: three designs in
/// turquoise vinyl are ticked and packed, a name tag of cardstock does not
/// go with them. Nothing is sent.
fn cut_list(theme: Theme, out: Out) {
    use flatcraft::ui::jobs::cut_list as list;
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = usb_session(&dir, theme, &[JINKA]);
    run(&s, "job.set_plotter", json!({ "id": JINKA.0.0 }));
    run(&s, "job.set_media", json!({ "id": "roll" }));
    run(&s, "job.set_roll_width", json!({ "width_mm": 300 }));
    const VINYL: &str = "adhesive-vinyl-permanent";
    // The last one put on the list is on top.
    let designs = [
        ("Name tag", TAG_SVG, 6, "cardstock-light", "#E9D8A6"),
        ("Star", STAR_SVG, 5, VINYL, SIGN_COLOUR),
        ("Coffee cup", CUP_SVG, 2, VINYL, SIGN_COLOUR),
        ("Rocket", LIST_ROCKET_SVG, 3, VINYL, SIGN_COLOUR),
    ];
    for (name, svg, count, material, colour) in designs {
        run(&s, "job.set_material", json!({ "id": material }));
        let step = run(&s, "steps.list", json!({}))["steps"][0]["id"].clone();
        let values = json!({ "id": step, "speed": 5, "force": 10, "passes": 1, "material_colour": colour });
        run(&s, "steps.set", values);
        let id = run(&s, "object.import_svg", json!({ "svg": svg, "name": name }))["id"].clone();
        let item = json!({ "ids": [id], "name": name, "count": count });
        run(&s, "cut_list.add", item);
        // The list sorts by the time they were put there.
        std::thread::sleep(Duration::from_millis(1100));
    }
    run(&s, "document.new", json!({}));
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let mut h = harness_clocked(&dir, s, &clock);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Jobs;
    settle(&mut h);
    for name in ["Rocket", "Coffee cup", "Star"] {
        let name: &'static str = list::tick_name(name).leak();
        h.get_by_role_and_label(Role::CheckBox, name).click();
        settle(&mut h);
    }
    h.event(egui::Event::PointerGone);
    sheet_planned(&mut h, &clock);
    put(&mut h, out, theme);
}

/// A cup of coffee for the shop sign, drawn here.
const CUP_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="110mm" height="100mm" viewBox="0 0 110 100">
<path fill-rule="evenodd" d="M12 36 L82 36 L82 42 C104 40 106 70 78 72 C74 82 66 88 58 88 L36 88 C22 88 12 74 12 58Z M82 50 L81 63 C94 62 94 50 82 50Z"/>
<path d="M4 92 L90 92 C86 98 80 100 74 100 L20 100 C14 100 8 98 4 92Z"/>
<path d="M30 28 C22 20 36 14 28 4 C42 12 30 20 36 28Z M46 28 C38 20 52 14 44 4 C58 12 46 20 52 28Z M62 28 C54 20 68 14 60 4 C74 12 62 20 68 28Z"/>
</svg>"#;

/// The vinyl of the shop sign: a light turquoise, so the numbers, the cut
/// lines and the yellow band read.
const SIGN_COLOUR: &str = "#8FD3CB";

/// A shop sign in vinyl on a roll of a Jinka XL Pro 721 in
/// Prepare: the yellow band lies along the edge where the cut starts.
fn roll_window(theme: Theme) -> (tempfile::TempDir, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = usb_session(&dir, theme, &[JINKA]);
    let cup = run(
        &s,
        "object.import_svg",
        json!({ "svg": CUP_SVG, "name": "Cup" }),
    )["id"]
        .clone();
    run(
        &s,
        "object.move",
        json!({ "ids": [cup], "center_mm": [150.0, 70.0] }),
    );
    let words = run(
        &s,
        "object.text",
        json!({
            "text": "GOOD\nCOFFEE",
            "font": { "family": "IBM Plex Sans", "style": "SemiBold" },
            "size_mm": 40,
            "line_spacing": 0.8,
            "align": "centre",
            "at": { "x": 40, "y": 140 },
        }),
    )["id"]
        .clone();
    run(
        &s,
        "object.move",
        json!({ "ids": [words], "center_mm": [150.0, 176.0] }),
    );
    sheet(&s, "adhesive-vinyl-permanent");
    // A file of it was written before, so Prepare does not ask for a first
    // test cut.
    run(&s, "job.send", json!({}));
    run(&s, "job.set_plotter", json!({ "id": JINKA.0.0 }));
    run(&s, "job.set_media", json!({ "id": "roll" }));
    run(&s, "job.set_roll_width", json!({ "width_mm": 300 }));
    let step = run(&s, "steps.list", json!({}))["steps"][0]["id"].clone();
    run(
        &s,
        "steps.set",
        json!({ "id": step, "material_colour": SIGN_COLOUR }),
    );
    run(&s, "object.select", json!({ "ids": [] }));
    save_as(&dir, &s, "Coffee sign");
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    settle(&mut h);
    (dir, h)
}

fn prepare_roll(theme: Theme, name: &str) {
    let (_dir, mut h) = roll_window(theme);
    save(&mut h, name);
}

/// The website's `roll` slot: 800 x 500 points of the canvas at 2x, zoomed
/// out so the roll is in it from side to side, with the band and its words
/// near the lower edge.
fn roll_card(theme: Theme) {
    let (_dir, mut h) = roll_window(theme);
    twice_as_sharp(&mut h);
    let cut = &mut app_mut(&mut h).ui.cut;
    let canvas = cut.canvas_rect;
    let side = cut.view.mm_to_screen(kurbo::Point::new(300.0, 0.0)).x;
    let fixed = egui::vec2(side, canvas.bottom());
    let px = 2.05;
    let k = px / cut.view.px_per_mm;
    cut.view = flatcraft::ui::canvas::CanvasView {
        // A bit higher than the fit, so the words stand below the band.
        offset: fixed + (cut.view.offset - fixed) * k - egui::vec2(0.0, 14.0),
        px_per_mm: px,
    };
    cut.fit_pending = false;
    settle(&mut h);
    let min = egui::pos2(
        (side - 150.0 * px - CARD[0] / 2.0).round(),
        (canvas.bottom() - CARD[1]).round(),
    );
    let crop = egui::Rect::from_min_size(min, egui::vec2(CARD[0], CARD[1]));
    save_site_crop(&mut h, "roll", theme, crop);
}

/// Two by two pixels for every point, the layout as before.
fn twice_as_sharp(h: &mut AppHarness) {
    sharper(h, 2.0);
}

/// `ppp` pixels for every point, the layout as before: a zoom of 2 halves
/// the points of the screen in the frame it starts, and the next frame
/// sets the size in points back.
fn sharper(h: &mut AppHarness, ppp: f32) {
    h.set_pixels_per_point(ppp);
    settle(h);
    h.set_size(egui::vec2(
        WINDOW[0] + 2.0 * MARGIN as f32,
        WINDOW[1] + 2.0 * MARGIN as f32,
    ));
    settle(h);
}

/// A bundled sample, saved under its title in the temp dir so the tab
/// has its name.
fn saved_sample(dir: &tempfile::TempDir, s: &SharedSession, id: &str) {
    open_sample(s, id);
    run(s, "object.select", json!({ "ids": [] }));
    save_as(dir, s, sample_title(id));
}

/// The title of a sample [`open_sample`] opens.
fn sample_title(id: &str) -> &'static str {
    match id {
        "gift-tags" => "Gift tags",
        "iron-on-shirt" => "Iron-on shirt motif",
        "stencil" => "Stencil",
        _ => flatcraft::ui::samples::file(id).unwrap().0.title,
    }
}

/// The website cards of samples: the file and the slot. The drawings are
/// the landscape sheets, which fill a card.
const SAMPLE_CARDS: [(&str, &str); 4] = [
    ("space-stickers", "sample-space-stickers"),
    ("folded-paper-star", "sample-folded-paper-star"),
    ("isle-of-kerf-a4-landscape", "sample-isle-of-kerf"),
    (
        "screws-nuts-and-holes-a4-landscape",
        "sample-screws-nuts-and-holes",
    ),
];

/// A website card of a sample: 800 x 500 points of the canvas in
/// Layout at 2x, zoomed to the design, on a Cameo 2 and in the sample's own
/// material.
fn sample_card(theme: Theme, id: &str, slot: &str) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    open_sample(&s, id);
    let state = run(&s, "document.state", json!({}));
    let design = state["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| bounds_of(&s, o["id"].as_u64().unwrap()))
        .reduce(|a, b| a.union(b))
        .unwrap();
    run(&s, "object.select", json!({ "ids": [] }));
    run(&s, "job.set_plotter", json!({ "id": CAMEO.0.0 }));
    save_as(&dir, &s, sample_title(id));
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    twice_as_sharp(&mut h);
    let canvas = app(&h).ui.prepare.canvas_rect;
    // A small edge around the sheets, so their details read.
    let room = 1.06;
    let px =
        (CARD[0] / (design.width() as f32 * room)).min(CARD[1] / (design.height() as f32 * room));
    view_on(&mut h, design.center(), canvas.center(), px);
    let min = (canvas.center() - egui::vec2(CARD[0], CARD[1]) / 2.0).round();
    let crop = egui::Rect::from_min_size(min, egui::vec2(CARD[0], CARD[1]));
    save_site_crop(&mut h, slot, theme, crop);
}

/// The middle of the iron-on sample as it is cut, in mat mm.
const WEED_MID: [f32; 2] = [152.0, 148.0];

/// The iron-on sample in Prepare, with a weed box and weed lines.
fn weeding(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    open_sample(&s, "iron-on-shirt");
    run(&s, "job.set_plotter", json!({ "id": CAMEO.0.0 }));
    run(
        &s,
        "job.set_weeding",
        json!({ "box": true, "margin_mm": 4, "lines": "both", "spacing_mm": 20 }),
    );
    save_as(&dir, &s, "Iron-on shirt motif");
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    // The weed box and lines are the subject: no numbers over them.
    app_mut(&mut h).ui.cut.show.order = false;
    app_mut(&mut h).ui.cut.show.travel = false;
    settle(&mut h);
    // Zoomed in on the weed box, in the middle of the cutting area.
    let cut = &mut app_mut(&mut h).ui.cut;
    let px = cut.canvas_rect.height() / 215.0;
    cut.view = flatcraft::ui::canvas::CanvasView {
        offset: cut.canvas_rect.center().to_vec2() - egui::vec2(WEED_MID[0], WEED_MID[1]) * px,
        px_per_mm: px,
    };
    cut.fit_pending = false;
    put(&mut h, out, theme);
}

/// The Trace dialog on the rocket, with its preview.
fn trace(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    rocket_tags(&dir, &s);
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
    app_mut(&mut h).ui.workspace = Workspace::Layout;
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

/// The rocket tags on copy paper, with the cut reports and own cuts of
/// `common::materials` (copy paper has a setting, ORACAL 651 (EU) has
/// reports and two own cuts), and the workspace Materials with
/// `select` picked.
fn materials_workspace(theme: Theme, select: &str) -> (tempfile::TempDir, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let (s, ids) = usb_session(&dir, theme, &[CAMEO]);
    // The graph shows the areas of the types as they ship: a type with one
    // own cut has a narrow one.
    if select == common::materials::PAPER {
        good_cuts(&s, &ids[0]);
    }
    common::materials::with_reports(&s);
    rocket_tags(&dir, &s);
    run(
        &s,
        "job.set_material",
        json!({ "id": common::materials::PAPER }),
    );
    common::materials::own_cuts(&s);
    common::materials::pin_days(&s);
    let path = dir.path().join("Rocket tags.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::OpenMaterials {
            select: Some(select.to_string()),
        }],
    );
    settle(&mut h);
    (dir, h)
}

/// Scrolls the list in Materials to its top with the wheel.
fn list_to_top(h: &mut AppHarness) {
    let window = app(h).ui.materials.rect.expect("Materials is drawn");
    h.hover_at(window.min + egui::vec2(200.0, 400.0));
    for _ in 0..20 {
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, 2000.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
            modifiers: egui::Modifiers::NONE,
        });
    }
    settle(h);
    h.event(egui::Event::PointerGone);
}

/// The list in Materials on copy paper: your setting and the
/// suggestion in the list, the details on the right. The list opened at
/// copy paper's row; it starts at its top, where no row is cut off and
/// copy paper still shows.
fn materials_list(theme: Theme, name: &str) {
    let (_dir, mut h) = materials_workspace(theme, common::materials::PAPER);
    list_to_top(&mut h);
    save(&mut h, name);
}

/// The website's `materials` slot: an 800 x 500 point crop of the main
/// view from its top left corner, rendered at 2x (1600 x 1000 pixels). The
/// list is sorted by Your setting, so the materials with a setting come
/// first.
fn materials_card(theme: Theme) {
    let (_dir, mut h) = materials_workspace(theme, common::materials::PAPER);
    // The column header: the leftmost button of that name.
    h.query_all_by_role_and_label(Role::Button, mw_text::COL_YOUR_SETTING)
        .min_by(|a, b| a.rect().min.x.total_cmp(&b.rect().min.x))
        .expect("the Your setting column")
        .click();
    settle(&mut h);
    // The list opened at copy paper's old row; the wheel takes it to the
    // top, where copy paper is now.
    list_to_top(&mut h);
    twice_as_sharp(&mut h);
    let window = app(&h).ui.materials.rect.expect("Materials is drawn");
    let crop = egui::Rect::from_min_size(window.min.round(), egui::vec2(CARD[0], CARD[1]));
    save_site_crop(&mut h, "materials", theme, crop);
}

/// The graph in Materials on ORACAL 651 (EU): the shaded areas of
/// the 14 types, and the reports and own cuts of the product as marks.
fn materials_graph(theme: Theme, name: &str) {
    let (_dir, mut h) = materials_workspace(theme, common::materials::VINYL_651);
    h.get_by_role_and_label(Role::Button, mw_text::GRAPH)
        .click();
    settle(&mut h);
    assert_eq!(app(&h).ui.materials.view, mw::View::Graph);
    // The pointer leaves the window, so the button looks as it rests.
    h.event(egui::Event::PointerGone);
    save(&mut h, name);
}

/// "How did it go?" after a job of a sticker on permanent vinyl and a
/// force ladder of copy paper: the two questions answered for the
/// sticker, four squares of the ladder rated.
fn rating(theme: Theme, name: &str) {
    let dir = tempfile::tempdir().unwrap();
    let (s, cameo) = maker_session(&dir, theme);
    rocket_tags(&dir, &s);
    sheet(&s, "adhesive-vinyl-permanent");
    run(
        &s,
        "materials.force_ladder",
        json!({ "id": common::materials::PAPER }),
    );
    cut_on(&s, &cameo);
    // The cut seems to be from one fixed day.
    common::materials::pin_days(&s);
    // Saved after its last change, so the tab shows no unsaved dot.
    let path = dir.path().join("Rocket tags.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let entry = s.lock().unwrap().cut_log().entries.last().unwrap().clone();
    let d = RatingDialog::about(&entry, &s.lock().unwrap()).expect("the cut can be rated");
    let forces: Vec<u8> = d.ladders[0].squares.iter().map(|q| q.0).collect();
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    settle(&mut h);
    app_mut(&mut h).ui.outcome = Some(d);
    settle(&mut h);
    for label in [outcome::THROUGH_YES, outcome::BACKING_NO] {
        h.get_by_role_and_label(Role::RadioButton, label).click();
        settle(&mut h);
    }
    for (force, column) in [
        (forces[0], outcome::NOT_THROUGH),
        (forces[2], outcome::THROUGH_FINE),
        (forces[3], outcome::THROUGH_FINE),
        (forces[5], outcome::BACKING_CUT),
    ] {
        h.get_by_role_and_label(Role::RadioButton, &outcome::square_name(force, column))
            .click();
        settle(&mut h);
    }
    // The pointer leaves the window, so no card covers the dialog.
    h.event(egui::Event::PointerGone);
    save(&mut h, name);
}

/// Four round felt coasters, each with another shape in its middle.
const COASTERS_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="210mm" height="210mm" viewBox="0 0 210 210">
<g fill-rule="evenodd">
<path d="M50 5 A45 45 0 1 0 50.01 5Z M50 72 C20 52 26 30 40 30 C46 30 50 35 50 39 C50 35 54 30 60 30 C74 30 80 52 50 72Z"/>
<path d="M160 5 A45 45 0 1 0 160.01 5Z M160 22 L167 43 L189 43 L171 56 L178 77 L160 64 L142 77 L149 56 L131 43 L153 43Z"/>
<path d="M50 115 A45 45 0 1 0 50.01 115Z M50 135 A25 25 0 1 0 50.01 135Z"/>
<path d="M160 115 A45 45 0 1 0 160.01 115Z M160 132 Q164 156 188 160 Q164 164 160 188 Q156 164 132 160 Q156 156 160 132Z"/>
</g></svg>"#;

/// The pictures FlatCraft takes of the jobs in the Journal: each design is
/// sent to File Output in a session of its own.
fn journal_pictures(dir: &tempfile::TempDir, theme: Theme) -> Vec<(&'static str, Vec<u8>)> {
    let bench = tempfile::tempdir().unwrap();
    let s = shot_session(&bench, theme);
    let box_net = std::fs::read_to_string(out_dir().join("box-net.svg")).unwrap();
    let svg = |svg: &str| {
        run(&s, "document.new", json!({}));
        let id = run(
            &s,
            "object.import_svg",
            json!({ "svg": svg, "name": "Design" }),
        )["id"]
            .clone();
        run(
            &s,
            "object.move",
            json!({ "ids": [id], "center_mm": [150.0, 150.0] }),
        );
    };
    let mut out = Vec::new();
    for name in [
        "Felt coasters",
        "Band shirt",
        "Gift tags",
        "Rocket sticker",
        "Window star",
        "Pantry labels",
        "Gift box net",
        "Stencil BOOK",
        "Make something",
    ] {
        match name {
            "Felt coasters" => svg(COASTERS_SVG),
            "Band shirt" => open_sample(&s, "iron-on-shirt"),
            "Gift tags" => open_sample(&s, "gift-tags"),
            "Rocket sticker" => {
                run(&s, "document.new", json!({}));
                add_rocket(dir, &s, 120.0, 110.0);
            }
            "Window star" => open_sample(&s, "window-star"),
            "Pantry labels" => open_sample(&s, "pantry-labels"),
            "Gift box net" => svg(&box_net),
            "Stencil BOOK" => svg(BOOK_SVG),
            _ => open_sample(&s, "make-something"),
        }
        run(&s, "job.send", json!({}));
        let g = s.lock().unwrap();
        let entry = g.cut_log().entries.last().unwrap().clone();
        let png = flatcraft_engine::cutlog::thumbnail_path(bench.path(), &entry)
            .and_then(|p| std::fs::read(p).ok())
            .unwrap_or_else(|| panic!("the picture of {name}"));
        out.push((name, png));
    }
    out
}

/// The Journal: eleven jobs over several months on two machines, each with
/// its picture, in felt, vinyl, card and more, a mix of ratings, and one
/// recipe, "Felt coasters, the good ones", picked so the
/// detail area shows its settings per step, its note and "Make it
/// again". The journal reads these entries through a reader (no cut log
/// file) and its file check says every file is there; the wall clock
/// stands on 18 Dec 2026, so the dates read the same on every run (the
/// Journal shows them in the local time zone). Rendered with the other
/// shots in the release's screenshot task, never by hand.
fn journal(theme: Theme, out: Out) {
    use flatcraft_engine::cutlog::{self, CutEntry, CutLog, EntryRating, JournalNote, NoteBy};
    use flatcraft_materials::record::CutResult;
    const BASE: &str = r#"{"kind":"cut","id":"j0","date":"2026-12-10T10:00:00Z","document":"Fox","plotter_id":"silhouette-cameo-2","plotter":"Silhouette Cameo 2","material_id":"adhesive-vinyl-permanent","material":"Adhesive vinyl","mat_id":"cameo-12x12","mat":"Cameo 12 x 12 in","speed":5,"force":12,"passes":1,"strategy":"quality","keep_mode":"pieces","size":{"bytes":1200,"toolpaths":3,"cut_mm":400.0,"travel_mm":120.0},"target":{"kind":"file","files":["/Users/maker/Cuts/Fox.gpgl"]},"machine_id":"m-0123456789abcdef","machine":"Cameo 2","end":{"state":"done"}}"#;
    let make =
        |id: &str, doc: &str, date: &str, machine: &str, mat: (&str, &str), s: (u8, u8, u32)| {
            let mut e: CutEntry = serde_json::from_str(BASE).unwrap();
            e.id = id.into();
            e.document = doc.into();
            e.date = date.into();
            e.machine = Some(machine.into());
            e.material_id = mat.0.into();
            e.material = mat.1.into();
            (e.speed, e.force, e.passes) = s;
            e.steps = vec![cutlog::LoggedStep {
                name: "Cut through".into(),
                tool: flatcraft_core::document::Tool::Blade,
                material_id: e.material_id.clone(),
                material: e.material.clone(),
                speed: s.0,
                force: s.1,
                passes: s.2,
                state: flatcraft_engine::jobs::StepState::Done,
                blade: None,
                blade_depth: Some(3),
                cut_intent: Some(flatcraft_materials::facts::CutIntent::Through),
                ladder: None,
                step_id: Some(1),
                material_type: e.material_id.clone(),
                bounds: None,
                material_colour: None,
                cut_mm: None,
                blade_cut_m: None,
                blade_name: None,
            }];
            e
        };
    let rate = |e: &mut CutEntry, r: CutResult, note: &str| {
        e.rating = Some(EntryRating {
            steps: vec![(0, r)],
            note: note.into(),
        });
    };
    let felt = ("felt", "Felt");
    let vinyl = ("adhesive-vinyl-permanent", "Adhesive vinyl (permanent)");
    let iron_on = ("heat-transfer-vinyl", "Heat transfer vinyl (smooth)");
    let card = ("cardstock-light", "Cardstock (light)");
    let kraft = ("kraft-paper", "Kraft paper");
    let cling = ("window-cling", "Window cling");
    let mut coasters = make(
        "j1",
        "Felt coasters",
        "2026-11-28T15:30:00Z",
        "Cameo 2",
        felt,
        (3, 18, 2),
    );
    rate(&mut coasters, CutResult::Worked, "");
    coasters.recipe = Some("Felt coasters, the good ones".into());
    // One note: with a second one the detail area cannot show it and
    // "Show the project file" at once.
    coasters.notes = vec![JournalNote {
        note: "n1".into(),
        at: "2026-12-12T18:45:00Z".into(),
        by: NoteBy::You,
        text: "Tape the felt down at the corners, or it creeps.".into(),
    }];
    let rated = |id, doc, date, machine, mat, values, r: Option<CutResult>| {
        let mut e = make(id, doc, date, machine, mat, values);
        if let Some(r) = r {
            rate(&mut e, r, "");
        }
        e
    };
    use CutResult::{TooDeep, TooShallow, Worked};
    let (cameo, file) = ("Cameo 2", "File Output");
    let mut entries = vec![
        coasters,
        rated(
            "j2",
            "Band shirt",
            "2026-12-16T19:20:00Z",
            cameo,
            iron_on,
            (5, 5, 1),
            Some(Worked),
        ),
        rated(
            "j3",
            "Gift tags",
            "2026-12-14T11:05:00Z",
            cameo,
            kraft,
            (3, 20, 1),
            Some(Worked),
        ),
        rated(
            "j4",
            "Gift tags",
            "2026-12-14T10:40:00Z",
            cameo,
            kraft,
            (3, 14, 1),
            Some(TooShallow),
        ),
        rated(
            "j5",
            "Rocket sticker",
            "2026-12-02T16:00:00Z",
            cameo,
            vinyl,
            (5, 9, 1),
            Some(Worked),
        ),
        rated(
            "j6",
            "Window star",
            "2026-11-30T09:10:00Z",
            cameo,
            cling,
            (5, 8, 1),
            Some(Worked),
        ),
        rated(
            "j7",
            "Pantry labels",
            "2026-11-07T14:25:00Z",
            cameo,
            vinyl,
            (5, 9, 1),
            Some(Worked),
        ),
        rated(
            "j8",
            "Pantry labels",
            "2026-11-07T14:05:00Z",
            cameo,
            vinyl,
            (5, 13, 1),
            Some(TooDeep),
        ),
        rated(
            "j9",
            "Gift box net",
            "2026-10-21T13:40:00Z",
            file,
            card,
            (3, 12, 1),
            None,
        ),
        rated(
            "j10",
            "Stencil BOOK",
            "2026-09-09T17:15:00Z",
            cameo,
            card,
            (3, 12, 1),
            Some(Worked),
        ),
        rated(
            "j11",
            "Make something",
            "2026-08-18T10:20:00Z",
            file,
            card,
            (3, 12, 1),
            None,
        ),
    ];
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    let pictures = journal_pictures(&dir, theme);
    for e in &mut entries {
        let png = &pictures
            .iter()
            .find(|(name, _)| *name == e.document)
            .unwrap_or_else(|| panic!("a picture of {}", e.document))
            .1;
        e.thumbnail = Some(cutlog::write_thumbnail(dir.path(), &e.id, png).unwrap());
    }
    // The recipe's file is a made-up path; the Journal's file check says
    // it is there, so Show, Open and Make it again are live and no temp
    // folder shows.
    entries[0].path = Some("/Users/maker/Projects/Felt coasters.flatcraft".into());
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    let now: std::time::SystemTime = {
        let ts: jiff::Timestamp = "2026-12-18T12:00:00Z".parse().unwrap();
        std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(ts.as_second()).unwrap())
    };
    app_mut(&mut h).wall_clock = Arc::new(move || now);
    let log = CutLog {
        entries,
        ..CutLog::default()
    };
    let w = std::mem::take(&mut app_mut(&mut h).ui.journal);
    app_mut(&mut h).ui.journal = w
        .with_reader(Arc::new(move |_| log.clone()))
        .with_file_check(Arc::new(|_| true));
    app_mut(&mut h).ui.workspace = Workspace::Journal;
    h.step();
    wait_until(&mut h, |a| a.ui.journal.loading());
    // The recipe is the first row; its click picks it.
    let rect = app(&h).ui.journal.rect.expect("the journal is drawn");
    let detail = app(&h).ui.journal.detail;
    h.query_all_by_label("Felt coasters, the good ones")
        .find(|n| {
            n.accesskit_node().role() == Role::Label
                && rect.contains(n.rect().center())
                && !detail.is_some_and(|d| d.contains(n.rect().center()))
        })
        .expect("the recipe row")
        .click();
    settle(&mut h);
    // The detail area scrolls just far enough that the note shows whole,
    // so "Show the project file", "Make it again" and the note are in the picture.
    let detail = app(&h).ui.journal.detail.expect("the detail area");
    let in_detail = |h: &AppHarness, text: &str| {
        h.query_all_by_label_contains(text)
            .map(|n| n.rect())
            .find(|r| detail.x_range().contains(r.center().x))
            .unwrap_or_else(|| panic!("{text} in the detail area"))
    };
    let last = in_detail(&h, "or it creeps")
        .bottom()
        .max(in_detail(&h, "Remove note 1").bottom());
    let shift = last + 6.0 - detail.bottom();
    if shift > 0.0 {
        h.hover_at(in_detail(&h, "Silhouette Cameo 2").center());
        h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -shift),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
            modifiers: egui::Modifiers::NONE,
        });
        settle(&mut h);
    }
    for text in [
        "Show the project file",
        "Make it again",
        "or it creeps",
        "Remove note 1",
    ] {
        let r = in_detail(&h, text);
        assert!(
            r.top() >= detail.top() && r.bottom() <= detail.bottom(),
            "{text} shows whole in the detail area: {r:?} in {detail:?}"
        );
    }
    // The pointer leaves the window, so no card covers the detail.
    h.event(egui::Event::PointerGone);
    put(&mut h, out, theme);
}

/// A planet with a ring and two sparkles, for the live outline: drawn
/// here, no third-party art. The sparkles sit about 5 mm off the planet,
/// so a wide outline takes them in and a narrow one lets them go.
const PLANET_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="84mm" height="64mm" viewBox="0 0 84 64">
<circle cx="42" cy="34" r="17"/>
<path fill-rule="evenodd" transform="rotate(-16 42 34)" d="M8 34 A34 9.5 0 1 0 76 34 A34 9.5 0 1 0 8 34 Z M15 34 A27 5.5 0 1 0 69 34 A27 5.5 0 1 0 15 34 Z"/>
<path d="M20 5 Q22 11 28 13 Q22 15 20 21 Q18 15 12 13 Q18 11 20 5 Z"/>
<path d="M67 44 Q68.5 48.5 73 50 Q68.5 51.5 67 56 Q65.5 51.5 61 50 Q65.5 48.5 67 44 Z"/>
</svg>"#;

/// The size of an animated website shot and its still, in points: the
/// spotlight sections of the page show them at this size.
const FILM: [u32; 2] = [960, 600];

/// The frames of one animated website shot. Each state of the window is
/// one frame, taken once the window holds still (see [`steady`]), cropped
/// to `crop` (screen points, the harness margin included). The frames go to
/// `site/assets/shots/.frames/<slot>-<theme>/0000.png` and on (git-ignored);
/// `cargo xtask readme-shots` turns each folder into `<slot>-<theme>.webp`,
/// its last frame into the still `<slot>-<theme>.png` and its first frame
/// into `<slot>-<theme>-start.png`.
struct Film {
    dir: std::path::PathBuf,
    crop: egui::Rect,
    frames: usize,
}

impl Film {
    /// A new film of `slot` in `theme`; frames of an earlier run go.
    fn new(slot: &str, theme: Theme, crop: egui::Rect) -> Self {
        let theme = match theme {
            Theme::Dark => "dark",
            _ => "light",
        };
        let dir = site_dir().join(".frames").join(format!("{slot}-{theme}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self {
            dir,
            crop,
            frames: 0,
        }
    }

    /// The window as it is now, as the next frame.
    fn frame(&mut self, h: &mut AppHarness) {
        let img = steady(h);
        self.keep(img);
    }

    /// A rendered window, cropped, as the next frame.
    fn keep(&mut self, (w, ht, raw): (u32, u32, Vec<u8>)) {
        let x0 = self.crop.min.x as u32;
        let y0 = self.crop.min.y as u32;
        let (cw, ch) = (self.crop.width() as u32, self.crop.height() as u32);
        assert!(
            x0 + cw <= w - MARGIN && y0 + ch <= ht - MARGIN,
            "the crop {:?} leaves the window",
            self.crop
        );
        let mut data = Vec::with_capacity((cw * ch * 4) as usize);
        for y in y0..y0 + ch {
            let start = ((y * w + x0) * 4) as usize;
            data.extend_from_slice(&raw[start..start + (cw * 4) as usize]);
        }
        let size = tiny_skia::IntSize::from_wh(cw, ch).unwrap();
        let pixmap = tiny_skia::Pixmap::from_vec(data, size).unwrap();
        pixmap
            .save_png(self.dir.join(format!("{:04}.png", self.frames)))
            .unwrap();
        self.frames += 1;
    }

    /// The window as it is now, `n` times: a pause in the film.
    fn hold(&mut self, h: &mut AppHarness, n: usize) {
        for _ in 0..n {
            self.frame(h);
        }
    }

    /// The point of the canvas in the middle of what the film shows.
    fn middle(&self, canvas: egui::Rect) -> egui::Pos2 {
        canvas.intersect(self.crop).center()
    }
}

/// The crop of the animated shots: the right part of the window, from
/// the Position and size group of the ribbon down, with the inspector.
/// The window is this much wider than [`WINDOW`], so the crop starts at
/// the line in front of that group and keeps the inspector whole.
const FILM_WINDOW: [f32; 2] = [1764.0, 900.0];

fn film_crop() -> egui::Rect {
    egui::Rect::from_min_size(
        egui::pos2(
            MARGIN as f32 + FILM_WINDOW[0] - FILM[0] as f32,
            MARGIN as f32,
        ),
        egui::vec2(FILM[0] as f32, FILM[1] as f32),
    )
}

fn film_harness(dir: &tempfile::TempDir, s: SharedSession) -> AppHarness {
    let size = [
        FILM_WINDOW[0] + 2.0 * MARGIN as f32,
        FILM_WINDOW[1] + 2.0 * MARGIN as f32,
    ];
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    harness_sized(dir, s, size, 8, move |a| {
        a.with_clock(move || *clock.lock().unwrap())
    })
}

/// Puts the mat point `mm` at the screen point `at`, `px` points per mm.
fn view_on(h: &mut AppHarness, mm: kurbo::Point, at: egui::Pos2, px: f32) {
    let p = &mut app_mut(h).ui.prepare;
    p.view = flatcraft::ui::canvas::CanvasView {
        offset: at.to_vec2() - egui::vec2(mm.x as f32, mm.y as f32) * px,
        px_per_mm: px,
    };
    p.fit_pending = false;
    settle(h);
}

/// The placed box of object `id`, in mat mm.
fn bounds_of(s: &SharedSession, id: u64) -> kurbo::Rect {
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
}

/// The live outline: a planet sticker gets an outline, and its distance
/// goes 0.5 mm -> 5 mm -> 2 mm through `object.set_offset`, the command of
/// the inspector's Outline section. The outline grows around the sparkles
/// and lets them go again; the Distance field counts along.
fn live_offset(theme: Theme) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    let planet = run(
        &s,
        "object.import_svg",
        json!({ "svg": PLANET_SVG, "name": "Planet" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "object.move",
        json!({ "ids": [planet], "center_mm": [150.0, 150.0] }),
    );
    let made = run(
        &s,
        "object.offset",
        json!({ "ids": [planet], "distance_mm": 0.5 }),
    );
    let outline = made["created"][0].as_u64().expect("the outline");
    run(&s, "object.select", json!({ "ids": [outline] }));
    let path = dir.path().join("Planet sticker.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = film_harness(&dir, s.clone());
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    let mut film = Film::new("live-offset", theme, film_crop());
    let at = film.middle(app(&h).ui.prepare.canvas_rect);
    view_on(&mut h, kurbo::Point::new(150.0, 150.0), at, 6.0);
    // The pointer leaves, so no hover card shows.
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    let set = |h: &mut AppHarness, mm: f64| {
        run(
            &s,
            "object.set_offset",
            json!({ "id": outline, "distance_mm": mm }),
        );
        settle(h);
    };
    film.frame(&mut h);
    // Quarter millimetres: 0.5 up to 5, a pause, then down to 2.
    for q in 3..=20 {
        set(&mut h, f64::from(q) * 0.25);
        film.frame(&mut h);
    }
    film.hold(&mut h, 8);
    for q in (8..20).rev() {
        set(&mut h, f64::from(q) * 0.25);
        film.frame(&mut h);
    }
}

/// A real double-click at `p`: two clicks 20 ms apart by the input clock,
/// one frame per press and release, well after any click before it, so
/// egui sees a double-click (not a triple) whatever the step time.
fn double_click(h: &mut AppHarness, p: egui::Pos2) {
    h.event(egui::Event::PointerMoved(p));
    settle(h);
    let mut t = h.ctx.input(|i| i.time) + 2.0;
    for _ in 0..2 {
        for pressed in [true, false] {
            t += 0.02;
            h.input_mut().time = Some(t);
            h.event(egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
    }
    settle(h);
}

/// Jordi's donkey: a black drawing on a transparent ground, 422 px
/// square, with no dpi in the file. Its white belly is a hole in the body
/// with a thin strip under it.
fn donkey_png() -> std::path::PathBuf {
    out_dir().join("assets").join("esel.png")
}

/// The hole a click at `at` (mat mm) inside object `id` picks: its box.
fn hole_at(s: &SharedSession, id: u64, at: kurbo::Point) -> kurbo::Rect {
    let got = run(
        s,
        "object.shapes",
        json!({ "id": id, "at_mm": [at.x, at.y] }),
    );
    let b = &got["shapes"][0]["holes"][0]["bounds_mm"];
    let f = |k: &str| {
        b[k].as_f64()
            .unwrap_or_else(|| panic!("no hole at {at:?}: {got}"))
    };
    kurbo::Rect::new(f("x0"), f("y0"), f("x1"), f("y1"))
}

/// A real click at `p`, well after any click before it, so egui sees a
/// single click.
fn click_once(h: &mut AppHarness, p: egui::Pos2) {
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 2.0);
    h.hover_at(p);
    settle(h);
    common::click_at(h, p);
    settle(h);
}

/// Shape editing: the traced donkey, zoomed in on its belly. A
/// double-click goes inside the object, a click picks the belly hole, and
/// a drag moves the hole alone 3 mm up, so the thin strip under it gets
/// thicker. The cut lines follow.
fn shape_edit(theme: Theme) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    // Imported from a copy named for the object; the link to the temp
    // file is dropped, so no path shows anywhere.
    let png = dir.path().join("Donkey.png");
    std::fs::copy(donkey_png(), &png).unwrap();
    let id = run(&s, "object.import", json!({ "path": png }))["id"]
        .as_u64()
        .unwrap();
    // The file has no dpi, so the trace takes 300 and the donkey is
    // 36 mm wide; that drops the belly hole as too small. At 80 dpi it is
    // about 134 mm wide.
    run(
        &s,
        "object.retrace",
        json!({ "id": id, "settings": { "dpi_override": 80.0 } }),
    );
    run(&s, "object.unlink", json!({ "ids": [id] }));
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "center_mm": [150.0, 150.0] }),
    );
    run(&s, "object.select", json!({ "ids": [] }));
    let path = dir.path().join("Donkey.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let b = bounds_of(&s, id);
    assert!(
        (120.0..150.0).contains(&b.width()),
        "the donkey is {} mm wide",
        b.width()
    );
    // The belly hole lies at x 131..251, y 238..258 of the drawing's
    // 422 px, the body around it.
    let at_px = |x: f64, y: f64| {
        kurbo::Point::new(
            b.x0 + (x - 1.0) / 419.0 * b.width(),
            b.y0 + (y - 1.0) / 419.0 * b.height(),
        )
    };
    let hole = hole_at(&s, id, at_px(191.0, 248.0));
    let belly = hole.center();
    // Hints folded: its header counts them, and no card is cut off below.
    s.lock()
        .unwrap()
        .prefs
        .panel_sections
        .insert(flatcraft::ui::inspector::object::HINTS.into(), false);
    let mut h = film_harness(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = f32::INFINITY);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    // The canvas starts at the crop, so the banner of the inside shows whole.
    canvas_at_crop(&mut h);
    let mut film = Film::new("shape-edit", theme, film_crop());
    let at = film.middle(app(&h).ui.prepare.canvas_rect);
    h.event(egui::Event::PointerGone);
    // The whole donkey (a bit low, below the banner's place), then a zoom in
    // on the belly.
    let (near, far) = (2.7_f32, 14.0_f32);
    let whole = b.center() - kurbo::Vec2::new(0.0, 9.0);
    // The view `e` of the way in: evenly in scale, around one fixed point.
    let zoom = |h: &mut AppHarness, e: f32| {
        let px = near * (far / near).powf(e);
        let left = f64::from((near / px) * (far - px) / (far - near));
        view_on(h, belly + (whole - belly) * left, at, px);
    };
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    zoom(&mut h, 0.0);
    film.hold(&mut h, 8);
    let steps = 18;
    for i in 1..=steps {
        zoom(&mut h, ease(i as f32 / steps as f32));
        film.frame(&mut h);
    }
    film.hold(&mut h, 6);
    let view = app(&h).ui.prepare.view;
    // Inside: a double-click on the body above the belly picks the body.
    let body = view.mm_to_screen(kurbo::Point::new(belly.x, hole.y0 - 4.0));
    h.hover_at(body);
    settle(&mut h);
    film.hold(&mut h, 4);
    double_click(&mut h, body);
    film.hold(&mut h, 10);
    // A click in the belly picks the hole alone.
    let from = view.mm_to_screen(belly);
    click_once(&mut h, from);
    film.hold(&mut h, 10);
    // Away from the clicks, so the press of the drag is no second click.
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 2.0);
    h.drag_at(from);
    settle(&mut h);
    let lift = 3.0;
    let to = from - egui::vec2(0.0, lift as f32 * far);
    let steps = 18;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let e = t * t * (3.0 - 2.0 * t);
        h.hover_at(from + (to - from) * e);
        settle(&mut h);
        film.frame(&mut h);
    }
    h.drop_at(to);
    settle(&mut h);
    let moved = hole_at(&s, id, belly - kurbo::Vec2::new(0.0, lift));
    assert!(
        (hole.y0 - moved.y0 - lift).abs() < 0.2,
        "the hole went from {hole:?} to {moved:?}"
    );
    film.hold(&mut h, 12);
    // Back out to the whole donkey, so the last picture stands alone.
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    for i in (0..steps).rev() {
        zoom(&mut h, ease(i as f32 / steps as f32));
        film.frame(&mut h);
    }
}

/// Snapping: gift tags in a row, and a third one dragged in from below.
/// Near the row it clicks into place: the guide lines of its top and
/// centre and the equal gap markers show. The film ends with the tag
/// still held there, so the still keeps the guides.
fn snap(theme: Theme) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    open_sample(&s, "gift-tags");
    run(&s, "object.delete", json!({ "ids": [2, 3, 4, 5, 6] }));
    let first = 1_u64;
    let copies = run(
        &s,
        "object.duplicate",
        json!({ "ids": [first], "offset_mm": [0.0, 0.0], "count": 2 }),
    );
    let second = copies["ids"][0].as_u64().unwrap();
    let third = copies["ids"][1].as_u64().unwrap();
    // Tags are 36 mm wide; a 12 mm gap between the first two.
    for (id, x, y) in [
        (first, 90.0, 110.0),
        (second, 138.0, 110.0),
        (third, 205.0, 150.0),
    ] {
        let to = json!({ "ids": [id], "x_mm": x, "y_mm": y });
        run(&s, "object.move", to);
    }
    run(&s, "object.select", json!({ "ids": [] }));
    let path = dir.path().join("Gift tag row.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = film_harness(&dir, s.clone());
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    let [a, b, start] = [first, second, third].map(|id| bounds_of(&s, id));
    let mut film = Film::new("snap", theme, film_crop());
    let at = film.middle(app(&h).ui.prepare.canvas_rect);
    let px = 3.6;
    // The row a little above the middle, the tag below it in view.
    let centre = kurbo::Point::new((a.x0 + start.x1) / 2.0, a.center().y + 14.0);
    view_on(&mut h, centre, at, px);
    let view = app(&h).ui.prepare.view;
    run(&s, "object.select", json!({ "ids": [third] }));
    settle(&mut h);
    // The pointer ends 1.5 mm off the spot where the gaps are equal, so
    // the tag visibly clicks into place.
    let want_x = b.x1 + (b.x0 - a.x1);
    let dx = want_x - start.x0 + 1.5;
    let dy = a.y0 - start.y0 + 1.5;
    let from_mm = kurbo::Point::new(start.center().x, start.center().y + 8.0);
    let from = view.mm_to_screen(from_mm);
    let to = view.mm_to_screen(kurbo::Point::new(from_mm.x + dx, from_mm.y + dy));
    h.hover_at(from);
    settle(&mut h);
    film.hold(&mut h, 6);
    h.drag_at(from);
    settle(&mut h);
    let steps = 24;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let e = t * t * (3.0 - 2.0 * t);
        h.hover_at(from + (to - from) * e);
        settle(&mut h);
        film.frame(&mut h);
    }
}

/// A test pattern made by `tools.test_patterns` with `params`, selected
/// and saved as "Test pattern", in a film window in Layout. Hover cards
/// wait for good, so a pointer resting on a switch shows none. Gives the
/// window and the pattern's id.
fn pattern_film(dir: &tempfile::TempDir, s: &SharedSession, params: Value) -> (AppHarness, u64) {
    let id = run(s, "tools.test_patterns", params)["id"]
        .as_u64()
        .unwrap();
    run(s, "object.select", json!({ "ids": [id] }));
    let path = dir.path().join("Test pattern.flatcraft");
    run(s, "project.save", json!({ "path": path }));
    let mut h = film_harness(dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = f32::INFINITY);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    (h, id)
}

/// The page of the test pattern `id` on the mat.
fn page_of(s: &SharedSession, id: u64) -> kurbo::Rect {
    let g = s.lock().unwrap();
    let o = g
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap();
    flatcraft_engine::commands::placed_frame(o).unwrap()
}

/// The width table of a pattern with `tests`, at the default ladder.
fn frontier_of(
    s: &SharedSession,
    id: u64,
    tests: &std::collections::BTreeSet<PatternTest>,
) -> std::sync::Arc<flatcraft_engine::patterns::Frontier> {
    let g = s.lock().unwrap();
    let o = g
        .doc()
        .document
        .get(flatcraft_core::document::ObjectId(id))
        .unwrap();
    let ladder = o.test_pattern.as_ref().unwrap().ladder;
    flatcraft_engine::patterns::frontier(tests, &ladder)
}

/// The part of the canvas the film shows.
fn film_canvas(h: &AppHarness, film: &Film) -> egui::Rect {
    app(h).ui.prepare.canvas_rect.intersect(film.crop)
}

/// A real click on the inspector's control `role` named `label`: the
/// pointer rests on it, presses and lets go, then the window shows the
/// result for a moment.
fn click_in_film(h: &mut AppHarness, film: &mut Film, role: Role, label: &str) {
    let p = h.get_by_role_and_label(role, label).rect().center();
    h.hover_at(p);
    settle(h);
    film.hold(h, 5);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    settle(h);
    film.hold(h, 12);
}

/// The test pattern's switches: a new Quick check, as wide as the cutting
/// area, selected in Layout. Real clicks in its inspector section turn
/// Circles and the Overcut pair on and Offset and closure off, then pick
/// Peel test and Quick check again. The pattern re-packs on the canvas after each
/// click, and the film ends where it began: Quick check after the Peel
/// test comes back at the area's width, like a new one.
fn test_toggle(theme: Theme) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    let (mut h, id) = pattern_film(&dir, &s, json!({ "preset": "quick_check" }));
    let page = page_of(&s, id);
    let width = page.width();
    // The tallest page of the film: Quick check with Circles and the
    // Overcut pair.
    let mut tallest = Preset::QuickCheck.tests(LADDER_AVAILABLE);
    tallest.extend([PatternTest::Circles, PatternTest::OvercutPair]);
    let high = frontier_of(&s, id, &tallest).for_width(width).page.y;
    let mut film = Film::new("test-toggle", theme, film_crop());
    let canvas = film_canvas(&h, &film);
    let pad = 36.0;
    let px = ((canvas.height() - 2.0 * pad) / high as f32)
        .min((canvas.width() - 2.0 * pad) / width as f32);
    // The page's top stays put while it grows down: under the ruler, the
    // tallest page centred in the view.
    let top = canvas.center().y - high as f32 * px / 2.0;
    view_on(
        &mut h,
        kurbo::Point::new(page.center().x, page.y0),
        egui::pos2(canvas.center().x, top),
        px,
    );
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.hold(&mut h, 4);
    for t in [
        PatternTest::Circles,
        PatternTest::OvercutPair,
        PatternTest::Offset,
    ] {
        click_in_film(&mut h, &mut film, Role::CheckBox, t.label());
    }
    for p in [Preset::PeelTest, Preset::QuickCheck] {
        click_in_film(&mut h, &mut film, Role::Button, p.name());
    }
    // The pointer leaves, so the last frame matches the first.
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.frame(&mut h);
}

/// The test pattern's side handle: a pattern of the peel test, small
/// details, the mirror check and sharp tips at its narrowest, a tall
/// block. A real drag of its bottom handle pulls it up, and the tests
/// re-pack wider and wider, into the thinnest strip that still fits
/// across the mat. Snapping is off, so every step of the drag shows.
fn test_resize(theme: Theme) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    s.lock().unwrap().prefs.snap.on = false;
    let tests = [
        PatternTest::Peel,
        PatternTest::Details,
        PatternTest::Mirror,
        PatternTest::Tips,
    ];
    let keys: Vec<&str> = tests.iter().map(|t| t.key()).collect();
    let (mut h, id) = pattern_film(&dir, &s, json!({ "tests": keys, "height_mm": 400.0 }));
    let set = tests.into_iter().collect();
    let f = frontier_of(&s, id, &set);
    run(
        &s,
        "object.set_test_pattern",
        json!({ "id": id, "width_mm": f.min_width() }),
    );
    settle(&mut h);
    let page = page_of(&s, id);
    // The thinnest strip that fits across the cutting area, 2 mm to spare.
    let area = {
        let g = s.lock().unwrap();
        let job = &g.doc().document.job;
        let plotter = g.profiles.plotter(&job.plotter_id).unwrap();
        plotter.cutting_area(&job.media_id).unwrap()
    };
    let (end_w, end_h) = f
        .entries()
        .iter()
        .rev()
        .map(|e| (e.0, e.1))
        .find(|(w, _)| page.x0 + w <= area.x1 - 2.0)
        .expect("a strip that fits the mat");
    let mut film = Film::new("test-resize", theme, film_crop());
    let canvas = film_canvas(&h, &film);
    let pad = 36.0;
    let px = ((canvas.width() - 2.0 * pad) / end_w as f32)
        .min((canvas.height() - 2.0 * pad) / page.height() as f32);
    // The left edge stays put: near the left of the view, the tall block
    // in the middle from top to bottom.
    let top = canvas.center().y - page.height() as f32 * px / 2.0;
    view_on(
        &mut h,
        kurbo::Point::new(page.x0, page.y0),
        egui::pos2(canvas.left() + pad, top),
        px,
    );
    let view = app(&h).ui.prepare.view;
    // The bottom handle, pulled up to just below the strip's height.
    let from = view.mm_to_screen(kurbo::Point::new(page.center().x, page.y1));
    let to = view.mm_to_screen(kurbo::Point::new(page.center().x, page.y0 + end_h + 0.5));
    h.hover_at(from);
    settle(&mut h);
    film.hold(&mut h, 6);
    h.drag_at(from);
    settle(&mut h);
    let steps = 40;
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let e = t * t * (3.0 - 2.0 * t);
        h.hover_at(from + (to - from) * e);
        settle(&mut h);
        film.frame(&mut h);
    }
    h.drop_at(to);
    settle(&mut h);
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.frame(&mut h);
    let end = page_of(&s, id);
    assert!(
        end.x1 <= area.x1 && (end.width() - end_w).abs() < 1e-6,
        "the strip {end:?} fits the cutting area {area:?} at {end_w} mm"
    );
}

/// A real click at `p` in a film: the pointer rests on it, presses and
/// lets go, then the window shows the result for `after` frames.
fn press_in_film(h: &mut AppHarness, film: &mut Film, p: egui::Pos2, after: usize) {
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 2.0);
    h.hover_at(p);
    settle(h);
    film.hold(h, 4);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
        h.step();
    }
    settle(h);
    common::wait_for_workers(h);
    film.hold(h, after);
}

/// A real pick in the inspector's drop-down `combo`: a click opens it,
/// a click on `choice` in its list picks it.
fn pick_in_film(h: &mut AppHarness, film: &mut Film, combo: &str, choice: &str) {
    let p = h
        .get_by_role_and_label(Role::ComboBox, combo)
        .rect()
        .center();
    press_in_film(h, film, p, 6);
    let item = h
        .query_all_by_label(choice)
        .rfind(|n| n.accesskit_node().role() != Role::ComboBox)
        .unwrap_or_else(|| panic!("no {choice} in {combo}"))
        .rect()
        .center();
    press_in_film(h, film, item, 14);
}

/// The Auto-arrange group of the document: its id and its settings.
fn auto_group_of(s: &SharedSession) -> (u64, flatcraft_core::auto_arrange::AutoArrange) {
    let g = s.lock().unwrap();
    g.doc()
        .document
        .groups
        .iter()
        .find_map(|n| Some((n.id.0, n.auto_arrange.clone()?)))
        .expect("an Auto-arrange group")
}

/// How the group `g` places its tags in `frame`: the number of rows, and
/// whether every tag fits.
fn rows_in(s: &SharedSession, g: u64, frame: kurbo::Rect) -> (usize, bool) {
    let guard = s.lock().unwrap();
    let knife = flatcraft_engine::commands::knife_of(&guard);
    let a = flatcraft_engine::auto_group::pass::plan_for(
        &guard.doc().document,
        flatcraft_core::document::ObjectId(g),
        frame,
        knife,
        &Default::default(),
        &Default::default(),
    );
    let mut tops: Vec<f64> = a.places.iter().map(|p| p.at.y0).collect();
    tops.sort_by(f64::total_cmp);
    tops.dedup_by(|a, b| (*a - *b).abs() < 1.0);
    (tops.len(), a.overflow.is_empty())
}

/// Drags the pointer from `from` to `to` in `steps` eased steps, one frame
/// each, the button held, and lets go.
fn drag_in_film(
    h: &mut AppHarness,
    film: &mut Film,
    from: egui::Pos2,
    to: egui::Pos2,
    steps: usize,
) {
    h.input_mut().time = Some(h.ctx.input(|i| i.time) + 2.0);
    h.hover_at(from);
    settle(h);
    film.hold(h, 4);
    h.drag_at(from);
    settle(h);
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        let e = t * t * (3.0 - 2.0 * t);
        h.hover_at(from + (to - from) * e);
        settle(h);
        film.frame(h);
    }
    h.drop_at(to);
    settle(h);
    common::wait_for_workers(h);
}

/// The Auto-arrange group: five gift tags, two big and three small, lie
/// about the mat, selected. Auto-arrange group in the Arrange group of the
/// ribbon asks for a frame, a real drag draws it, and the tags pack inside.
/// A real drag of the frame's right handle pulls it narrower, and the tags
/// flow into more rows while it moves; pulled wider again, they flow back.
/// Then real picks in the inspector's Auto-arrange section switch Layout to
/// Grid and Across to Spread, and the rows line up from edge to edge.
/// Snapping is off, so every step of the drags shows.
fn auto_groups(theme: Theme) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    s.lock().unwrap().prefs.snap.on = false;
    open_sample(&s, "gift-tags");
    run(&s, "object.delete", json!({ "ids": [2, 3, 4, 5, 6] }));
    let copies = run(
        &s,
        "object.duplicate",
        json!({ "ids": [1], "offset_mm": [0.0, 0.0], "count": 4 }),
    );
    let mut tags = vec![1_u64];
    tags.extend(
        copies["ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_u64().unwrap()),
    );
    // Scattered over the mat; the last three are small tags, so three of
    // them make a row as wide as two big ones.
    for (i, (id, x, y)) in tags
        .iter()
        .zip([
            (38.0, 140.0),
            (100.0, 60.0),
            (130.0, 150.0),
            (195.0, 80.0),
            (190.0, 160.0),
        ])
        .map(|(id, (x, y))| (*id, x, y))
        .enumerate()
    {
        if i >= 2 {
            run(&s, "object.scale", json!({ "ids": [id], "factor": 0.62 }));
        }
        run(
            &s,
            "object.move",
            json!({ "ids": [id], "x_mm": x, "y_mm": y }),
        );
    }
    run(&s, "object.select", json!({ "ids": tags }));
    let path = dir.path().join("Gift tags.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = film_harness(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = f32::INFINITY);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    // The Objects panel folds to its rail, so the frame tool's prompt at
    // the canvas's top left lies wholly outside the crop, not cut in half.
    app_mut(&mut h)
        .ui
        .prepare
        .panels
        .set_collapsed(flatcraft::ui::rails::SidePanel::Objects, true);
    settle(&mut h);
    let mut film = Film::new("auto-groups", theme, film_crop());
    let canvas = film_canvas(&h, &film);
    // The frame drawn, and how narrow and wide it gets.
    let frame = kurbo::Rect::new(60.0, 55.0, 155.0, 190.0);
    let narrow = 70.0;
    let view_box = kurbo::Rect::new(30.0, 45.0, 240.0, 215.0);
    let pad = 24.0;
    let px = ((canvas.width() - 2.0 * pad) / view_box.width() as f32)
        .min((canvas.height() - 2.0 * pad) / view_box.height() as f32);
    view_on(&mut h, view_box.center(), canvas.center(), px);
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.hold(&mut h, 4);
    // Auto-arrange group, from the Arrange group's list.
    let tool = flatcraft::ui::tools::TOOLS
        .iter()
        .find(|t| t.title == "Auto-arrange group")
        .unwrap();
    let list = h
        .get_by_role_and_label(Role::Button, tool.group.def().title)
        .rect()
        .center();
    press_in_film(&mut h, &mut film, list, 6);
    let row = h.get_by_label(&tool.row_name()).rect().center();
    press_in_film(&mut h, &mut film, row, 6);
    assert!(app(&h).ui.prepare.frame_tool.is_some(), "no frame tool");
    // The frame, drawn from corner to corner.
    let view = app(&h).ui.prepare.view;
    let corner = |p: kurbo::Point| view.mm_to_screen(p);
    drag_in_film(
        &mut h,
        &mut film,
        corner(kurbo::Point::new(frame.x0, frame.y0)),
        corner(kurbo::Point::new(frame.x1, frame.y1)),
        20,
    );
    film.hold(&mut h, 14);
    let (g, a) = auto_group_of(&s);
    let made = a.frame;
    let (rows, fits) = rows_in(&s, g, made);
    assert!(fits, "the tags do not fit the frame {made:?}");
    let narrower = kurbo::Rect::new(made.x0, made.y0, made.x0 + narrow, made.y1);
    let (more, fits) = rows_in(&s, g, narrower);
    assert!(
        fits && more > rows,
        "{rows} rows, then {more} in {narrower:?}"
    );
    // The right handle: narrower, then wide again.
    let handle = |r: kurbo::Rect| view.mm_to_screen(kurbo::Point::new(r.x1, r.center().y));
    drag_in_film(&mut h, &mut film, handle(made), handle(narrower), 30);
    film.hold(&mut h, 14);
    let now = auto_group_of(&s).1.frame;
    drag_in_film(&mut h, &mut film, handle(now), handle(made), 30);
    film.hold(&mut h, 14);
    // Grid, spread edge to edge.
    pick_in_film(&mut h, &mut film, "Layout", "Grid");
    pick_in_film(&mut h, &mut film, "Across", "Spread");
    let a = auto_group_of(&s).1;
    assert_eq!(
        (a.layout, a.across),
        (
            flatcraft_core::auto_arrange::Layout::Grid,
            flatcraft_core::auto_arrange::Across::Spread
        )
    );
    assert!(a.overflow.is_empty(), "{:?} do not fit", a.overflow);
    // Every row reaches from one side of the frame to the other.
    let placed = {
        let guard = s.lock().unwrap();
        let knife = flatcraft_engine::commands::knife_of(&guard);
        flatcraft_engine::auto_group::pass::plan_for(
            &guard.doc().document,
            flatcraft_core::document::ObjectId(g),
            a.frame,
            knife,
            &Default::default(),
            &Default::default(),
        )
    };
    let mut rows: Vec<(f64, f64, f64)> = Vec::new();
    for p in &placed.places {
        match rows.iter_mut().find(|r| (r.0 - p.at.y0).abs() < 1.0) {
            Some(r) => {
                r.1 = r.1.min(p.at.x0);
                r.2 = r.2.max(p.at.x1);
            }
            None => rows.push((p.at.y0, p.at.x0, p.at.x1)),
        }
    }
    assert!(rows.len() > 1, "one row: {rows:?}");
    for (_, x0, x1) in &rows {
        assert!(
            (x0 - a.frame.x0).abs() < 0.5 && (x1 - a.frame.x1).abs() < 0.5,
            "a row from {x0} to {x1} in {:?}",
            a.frame
        );
    }
    // The pointer leaves, so the still shows no pointer.
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.frame(&mut h);
}

/// How many units (the original and its copies, placed or waiting) the
/// Auto-copy group `g` holds now.
fn units_of(s: &SharedSession, g: u64) -> usize {
    let guard = s.lock().unwrap();
    flatcraft_engine::auto_group::pass::units(
        &guard.doc().document,
        flatcraft_core::document::ObjectId(g),
    )
    .len()
}

/// The one widget labelled `label` that is no ribbon button or tab (the
/// ribbon has a Copies action too).
fn inspector_field(h: &AppHarness, label: &str) -> egui::Rect {
    let found: Vec<_> = h
        .query_all_by_label(label)
        .filter(|n| !matches!(n.accesskit_node().role(), Role::Tab | Role::Button))
        .collect();
    assert_eq!(found.len(), 1, "{label}: {} widgets", found.len());
    found[0].rect()
}

/// A real drag of the Objects panel's edge makes the panel as wide as
/// the part of the window left of the film's crop, so the canvas starts at
/// the crop's left edge and a prompt at the canvas's top left shows whole.
/// Returns the crop.
fn canvas_at_crop(h: &mut AppHarness) -> egui::Rect {
    let crop = film_crop();
    canvas_from(h, crop);
    crop
}

/// A real drag of the Objects panel's edge makes the canvas start at the
/// left edge of `crop`.
fn canvas_from(h: &mut AppHarness, crop: egui::Rect) {
    let edge = app(h).ui.prepare.canvas_rect.min.x - 2.0;
    let y = app(h).ui.prepare.canvas_rect.center().y;
    let to = crop.min.x - 1.0;
    h.hover_at(egui::pos2(edge, y));
    settle(h);
    h.drag_at(egui::pos2(edge, y));
    settle(h);
    for i in 1..=10 {
        h.hover_at(egui::pos2(edge + (to - edge) * i as f32 / 10.0, y));
        settle(h);
    }
    h.drop_at(egui::pos2(to, y));
    settle(h);
    let left = app(h).ui.prepare.canvas_rect.min.x;
    assert!(
        (left - to).abs() <= 2.0,
        "the canvas starts at {left}, not at {to}"
    );
}

/// The Auto-copy group: one small gift tag, selected. Auto-copy group in
/// the Arrange group of the ribbon asks for a frame, and a real drag draws
/// it from the tag's corner while the count badge next to the pointer
/// counts along; the copies fill it when the drag lets go. A real drag of the frame's
/// right handle pulls it to two columns, and copies go; pulled back to
/// five, they come again. Then a real click turns "As many as fit" off,
/// 9 is typed into Copies, and six copies go. A last drag pulls the
/// frame to three columns, and the 9 flow into a square of three rows.
/// Snapping is off, so every step of the drags shows.
fn auto_copy(theme: Theme) {
    use flatcraft::ui::inspector::auto_group as section;
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    s.lock().unwrap().prefs.snap.on = false;
    open_sample(&s, "gift-tags");
    run(&s, "object.delete", json!({ "ids": [2, 3, 4, 5, 6] }));
    run(&s, "object.scale", json!({ "ids": [1], "factor": 0.62 }));
    run(
        &s,
        "object.move",
        json!({ "ids": [1], "x_mm": 45.0, "y_mm": 60.0 }),
    );
    run(&s, "object.select", json!({ "ids": [1] }));
    let tag = bounds_of(&s, 1);
    let path = dir.path().join("Gift tags.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = film_harness(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = f32::INFINITY);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    let crop = canvas_at_crop(&mut h);
    let mut film = Film::new("auto-copy", theme, crop);
    let canvas = film_canvas(&h, &film);
    // Frames of `cols` columns and three rows of tags, from the tag's
    // top left corner, with a millimetre to spare.
    let spacing = flatcraft_core::auto_arrange::DEFAULT_SPACING_MM;
    let frame_of = |cols: f64| {
        kurbo::Rect::new(
            tag.x0,
            tag.y0,
            tag.x0 + cols * tag.width() + (cols - 1.0) * spacing + 1.0,
            tag.y0 + 3.0 * tag.height() + 2.0 * spacing + 1.0,
        )
    };
    let (wide, narrow, square) = (frame_of(5.0), frame_of(2.0), frame_of(3.0));
    // No copy ever waits under the frame here, so the view holds just
    // the widest frame. The prompt of the frame tool takes two lines at
    // the top and must not lie on the tag, so the frame stands under it.
    let mut canvas = canvas;
    canvas.min.y += 44.0;
    let view_box = wide.inflate(12.0, 12.0);
    let pad = 24.0;
    let px = ((canvas.width() - 2.0 * pad) / view_box.width() as f32)
        .min((canvas.height() - 2.0 * pad) / view_box.height() as f32);
    view_on(&mut h, view_box.center(), canvas.center(), px);
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.hold(&mut h, 4);
    // Auto-copy group, from the Arrange group's list.
    let tool = flatcraft::ui::tools::TOOLS
        .iter()
        .find(|t| t.title == "Auto-copy group")
        .unwrap();
    let list = h
        .get_by_role_and_label(Role::Button, tool.group.def().title)
        .rect()
        .center();
    press_in_film(&mut h, &mut film, list, 6);
    let row = h.get_by_label(&tool.row_name()).rect().center();
    press_in_film(&mut h, &mut film, row, 6);
    assert!(app(&h).ui.prepare.frame_tool.is_some(), "no frame tool");
    // The frame, drawn from the tag's corner: the badge counts along.
    let view = app(&h).ui.prepare.view;
    let at = |p: kurbo::Point| view.mm_to_screen(p);
    drag_in_film(
        &mut h,
        &mut film,
        at(kurbo::Point::new(wide.x0, wide.y0)),
        at(kurbo::Point::new(wide.x1, wide.y1)),
        36,
    );
    film.hold(&mut h, 14);
    let (g, a) = auto_group_of(&s);
    assert!(a.copies.is_some(), "no Auto-copy group");
    let full = units_of(&s, g);
    assert!(full > 9, "{full} copies in {wide:?}");
    // The right handle: to two columns, then back to five.
    let handle = |r: kurbo::Rect| at(kurbo::Point::new(r.x1, r.center().y));
    drag_in_film(&mut h, &mut film, handle(wide), handle(narrow), 30);
    film.hold(&mut h, 14);
    let fewer = units_of(&s, g);
    assert!(fewer < full, "{fewer} copies, then {full}");
    let now = auto_group_of(&s).1.frame;
    drag_in_film(&mut h, &mut film, handle(now), handle(wide), 30);
    film.hold(&mut h, 14);
    assert_eq!(units_of(&s, g), full);
    // As many as fit, off: the count stays; then 9, typed in.
    let fit = h.get_by_label(section::FIT_LABEL).rect();
    let count = inspector_field(&h, section::COUNT_LABEL);
    assert!(
        film.crop.contains_rect(fit) && film.crop.contains_rect(count),
        "the switch {fit:?} or the field {count:?} is outside the film"
    );
    press_in_film(&mut h, &mut film, fit.center(), 10);
    assert_eq!(
        auto_group_of(&s).1.copies.and_then(|c| c.count),
        Some(full as u32)
    );
    press_in_film(&mut h, &mut film, count.center(), 4);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    settle(&mut h);
    film.hold(&mut h, 4);
    h.event(egui::Event::Text("9".into()));
    settle(&mut h);
    film.hold(&mut h, 8);
    h.key_press(egui::Key::Enter);
    settle(&mut h);
    common::wait_for_workers(&mut h);
    film.hold(&mut h, 16);
    let a = auto_group_of(&s).1;
    assert_eq!(a.copies.and_then(|c| c.count), Some(9));
    assert_eq!(units_of(&s, g), 9);
    // Three columns: the 9 flow into a square.
    drag_in_film(&mut h, &mut film, handle(a.frame), handle(square), 24);
    film.hold(&mut h, 6);
    let a = auto_group_of(&s).1;
    let placed = {
        let guard = s.lock().unwrap();
        let knife = flatcraft_engine::commands::knife_of(&guard);
        flatcraft_engine::auto_group::pass::plan_for(
            &guard.doc().document,
            flatcraft_core::document::ObjectId(g),
            a.frame,
            knife,
            &Default::default(),
            &Default::default(),
        )
    };
    assert!(placed.overflow.is_empty(), "{:?} wait", placed.overflow);
    assert_eq!(placed.places.len(), 9);
    // The pointer leaves, so the still shows no pointer.
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.frame(&mut h);
}

/// "BOOK" from plain paths, 69 x 20 mm, letters 20 mm tall with 3 mm
/// strokes: the B has two counters and each O one, so a stencil of it has
/// 4 parts that fall out. The same paths as the engine's bridge tests.
const BOOK_SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="69mm" height="20mm" viewBox="0 0 69 20"><path fill-rule="evenodd" d="M0 0H14V20H0Z M3 3H11V8.5H3Z M3 11.5H11V17H3Z M18 0H32V20H18Z M21 3H29V17H21Z M36 0H50V20H36Z M39 3H47V17H39Z M54 0H57V8L65 0H68.5L60 10L68.5 20H65L57 12V20H54Z"/></svg>"#;

/// Waits until the bridge worker (the waste and the Auto bridges plan)
/// and every other worker of the window ended.
fn bridges_done(h: &mut AppHarness) {
    wait_until(h, |a| a.ui.prepare.bridge_preview.busy());
    common::wait_for_workers(h);
}

/// Bridges: a paper stencil of the word BOOK, 45 mm tall, in the middle
/// of the cutting area. Keep is set to Stencil before the film starts,
/// so the check's card says that 4 parts fall out. A real click on its
/// "Auto bridges..." opens the Auto bridges card, whose preview puts two
/// bridges on each of the 4 middles (8), then one (1 typed into Bridges
/// per island: 4), then two again (8). OK adds them. B starts the Bridge tool, and a real drag with Shift
/// across the K's upper arm draws one more at 30 degrees (snapping stays
/// on). Esc twice leaves the tool and the selection, and a real click on
/// the View tab's Kept & waste shows every middle held. A last click on
/// the Layout tab ends the film with the ribbon it began with.
fn bridges(theme: Theme) {
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    let book = run(
        &s,
        "object.import_svg",
        json!({ "svg": BOOK_SVG, "name": "BOOK" }),
    )["id"]
        .as_u64()
        .unwrap();
    // 45 mm letters, from the file's 20 mm.
    let scale = 45.0 / 20.0;
    run(
        &s,
        "object.scale",
        json!({ "ids": [book], "factor": scale }),
    );
    let area = {
        let g = s.lock().unwrap();
        let job = &g.doc().document.job;
        let plotter = g.profiles.plotter(&job.plotter_id).unwrap();
        plotter.cutting_area(&job.media_id).unwrap()
    };
    run(
        &s,
        "object.move",
        json!({ "ids": [book], "center_mm": [area.center().x, area.center().y] }),
    );
    run(&s, "object.select", json!({ "ids": [book] }));
    let path = dir.path().join("BOOK stencil.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = film_harness(&dir, s.clone());
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = f32::INFINITY);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    // The Bridge tool's hint at the canvas's top left shows whole.
    let crop = canvas_at_crop(&mut h);
    // Keep, Stencil: the window checks the stencil and opens its card.
    let keep = h
        .get_by_role_and_label(Role::ComboBox, "Keep")
        .rect()
        .center();
    h.hover_at(keep);
    settle(&mut h);
    h.get_by_role_and_label(Role::ComboBox, "Keep").click();
    settle(&mut h);
    h.get_by_label("Stencil").click();
    settle(&mut h);
    bridges_done(&mut h);
    let card = app(&h)
        .ui
        .prepare
        .report
        .as_ref()
        .expect("the stencil card");
    assert_eq!(card.header, "Parts that fall out");
    assert!(
        card.all()
            .iter()
            .any(|i| i.message == "'BOOK': 4 parts fall out when you cut it."),
        "{:?}",
        card.all().iter().map(|i| &i.message).collect::<Vec<_>>()
    );
    let mut film = Film::new("bridges", theme, crop);
    // The word sits under the card, so the card covers none of it.
    let mut canvas = film_canvas(&h, &film);
    canvas.min.y = h
        .get_by_role_and_label(Role::Button, "Auto bridges...")
        .rect()
        .max
        .y;
    let word = bounds_of(&s, book);
    let view_box = word.inflate(10.0, 6.0);
    let pad = 24.0;
    let px = ((canvas.width() - 2.0 * pad) / view_box.width() as f32)
        .min((canvas.height() - 2.0 * pad) / view_box.height() as f32);
    view_on(&mut h, view_box.center(), canvas.center(), px);
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.hold(&mut h, 12);
    // The card's "Auto bridges...": the preview holds each middle twice.
    let auto = h
        .get_by_role_and_label(Role::Button, "Auto bridges...")
        .rect();
    let line = h
        .get_by_label_contains("4 parts fall out when you cut it.")
        .rect();
    assert!(
        film.crop.contains_rect(auto) && film.crop.contains_rect(line),
        "the card's line {line:?} or its button {auto:?} is outside the film"
    );
    press_in_film(&mut h, &mut film, auto.center(), 0);
    bridges_done(&mut h);
    film.hold(&mut h, 16);
    let note = |h: &AppHarness, n: usize| {
        let text = format!("Holds 4 islands with {n} bridges.");
        assert!(
            h.query_by_label(&text).is_some(),
            "the note does not say {text}"
        );
    };
    note(&h, 8);
    // Bridges per island: 1, then 2 again.
    for n in ["1", "2"] {
        let field = inspector_field(&h, "Bridges per island");
        assert!(
            film.crop.contains_rect(field),
            "{field:?} is outside the film"
        );
        press_in_film(&mut h, &mut film, field.center(), 4);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        settle(&mut h);
        h.event(egui::Event::Text(n.into()));
        settle(&mut h);
        film.hold(&mut h, 6);
        h.key_press(egui::Key::Enter);
        settle(&mut h);
        bridges_done(&mut h);
        film.hold(&mut h, 16);
        note(&h, 4 * n.parse::<usize>().unwrap());
    }
    let ok = h.get_by_role_and_label(Role::Button, "OK").rect();
    assert!(film.crop.contains_rect(ok), "OK {ok:?} is outside the film");
    press_in_film(&mut h, &mut film, ok.center(), 0);
    bridges_done(&mut h);
    film.hold(&mut h, 14);
    let count = |s: &SharedSession| {
        let g = s.lock().unwrap();
        g.doc()
            .document
            .objects
            .iter()
            .filter(|o| o.bridge.is_some())
            .count()
    };
    assert_eq!(count(&s), 8, "Auto bridges adds 8");
    // B, with the pointer over the canvas, then a drag with Shift across
    // the K's upper arm: aimed at 33 degrees, it snaps to 30.
    let view = app(&h).ui.prepare.view;
    let mm = |x: f64, y: f64| {
        view.mm_to_screen(kurbo::Point::new(word.x0 + x * scale, word.y0 + y * scale))
    };
    h.hover_at(mm(40.0, 24.0));
    settle(&mut h);
    film.hold(&mut h, 4);
    h.key_press(egui::Key::B);
    settle(&mut h);
    bridges_done(&mut h);
    film.hold(&mut h, 10);
    let arm = kurbo::Point::new(62.0, 4.5);
    let dir = kurbo::Vec2::from_angle(33f64.to_radians()) * 4.0;
    let (a, b) = (arm - dir, arm + dir);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::SHIFT));
    drag_in_film(&mut h, &mut film, mm(a.x, a.y), mm(b.x, b.y), 24);
    h.event(egui::Event::ModifiersChanged(egui::Modifiers::NONE));
    bridges_done(&mut h);
    film.hold(&mut h, 12);
    let angle = {
        let g = s.lock().unwrap();
        let last = g
            .doc()
            .document
            .objects
            .iter()
            .rfind(|o| o.bridge.as_ref().is_some_and(|b| !b.auto))
            .unwrap();
        let p = flatcraft_engine::bridge::object::placed_points(last);
        (p[1][1] - p[0][1]).atan2(p[1][0] - p[0][0]).to_degrees()
    };
    assert_eq!(count(&s), 9, "one more by hand");
    assert!(
        (angle - 30.0).abs() < 1e-6,
        "the bridge runs at {angle} degrees"
    );
    // Esc twice: out of the tool, nothing selected.
    for _ in 0..2 {
        h.key_press(egui::Key::Escape);
        settle(&mut h);
        film.hold(&mut h, 6);
    }
    // The View tab, then Kept & waste.
    let tab = h.get_by_role_and_label(Role::Tab, "View").rect().center();
    press_in_film(&mut h, &mut film, tab, 6);
    let kept = flatcraft::ui::tools::TOOLS
        .iter()
        .find(|t| t.act == flatcraft::ui::tools::Act::KeptWaste)
        .unwrap();
    let button = h
        .get_by_role_and_label(Role::Button, &kept.button_name())
        .rect()
        .center();
    press_in_film(&mut h, &mut film, button, 0);
    bridges_done(&mut h);
    film.hold(&mut h, 10);
    // Back to the Layout tab, so the film ends with the ribbon it began
    // with.
    let tab = h.get_by_role_and_label(Role::Tab, "Layout").rect().center();
    press_in_film(&mut h, &mut film, tab, 0);
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.frame(&mut h);
}

/// The medallion of the simulation film, drawn here: 42 mm across, a
/// twelve-petal outline with sharp tips and valleys, and 49 holes (a
/// six-point star, round dots, teardrops and diamonds). Many small
/// curves and sharp corners, so the blade swivels at every turn. It is
/// drawn in a box of 60 units, shown 42 mm wide.
fn medallion_svg() -> String {
    use std::fmt::Write as _;
    let c = 30.0;
    // A point `r` units from the centre, `deg` clockwise from the top.
    let at = |r: f64, deg: f64| {
        let a = f64::to_radians(deg);
        (c + r * a.sin(), c - r * a.cos())
    };
    let p = |r: f64, deg: f64| {
        let (x, y) = at(r, deg);
        format!("{x:.3} {y:.3}")
    };
    let mut d = format!("M{}", p(22.0, -15.0));
    for i in 0..12 {
        let th = f64::from(i) * 30.0;
        write!(
            d,
            " Q{} {} Q{} {}",
            p(27.5, th - 11.0),
            p(29.5, th),
            p(27.5, th + 11.0),
            p(22.0, th + 15.0)
        )
        .unwrap();
    }
    d.push_str(" Z");
    // The star in the middle.
    for k in 0..12 {
        let r = if k % 2 == 0 { 4.5 } else { 2.0 };
        write!(
            d,
            " {}{}",
            if k == 0 { "M" } else { "L" },
            p(r, f64::from(k) * 30.0)
        )
        .unwrap();
    }
    d.push_str(" Z");
    let dot = |d: &mut String, r: f64, deg: f64, rad: f64| {
        let (x, y) = at(r, deg);
        write!(
            d,
            " M{:.3} {y:.3} a{rad} {rad} 0 1 0 {} 0 a{rad} {rad} 0 1 0 {} 0 Z",
            x - rad,
            2.0 * rad,
            -2.0 * rad
        )
        .unwrap();
    };
    for i in 0..12 {
        let th = f64::from(i) * 30.0;
        // A dot between the petals near the star, and one in each petal tip.
        dot(&mut d, 8.0, th + 15.0, 1.0);
        dot(&mut d, 25.0, th, 0.9);
        // A teardrop in each petal: round inside, pointed outside.
        let (r0, rad) = (13.0, 1.7);
        let side = |s: f64| {
            let (x, y) = at(r0, th);
            let a = f64::to_radians(th);
            format!("{:.3} {:.3}", x + s * rad * a.cos(), y + s * rad * a.sin())
        };
        write!(
            d,
            " M{} L{} A{rad} {rad} 0 0 1 {} Z",
            p(20.5, th),
            side(1.0),
            side(-1.0)
        )
        .unwrap();
        // A diamond between the petals.
        let (r1, w) = (17.0, 0.9);
        let a = f64::to_radians(th + 15.0);
        let (x, y) = at(r1, th + 15.0);
        write!(
            d,
            " M{} L{:.3} {:.3} L{} L{:.3} {:.3} Z",
            p(14.5, th + 15.0),
            x + w * a.cos(),
            y + w * a.sin(),
            p(19.5, th + 15.0),
            x - w * a.cos(),
            y - w * a.sin()
        )
        .unwrap();
    }
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="42mm" height="42mm" viewBox="0 0 60 60"><path fill-rule="evenodd" d="{d}"/></svg>"#
    )
}

/// One frame of a playing simulation at the window time `t`, seconds:
/// the playback clock reads that time, so the head stands where the
/// app's own playback puts it then.
fn frame_at(h: &mut AppHarness, film: &mut Film, t: f64) {
    let mut last = None;
    for _ in 0..10 {
        for _ in 0..3 {
            h.input_mut().time = Some(t);
            h.step();
        }
        let img = h
            .render()
            .expect("rendering needs the wgpu feature: run `cargo xtask readme-shots`");
        let img = (img.width(), img.height(), img.into_raw());
        if last.as_ref() == Some(&img) {
            film.keep(img);
            return;
        }
        last = Some(img);
    }
    panic!("the window never held still at {t} s");
}

/// The knife simulation: the medallion on the host steering plotter, in
/// the simulation view of a window as small as the film, zoomed in on its
/// middle. The app's own playback runs at 0.25x, and each frame is the
/// next twentieth of a second on its clock: the blade cuts the last dots
/// of the ring, then the star, swivelling round every point, and the cut
/// grows behind it. The film ends when the star is done.
fn knife_sim(theme: Theme) {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(plotters.join("host.toml"), HOST_PRESET).unwrap();
    let (s, _) = usb_session(&dir, theme, &[(("host", "Cameo 2"), CAMEO.1)]);
    let id = run(
        &s,
        "object.import_svg",
        json!({ "svg": medallion_svg(), "name": "Medallion" }),
    )["id"]
        .as_u64()
        .unwrap();
    let mid = kurbo::Point::new(150.0, 150.0);
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "center_mm": [mid.x, mid.y] }),
    );
    run(&s, "object.select", json!({ "ids": [] }));
    run(&s, "job.set_plotter", json!({ "id": "host" }));
    // Slower than the material's 5, as one cuts fine detail.
    run(&s, "job.set_overrides", json!({ "speed": 3 }));
    let path = dir.path().join("Medallion.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let size = [
        FILM[0] as f32 + 2.0 * MARGIN as f32,
        FILM[1] as f32 + 2.0 * MARGIN as f32,
    ];
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let mut h = harness_sized(&dir, s.clone(), size, 8, move |a| {
        a.with_clock(move || *clock.lock().unwrap())
    });
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = f32::INFINITY);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    settle(&mut h);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::ShowSimulation]);
    wait_until(&mut h, |a| a.ui.cut.sim.busy());
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    // The whole window: at this width the Plan panel folds to its rail
    // and a compact Send card sits at the bottom right of the canvas.
    let crop = egui::Rect::from_min_size(
        egui::pos2(MARGIN as f32, MARGIN as f32),
        egui::vec2(FILM[0] as f32, FILM[1] as f32),
    );
    let mut film = Film::new("knife-sim", theme, crop);
    // The ring of dots fills the canvas from top to bottom, left of the
    // Send card.
    let canvas = app(&h).ui.cut.canvas_rect;
    let px = 30.0_f32;
    let at = egui::pos2(canvas.left() + 400.0, canvas.center().y);
    {
        let cut = &mut app_mut(&mut h).ui.cut;
        cut.view = flatcraft::ui::canvas::CanvasView {
            offset: at.to_vec2() - egui::vec2(mid.x as f32, mid.y as f32) * px,
            px_per_mm: px,
        };
        cut.fit_pending = false;
    }
    settle(&mut h);
    // Where the blade cuts the star, as head travel: the blade-down
    // samples near the middle.
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    let cur = app(&h).ui.cut.sim.current(&snap).cloned().unwrap().unwrap();
    let star: Vec<f64> = cur
        .run
        .display
        .iter()
        .filter(|d| d.down && d.tip.distance(mid) < 3.5)
        .map(|d| d.t_mm)
        .collect();
    // From a few dots before the star to just after it.
    let (from, to) = (star[0] - 40.0, star[star.len() - 1] + 2.0);
    let (speed, step) = (0.25, 0.05);
    let t0 = h.ctx.input(|i| i.time) + 10.0;
    let rate = {
        let c = &mut app_mut(&mut h).ui.cut.sim.clock;
        c.set_speed(speed, t0);
        c.t_mm = from;
        c.play(t0);
        c.rate()
    };
    let frames = ((to - from) / (rate * speed * step)).ceil() as usize;
    for k in 0..=frames {
        frame_at(&mut h, &mut film, t0 + step * k as f64);
    }
}

/// Text: "Hello" in IBM Plex Sans SemiBold at 30 mm, once as Outline
/// and once below it as Centre line, zoomed to both. The Centre line one
/// is selected, so its letters show faint behind the line and the Text
/// section is open.
fn text_card(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    run(&s, "job.set_plotter", json!({ "id": CAMEO.0.0 }));
    let font = json!({ "family": "IBM Plex Sans", "style": "SemiBold" });
    let make = |y: f64, draw: &str| {
        run(
            &s,
            "object.text",
            json!({
                "text": "Hello",
                "font": font,
                "size_mm": 30,
                "draw": draw,
                "at": { "x": 40, "y": y },
            }),
        )["id"]
            .as_u64()
            .unwrap()
    };
    let outline = make(70.0, "outline");
    let centre = make(125.0, "centre_line");
    let both = bounds_of(&s, outline).union(bounds_of(&s, centre));
    run(&s, "object.select", json!({ "ids": [centre] }));
    // Lines folded, so the inspector ends on a whole header line.
    s.lock()
        .unwrap()
        .prefs
        .panel_sections
        .insert(flatcraft::ui::inspector::object::CUT.into(), false);
    let path = dir.path().join("Hello.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    let canvas = app(&h).ui.prepare.canvas_rect;
    let px = (canvas.width() / (both.width() as f32 * 1.6))
        .min(canvas.height() / (both.height() as f32 * 1.8));
    view_on(&mut h, both.center(), canvas.center(), px);
    put(&mut h, out, theme);
}

/// Steps: a sticker sheet in two steps on vinyl. Step 1 "Kiss cut"
/// holds the planet and the rocket at blade setting 3; step 2 "Cut through"
/// holds their projections with a 3 mm outline around them, at blade
/// setting 6, with a note. Step 2 is active, so its borders lie on top and
/// step 1 is dimmed; nothing is selected, so the right panel shows the
/// step's settings. The view is zoomed in on the two stickers.
fn steps_card(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    run(&s, "job.set_plotter", json!({ "id": CAMEO.0.0 }));
    run(
        &s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    let planet = run(
        &s,
        "object.import_svg",
        json!({ "svg": PLANET_SVG, "name": "Planet" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "object.move",
        json!({ "ids": [planet], "center_mm": [110.0, 120.0] }),
    );
    let rocket = add_rocket(&dir, &s, 175.0, 80.0);
    let first = run(&s, "steps.list", json!({}))["steps"][0]["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "steps.set",
        json!({ "id": first, "name": "Kiss cut", "blade_setting": 3 }),
    );
    let second = run(
        &s,
        "steps.add",
        json!({ "name": "Cut through", "ids": [planet, rocket], "project": true }),
    );
    let step = second["id"].as_u64().unwrap();
    let projections: Vec<u64> = second["projections"]
        .as_array()
        .expect("the projections")
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    run(
        &s,
        "steps.set",
        json!({
            "id": step,
            "blade_setting": 6,
            "note": "Weed the stickers and put on transfer tape.",
        }),
    );
    run(&s, "steps.show", json!({ "id": step, "active": true }));
    run(
        &s,
        "object.offset",
        json!({ "ids": projections, "distance_mm": 3 }),
    );
    let both = bounds_of(&s, planet).union(bounds_of(&s, rocket));
    run(&s, "object.select", json!({ "ids": [] }));
    let path = dir.path().join("Space stickers.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    // Zoomed in on the two stickers, so their borders and the dimmed
    // kiss cut lines read.
    let canvas = app(&h).ui.prepare.canvas_rect;
    let px = (canvas.width() / (both.width() as f32 * 1.5))
        .min(canvas.height() / (both.height() as f32 * 1.5));
    view_on(&mut h, both.center(), canvas.center(), px);
    put(&mut h, out, theme);
}

/// The size of the cropped website cards, in points.
const CARD: [f32; 2] = [800.0, 500.0];

/// Renders `crop` of the window (screen points, the harness margin
/// included) to `site/assets/shots/<name>-<theme>.png`.
fn save_site_crop(h: &mut AppHarness, name: &str, theme: Theme, crop: egui::Rect) {
    let theme = match theme {
        Theme::Dark => "dark",
        _ => "light",
    };
    let (w, ht, raw) = steady(h);
    // Pixels per point: 2 for a harness set to 2x.
    let scale = (w as f32 / (WINDOW[0] + 2.0 * MARGIN as f32)).round();
    let x0 = (crop.min.x * scale) as u32;
    let y0 = (crop.min.y * scale) as u32;
    let (cw, ch) = (
        (crop.width() * scale) as u32,
        (crop.height() * scale) as u32,
    );
    let m = MARGIN * scale as u32;
    assert!(
        x0 >= m && y0 >= m && x0 + cw <= w - m && y0 + ch <= ht - m,
        "the crop {crop:?} leaves the window"
    );
    let mut data = Vec::with_capacity((cw * ch * 4) as usize);
    for y in y0..y0 + ch {
        let start = ((y * w + x0) * 4) as usize;
        data.extend_from_slice(&raw[start..start + (cw * 4) as usize]);
    }
    let size = tiny_skia::IntSize::from_wh(cw, ch).unwrap();
    let pixmap = tiny_skia::Pixmap::from_vec(data, size).unwrap();
    let dir = site_dir();
    std::fs::create_dir_all(&dir).unwrap();
    pixmap
        .save_png(dir.join(format!("{name}-{theme}.png")))
        .unwrap();
}

/// The website's `drawing-size` slot: the window that asks how big a DXF is
/// which names no unit, over Layout, at 2x. The drawing is a rocket of
/// 120 x 180 made here.
fn drawing_size_card(theme: Theme) {
    use flatcraft::ui::import_ask::pages::Pic;
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, theme);
    let path = dir.path().join("rocket.dxf");
    std::fs::write(&path, rocket_dxf()).unwrap();
    let mut h = harness(&dir, s);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    twice_as_sharp(&mut h);
    h.input_mut().dropped_files.push(Arc::new(Dropped(path)));
    common::wait_for_long(&mut h);
    // The next frame asks for the picture.
    h.step();
    wait_until(&mut h, |app| {
        let ask = app.ui.import_ask.current.as_ref();
        ask.is_none_or(|a| {
            let mut pics = a.files.iter().flat_map(|f| f.pics());
            pics.any(|p| !matches!(p, Pic::Ready(_)))
        })
    });
    h.get_by_label("How big is this drawing?");
    // Off every control, so no card shows.
    h.hover_at(egui::pos2(30.0, 880.0));
    settle(&mut h);
    let middle = egui::pos2(WINDOW[0] / 2.0, WINDOW[1] / 2.0) + egui::Vec2::splat(MARGIN as f32);
    let crop = egui::Rect::from_center_size(middle, egui::vec2(CARD[0], CARD[1]));
    save_site_crop(&mut h, "drawing-size", theme, crop);
}

/// A file dropped on the window.
#[derive(Debug)]
struct Dropped(std::path::PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        std::fs::read(&self.0).map_err(|e| e.to_string())
    }
}

/// A rocket of 120 x 180 without a unit: hull and window, fins and flame.
fn rocket_dxf() -> String {
    // x, y and the bulge to the next corner.
    let outline = |colour: u8, corners: &[(f64, f64, f64)]| {
        let mut e = format!(
            "0\nLWPOLYLINE\n8\n0\n62\n{colour}\n90\n{}\n70\n1\n",
            corners.len()
        );
        for (x, y, bulge) in corners {
            e += &format!("10\n{x}\n20\n{y}\n42\n{bulge}\n");
        }
        e
    };
    let hull = [
        (84.0, 40.0, 0.0),
        (84.0, 110.0, 0.2),
        (60.0, 180.0, 0.2),
        (36.0, 110.0, 0.0),
        (36.0, 40.0, 0.0),
    ];
    let right = [(84.0, 90.0, 0.0), (84.0, 45.0, 0.0), (120.0, 25.0, 0.2)];
    let left = [(36.0, 90.0, 0.2), (0.0, 25.0, 0.0), (36.0, 45.0, 0.0)];
    let flame = [(48.0, 34.0, 0.3), (60.0, 0.0, 0.3), (72.0, 34.0, 0.0)];
    let shapes = [
        outline(5, &hull),
        outline(1, &right),
        outline(1, &left),
        outline(1, &flame),
        "0\nCIRCLE\n8\n0\n62\n5\n10\n60\n20\n115\n40\n12\n".to_string(),
    ];
    format!(
        "0\nSECTION\n2\nENTITIES\n{}0\nENDSEC\n0\nEOF\n",
        shapes.concat()
    )
}

/// Line styles: a gift box net (`docs/images/box-net.svg`) imported as
/// one object. Its outline is cut, the folds between the sides and of the
/// flaps are Fold, the two edges of the tear strip are Tear-off and the
/// glue guide is None, so it shows dotted. Inside the object the fold
/// lines of two top flaps are picked, so the inspector's Line style row
/// says Fold. An 800 x 500 crop of the right of the window, the row in it.
fn line_styles_card(theme: Theme) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    run(&s, "job.set_plotter", json!({ "id": CAMEO.0.0 }));
    sheet(&s, "cardstock-light");
    let svg = std::fs::read_to_string(out_dir().join("box-net.svg")).unwrap();
    let id = run(
        &s,
        "object.import_svg",
        json!({ "svg": svg, "name": "Gift box" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "object.move",
        json!({ "ids": [id], "center_mm": [130.0, 110.0] }),
    );
    // The outline and 15 lines, in the order of the file.
    let shapes = run(&s, "object.shapes", json!({ "id": id }));
    assert_eq!(shapes["shapes"].as_array().unwrap().len(), 16, "{shapes}");
    let lines = |r: std::ops::RangeInclusive<usize>| -> Vec<Value> {
        r.map(|n| json!({ "shape": n })).collect()
    };
    let style = |shapes: Vec<Value>, style: &str| {
        run(
            &s,
            "shape.set_line_style",
            json!({ "id": id, "shapes": shapes, "style": style }),
        );
    };
    // object.shapes counts from 1: the outline is shape 1.
    style(lines(2..=13), "fold");
    // A bit longer than the preset, so the gaps show at this zoom.
    run(
        &s,
        "shape.set_line_style",
        json!({
            "id": id,
            "shapes": lines(14..=15),
            "style": "tear_off",
            "cut_mm": 3,
            "gap_mm": 1,
        }),
    );
    style(lines(16..=16), "none");
    run(&s, "object.select", json!({ "ids": [id] }));
    // Hints folded, so the Lines section sits higher.
    s.lock()
        .unwrap()
        .prefs
        .panel_sections
        .insert(flatcraft::ui::inspector::object::HINTS.into(), false);
    let net = bounds_of(&s, id);
    let path = dir.path().join("Gift box.flatcraft");
    run(&s, "project.save", json!({ "path": path }));
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    // Inside the object, with the fold lines of two top flaps picked.
    let ctx = h.ctx.clone();
    let doc_id = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx).doc_id;
    flatcraft::ui::inside::enter(&mut app_mut(&mut h).ui.prepare, doc_id, id, Vec::new());
    settle(&mut h);
    for (n, toggle) in [(7, false), (8, true)] {
        let ctx = h.ctx.clone();
        let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
        let r = flatcraft_core::shapes::ShapeRef {
            shape: n,
            hole: None,
        };
        flatcraft::ui::inside::click_shape(&mut app_mut(&mut h).ui.prepare, &snap, r, toggle);
        settle(&mut h);
    }
    let row = inspector_field(&h, flatcraft::ui::line_style::ROW);
    let x0 = MARGIN as f32 + WINDOW[0] - CARD[0];
    // From the canvas's top, so the banner of the inside shows whole.
    let y0 = app(&h).ui.prepare.canvas_rect.min.y.round();
    let crop = egui::Rect::from_min_size(egui::pos2(x0, y0), egui::vec2(CARD[0], CARD[1]));
    assert!(
        crop.contains_rect(row),
        "the Line style row {row:?} in {crop:?}"
    );
    // The canvas starts at the crop, so the banner of the inside shows whole.
    canvas_from(&mut h, crop);
    // The net fills the part of the canvas in the crop.
    let canvas = app(&h).ui.prepare.canvas_rect;
    let seen = canvas.intersect(crop);
    let px = (seen.width() / (net.width() as f32 * 1.15))
        .min(seen.height() / (net.height() as f32 * 1.4));
    view_on(&mut h, net.center(), seen.center(), px);
    save_site_crop(&mut h, "line-styles", theme, crop);
}

/// The words of the handwriting card and of the handwriting film.
const CARD_WORDS: [&str; 2] = ["Happy birthday, Anna!", "Live long and prosper."];

/// The card itself: 150 x 100 mm with round corners, in the middle of the
/// mat.
const CARD_BOX: kurbo::Rect = kurbo::Rect::new(75.0, 90.0, 225.0, 190.0);

/// Where its first line starts, and the size of its letters, mm.
const CARD_START: [f64; 2] = [94.0, 132.0];
const CARD_LETTERS: f64 = 8.5;

/// Which take of the hand is on the card, a number for each line. They were
/// picked by eye, as a person presses "Write it again" until they like it.
const CARD_TAKES: [u64; 2] = [14, 14];

/// The takes of the film, in the order it writes them: Apply, Apply with
/// another Neatness, Write it again.
const FILM_TAKES: [u64; 6] = [13, 13, 3, 3, 13, 2];

/// The handwriting model, whose file `FLATCRAFT_HANDWRITING_MODEL` names:
/// its name and its writer. The file is never in the repository, so
/// without it there is none.
fn real_hand() -> Option<(String, LineWriter)> {
    let file = std::env::var_os("FLATCRAFT_HANDWRITING_MODEL")?;
    let turn = Arc::new(Handwriter::from_file(file.into()))
        .take(Origin::User)
        .unwrap();
    Some(turn.load(None).unwrap())
}

/// The real hand with fixed takes in place of a new one every time, so
/// two runs on one computer write the same.
fn hand_with_takes((model, writer): (String, LineWriter), takes: &'static [u64]) -> Handwriter {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let writer: LineWriter = Arc::new(move |words, neatness, _, control| {
        let n = next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        writer(words, neatness, takes[n], control)
    });
    Handwriter::made_up(&model, writer)
}

/// A birthday card without its words: a pen writes in the first step, the
/// blade cuts the card out in the second. Nothing is selected.
fn blank_card(s: &SharedSession) {
    run(s, "job.set_plotter", json!({ "id": CAMEO.0.0 }));
    sheet(s, "cardstock-light");
    let card = run(
        s,
        "object.add_basic_shape",
        json!({
            "kind": "rectangle",
            "center_mm": [CARD_BOX.center().x, CARD_BOX.center().y],
            "settings": {
                "width_mm": CARD_BOX.width(),
                "height_mm": CARD_BOX.height(),
                "corner_radius_mm": 5,
            },
        }),
    )["id"]
        .clone();
    run(s, "object.rename", json!({ "id": card, "name": "Card" }));
    let first = run(s, "steps.list", json!({}))["steps"][0]["id"].clone();
    run(
        s,
        "steps.add",
        json!({ "name": "Cut out", "after": first, "ids": [card] }),
    );
    run(
        s,
        "steps.set",
        json!({ "id": first, "name": "Write", "tool": "pen" }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

/// Writes `docs/images/handwriting-card.flatcraft` with the real model. The
/// strokes differ a little from computer to computer, so the picture opens
/// this file and writes nothing.
#[test]
#[ignore = "writes the handwriting card: cargo xtask handwriting-card"]
fn handwriting_card() {
    let hand = real_hand().expect("FLATCRAFT_HANDWRITING_MODEL names the model file");
    let dir = tempfile::tempdir().unwrap();
    let s = shot_session(&dir, Theme::Light);
    s.lock()
        .unwrap()
        .set_handwriter(hand_with_takes(hand, &CARD_TAKES));
    blank_card(&s);
    let made = run(
        &s,
        "object.handwriting",
        json!({
            "lines": CARD_WORDS,
            "at": { "x": CARD_START[0], "y": CARD_START[1] },
            "size_mm": CARD_LETTERS,
        }),
    );
    assert_eq!(made["hard_to_read"], json!([]), "{made}");
    run(&s, "object.select", json!({ "ids": [] }));
    run(
        &s,
        "project.save",
        json!({ "path": out_dir().join("handwriting-card.flatcraft") }),
    );
}

/// Handwriting: the card of `handwriting-card.flatcraft` in Layout, its
/// words selected, so the Handwriting section is open. The strokes are the
/// real ones in the file.
fn handwriting(theme: Theme, out: Out) {
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    let bytes = std::fs::read(out_dir().join("handwriting-card.flatcraft")).unwrap();
    flatcraft_engine::commands::project::open_bytes(&mut s.lock().unwrap(), &bytes, "card")
        .unwrap();
    let words = {
        let g = s.lock().unwrap();
        let mut all = g.doc().document.objects.iter();
        all.find(|o| o.handwriting.is_some()).unwrap().id.0
    };
    save_as(&dir, &s, "Birthday card");
    run(&s, "object.select", json!({ "ids": [words] }));
    let mut h = harness(&dir, s);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    let canvas = app(&h).ui.prepare.canvas_rect;
    let px = canvas.width() / (CARD_BOX.width() as f32 * 1.2);
    view_on(&mut h, CARD_BOX.center(), canvas.center(), px);
    put(&mut h, out, theme);
}

/// How long the film shows one line being written: 2 s, about what a short
/// line takes, so the film is not faster than the app.
const LINE_FRAMES: usize = 40;

/// The window as it is now, as the next frame, while the hand writes: the
/// window never settles then, so this waits for two equal renders only.
fn busy_frames(h: &mut AppHarness, film: &mut Film, n: usize) {
    let mut last = None;
    for _ in 0..20 {
        for _ in 0..3 {
            h.step();
        }
        let img = h
            .render()
            .expect("rendering needs the wgpu feature: run `cargo xtask readme-shots`");
        let img = (img.width(), img.height(), img.into_raw());
        if last.as_ref() == Some(&img) {
            for _ in 0..n {
                film.keep(img.clone());
            }
            return;
        }
        last = Some(img);
    }
    panic!("the window never held still");
}

/// Handwriting: a blank card on the mat. Real clicks on Handwriting in the
/// ribbon and on the card set the starting point, the words are typed
/// letter by letter, and Apply writes them: each line shows when it is
/// finished, as in the app. Then Neatness goes from 50 to 90 with Apply, and
/// Write it again gives another take. The strokes come from the real
/// model with fixed takes; the hand waits before each line until its frames
/// are taken, and each line gets [`LINE_FRAMES`].
fn handwriting_film(theme: Theme) {
    let Some((model, writer)) = real_hand() else {
        println!(
            "FLATCRAFT_HANDWRITING_MODEL names no model file: the handwriting film stays as it is"
        );
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (s, _) = maker_session(&dir, theme);
    let (begun_tx, begun) = std::sync::mpsc::channel::<()>();
    let (go, go_rx) = std::sync::mpsc::channel::<()>();
    let gate = Mutex::new((begun_tx, go_rx));
    let waits: LineWriter = Arc::new(move |words, neatness, take, control| {
        let gate = gate.lock().unwrap();
        let _ = gate.0.send(());
        let _ = gate.1.recv();
        writer(words, neatness, take, control)
    });
    s.lock()
        .unwrap()
        .set_handwriter(hand_with_takes((model, waits), &FILM_TAKES));
    blank_card(&s);
    save_as(&dir, &s, "Birthday card");
    // The window is so narrow that the Objects panel would fold to its rail.
    s.lock().unwrap().prefs.panel_objects = flatcraft_engine::prefs::PanelUser::Open;
    let size = [
        HAND_WINDOW[0] + 2.0 * MARGIN as f32,
        HAND_WINDOW[1] + 2.0 * MARGIN as f32,
    ];
    let clock: Clock = Arc::new(Mutex::new(Instant::now()));
    let mut h = harness_sized(&dir, s.clone(), size, 8, move |a| {
        a.with_clock(move || *clock.lock().unwrap())
    });
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = f32::INFINITY);
    on_the_bus(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    let crop = egui::Rect::from_min_size(
        egui::pos2(
            MARGIN as f32 + HAND_WINDOW[0] - FILM[0] as f32,
            MARGIN as f32,
        ),
        egui::vec2(FILM[0] as f32, FILM[1] as f32),
    );
    canvas_from(&mut h, crop);
    let mut film = Film::new("handwriting", theme, crop);
    let seen = film_canvas(&h, &film);
    let px = seen.width() / (CARD_BOX.width() as f32 * 1.14);
    view_on(&mut h, CARD_BOX.center(), seen.center(), px);
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.hold(&mut h, 4);
    // Handwriting in the ribbon, then the starting point on the card.
    let tool = h
        .get_by_role_and_label(Role::Button, "Handwriting")
        .rect()
        .center();
    assert!(film.crop.contains(tool), "the button is outside the film");
    press_in_film(&mut h, &mut film, tool, 4);
    let view = app(&h).ui.prepare.view;
    let start = view.mm_to_screen(kurbo::Point::new(CARD_START[0], CARD_START[1]));
    for i in 1..=10 {
        h.hover_at(tool + (start - tool) * (i as f32 / 10.0));
        settle(&mut h);
        film.frame(&mut h);
    }
    press_in_film(&mut h, &mut film, start, 8);
    // The words, typed: the cursor is in their field already.
    for (k, line) in CARD_WORDS.iter().enumerate() {
        if k > 0 {
            h.key_press(egui::Key::Enter);
            settle(&mut h);
            film.hold(&mut h, 4);
        }
        for c in line.chars() {
            h.event(egui::Event::Text(c.into()));
            settle(&mut h);
            film.hold(&mut h, 2);
        }
    }
    film.hold(&mut h, 8);
    let set = |h: &mut AppHarness, film: &mut Film, name: &str, to: &str| {
        let field = inspector_field(h, name);
        assert!(film.crop.contains_rect(field), "{name} is outside the film");
        press_in_film(h, film, field.center(), 3);
        h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
        settle(h);
        h.event(egui::Event::Text(to.into()));
        settle(h);
        film.hold(h, 5);
        h.key_press(egui::Key::Tab);
        settle(h);
        film.hold(h, 5);
    };
    let write = |h: &mut AppHarness, film: &mut Film, button: &str| {
        let r = h.get_by_role_and_label(Role::Button, button).rect();
        assert!(film.crop.contains_rect(r), "{button} is outside the film");
        h.input_mut().time = Some(h.ctx.input(|i| i.time) + 2.0);
        h.hover_at(r.center());
        settle(h);
        film.hold(h, 6);
        for pressed in [true, false] {
            h.event(egui::Event::PointerButton {
                pos: r.center(),
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
            h.step();
        }
        for _ in CARD_WORDS {
            begun
                .recv_timeout(Duration::from_secs(60))
                .expect("the hand begins a line");
            busy_frames(h, film, LINE_FRAMES);
            go.send(()).unwrap();
        }
        wait_until(h, |a| a.ui.prepare.handwriting.worker.busy());
        common::wait_for_workers(h);
        film.hold(h, 24);
    };
    write(&mut h, &mut film, section::APPLY);
    set(&mut h, &mut film, section::NEATNESS_VALUE, "90");
    write(&mut h, &mut film, section::APPLY);
    write(&mut h, &mut film, section::AGAIN);
    h.event(egui::Event::PointerGone);
    settle(&mut h);
    film.frame(&mut h);
    let g = s.lock().unwrap();
    let mut all = g.doc().document.objects.iter();
    let hand = all.find_map(|o| o.handwriting.as_ref()).unwrap();
    assert!(
        hand.lines.iter().all(|l| !l.hard_to_read),
        "a line is hard to read: pick another take"
    );
}

/// The window of the handwriting film: so wide that the crop starts at the
/// line in front of the ribbon's Create group, which has Handwriting.
const HAND_WINDOW: [f32; 2] = [1180.0, 900.0];

/// The files of `assets/samples`, on the Start page or not yet, each opened
/// in Layout as a person sees it first: all of them, or the ones named in
/// `FLATCRAFT_SAMPLES`. Only for looking at a design; nothing in the
/// repository changes.
#[test]
#[ignore = "renders the samples: cargo xtask sample-pictures"]
fn sample_pictures() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let samples = root.join("assets/samples");
    let wanted = std::env::var("FLATCRAFT_SAMPLES").unwrap_or_default();
    let mut names: Vec<String> = wanted.split_whitespace().map(str::to_string).collect();
    if names.is_empty() {
        names = std::fs::read_dir(&samples)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter_map(|n| n.strip_suffix(".flatcraft").map(str::to_string))
            .collect();
    }
    for name in names {
        let file = samples.join(format!("{name}.flatcraft"));
        let bytes = std::fs::read(&file).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        let dir = tempfile::tempdir().unwrap();
        let s = shot_session(&dir, Theme::Light);
        flatcraft_engine::commands::project::open_bytes(&mut s.lock().unwrap(), &bytes, &name)
            .unwrap();
        run(&s, "object.select", json!({ "ids": [] }));
        let mut h = harness(&dir, s);
        app_mut(&mut h).ui.workspace = Workspace::Layout;
        save_to(&mut h, &root.join("target/sample-pictures"), &name);
    }
}

#[test]
#[ignore = "renders the README screenshots: cargo xtask readme-shots"]
fn readme_shots() {
    layout(Theme::Light, Out::Readme("layout"));
    handwriting(Theme::Light, Out::Readme("handwriting"));
    prepare(Theme::Light, Out::Readme("prepare"));
    prepare(Theme::Dark, Out::Readme("prepare-dark"));
    prepare_roll(Theme::Light, "prepare-roll");
    simulation(Theme::Light, "simulation");
    home(Theme::Light, "home");
    jobs(Theme::Light, Out::Readme("jobs"));
    cut_list(Theme::Light, Out::Readme("cut-list"));
    machines(Theme::Light, Out::Readme("machines"));
    materials_list(Theme::Light, "materials-list");
    materials_graph(Theme::Light, "materials-graph");
    rating(Theme::Light, "rating");
    journal(Theme::Light, Out::Readme("journal"));
}

/// The website's slots, light and dark; see `docs/images/README.md`. The
/// animated slots are in [`site_animations`].
#[test]
#[ignore = "renders the website screenshots: cargo xtask readme-shots"]
fn site_shots() {
    for theme in [Theme::Light, Theme::Dark] {
        layout(theme, Out::Site("hero"));
        jobs(theme, Out::Site("jobs"));
        cut_list(theme, Out::Site("cut-list"));
        roll_card(theme);
        machines(theme, Out::Site("machines"));
        trace(theme, Out::Site("trace"));
        drawing_size_card(theme);
        weeding(theme, Out::Site("weeding"));
        materials_card(theme);
        for (id, slot) in SAMPLE_CARDS {
            sample_card(theme, id, slot);
        }
        text_card(theme, Out::Site("text"));
        steps_card(theme, Out::Site("steps"));
        line_styles_card(theme);
        journal(theme, Out::Site("journal"));
    }
}

/// The website's animated shots, light and dark: the frames of each
/// slot, which `cargo xtask readme-shots` turns into an animated WebP and
/// a still. See `docs/images/README.md`.
#[test]
#[ignore = "renders the animated website shots: cargo xtask readme-shots"]
fn site_animations() {
    for theme in [Theme::Light, Theme::Dark] {
        live_offset(theme);
        shape_edit(theme);
        snap(theme);
        test_toggle(theme);
        test_resize(theme);
        knife_sim(theme);
        auto_groups(theme);
        auto_copy(theme);
        bridges(theme);
        handwriting_film(theme);
    }
}
