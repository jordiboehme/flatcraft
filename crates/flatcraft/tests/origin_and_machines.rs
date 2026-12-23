//! Start at the origin with the plotter presets of a machine: a preset with
//! other mirror axes moves the start line, the plan, the simulation and the
//! bytes together, and the Machine group has room for all of it.

mod common;
use common::RunPlan as _;

use std::path::Path;

use common::held::{add_machine, run, runner, send};
use common::{AppHarness, app, app_mut, session, wait_for_workers};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::cut::start_line;
use flatcraft::ui::cut_bar::{self, BarGroup, START};
use flatcraft::ui::prepare::Snapshot;
use flatcraft::ui::settings_window::search;
use flatcraft::ui::{Action, Workspace, simulate};
use flatcraft_engine::jobs::state::Payload;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::start::Edge;
use flatcraft_mcp::SharedSession;
use kurbo::{Point, Rect};
use serde_json::json;

const JINKA: &str = "jinka-xl-pro-1351";
const NAME: &str = "Jinka XL Pro 1351";
const COPY: &str = "user-my-jinka";
const COPY_NAME: &str = "My Jinka XL Pro 1351";
const BUILT_IN_LINE: &str = "Jinka XL Pro 1351 (built-in)";

/// An own preset in the store, before the session is made.
fn own_preset(dir: &Path, id: &str, name: &str, body: &str) {
    let plotters = dir.join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let text = format!("id = \"{id}\"\nname = \"{name}\"\n{body}");
    std::fs::write(plotters.join(format!("{id}.toml")), text).unwrap();
}

/// A copy of the Jinka's preset that mirrors no axis: its origin is the
/// other corner of the roll.
fn unmirrored_copy(dir: &Path) {
    own_preset(
        dir,
        COPY,
        COPY_NAME,
        "inherits = \"jinka-xl-pro-1351\"\naxis = { mirror_x = false, mirror_y = false }\n",
    );
}

fn small_at(s: &SharedSession, x: f64, y: f64) {
    run(
        s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 5.0, "height_mm": 3.0 },
                "center_mm": [x + 2.5, y + 1.5] }),
    );
}

fn rect_at(s: &SharedSession, x: f64, y: f64) -> u64 {
    run(
        s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "settings": { "width_mm": 20.0, "height_mm": 10.0 },
                "center_mm": [x + 10.0, y + 5.0] }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// The active design on `preset`, on a roll 200 mm wide, with two rectangles
/// in the middle of it.
fn on_the_roll(s: &SharedSession, preset: &str, media: &str) {
    design(s, preset, media, 400.0);
}

/// [`on_the_roll`] with the rectangles at `y`.
fn design(s: &SharedSession, preset: &str, media: &str, y: f64) {
    run(s, "job.set_plotter", json!({ "id": preset }));
    run(s, "job.set_media", json!({ "id": media }));
    run(s, "job.set_roll_width", json!({ "width_mm": 200 }));
    rect_at(s, 90.0, y);
    // Turned by 180 degrees, one rectangle alone gives the same commands.
    small_at(s, 90.0, y + 15.0);
    run(s, "object.select", json!({ "ids": [] }));
}

/// A Jinka on its built-in preset, and an own copy it does not use yet.
fn jinka(dir: &tempfile::TempDir) -> (SharedSession, MachineId) {
    unmirrored_copy(dir.path());
    let s = session(dir);
    let id = add_machine(&s, JINKA, NAME, None);
    on_the_roll(&s, JINKA, "roll");
    (s, id)
}

fn prepare(dir: &tempfile::TempDir, s: &SharedSession, size: [f32; 2]) -> AppHarness {
    let mut h = common::harness_sized(dir, s.clone(), size, 8, |a| a);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    wait_for_workers(&mut h);
    h
}

const WIDE: [f32; 2] = [1400.0, 900.0];

fn snap(h: &mut AppHarness) -> Snapshot {
    let ctx = h.ctx.clone();
    flatcraft::ui::prepare::snapshot_with(app_mut(h), &ctx, true)
}

/// The box of a plan's cuts, without the warm-up cut.
fn cuts(job: &flatcraft_engine::job::JobResult) -> Rect {
    job.plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == flatcraft_path::ToolpathKind::Cut)
        .flat_map(|t| t.points.iter())
        .map(|p| Rect::from_points(*p, *p))
        .reduce(|a, b| a.union(b))
        .unwrap()
}

/// Picks `preset` under `machine` in the open bar's machine list.
fn pick_preset(h: &mut AppHarness, machine: &str, preset: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Machine").click();
    h.run_plan();
    h.run_plan();
    let line = h.get_by_role_and_label(Role::Button, machine).rect();
    h.hover_at(line.center());
    h.run_plan();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, preset).click();
    h.run_plan();
    wait_for_workers(h);
}

