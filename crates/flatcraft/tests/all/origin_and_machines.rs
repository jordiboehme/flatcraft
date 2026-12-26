//! Start at the origin with the plotter presets of a machine: a preset with
//! other mirror axes moves the start line, the plan, the simulation and the
//! bytes together, and the Machine group has room for all of it.

use crate::common;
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
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::start::{Edge, RollFrom};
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

/// A change for the machine gives it a copy: the design goes with it
/// and the start stays where the copy has it.
#[test]
fn a_copy_for_the_machine_keeps_the_start() {
    let dir = tempfile::tempdir().unwrap();
    let (s, id) = jinka(&dir);
    let mut h = prepare(&dir, &s, WIDE);
    let before = shown_is_cut(&mut h, &s, &id, MIRRORED);
    let said = "Changed.".to_string();
    assert!(app_mut(&mut h).change_preset_of(&id, said, |p| p.notes = Some("Mine.".into())));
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

// ---------------------------------------------------------------- one answer

/// The own setting of `material` on `machine` with `blade`: a cut that
/// worked at `force`.
fn own_setting(dir: &Path, machine: &MachineId, material: &str, blade: &str, force: u8) {
    let id = format!("own-{}-{material}-{blade}", machine.0);
    let entry = json!({
        "kind": "cut", "id": id, "date": "2026-12-03T10:00:00Z", "document": "Fox",
        "plotter_id": CAMEO, "plotter": "Plotter", "material_id": material,
        "material": material, "mat_id": "no-mat", "mat": "Roll", "speed": 3,
        "force": force, "passes": 1, "strategy": "quality",
        "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 1.0, "travel_mm": 1.0 },
        "target": { "kind": "usb" }, "end": { "state": "done" }, "machine_id": machine.0,
    });
    let result = json!({
        "kind": "result",
        "record": {
            "schema": 1, "app": "0.3.0", "type": material, "machine": CAMEO,
            "blade": blade, "cut_intent": "through", "date": "2026-12", "origin": "send",
            "cut": [{ "speed": 3, "force": force, "passes": 1, "result": "worked" }],
        },
        "local": {
            "id": format!("r-{id}"), "machine_id": machine.0, "material": material,
            "at": "2026-12-03T10:00:00Z", "entry": id, "step": 0,
        },
    });
    use std::io::Write as _;
    let path = flatcraft_engine::cutlog::path(dir);
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .unwrap();
    writeln!(f, "{entry}\n{result}").unwrap();
    let log = flatcraft_engine::cutlog::read(dir);
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
}

const CAMEO: &str = "silhouette-cameo-2";
const THICK: &str = "user-thick";
const MATERIALS: [&str; 2] = ["cardstock-light", "adhesive-vinyl-permanent"];
const BLADES: [&str; 2] = ["silhouette-ratchet", "silhouette-premium"];

/// Two Cameos and two Jinkas, with own presets of other axes and ranges,
/// each Cameo with another blade and another own setting.
fn shop(dir: &tempfile::TempDir) -> (SharedSession, Vec<MachineId>) {
    unmirrored_copy(dir.path());
    let body = "inherits = \"silhouette-cameo-2\"\nforce_range = [1, 20]\naxis = { mirror_x = true, mirror_y = true }\n";
    own_preset(dir.path(), THICK, "Thick card", body);
    let s = session(dir);
    let ids = vec![
        add_machine(&s, CAMEO, "Kitchen", None),
        add_machine(&s, CAMEO, "Garage", None),
        add_machine(&s, JINKA, "Shed", None),
        add_machine(&s, JINKA, "Attic", None),
    ];
    {
        let mut g = s.lock().unwrap();
        let config = g.config_dir.clone();
        let (fresh, written) = Machines::update(&config, &g.machines.clone(), |all| {
            for (id, blade) in ids.iter().zip(BLADES) {
                let m = all.list.iter_mut().find(|m| &m.id == id).unwrap();
                common::blade_in(m, blade);
            }
        });
        written.unwrap();
        g.machines = fresh;
    }
    // Each Cameo with the blade it has, and with the other one.
    for (material, more) in MATERIALS.into_iter().zip([0, 1]) {
        own_setting(dir.path(), &ids[0], material, BLADES[0], 11 + more);
        own_setting(dir.path(), &ids[1], material, BLADES[1], 17 + more);
        own_setting(dir.path(), &ids[0], material, BLADES[1], 13 + more);
        own_setting(dir.path(), &ids[1], material, BLADES[0], 15 + more);
    }
    (s, ids)
}

/// Everything that says where the active design goes and what it cuts with.
#[derive(Debug, Clone, PartialEq)]
struct Says {
    machine: Option<MachineId>,
    preset: String,
    speed: u8,
    force: u8,
    passes: u32,
    blade: Option<String>,
}

/// Asks the button, the snapshot, the plan, `job.preview`, `job.simulate`,
/// Materials and a send without a machine, and compares all of them.
fn every_answer(h: &mut AppHarness, s: &SharedSession, what: &str) -> Says {
    wait_for_workers(h);
    let sn = snap(h);
    let doc = sn.doc_id;
    let to = s.lock().unwrap().destination(doc).unwrap();
    let machine = to.machine.clone();
    // The button, for the person and for a screen reader.
    let system = sn
        .plotters
        .iter()
        .find(|p| p.id == to.plotter.id)
        .unwrap()
        .system;
    let name = machine
        .as_ref()
        .map_or(to.plotter.name.clone(), |m| m.name.clone());
    let named = if system || machine.is_none() {
        name.clone()
    } else {
        format!("{name} \u{b7} {}", to.plotter.name)
    };
    assert_eq!(
        cut_bar::machine_and_preset(&sn),
        named,
        "{what}: the button"
    );
    if machine.is_some() {
        let send = format!("Send to {name}");
        assert_eq!(h.query_all_by_label(&send).count(), 1, "{what}");
    }
    // The snapshot and the plan.
    assert_eq!(
        sn.plotter.as_ref().unwrap().id,
        to.plotter.id,
        "{what}: the snapshot"
    );
    let input = sn.step_input.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(input.plotter, to.plotter, "{what}: the plan's input");
    let plan = app(h).ui.cut.job().unwrap_or_else(|| {
        panic!(
            "{what}: no plan, {:?}",
            sn.step_input.as_ref().map(|i| i.is_ok())
        )
    });
    assert_eq!(plan.built_for, to.plotter, "{what}: the plan");
    // An agent.
    let preview = run(s, "job.preview", json!({}));
    assert_eq!(preview["ready"], true, "{what}: {preview}");
    assert_eq!(
        preview["plotter_id"],
        json!(to.plotter.id),
        "{what}: job.preview"
    );
    assert_eq!(
        preview["machine_id"],
        json!(machine.as_ref().map(|m| &m.id)),
        "{what}"
    );
    let previewed = s
        .lock()
        .unwrap()
        .doc()
        .last_job()
        .unwrap()
        .job
        .bytes
        .clone();
    assert!(
        previewed == plan.job.bytes,
        "{what}: the bytes of job.preview"
    );
    let played = run(s, "job.simulate", json!({}));
    assert_eq!(
        played["plotter_id"],
        json!(to.plotter.id),
        "{what}: job.simulate"
    );
    assert_eq!(
        played["start_at_origin"], preview["start_at_origin"],
        "{what}"
    );
    let of_sim = {
        let g = s.lock().unwrap();
        g.last_sim().expect("just played").job.job.bytes.clone()
    };
    assert!(
        of_sim == plan.job.bytes,
        "{what}: the job the simulation plays"
    );
    // The values the window shows, and the machine Materials is for.
    let (m, step) = (sn.material.as_ref().unwrap(), sn.step());
    let blade = {
        let g = s.lock().unwrap();
        let doc = &g.doc().document;
        let resolved = g.resolve_step(doc, doc.job.primary()).unwrap();
        assert_eq!(&resolved, m, "{what}: the material");
        let on = g.values_machine(sn.doc_id);
        if let Some(m) = &machine {
            assert_eq!(on.as_ref(), Some(&m.id), "{what}: Materials");
        }
        g.blade_for(&to.plotter, on.as_ref())
    };
    let says = Says {
        machine: machine.as_ref().map(|m| m.id.clone()),
        preset: to.plotter.id.clone(),
        speed: step.speed.unwrap_or(m.speed),
        force: step.force.unwrap_or(m.force),
        passes: step.passes.unwrap_or(m.passes),
        blade,
    };
    if machine.is_none() {
        return says;
    }
    // The send, by the window's own way and by an agent's.
    let planned = app(h).ui.cut.planned(doc);
    let plotter = sn.job.plotter_id.clone();
    let id = to.machine_id().map(|m| m.0.clone());
    let queue = flatcraft_engine::unlocked::queue_window_send;
    let by_window = queue(s, doc, &plotter, id.as_deref(), planned).unwrap();
    let r = runner(s);
    let by_agent = {
        let s = s.clone();
        let send = move || {
            let send = flatcraft_engine::unlocked::execute;
            send(
                &s,
                "job.send",
                json!({}),
                flatcraft_engine::session::Origin::User,
            )
        };
        let reply = std::thread::spawn(send).join().unwrap().unwrap();
        assert_eq!(
            reply["plotter_id"],
            json!(to.plotter.id),
            "{what}: job.send"
        );
        flatcraft_engine::jobs::JobId(reply["job_id"].as_u64().unwrap())
    };
    for job in [by_window, by_agent] {
        r.wait_placed(job);
        let frozen = r.frozen(job).expect("planned");
        assert_eq!(
            Some(&frozen.machine),
            says.machine.as_ref(),
            "{what}: the send"
        );
        assert_eq!(frozen.profile, to.plotter, "{what}: the send");
        let f = &frozen.steps[0];
        let cuts = (f.speed, f.force, f.passes, f.blade.clone());
        let shown = (says.speed, says.force, says.passes, says.blade.clone());
        assert_eq!(cuts, shown, "{what}: the values");
        if let Payload::Commands(sent) = &f.payload {
            assert!(sent.bytes == plan.job.bytes, "{what}: the bytes");
        }
    }
    for job in [by_agent, by_window] {
        r.cancel(job);
        r.wait_settled(job);
    }
    says
}

/// The next number of a seeded sequence below `n`.
fn next(seed: &mut u64, n: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed % n as u64) as usize
}

