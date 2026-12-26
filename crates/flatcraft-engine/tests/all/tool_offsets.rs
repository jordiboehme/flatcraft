//! The offset of a blade: every step is planned, shown, simulated and sent
//! with that of its own blade, and a machine without tools does all as
//! before.

use crate::common;

use common::{Dirs, dirs, import_svg, run, session};
use flatcraft_core::document::{Step, StepId, Tool, ToolLike};
use flatcraft_device::{KnifeCompensation, PlotterProfile, PresetInfo, ProfileStore, Protocol};
use flatcraft_engine::job::{self, JobInput};
use flatcraft_engine::jobs::{FrozenJob, freeze};
use flatcraft_engine::machine_tools::{FIRST_BLADE, MachineTool, NewTool, ToolChange};
use flatcraft_engine::machines::{Machine, MachineId};
use flatcraft_engine::session::Session;
use flatcraft_engine::simulate;
use flatcraft_engine::start;
use flatcraft_engine::step_tools::{ToolWhy, find_tool};
use flatcraft_path::ToolpathKind;
use serde_json::{Value, json};

const JINKA: &str = "jinka-xl-pro-721";
const CAMEO: &str = "silhouette-cameo-2";

/// The shipped presets of cutters FlatCraft drives.
fn driven() -> Vec<PresetInfo> {
    let store = ProfileStore::load(tempfile::tempdir().unwrap().path()).unwrap();
    let mut all = store.plotters();
    all.retain(|p| {
        let export = |p: PlotterProfile| matches!(p.protocol, Protocol::Export { .. });
        !p.simulator && !export(store.plotter(&p.id).unwrap())
    });
    all
}

/// A session with a machine of the preset `id`, which the design is for.
fn on(d: &Dirs, id: &str) -> (Session, MachineId) {
    let mut s = session(d);
    let preset = s.profiles.plotters().into_iter().find(|p| p.id == id);
    let m = s.machines.add(&preset.unwrap(), false);
    s.machines.save(d.config.path()).unwrap();
    run(&mut s, "job.set_plotter", json!({ "id": id }));
    (s, m)
}

/// `star.svg`, 40 mm, with its top left corner at `x`, `y`.
fn star(s: &mut Session, x: f64, y: f64) -> u64 {
    let small = "width=\"6mm\" height=\"6mm\"";
    let svg = include_str!("../fixtures/star.svg");
    assert!(svg.contains(small));
    let id = import_svg(
        s,
        "star",
        &svg.replace(small, "width=\"40mm\" height=\"40mm\""),
    );
    let to = json!({ "ids": [id], "x_mm": x, "y_mm": y });
    run(s, "object.move", to);
    id
}

/// Speed 5, force 10 and one pass, with a blade or a pen.
fn values(s: &mut Session, step: u64, tool: &str) {
    let what = json!({ "id": step, "tool": tool, "speed": 5, "force": 10, "passes": 1 });
    run(s, "steps.set", what);
}

fn frozen(s: &Session, machine: &MachineId) -> FrozenJob {
    let m = s.machines.get(machine).unwrap().clone();
    freeze(s, s.doc().id(), &m, None, None).unwrap_or_else(|e| panic!("{machine:?}: {e}"))
}

/// The bytes of each step of the job.
fn payloads(s: &Session, machine: &MachineId) -> Vec<Vec<u8>> {
    let job = frozen(s, machine);
    let built = job.steps.iter().map(|s| s.result.as_ref().unwrap());
    built.map(|r| r.job.bytes.clone()).collect()
}

fn payload(s: &Session, machine: &MachineId) -> Vec<u8> {
    let mut all = payloads(s, machine);
    assert_eq!(all.len(), 1);
    all.remove(0)
}

fn sha(bytes: &[u8]) -> String {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(bytes);
    hash.iter().map(|b| format!("{b:02x}")).collect()
}

fn blade(angle_deg: f64, offset_mm: f64, name: &str) -> NewTool {
    NewTool::Blade {
        numbered_cap: false,
        angle_deg,
        offset_mm,
        name: name.into(),
    }
}

fn pen(name: &str, speed: u8, force: u8) -> NewTool {
    NewTool::Pen {
        name: name.into(),
        speed,
        force,
    }
}

fn step_mut(s: &mut Session, i: usize) -> &mut Step {
    &mut s.doc_mut().document.job.steps[i]
}

/// The person picks the tool `id` for step `i`.
fn pick(s: &mut Session, i: usize, id: &str) {
    step_mut(s, i).tool_id = Some(id.into());
}