/// The commands the machine `id` gets for the active design, and the preset
/// and the box of the cuts they were planned with. The job is cancelled.
fn sent(s: &SharedSession, id: &MachineId) -> (Vec<u8>, String, Rect) {
    let job = send(s, id);
    let r = runner(s);
    r.wait_settled(job);
    let frozen = r.frozen(job).expect("planned");
    let step = &frozen.steps[0];
    let Payload::Commands(bytes) = &step.payload else {
        panic!("no commands")
    };
    let out = (
        bytes.bytes.clone(),
        frozen.profile.id.clone(),
        cuts(step.result.as_ref().unwrap()),
    );
    r.cancel(job);
    out
}

/// What Prepare shows is what the machine `id` gets, and it starts at
/// `edge` with the origin at `x`. Returns the bytes.
fn shown_is_cut(
    h: &mut AppHarness,
    s: &SharedSession,
    id: &MachineId,
    (preset, edge, x): (&str, Edge, f64),
) -> Vec<u8> {
    wait_for_workers(h);
    let sn = snap(h);
    let roll = sn.roll.expect("a roll");
    assert_eq!(roll.edge, edge, "{preset}");
    let (_, dot) = start_line(&sn).expect("a start line");
    let y = match edge {
        Edge::Top => 0.0,
        Edge::Bottom => roll.length_mm,
    };
    assert_eq!(dot, Point::new(x, y), "{preset}");
    // The first cut lies the default distance from the origin.
    let plan = cuts(&app(h).ui.cut.job().expect("a plan"));
    let along = match edge {
        Edge::Top => plan.y0,
        Edge::Bottom => roll.length_mm - plan.y1,
    };
    let across = if x == 0.0 { plan.x0 } else { x - plan.x1 };
    assert!((along - 5.0).abs() < 0.3, "{preset}: {along}");
    assert!((across - 5.0).abs() < 0.3, "{preset}: {across}");
    let input = sn.step_input.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(input.plotter.id, preset);
    let shown = app(h).ui.cut.job().unwrap().job.bytes.clone();
    let (bytes, with, cut) = sent(s, id);
    assert_eq!(with, preset);
    assert_eq!(cut, plan, "{preset}");
    assert!(bytes == shown, "{preset}: the bytes are those of the plan");
    bytes
}

const MIRRORED: (&str, Edge, f64) = (JINKA, Edge::Bottom, 200.0);
const UNMIRRORED: (&str, Edge, f64) = (COPY, Edge::Top, 0.0);

#[test]
fn a_preset_picked_in_the_list_moves_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = jinka(&dir);
    let mut h = prepare(&dir, &s, WIDE);
    let before = shown_is_cut(&mut h, &s, &id, MIRRORED);
    h.run_plan();
    pick_preset(&mut h, NAME, COPY_NAME);
    let after = shown_is_cut(&mut h, &s, &id, UNMIRRORED);
    assert_ne!(before, after);
    // And back, by the list and by the Undo of the notice.
    h.run_plan();
    pick_preset(&mut h, NAME, BUILT_IN_LINE);
    assert_eq!(shown_is_cut(&mut h, &s, &id, MIRRORED), before);
    h.run_plan();
    let undo = flatcraft::ui::toasts::UNDO;
    h.query_all_by_role_and_label(Role::Button, undo)
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .unwrap()
        .click();
    h.run_plan();
    assert_eq!(shown_is_cut(&mut h, &s, &id, UNMIRRORED), after);
}

/// Another open design stays on the preset it was made with and goes to the
/// machine all the same. The machine cuts it with its own preset, so
/// Prepare shows it that way.
#[test]
fn a_design_on_another_preset_shows_the_start_of_its_machine() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = jinka(&dir);
    let first = s.lock().unwrap().doc().id();
    run(&s, "document.new", json!({}));
    on_the_roll(&s, JINKA, "roll");
    let mut h = prepare(&dir, &s, WIDE);
    shown_is_cut(&mut h, &s, &id, MIRRORED);
    // The simulation of the state before is not the one of now.
    let before = simulate::key_of(&snap(&mut h));
    pick_preset(&mut h, NAME, COPY_NAME);
    let second = shown_is_cut(&mut h, &s, &id, UNMIRRORED);
    run(&s, "document.switch", json!({ "doc_id": first }));
    h.run_plan();
    assert_eq!(s.lock().unwrap().doc().document.job.plotter_id, JINKA);
    assert_eq!(shown_is_cut(&mut h, &s, &id, UNMIRRORED), second);
    let sn = snap(&mut h);
    assert_ne!(simulate::key_of(&sn).goes, before.goes);
    // The simulation plays that job too.
    app_mut(&mut h).ui.cut.sim_view = true;
    wait_for_workers(&mut h);
    let played = match app(&h).ui.cut.sim.current(&sn) {
        Some(Ok(c)) => c.run.clone(),
        other => panic!("no simulation: {:?}", other.map(|r| r.is_ok())),
    };
    assert_eq!(cuts(&played.job), cuts(&app(&h).ui.cut.job().unwrap()));
    // The steps' times too: another step is planned with the same preset.
    let two = run(&s, "steps.add", json!({}))["id"].as_u64().unwrap();
    let other = rect_at(&s, 90.0, 440.0);
    run(
        &s,
        "object.set_step",
        json!({ "ids": [other], "step": two }),
    );
    run(
        &s,
        "steps.set",
        json!({ "id": two, "material_id": "copy-paper" }),
    );
    wait_for_workers(&mut h);
    let sn = snap(&mut h);
    let plans = app(&h)
        .ui
        .cut
        .estimates
        .other_plans(&sn.estimate_key(), sn.active_step.0);
    assert_eq!(plans.len(), 1);
    let all = cuts(plans[0]).union(cuts(&app(&h).ui.cut.job().unwrap()));
    assert!(
        (all.y0 - 5.0).abs() < 0.3 && (all.x0 - 5.0).abs() < 0.3,
        "{all:?}"
    );
}