/// Several machines of two models, own presets with other axes and ranges,
/// and everything that changes where a design goes, in any order. After each
/// change all answers are the same, and the knife never moves to a machine
/// of the same model that nobody named. An Undo and a Redo, those of the
/// notices too, bring a speed, a force or a number of passes only to the
/// machine, the blade and the material it was in use with.
#[test]
fn every_answer_is_the_same() {
    any_order(0, 4);
}

#[test]
fn every_answer_is_the_same_too() {
    any_order(4, 4);
}

/// By hand, with `FLATCRAFT_ANSWER_FROM` and `FLATCRAFT_ANSWER_RUNS`.
#[test]
#[ignore = "a long run by hand"]
fn every_answer_is_the_same_at_length() {
    let of = |name: &str, or: u64| std::env::var(name).map_or(or, |n| n.parse().unwrap());
    any_order(
        of("FLATCRAFT_ANSWER_FROM", 8),
        of("FLATCRAFT_ANSWER_RUNS", 150),
    );
}

/// A value of a design where it is in use.
type InUse = (
    u64,
    Option<MachineId>,
    Option<String>,
    String,
    &'static str,
    u32,
);

/// Whether the value `v` was in use there: on this machine with this blade
/// and material, or without a machine and on no other one.
fn was_in_use(seen: &std::collections::HashSet<InUse>, v: &InUse) -> bool {
    let same = |s: &&InUse| (s.0, &s.3, s.4, s.5) == (v.0, &v.3, v.4, v.5);
    let mut all = seen.iter().filter(same).peekable();
    seen.contains(v) || all.peek().is_some() && all.all(|s| s.1.is_none())
}