/// The preset of the active step's plan, as its blade has it.
fn offset_of(p: &PlotterProfile) -> (f64, Option<f64>) {
    let host = match p.knife_compensation {
        KnifeCompensation::Host { offset_mm, .. } => Some(offset_mm),
        _ => None,
    };
    (p.blade_offset_mm, host)
}

/// A preset of the person's own, before the session starts.
fn own_preset(d: &Dirs, from: &str, more: &str) {
    let dir = d.config.path().join("plotters");
    std::fs::create_dir_all(&dir).unwrap();
    let text = format!("id = \"mine\"\nname = \"mine\"\ninherits = \"{from}\"\n{more}");
    std::fs::write(dir.join("mine.toml"), text).unwrap();
}

/// What a preset has to say to cut with a 0.38 blade.
const WITH_038: &str = "knife_compensation = { Host = { offset_mm = 0.38, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.38\ndetail_offset_mm = 0.23\n";

/// The job of a star on `preset`, after `change` had the machine.
fn star_bytes(preset: &str, tool: &str, change: impl Fn(&mut Session, &MachineId)) -> Vec<u8> {
    let d = dirs();
    let (mut s, m) = on(&d, preset);
    star(&mut s, 20.0, 20.0);
    values(&mut s, 1, tool);
    change(&mut s, &m);
    payload(&s, &m)
}

/// What the tag v0.4.0 sent. A blade FlatCraft steers gets a curved warm-up
/// cut since then, the only thing that differs: for those presets
/// `blade_curved_warm_up` was recorded right before steps knew their blade.
/// Where a job on a roll ends is another one now ([`ending_as_0_4_0`]).
fn recorded() -> Value {
    serde_json::from_str(include_str!("../fixtures/bytes-0.4.0.json")).unwrap()
}

/// `bytes` for `preset` with the last move of 0.4.0. It went back to 0,0. On
/// the roll of an HPGL cutter a job stops behind its last cut since then, at
/// the carriage number 0 (`roll_end` tests where), and all before that move is
/// as it was.
fn ending_as_0_4_0(preset: &str, bytes: Vec<u8>) -> Vec<u8> {
    let plotter = ProfileStore::system().plotter(preset).unwrap();
    let Protocol::Hpgl { swap_xy, .. } = plotter.protocol else {
        return bytes; // GPGL, which ends as before
    };
    let text = String::from_utf8(bytes).unwrap();
    let last = text.rmatch_indices("PU").find_map(|(at, _)| {
        let to = text[at + 2..].split(';').next()?;
        to.contains(',').then_some((at + 2, to))
    });
    let (at, to) = last.unwrap();
    let (x, y) = to.split_once(',').unwrap();
    // With swapped axes the feed comes first.
    let carriage = if swap_xy { y } else { x };
    assert_eq!(carriage, "0", "{preset} ends at {to}");
    format!("{}0,0{}", &text[..at], &text[at + to.len()..]).into_bytes()
}

fn sends_what_was_recorded(change: impl Fn(&mut Session, &MachineId)) {
    let recorded = recorded();
    let presets = driven();
    assert_eq!(presets.len(), recorded.as_object().unwrap().len());
    for p in presets {
        for tool in ["blade", "pen"] {
            let now = sha(&ending_as_0_4_0(&p.id, star_bytes(&p.id, tool, &change)));
            let was = &recorded[&p.id];
            let was = match &was["blade_curved_warm_up"] {
                curved if tool == "blade" && !curved.is_null() => curved,
                _ => &was[tool],
            };
            assert_eq!(json!(now), *was, "{} {tool}", p.id);
        }
    }
}

#[test]
fn every_preset_sends_the_bytes_of_0_4_0() {
    sends_what_was_recorded(|_, _| ());
}

#[test]
fn a_first_blade_alone_sends_the_same_bytes() {
    sends_what_was_recorded(|s, m| {
        s.add_tool(m, pen("Fineliner", 5, 10), None).unwrap();
    });
}

#[test]
fn a_blade_brings_its_offset() {
    let own = star_bytes(JINKA, "blade", |s, m| {
        let id = s.add_tool(m, blade(45.0, 0.38, "45"), None).unwrap();
        pick(s, 0, &id);
    });
    let d = dirs();
    own_preset(&d, JINKA, WITH_038);
    let (mut s, m) = on(&d, "mine");
    star(&mut s, 20.0, 20.0);
    values(&mut s, 1, "blade");
    let preset = payload(&s, &m);
    assert_ne!(preset, star_bytes(JINKA, "blade", |_, _| ()));
    assert!(own == preset, "the blade cuts as a preset with its offset");
}