/// The owner's names, a Jinka and an own preset each: the list, the switch
/// and the Mat stand side by side at every width.
#[test]
fn the_machine_group_has_room_for_the_switch_and_an_own_preset() {
    let mine = "user-my-silhouette-cameo-2";
    let cases = [
        (
            "silhouette-cameo-2",
            "Silhouette Cameo 2",
            mine,
            "My Silhouette Cameo 2",
            "no-mat",
        ),
        (JINKA, NAME, COPY, COPY_NAME, "roll"),
    ];
    for (built_in, machine, own, own_name, media) in cases {
        for w in [900.0, 1000.0, 1200.0, 1400.0, 1700.0] {
            let dir = tempfile::tempdir().unwrap();
            own_preset(
                dir.path(),
                own,
                own_name,
                &format!("inherits = \"{built_in}\"\n"),
            );
            let s = session(&dir);
            add_machine(&s, own, machine, None);
            on_the_roll(&s, own, media);
            let mut h = prepare(&dir, &s, [w, 900.0]);
            let combo = h.get_by_role_and_label(Role::ComboBox, "Machine");
            let value = combo.accesskit_node().value().unwrap_or_default();
            assert_eq!(value, format!("{machine} \u{b7} {own_name}"), "{w}");
            let combo = combo.rect();
            let mat = h.get_by_role_and_label(Role::ComboBox, "Mat").rect();
            let switch = h.get_by_role_and_label(Role::CheckBox, START).rect();
            let footer = cut_bar::footer_name(BarGroup::Machine);
            let footer = h.get_by_label(&footer).rect();
            assert!(
                (switch.right() - combo.right()).abs() < 1.0,
                "{w}: {switch:?} {combo:?}"
            );
            assert!((mat.left() - combo.left()).abs() < 1.0, "{w}");
            assert!(mat.right() <= switch.left(), "{w}: {mat:?} {switch:?}");
            assert!(combo.bottom() <= mat.top() + 0.5, "{w}: {combo:?} {mat:?}");
            assert!(
                combo.right() <= footer.right() + 1.0,
                "{w}: {combo:?} {footer:?}"
            );
            assert!(mat.width() >= 60.0, "{w}: {mat:?}");
            // The group's list has the switch by its name, and the distance.
            h.get_by_label(&cut_bar::footer_name(BarGroup::Machine))
                .click();
            h.run_plan();
            let gap = h.get_by_label(cut_bar::START_GAP).rect();
            assert!(h.ctx.content_rect().contains_rect(gap), "{w}: {gap:?}");
        }
    }
}

/// Two words that lead to two places: the start on a roll is a setting, the
/// blade offset a value of a preset in Machines.
#[test]
fn settings_finds_the_origin_and_the_blade_offset() {
    let first = |q: &str| search(q).first().map(|r| r.id);
    for q in [
        "origin",
        "start at the origin",
        "distance from the edge",
        "roll",
    ] {
        assert_eq!(first(q), Some("roll_start_gap_mm"), "{q}");
    }
    for q in ["blade offset", "grid origin", "mirror"] {
        assert!(search(q).iter().all(|r| r.id != "roll_start_gap_mm"), "{q}");
    }
    assert_eq!(first("blade offset"), Some("machines"));
    assert_eq!(first("grid origin"), Some("machines"));
}

/// "Change its settings" gives the machine a copy: the design goes with it
/// and the start stays where the copy has it.
#[test]
fn a_copy_for_the_machine_keeps_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = jinka(&dir);
    let mut h = prepare(&dir, &s, WIDE);
    let before = shown_is_cut(&mut h, &s, &id, MIRRORED);
    app_mut(&mut h).change_machine_settings(&id);
    let copy = s
        .lock()
        .unwrap()
        .machines
        .get(&id)
        .unwrap()
        .profile_id
        .clone();
    assert_ne!(copy, JINKA);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::SetWorkspace(Workspace::Prepare)]);
    let after = shown_is_cut(&mut h, &s, &id, (&copy, Edge::Bottom, 200.0));
    assert_eq!(before, after);
}