/// The speed, force and passes every open design has of its own now, and
/// where they are in use.
fn in_use(s: &SharedSession) -> Vec<InUse> {
    let g = s.lock().unwrap();
    let mut all = Vec::new();
    for d in &g.docs {
        let machine = g.values_machine(d.id());
        let blade = machine.as_ref().and_then(|m| g.machines.get(m));
        let blade = blade.and_then(|m| m.blade.clone());
        for step in &d.document.job.steps {
            let of = [
                ("speed", step.speed.map(u32::from)),
                ("force", step.force.map(u32::from)),
                ("passes", step.passes),
            ];
            for (name, value) in of {
                let Some(value) = value else { continue };
                let (m, b) = (machine.clone(), blade.clone());
                all.push((d.id(), m, b, step.material_id.clone(), name, value));
            }
        }
    }
    all
}

fn lock(s: &SharedSession) -> std::sync::MutexGuard<'_, flatcraft_engine::Session> {
    s.lock().unwrap()
}

/// Where every open design goes.
fn all_go(s: &SharedSession) -> Vec<(u64, Option<MachineId>)> {
    let g = s.lock().unwrap();
    let ids = g.docs.iter().map(|d| d.id());
    ids.map(|d| (d, g.goes_to(d).machine)).collect()
}

/// `runs` sequences of sixteen changes each, after the first `from` ones.
fn any_order(from: u64, runs: u64) {
    let mut asked = 0;
    // Undos and Redos, those of the notices, and values left out.
    let (mut backs, mut notices, mut gone) = (0, 0, 0);
    // Changes of a preset, their Undos, and values it does not allow.
    let (mut in_place, mut copies, mut changes_back, mut too_much) = (0, 0, 0, 0);
    let mut turned = 0;
    for run_no in from + 1..=from + runs {
        let mut seed = run_no.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let dir = tempfile::tempdir().unwrap();
        let (s, ids) = shop(&dir);
        // Also on a mat, which a design gets that comes from a Jinka.
        design(&s, CAMEO, "no-mat", 100.0);
        run(&s, "job.set_material", json!({ "id": "cardstock-light" }));
        let first = s.lock().unwrap().doc().id();
        run(&s, "document.new", json!({}));
        design(&s, JINKA, "roll", 100.0);
        run(&s, "job.set_material", json!({ "id": "cardstock-light" }));
        let docs = [first, s.lock().unwrap().doc().id()];
        // An Undo never takes the design itself away.
        let made = {
            let g = s.lock().unwrap();
            docs.map(|d| g.docs[g.doc_index(d).unwrap()].undo.undo_len())
        };
        let mut h = prepare(&dir, &s, WIDE);
        let mut went: std::collections::HashMap<(u64, String), MachineId> = Default::default();
        let mut trail = Vec::new();
        let mut seen: std::collections::HashSet<InUse> = Default::default();
        let mut far_before: Vec<InUse> = Vec::new();
        for _ in 0..16 {
            let doc = s.lock().unwrap().doc().id();
            let there: Vec<MachineId> = {
                let g = s.lock().unwrap();
                ids.iter()
                    .filter(|id| g.machines.get(id).is_some())
                    .cloned()
                    .collect()
            };
            let any = |seed: &mut u64| there[next(seed, there.len())].clone();
            // The machine the person names for the active design.
            let mut named = None;
            let ctx = h.ctx.clone();
            let before = in_use(&s);
            let went_before = all_go(&s);
            // 1: an Undo or a Redo, 2: the Undo of a notice.
            let mut back = 0;
            let mut old_ones: Vec<Option<MachineId>> = Vec::new();
            let what = match next(&mut seed, 32) {
                // Where the roll of a machine comes from.
                28..=31 => {
                    let id = any(&mut seed);
                    let from = [RollFrom::Behind, RollFrom::Front][next(&mut seed, 2)];
                    let old = lock(&s).machines.get(&id).unwrap().profile_id.clone();
                    let of = |s: &SharedSession| {
                        let g = lock(s);
                        let on = &g.machines.get(&id).unwrap().profile_id;
                        RollFrom::of(&g.profiles.plotter(on).unwrap())
                    };
                    let before = of(&s);
                    let done = app_mut(&mut h).turn_roll(&id, from);
                    // Only a cutter with nothing but rolls has it.
                    assert_eq!(done, before.is_some());
                    assert_eq!(of(&s), before.map(|_| from));
                    turned += usize::from(before.is_some_and(|b| b != from));
                    format!("{from:?} for {id:?} on {old}: {done}")
                }
                // The values of a machine's preset: "Save for ...", in place
                // or in a copy.
                22..=25 => {
                    let id = any(&mut seed);
                    let n = next(&mut seed, 5);
                    let change = |p: &mut flatcraft_device::PlotterProfile| match n {
                        0 => p.force_range[1] = if p.force_range[1] > 12 { 12 } else { 33 },
                        1 => p.speed_range[1] = if p.speed_range[1] > 3 { 3 } else { 10 },
                        2 => p.axis.mirror_x = !p.axis.mirror_x,
                        3 => p.scale_x = if p.scale_x > 1.005 { 1.0 } else { 1.01 },
                        _ => p.passes_range[1] = if p.passes_range[1] > 1 { 1 } else { 20 },
                    };
                    let old = lock(&s).machines.get(&id).unwrap().profile_id.clone();
                    let done =
                        app_mut(&mut h).change_preset_of(&id, "Changed.".to_string(), change);
                    let new = lock(&s).machines.get(&id).unwrap().profile_id.clone();
                    if done {
                        let kind = if new == old {
                            &mut in_place
                        } else {
                            &mut copies
                        };
                        *kind += 1;
                    }
                    format!("change {n} of {old} for {id:?}: {done}, {new}")
                }
                // "Save" on a preset that others may use too.
                26 | 27 => {
                    let own = lock(&s).profiles.plotters();
                    let own: Vec<_> = own.into_iter().filter(|p| !p.system).collect();
                    let info = own[next(&mut seed, own.len())].clone();
                    let mut p = lock(&s).profiles.plotter(&info.id).unwrap();
                    match next(&mut seed, 2) {
                        0 => p.force_range[1] = if p.force_range[1] > 12 { 12 } else { 33 },
                        _ => p.axis.mirror_y = !p.axis.mirror_y,
                    }
                    let save = flatcraft::ui::profiles_window::Request::SavePlotter {
                        profile: Box::new(p),
                        parent: info.inherits.clone(),
                        new: false,
                    };
                    flatcraft::ui::profiles_window::apply(app_mut(&mut h), save);
                    format!("save {}", info.id)
                }
                10..=12 => {
                    let force = 2 + next(&mut seed, 18);
                    let v = match next(&mut seed, 3) {
                        0 => json!({ "force": force }),
                        1 => json!({ "force": force, "speed": 1 + next(&mut seed, 6) }),
                        _ => json!({ "force": force, "passes": 1 + next(&mut seed, 3) }),
                    };
                    let set = lock(&s).execute(
                        "job.set_overrides",
                        v.clone(),
                        flatcraft_engine::session::Origin::User,
                    );
                    format!("overrides {v}: {:?}", set.err())
                }
                13 => {
                    // The names of these blades mean a Cameo.
                    let id = ids[next(&mut seed, 2)].clone();
                    let blade = BLADES[next(&mut seed, 2)];
                    let mut g = s.lock().unwrap();
                    let config = g.config_dir.clone();
                    let (fresh, _) = Machines::update(&config, &g.machines.clone(), |all| {
                        if let Some(m) = all.list.iter_mut().find(|m| m.id == id) {
                            common::blade_in(m, blade);
                        }
                    });
                    g.machines = fresh;
                    format!("{blade} in {id:?}")
                }
                14 => {
                    let m = MATERIALS[next(&mut seed, 2)];
                    run(&s, "job.set_material", json!({ "id": m }));
                    format!("material {m}")
                }
                0 | 1 => {
                    let id = any(&mut seed);
                    let plotter_id = {
                        let g = s.lock().unwrap();
                        g.machines.get(&id).unwrap().profile_id.clone()
                    };
                    named = Some(id.clone());
                    let pick = Action::PickMachine {
                        doc_id: doc,
                        machine: Some(id.clone()),
                        plotter_id,
                    };
                    app_mut(&mut h).apply(&ctx, vec![pick]);
                    format!("pick {id:?}")
                }
                2 | 3 => {
                    let id = any(&mut seed);
                    let presets = {
                        let g = s.lock().unwrap();
                        g.machines.presets_for(&g.profiles, &id)
                    };
                    let preset = presets[next(&mut seed, presets.len())].id.clone();
                    named = Some(id.clone());
                    let what = format!("pick {id:?} with {preset}");
                    let pick = Action::PickPreset {
                        doc_id: doc,
                        machine: id,
                        preset,
                    };
                    app_mut(&mut h).apply(&ctx, vec![pick]);
                    what
                }
                // In Machines: another preset for a machine.
                4 => {
                    let id = any(&mut seed);
                    let presets = {
                        let g = s.lock().unwrap();
                        g.machines.presets_for(&g.profiles, &id)
                    };
                    let preset = presets[next(&mut seed, presets.len())].id.clone();
                    app_mut(&mut h).use_preset(&id, &preset, Some(doc));
                    format!("{id:?} uses {preset}")
                }
                5 | 6 | 15..=21 => {
                    let at = docs.iter().position(|d| *d == doc).unwrap();
                    let can = s.lock().unwrap().doc().undo.undo_len() > made[at];
                    let redo = !can || next(&mut seed, 3) == 0;
                    let cmd = if redo { "edit.redo" } else { "edit.undo" };
                    let reply = s.lock().unwrap().execute(
                        cmd,
                        json!({}),
                        flatcraft_engine::session::Origin::User,
                    );
                    if let Ok(reply) = reply {
                        back = 1;
                        backs += 1;
                        gone += usize::from(reply["cleared_overrides"].is_array());
                        // Before any window looks: the engine's own rule.
                        for v in in_use(&s) {
                            assert!(
                                was_in_use(&seen, &v),
                                "run {run_no}: {trail:#?} {cmd}: {v:?}"
                            );
                        }
                    }
                    cmd.to_string()
                }
                7 => {
                    let undo = h
                        .query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
                        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
                    // The app bar has an Undo too.
                    let mut notice = false;
                    for t in &app(&h).ui.toasts {
                        use flatcraft::ui::toasts::ToastAction;
                        if let Some(ToastAction::PresetBack { design, .. }) = &t.action {
                            notice = true;
                            old_ones.extend(design.iter().map(|d| d.before.machine.clone()));
                        }
                        if let Some(ToastAction::ValuesBack { .. }) = &t.action {
                            notice = true;
                        }
                    }
                    if let Some(b) = undo.filter(|_| notice) {
                        let before = lock(&s).profiles.revision();
                        b.click();
                        h.run_plan();
                        changes_back += usize::from(lock(&s).profiles.revision() != before);
                        back = 2;
                        notices += 1;
                        // It takes the design of its notice back where it was,
                        // also one in another tab.
                        went.clear();
                    }
                    "the Undo of the notice".to_string()
                }
                8 => {
                    let next = docs[next(&mut seed, 2)];
                    run(&s, "document.switch", json!({ "doc_id": next }));
                    "another design".to_string()
                }
                _ if there.len() > 2 && next(&mut seed, 2) == 0 => {
                    let id = any(&mut seed);
                    app_mut(&mut h).remove_machine(&id, None);
                    went.retain(|_, m| *m != id);
                    format!("remove {id:?}")
                }
                // An agent puts the design on a simulator, a file or a model.
                _ => {
                    let to = [
                        "simulator:silhouette-cameo-2",
                        "file-output-gpgl-cameo2",
                        CAMEO,
                        JINKA,
                    ];
                    let to = to[next(&mut seed, 4)];
                    run(&s, "job.set_plotter", json!({ "id": to }));
                    format!("set_plotter {to}")
                }
            };
            h.run_plan();
            trail.push(what);
            let trail_ = format!("run {run_no}: {trail:#?}");
            let now = in_use(&s);
            for v in &now {
                let new = back == 1 || !before.iter().any(|b| (b.0, b.4, b.5) == (v.0, v.4, v.5));
                assert!(
                    back == 0 || !new || was_in_use(&seen, v),
                    "{trail_}: {v:?} was never in use there"
                );
            }
            seen.extend(now);
            if back == 2 {
                for (was, now) in went_before.iter().zip(all_go(&s)) {
                    assert!(
                        was.1 == now.1 || old_ones.contains(&now.1),
                        "{trail_}: {was:?} went to {now:?}"
                    );
                }
            }
            // A speed or a force the preset does not allow any more is refused,
            // never cut, until the person takes it away.
            let far = {
                let g = lock(&s);
                let p = g.plan_plotter().unwrap();
                let step = g.doc().document.job.primary();
                step.speed.is_some_and(|v| v > p.speed_range[1])
                    || step.force.is_some_and(|v| v > p.force_range[1])
                    || step.passes.is_some_and(|v| v > p.passes_range[1])
            };
            if far {
                // An Undo brings it only when it was there before like this.
                let all = in_use(&s);
                assert!(
                    back != 1 || all.iter().any(|v| far_before.contains(v)),
                    "{trail_}: an Undo brought it"
                );
                far_before.extend(all);
                too_much += 1;
                let (p, step) = {
                    let g = lock(&s);
                    let step = g.doc().document.job.primary().clone();
                    (g.plan_plotter().unwrap(), step)
                };
                // The Jinka gets neither: they are set on the plotter.
                let sent = p.material_machine.as_deref() == Some(CAMEO);
                if sent
                    && (step.speed.is_some_and(|v| v > p.speed_range[1])
                        || step.force.is_some_and(|v| v > p.force_range[1]))
                {
                    let origin = flatcraft_engine::session::Origin::User;
                    let plan = lock(&s).execute("job.preview", json!({}), origin);
                    assert!(plan.is_err(), "{trail_}: {:?} on {}", step, p.id);
                }
                run(&s, "job.set_overrides", json!({ "clear": true }));
                h.run_plan();
            }
            let says = every_answer(&mut h, &s, &trail_);
            asked += 1;
            let g = s.lock().unwrap();
            let doc = g.doc().id();
            let model = flatcraft_engine::machines::family_root(&g.profiles, &says.preset);
            if let (Some(model), Some(now)) = (model, says.machine.clone()) {
                let key = (doc, model);
                if named.as_ref().is_none_or(|n| *n != now)
                    && let Some(old) = went.get(&key)
                {
                    assert_eq!(&now, old, "{trail_}: the design moved by itself");
                }
                went.insert(key, now);
            }
        }
    }
    eprintln!(
        "{asked} times every answer was the same, {backs} Undos and Redos, {gone} left a value out, {notices} Undos of a notice, {in_place} presets changed in place, {copies} in a copy, {changes_back} taken back, {too_much} times a value the preset does not allow, {turned} rolls turned"
    );
    assert!(turned > 0, "no roll turned");
}