/// The blade that is in cuts a step nobody picked a tool for.
#[test]
fn a_step_without_a_pick_takes_the_blade_that_is_in() {
    let d = dirs();
    let (mut s, m) = on(&d, JINKA);
    let id = s.add_tool(&m, blade(45.0, 0.38, "45"), None).unwrap();
    let preset = s.profiles.plotter(JINKA).unwrap();
    let step = Step::new(StepId(1), "a", "paper");
    let of = |s: &Session, step: &Step| s.tool_of(step, &preset, Some(&m));
    let first = of(&s, &step);
    assert_eq!(first.id.as_deref(), Some(FIRST_BLADE));
    assert_eq!((first.offset_mm, first.why), (None, ToolWhy::InMachine));
    s.put_tool_in(&m, &id).unwrap();
    let now = of(&s, &step);
    assert_eq!(
        (now.id.as_deref(), now.name.as_deref()),
        (Some(&*id), Some("45"))
    );
    assert_eq!((now.offset_mm, now.why), (Some(0.38), ToolWhy::InMachine));
    // A pen that is in leaves the blade that was last in.
    let fine = s.add_tool(&m, pen("Fineliner", 5, 10), None).unwrap();
    s.put_tool_in(&m, &fine).unwrap();
    assert_eq!(of(&s, &step).id, Some(id.clone()));
    // A pen step has no blade, and no pen it was not given.
    let mut drawn = step.clone();
    drawn.tool = Tool::Pen;
    let got = of(&s, &drawn);
    assert_eq!((got.id, got.offset_mm), (None, None));
    drawn.tool_id = Some(fine.clone());
    let got = of(&s, &drawn);
    assert_eq!(
        (got.id, got.offset_mm, got.why),
        (Some(fine), None, ToolWhy::Picked)
    );
    // With one blade there is nothing to choose.
    s.remove_tool(&m, &id).unwrap();
    assert_eq!(of(&s, &step).why, ToolWhy::OnlyOne);
}

#[test]
fn preview_simulation_and_job_agree() {
    let d = dirs();
    let (mut s, m) = on(&d, JINKA);
    star(&mut s, 20.0, 20.0);
    values(&mut s, 1, "blade");
    let id = s.add_tool(&m, blade(45.0, 0.38, "45"), None).unwrap();
    pick(&mut s, 0, &id);
    let want = (0.38, Some(0.38));
    let whole = JobInput::of(&s).unwrap();
    assert_eq!(offset_of(&whole.plotter), want, "the plan");
    let step = JobInput::of_step(&s, StepId(1)).unwrap();
    assert_eq!(offset_of(&step.plotter), want, "the step");
    let sim = simulate::snapshot(&s, None, simulate::SimGrid::Device).unwrap();
    assert_eq!(offset_of(&sim.input.plotter), want, "the simulator");
    let job = frozen(&s, &m);
    let sent = job.steps[0].result.as_ref().unwrap();
    assert_eq!(offset_of(&sent.built_for), want, "the job");
    // All three cut the same.
    let run = simulate::compute(sim).unwrap();
    assert_eq!(run.job.job.bytes, sent.job.bytes);
    assert_eq!(job::build_input(&step).unwrap().job.bytes, sent.job.bytes);
    // The simulation counts as the job's own.
    assert!(simulate::store(&mut s, run.into()));
}

/// The arc of the warm-up cut has a radius of 2.8 offsets and the line after
/// it 6.7, but at least 0.5 mm and 2 mm.
#[test]
fn the_warm_up_cut_has_the_size_of_the_blade() {
    let d = dirs();
    let (mut s, m) = on(&d, JINKA);
    star(&mut s, 20.0, 20.0);
    values(&mut s, 1, "blade");
    let id = s.add_tool(&m, blade(45.0, 0.38, "45"), None).unwrap();
    let mut line = |offset: f64| {
        let job = frozen(&s, &m);
        let r = job.steps[0].result.clone().unwrap();
        let warm_up = &r.plan.toolpaths[0];
        assert_eq!(warm_up.kind, ToolpathKind::Alignment);
        let p = &warm_up.points;
        let last = p[p.len() - 2].distance(p[p.len() - 1]);
        let want = (6.7 * offset).max(2.0);
        assert!((last - want).abs() < 0.03, "{last} for {offset}");
        // The arc: the circle through three of its points.
        let (a, b, c) = (p[0], p[p.len() / 2 - 1], p[p.len() - 2]);
        let (ab, bc, ca) = (a.distance(b), b.distance(c), c.distance(a));
        let area = ((b - a).cross(c - a) / 2.0).abs();
        let radius = ab * bc * ca / (4.0 * area);
        let want = (2.8 * offset).max(0.5);
        assert!((radius - want).abs() < 0.03, "{radius} for {offset}");
        pick(&mut s, 0, &id);
    };
    line(0.23);
    line(0.38);
}

#[test]
fn two_steps_two_offsets() {
    // Two stars, one step each; `only` leaves one of the two.
    let job = |only: Option<usize>| {
        let d = dirs();
        let (mut s, m) = on(&d, JINKA);
        run(&mut s, "job.set_start_at_origin", json!({ "on": false }));
        let wide = s.add_tool(&m, blade(45.0, 0.38, "45"), None).unwrap();
        let sharp = s.add_tool(&m, blade(60.0, 0.23, "60"), None).unwrap();
        let ids = [star(&mut s, 20.0, 20.0), star(&mut s, 220.0, 20.0)];
        let two = run(&mut s, "steps.add", json!({ "tool": "blade" }))["id"]
            .as_u64()
            .unwrap();
        let to = json!({ "ids": [ids[1]], "step": two });
        run(&mut s, "object.set_step", to);
        for step in [1, two] {
            values(&mut s, step, "blade");
        }
        if let Some(i) = only {
            run(&mut s, "object.delete", json!({ "ids": [ids[1 - i]] }));
        }
        pick(&mut s, 0, &wide);
        pick(&mut s, 1, &sharp);
        let job = frozen(&s, &m);
        let offsets: Vec<f64> = (job.steps.iter())
            .map(|s| s.result.as_ref().unwrap().built_for.blade_offset_mm)
            .collect();
        (offsets, payloads(&s, &m))
    };
    let (offsets, both) = job(None);
    assert_eq!(offsets, [0.38, 0.23]);
    for (i, bytes) in both.iter().enumerate() {
        let (offset, alone) = job(Some(i));
        assert_eq!(offset, [offsets[i]]);
        // The first step goes back to the start for the one after it on the
        // same sheet. Alone it stops behind its cut, as the last step does.
        let alone = match i {
            0 => ending_as_0_4_0(JINKA, alone[0].clone()),
            _ => alone[0].clone(),
        };
        assert!(alone == *bytes, "step {}", i + 1);
    }
}

#[test]
fn the_start_on_a_roll_leaves_room_for_the_larger_offset() {
    let d = dirs();
    let (mut s, m) = on(&d, JINKA);
    run(
        &mut s,
        "job.set_start_at_origin",
        json!({ "distance_mm": 0 }),
    );
    let wide = s.add_tool(&m, blade(45.0, 0.38, "45"), None).unwrap();
    star(&mut s, 20.0, 20.0);
    values(&mut s, 1, "blade");
    let two = run(&mut s, "steps.add", json!({ "tool": "blade" }))["id"]
        .as_u64()
        .unwrap();
    values(&mut s, two, "blade");
    let ahead = |s: &Session| {
        let to = s.destination(s.doc().id()).unwrap();
        let p = s.plotter_of_job(&s.doc().document, &to.plotter, to.machine_id());
        start::ahead_mm(&s.doc().document, &p)
    };
    let near = |a: f64, b: f64| assert!((a - b).abs() < 1e-9, "{a} is not {b}");
    near(ahead(&s), 0.28);
    pick(&mut s, 1, &wide);
    near(ahead(&s), 0.28); // nothing is cut with it
    let other = star(&mut s, 220.0, 20.0);
    let to = json!({ "ids": [other], "step": two });
    run(&mut s, "object.set_step", to);
    near(ahead(&s), 0.43);
    // The plan, the simulator, the job and what agents read start there.
    let job = frozen(&s, &m);
    for step in &job.steps {
        let start = step.result.as_ref().unwrap().start.unwrap();
        near(start.ahead_mm, 0.43);
    }
    let by = job.steps[0].result.as_ref().unwrap().start.unwrap().by;
    for step in [1, two as u32] {
        let input = JobInput::of_step(&s, StepId(step)).unwrap();
        assert_eq!(input.start.unwrap().by, by);
        let at = simulate::snapshot_step(&s, None, simulate::SimGrid::Device, Some(StepId(step)));
        assert_eq!(at.unwrap().input.start.unwrap().by, by);
    }
    let state = start::state_json(&s);
    near(state["moved_by_mm"]["y"].as_f64().unwrap(), by.y);
    let Some(start::OnRoll::Fits(shown)) = start::on_roll_now(&s) else {
        panic!("it fits")
    };
    assert_eq!(shown.by, by);
}