/// Materials names the machine the design goes to and shows its setting.
#[test]
fn materials_is_for_the_machine_the_design_goes_to() {
    let dir = tempfile::tempdir().unwrap();
    let (s, ids) = shop(&dir);
    on_the_roll(&s, CAMEO, "no-mat");
    run(&s, "job.set_material", json!({ "id": "cardstock-light" }));
    let mut h = prepare(&dir, &s, WIDE);
    let mut forces = Vec::new();
    for (id, name) in ids.iter().zip(["Kitchen", "Garage"]) {
        app_mut(&mut h).ui.workspace = Workspace::Prepare;
        h.run_plan();
        let doc = s.lock().unwrap().doc().id();
        s.lock().unwrap().pick_machine(doc, Some(id.clone()));
        forces.push(every_answer(&mut h, &s, name).force);
        app_mut(&mut h).ui.workspace = Workspace::Materials;
        h.run_plan();
        let combo = h.get_by_role_and_label(Role::ComboBox, "Machine");
        assert_eq!(combo.accesskit_node().value().as_deref(), Some(name));
    }
    assert_eq!(forces, [11, 17], "each machine has its own setting");
}

/// In the window too: what an agent sends or sets never changes what the
/// person picked, and a design without a pick stays where it was without
/// getting one.
#[test]
fn an_agent_never_moves_a_design() {
    use flatcraft_engine::session::Origin;
    let dir = tempfile::tempdir().unwrap();
    let (s, ids) = shop(&dir);
    design(&s, CAMEO, "no-mat", 100.0);
    run(&s, "job.set_material", json!({ "id": "cardstock-light" }));
    let mut h = prepare(&dir, &s, WIDE);
    let doc = s.lock().unwrap().doc().id();
    let agent = |id: &str, params: serde_json::Value| {
        let (s, id) = (s.clone(), id.to_string());
        let run = move || flatcraft_engine::unlocked::execute(&s, &id, params, Origin::Agent);
        std::thread::spawn(run).join().unwrap().unwrap()
    };
    // The first machine without a pick, then a picked one.
    for (pick, stays, other) in [(None, &ids[0], &ids[1]), (Some(&ids[0]), &ids[0], &ids[1])] {
        s.lock().unwrap().pick_machine(doc, pick.cloned());
        h.run_plan();
        let sent = agent("job.send", json!({ "machine_id": other.0 }));
        assert_eq!(sent["machine"], "Garage");
        // The job made Garage the machine used last.
        {
            let mut g = s.lock().unwrap();
            let config = g.config_dir.clone();
            let (fresh, _) = Machines::update(&config, &g.machines.clone(), |all| {
                let m = all.list.iter_mut().find(|m| &m.id == other).unwrap();
                m.remembered.last_used = Some("2026-12-23T08:00:00Z".into());
            });
            g.machines = fresh;
        }
        h.run_plan();
        for plotter in [JINKA, "file-output-gpgl-cameo2", CAMEO] {
            agent("job.set_plotter", json!({ "id": plotter }));
            h.run_plan();
        }
        let g = s.lock().unwrap();
        assert_eq!(g.machine_pick(doc), pick);
        assert_eq!(g.goes_to(doc).machine.as_ref(), Some(stays));
        let job = flatcraft_engine::jobs::JobId(sent["job_id"].as_u64().unwrap());
        g.jobs.cancel(job);
        drop(g);
        h.get_by_role_and_label(Role::Button, "Send to Kitchen");
        let preview = agent("job.preview", json!({}));
        assert_eq!(preview["machine"], "Kitchen");
    }
}