#[test]
fn limits_do_not_follow_the_blade() {
    let findings = |change: &dyn Fn(&mut Session, &MachineId)| {
        let d = dirs();
        let (mut s, m) = on(&d, JINKA);
        // Bars of 0.3 to 1.3 mm: some below the limit of 0.23, some above.
        let bars: String = (0..11)
            .map(|i| {
                let w = 0.3 + 0.1 * f64::from(i);
                format!("<path d=\"M{} 0h{w}v{w}h-{w}Z\"/>", i * 4)
            })
            .collect();
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"50mm\" height=\"10mm\" viewBox=\"0 0 50 10\">{bars}</svg>"
        );
        import_svg(&mut s, "bars", &svg);
        change(&mut s, &m);
        let plotter = JobInput::of(&s).unwrap().plotter;
        assert_eq!(plotter.limit_offset_mm(), 0.23);
        let report = run(&mut s, "document.check", json!({}));
        (plotter.blade_offset_mm, report["issues"].clone())
    };
    let (before, first) = findings(&|_, _| ());
    let (after, wide) = findings(&|s, m| {
        let id = s.add_tool(m, blade(45.0, 0.38, "45"), None).unwrap();
        pick(s, 0, &id);
    });
    assert_eq!((before, after), (0.23, 0.38));
    assert!(!first.as_array().unwrap().is_empty());
    assert_eq!(first, wide);
}

#[test]
fn firmware_sends_the_same_bytes() {
    let d = dirs();
    let (mut s, m) = on(&d, CAMEO);
    star(&mut s, 20.0, 20.0);
    values(&mut s, 1, "blade");
    let before = payload(&s, &m);
    let id = s.add_tool(&m, blade(60.0, 0.9, "60"), None).unwrap();
    pick(&mut s, 0, &id);
    assert_eq!(payload(&s, &m), before);
    // "Compare with FlatCraft's correction" steers with that offset.
    let sim = simulate::snapshot(&s, None, simulate::SimGrid::Device).unwrap();
    let sim = simulate::with_host_compensation(sim);
    assert_eq!(offset_of(&sim.input.plotter), (0.9, Some(0.9)));
}

#[test]
fn a_copy_of_the_preset_and_the_simulator_follow_the_machine() {
    let d = dirs();
    own_preset(&d, JINKA, "");
    let (mut s, m) = on(&d, JINKA);
    star(&mut s, 20.0, 20.0);
    values(&mut s, 1, "blade");
    let id = s.add_tool(&m, blade(45.0, 0.38, "45"), None).unwrap();
    s.put_tool_in(&m, &id).unwrap();
    for preset in [JINKA, "mine", &format!("simulator:{JINKA}")] {
        run(&mut s, "job.set_plotter", json!({ "id": preset }));
        let input = JobInput::of(&s).unwrap();
        assert_eq!(offset_of(&input.plotter), (0.38, Some(0.38)), "{preset}");
        assert_eq!(input.plotter.limit_offset_mm(), 0.23, "{preset}");
    }
}

/// Another machine on the same preset keeps the preset's offset.
#[test]
fn the_other_machine_cuts_as_before() {
    let d = dirs();
    let (mut s, m) = on(&d, JINKA);
    let info = s.profiles.plotters().into_iter().find(|p| p.id == JINKA);
    let other = s.machines.add(&info.unwrap(), false);
    s.machines.save(d.config.path()).unwrap();
    star(&mut s, 20.0, 20.0);
    values(&mut s, 1, "blade");
    let before = payload(&s, &other);
    let id = s.add_tool(&m, blade(45.0, 0.38, "45"), None).unwrap();
    s.put_tool_in(&m, &id).unwrap();
    assert_eq!(payload(&s, &other), before);
    assert_ne!(payload(&s, &m), before);
}

#[test]
fn a_step_of_0_4_0_loads_and_saves_unchanged() {
    let old = json!({
        "id": 1, "name": "Step 1", "tool": "blade", "material_id": "cardstock-light",
        "speed": 5, "force": null, "passes": null, "strategy": "quality",
        "material_type": "cardstock", "material_colour": "#FF0000"
    });
    let step: Step = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(&step).unwrap(), old);
    // What is set is kept.
    let mut step = step;
    step.tool_id = Some("blade-1".into());
    step.tool_name = "60".into();
    step.tool_like = Some(ToolLike {
        angle_deg: Some(60.0),
        offset_mm: Some(0.23),
        ..ToolLike::default()
    });
    let now = serde_json::to_value(&step).unwrap();
    assert_eq!(
        now["tool_like"],
        json!({ "angle_deg": 60.0, "offset_mm": 0.23 })
    );
    assert_eq!(serde_json::from_value::<Step>(now).unwrap(), step);
}

// ---------------------------------------------------------- a similar tool

/// A Jinka with the tools `tools` and the ids they got.
fn with_tools(d: &Dirs, tools: &[NewTool]) -> (Session, MachineId, Vec<String>) {
    let (mut s, m) = on(d, JINKA);
    let ids = tools
        .iter()
        .map(|t| s.add_tool(&m, t.clone(), None).unwrap())
        .collect();
    (s, m, ids)
}

fn like(angle_deg: f64, offset_mm: f64) -> ToolLike {
    ToolLike {
        angle_deg: Some(angle_deg),
        offset_mm: Some(offset_mm),
        ..ToolLike::default()
    }
}

fn drawn_like(speed: u8, force: u8) -> ToolLike {
    ToolLike {
        speed: Some(speed),
        force: Some(force),
        ..ToolLike::default()
    }
}

/// The id of what [`find_tool`] finds, and whether it is the same tool.
fn found(
    s: &Session,
    m: &MachineId,
    kind: Tool,
    id: &str,
    name: &str,
    like: &ToolLike,
) -> Option<(String, bool)> {
    let m: &Machine = s.machines.get(m).unwrap();
    let preset = s.profiles.plotter(&m.profile_id).unwrap();
    let got: Option<(&MachineTool, bool)> = find_tool(m, &preset, kind, id, name, like);
    got.map(|(t, same)| (t.id.clone(), same))
}

fn other(id: &str) -> Option<(String, bool)> {
    Some((id.to_string(), false))
}

#[test]
fn the_same_tool_wins_over_a_similar_one() {
    let d = dirs();
    let (s, m, ids) = with_tools(&d, &[blade(60.0, 0.23, "Flock"), blade(45.0, 0.5, "Old")]);
    let got = found(&s, &m, Tool::Blade, &ids[1], "Flock", &like(60.0, 0.23));
    assert_eq!(got, Some((ids[1].clone(), true)));
    // An id of the other kind is no tool for this step.
    let got = found(&s, &m, Tool::Pen, &ids[1], "Old", &like(45.0, 0.5));
    assert_eq!(got, None);
}

#[test]
fn a_blade_of_the_same_angle_steps_in() {
    let d = dirs();
    let tools = [blade(60.0, 0.23, "A"), blade(60.0, 0.3, "B")];
    let (mut s, m, ids) = with_tools(&d, &tools);
    let ask = |s: &Session, l: &ToolLike| found(s, &m, Tool::Blade, "blade-x", "Gone", l);
    assert_eq!(ask(&s, &like(60.0, 0.28)), other(&ids[1]));
    assert_eq!(ask(&s, &like(60.0, 0.24)), other(&ids[0]));
    assert_eq!(ask(&s, &like(60.1, 0.24)), other(&ids[0]));
    assert_eq!(ask(&s, &like(60.2, 0.24)), None);
    // As near: the one that is in, else the first.
    s.change_tool(&m, &ids[1], ToolChange::Offset(0.23))
        .unwrap();
    assert_eq!(ask(&s, &like(60.0, 0.28)), other(&ids[0]));
    s.put_tool_in(&m, &ids[1]).unwrap();
    assert_eq!(ask(&s, &like(60.0, 0.28)), other(&ids[1]));
}

/// A blade that follows the preset has its offset.
#[test]
fn the_first_blade_is_as_near_as_its_preset() {
    let d = dirs();
    let (mut s, m) = on(&d, JINKA);
    s.add_tool(&m, blade(60.0, 0.3, "B"), Some(60.0)).unwrap();
    let got = found(&s, &m, Tool::Blade, "x", "", &like(60.0, 0.22));
    assert_eq!(got, other(FIRST_BLADE));
}

#[test]
fn a_blade_of_the_same_name_steps_in() {
    let d = dirs();
    let tools = [blade(60.0, 0.23, "Other"), blade(45.0, 0.38, "Flock blade")];
    let (mut s, m, ids) = with_tools(&d, &tools);
    let wanted = like(60.0, 0.23);
    let got = found(&s, &m, Tool::Blade, "blade-x", " flock  blade", &wanted);
    assert_eq!(got, other(&ids[1]));
    // It brings its own offset.
    pick(&mut s, 0, "blade-x");
    step_mut(&mut s, 0).tool_name = "flock  blade".into();
    step_mut(&mut s, 0).tool_like = Some(wanted);
    let preset = s.profiles.plotter(JINKA).unwrap();
    let step = s.doc().document.job.primary();
    let got = s.tool_of(step, &preset, Some(&m));
    assert_eq!(got.offset_mm, Some(0.38));
    let wanted = "flock  blade".to_string();
    assert_eq!(got.why, ToolWhy::Similar { wanted });
}