/// Prepare and the simulation cut with the blade of each step, and the plan
/// a click sends is the one the engine makes.
#[test]
fn prepare_shows_the_cut_of_the_blade() {
    use flatcraft_engine::job::JobInput;
    use flatcraft_engine::machine_tools::NewTool;
    let dir = tempfile::tempdir().unwrap();
    let (s, m) = jinka(&dir);
    let blade = {
        let mut s = s.lock().unwrap();
        let config = s.config_dir.clone();
        s.machines.save(&config).unwrap();
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 45.0,
            offset_mm: 0.38,
            name: "Wide".into(),
        };
        s.add_tool(&m, new, None).unwrap()
    };
    let mut h = prepare(&dir, &s, WIDE);
    let offset = |input: &JobInput| input.plotter.blade_offset_mm;
    let before = snap(&mut h).step_input.unwrap().unwrap();
    assert_eq!(offset(&before), 0.23);
    s.lock().unwrap().put_tool_in(&m, &blade).unwrap();
    wait_for_workers(&mut h);
    let sn = snap(&mut h);
    let shown = sn.step_input.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(offset(shown), 0.38);
    let canvas = sn.job_input.as_ref().unwrap().as_ref().unwrap();
    assert_eq!(offset(canvas), 0.38);
    {
        let s = s.lock().unwrap();
        let step = s.doc().document.job.primary().id;
        assert!(*shown == JobInput::of_step(&s, step).unwrap());
    }
    let plan = app(&h).ui.cut.job().expect("a plan").job.bytes.clone();
    let (bytes, ..) = sent(&s, &m);
    assert!(bytes == plan, "the bytes are those of the plan");
}