#[test]
fn another_angle_is_not_similar() {
    let d = dirs();
    let (mut s, m, ids) = with_tools(&d, &[blade(45.0, 0.38, "45")]);
    let wanted = like(60.0, 0.38);
    assert_eq!(found(&s, &m, Tool::Blade, "x", "60", &wanted), None);
    // The usual order counts then.
    pick(&mut s, 0, "x");
    step_mut(&mut s, 0).tool_name = "60".into();
    step_mut(&mut s, 0).tool_like = Some(wanted);
    s.put_tool_in(&m, &ids[0]).unwrap();
    let preset = s.profiles.plotter(JINKA).unwrap();
    let got = s.tool_of(s.doc().document.job.primary(), &preset, Some(&m));
    assert_eq!(
        (got.id.as_ref(), got.why),
        (Some(&ids[0]), ToolWhy::InMachine)
    );
}

#[test]
fn a_pen_is_found_by_name_then_by_its_values() {
    let d = dirs();
    let tools = [pen("Fine", 3, 7), pen("Brush", 4, 9), pen("Wide", 3, 7)];
    let (mut s, m, ids) = with_tools(&d, &tools);
    let ask = |s: &Session, name: &str, l: &ToolLike| found(s, &m, Tool::Pen, "x", name, l);
    assert_eq!(ask(&s, "BRUSH", &drawn_like(3, 7)), other(&ids[1]));
    assert_eq!(ask(&s, "Gone", &drawn_like(3, 7)), other(&ids[0]));
    s.put_tool_in(&m, &ids[2]).unwrap();
    assert_eq!(ask(&s, "Gone", &drawn_like(3, 7)), other(&ids[2]));
    assert_eq!(ask(&s, "Gone", &drawn_like(3, 9)), None);
    // Without values nothing is alike.
    assert_eq!(ask(&s, "Gone", &ToolLike::default()), None);
}

#[test]
fn the_step_keeps_the_tool_it_asked_for() {
    let d = dirs();
    let (mut s, m, ids) = with_tools(&d, &[blade(60.0, 0.23, "A"), blade(60.0, 0.38, "B")]);
    star(&mut s, 20.0, 20.0);
    values(&mut s, 1, "blade");
    pick(&mut s, 0, &ids[1]);
    step_mut(&mut s, 0).tool_name = "B".into();
    step_mut(&mut s, 0).tool_like = Some(like(60.0, 0.38));
    let offset = |s: &Session| JobInput::of(s).unwrap().plotter.blade_offset_mm;
    assert_eq!(offset(&s), 0.38);
    let was = s.remove_tool(&m, &ids[1]).unwrap();
    assert_eq!(offset(&s), 0.23);
    frozen(&s, &m);
    let asked = s.doc().document.job.primary().tool_id.clone();
    assert_eq!(asked.as_ref(), Some(&ids[1]));
    s.put_tool_back(&m, was).unwrap();
    assert_eq!(offset(&s), 0.38);
}

/// The Jinka with a 0.38 blade picked in the first of two steps, on a roll
/// with the start at the edge. Returns the second step too.
fn wide_first(d: &Dirs, second: &str) -> (Session, MachineId, u64) {
    let (mut s, m) = on(d, JINKA);
    run(
        &mut s,
        "job.set_start_at_origin",
        json!({ "distance_mm": 0 }),
    );
    let wide = s.add_tool(&m, blade(45.0, 0.38, "45"), None).unwrap();
    let two = run(&mut s, "steps.add", json!({ "tool": second }))["id"]
        .as_u64()
        .unwrap();
    values(&mut s, 1, "blade");
    values(&mut s, two, second);
    pick(&mut s, 0, &wide);
    (s, m, two)
}

/// A step that cuts nothing takes no room from the others, in the job and in
/// what a check says.
#[test]
fn an_empty_step_does_not_make_the_roll_narrower() {
    let d = dirs();
    let (mut s, m, two) = wide_first(&d, "blade");
    let preset = s.profiles.plotter(JINKA).unwrap();
    let width = |mm: f64| {
        let p = preset.with_blade_offset(Some(mm));
        let largest = start::largest(&p, &s.doc().document.job, true);
        largest.unwrap().width_mm
    };
    let (narrow, broad) = (width(0.38), width(0.23));
    assert!(narrow < broad - 0.1, "{narrow} {broad}");
    let rect = json!({
        "kind": "rectangle",
        "settings": { "width_mm": (narrow + broad) / 2.0, "height_mm": 20.0 },
        "center_mm": [300.0, 100.0],
    });
    let id = run(&mut s, "object.add_basic_shape", rect)["id"].clone();
    let to = json!({ "ids": [id], "step": two });
    run(&mut s, "object.set_step", to);
    let too_large = |s: &mut Session| {
        let report = run(s, "document.check", json!({}));
        let codes = report["issues"].as_array().unwrap().iter();
        let mut codes = codes.map(|i| i["code"].as_str().unwrap().to_string());
        codes.any(|c| c == "larger_than_area" || c == "job_too_large")
    };
    frozen(&s, &m);
    assert!(!too_large(&mut s), "the job goes, so the check says so");
    // Something the wide blade cuts takes the room.
    star(&mut s, 20.0, 200.0);
    let job = freeze(&s, s.doc().id(), s.machines.get(&m).unwrap(), None, None);
    assert!(job.is_err());
    assert!(too_large(&mut s));
}

/// All of `job` lies on the roll, all steps with the same move.
fn lies_on_the_roll(job: &FrozenJob) {
    let start = |i: usize| job.steps[i].result.as_ref().unwrap().start.unwrap();
    for (i, step) in job.steps.iter().enumerate() {
        let r = step.result.as_ref().unwrap();
        assert_eq!(start(i).by, start(0).by, "step {i}");
        assert!((start(i).ahead_mm - 0.43).abs() < 1e-9, "step {i}");
        assert_eq!(r.plan.dropped_weed_boxes, 0, "step {i}");
        let area = start(i).area.inflate(1e-6, 1e-6);
        let mut points = r.plan.toolpaths.iter().flat_map(|t| &t.points);
        assert!(points.all(|p| area.contains(*p)), "step {i}");
    }
}

/// The plan of each step, as Prepare has it, sends the bytes of the job.
fn plans_are_the_job(s: &Session, m: &MachineId, steps: &[u64]) {
    let sent = payloads(s, m);
    assert_eq!(sent.len(), steps.len());
    for (step, bytes) in steps.iter().zip(sent) {
        let input = JobInput::of_step(s, StepId(*step as u32)).unwrap();
        assert!(
            job::build_input(&input).unwrap().job.bytes == bytes,
            "{step}"
        );
    }
}

#[test]
fn two_offsets_with_weed_boxes_lie_on_the_roll() {
    for margin in [1.0, 8.0, 30.0] {
        let d = dirs();
        let (mut s, m, two) = wide_first(&d, "blade");
        star(&mut s, 20.0, 20.0);
        let other = star(&mut s, 220.0, 20.0);
        let to = json!({ "ids": [other], "step": two });
        run(&mut s, "object.set_step", to);
        for step in [1, two] {
            let weed = json!({ "step": step, "box": true, "margin_mm": margin });
            run(&mut s, "job.set_weeding", weed);
        }
        let job = frozen(&s, &m);
        lies_on_the_roll(&job);
        for (step, offset) in job.steps.iter().zip([0.38, 0.23]) {
            let r = step.result.as_ref().unwrap();
            assert_eq!(offset_of(&r.built_for), (offset, Some(offset)));
            let kinds = r.plan.toolpaths.iter().map(|t| t.kind);
            let weeds = kinds.filter(|k| *k == ToolpathKind::Weed).count();
            assert!(weeds > 0, "margin {margin}: no weed box");
        }
        plans_are_the_job(&s, &m, &[1, two]);
    }
}

#[test]
fn a_pen_beside_a_blade_with_its_own_offset() {
    let d = dirs();
    let (mut s, m, two) = wide_first(&d, "pen");
    star(&mut s, 20.0, 20.0);
    let other = star(&mut s, 220.0, 20.0);
    let to = json!({ "ids": [other], "step": two });
    run(&mut s, "object.set_step", to);
    let job = frozen(&s, &m);
    lies_on_the_roll(&job);
    // In the order they are cut: the pen has no blade, so its preset stays.
    let mut order = Vec::new();
    for step in &job.steps {
        let pen = step.step.tool == Tool::Pen;
        let offset = step.result.as_ref().unwrap().built_for.blade_offset_mm;
        assert_eq!(offset, if pen { 0.23 } else { 0.38 });
        order.push(u64::from(step.step.id.0));
    }
    assert_eq!(order.len(), 2);
    plans_are_the_job(&s, &m, &order);
}