/// Two machines on one preset, one with another blade in: a pick in the bar
/// changes neither the design nor the presets, and still the cut starts where
/// the blade of the picked machine needs it.
fn the_start_follows_the_pick(wide_first: bool) {
    use flatcraft_engine::job::JobInput;
    use flatcraft_engine::machine_tools::NewTool;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let narrow = add_machine(&s, JINKA, "Narrow", None);
    let wide = add_machine(&s, JINKA, "Wide", None);
    on_the_roll(&s, JINKA, "roll");
    run(
        &s,
        "job.set_start_at_origin",
        json!({ "on": true, "distance_mm": 0 }),
    );
    {
        let mut s = s.lock().unwrap();
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg: 45.0,
            offset_mm: 0.38,
            name: "Wide".into(),
        };
        let blade = s.add_tool(&wide, new, None).unwrap();
        s.put_tool_in(&wide, &blade).unwrap();
    }
    let doc_id = s.lock().unwrap().doc().id();
    let mut order = [(&narrow, "Narrow", 0.28), (&wide, "Wide", 0.43)];
    if wide_first {
        order.reverse();
    }
    let first = order[0].0.clone();
    s.lock().unwrap().pick_machine(doc_id, Some(first));
    let mut h = prepare(&dir, &s, WIDE);
    // There and back again.
    for (id, name, ahead) in [order[0], order[1], order[0]] {
        let ctx = h.ctx.clone();
        let pick = Action::PickMachine {
            doc_id,
            machine: Some(id.clone()),
            plotter_id: JINKA.into(),
        };
        app_mut(&mut h).apply(&ctx, vec![pick]);
        h.run_plan();
        wait_for_workers(&mut h);
        let sn = snap(&mut h);
        assert_eq!(sn.goes.machine.as_ref(), Some(id));
        let shown = sn.step_input.as_ref().unwrap().as_ref().unwrap();
        let start = shown.start.expect("moved to the origin");
        assert!((start.ahead_mm - ahead).abs() < 1e-9, "{name}: {start:?}");
        {
            let s = s.lock().unwrap();
            let step = s.doc().document.job.primary().id;
            assert!(*shown == JobInput::of_step(&s, step).unwrap(), "{name}");
            assert_eq!(sn.on_roll, flatcraft_engine::start::on_roll_now(&s));
        }
        let plan = app(&h).ui.cut.job().expect("a plan").job.bytes.clone();
        let send = format!("Send to {name}");
        let send = h.get_by_role_and_label(Role::Button, &send);
        assert!(!send.accesskit_node().is_disabled(), "{name}");
        let (bytes, ..) = sent(&s, id);
        assert!(bytes == plan, "{name}: the bytes are those of the plan");
    }
}

#[test]
fn the_start_follows_the_pick_of_a_wider_blade() {
    the_start_follows_the_pick(false);
}

#[test]
fn the_start_follows_the_pick_of_a_narrower_blade() {
    the_start_follows_the_pick(true);
}
