//! Picking the tool of a step in Prepare, why FlatCraft chose one, and the
//! name the start check asks for. What the window names must be what the
//! job cuts or draws with.

use crate::common;
use common::held::{self, Hold, LetGo, add_machine, run, send, test_machine};
use common::{
    AppHarness, RunPlan, app, app_mut, harness_sized, import_square, session, wait_until,
};

use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::cut_bar::{BarGroup, footer_name};
use flatcraft::ui::materials_window::list::Column;
use flatcraft::ui::materials_window::text;
use flatcraft_core::document::{Step, ToolLike};
use flatcraft_device::gpgl;
use flatcraft_engine::cutlog;
use flatcraft_engine::jobs::state::{Check, JobState};
use flatcraft_engine::jobs::{FrozenStep, JobId, Payload};
use flatcraft_engine::machine_tools::{MachineTool, NewTool};
use flatcraft_engine::machines::{EjectReason, MachineId, Machines};
use flatcraft_engine::materials::{Backing, StepAnswer, Through};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

const FINE: &str = "Fineliner 0.4";
const BROAD: &str = "Brush 1.0";
const USE_PEN: &str = "Use the pen's";
const KEEP: &str = "Keep for this pen";
const USE_THIS: &str = "Use this one";
const NO_OTHER: &str =
    "This machine has no other one to pick. Add yours on the Machine tab with Add tool...";

struct Setup {
    dir: tempfile::TempDir,
    s: SharedSession,
    m: MachineId,
}

/// The test machine (cardstock) with a square and no list of tools.
fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let m = test_machine(&s);
    Setup { dir, s, m }
}

/// [`setup`] on a test machine whose blade FlatCraft steers itself, so the
/// offset of a blade is in the bytes of a job.
fn steered_setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let preset = "id = \"steered\"\nname = \"steered\"\ninherits = \"test-machine\"\nknife_compensation = { Host = { offset_mm = 0.38, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.38\ndetail_offset_mm = 0.23\n";
    std::fs::write(plotters.join("steered.toml"), preset).unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock().unwrap().prefs.developer = true;
    let m = add_machine(&s, "steered", "Workbench test", None);
    run(&s, "job.set_plotter", json!({ "id": "steered" }));
    run(&s, "job.set_material", json!({ "id": "cardstock-light" }));
    Setup { dir, s, m }
}

impl Setup {
    /// Adds a blade of `angle`. The blade that is there is the 45° blade.
    fn blade(&self, angle: f64, offset: f64) -> String {
        let new = NewTool::Blade {
            numbered_cap: false,
            angle_deg: angle,
            offset_mm: offset,
            name: format!("{angle}° blade"),
        };
        let mut g = self.s.lock().unwrap();
        g.add_tool(&self.m, new, Some(45.0)).unwrap()
    }

    fn pen(&self, name: &str, speed: u8, force: u8) -> String {
        let new = NewTool::Pen {
            name: name.into(),
            speed,
            force,
        };
        let mut g = self.s.lock().unwrap();
        g.add_tool(&self.m, new, None).unwrap()
    }

    fn tool(&self, name: &str) -> MachineTool {
        let g = self.s.lock().unwrap();
        let tools = &g.machines.get(&self.m).unwrap().tools;
        tools.iter().find(|t| t.name == name).unwrap().clone()
    }

    fn put_in(&self, name: &str) {
        let id = self.tool(name).id;
        self.s.lock().unwrap().put_tool_in(&self.m, &id).unwrap();
    }

    /// The offset of the blade of the machine's preset.
    fn preset_offset(&self) -> f64 {
        let g = self.s.lock().unwrap();
        let profile = &g.machines.get(&self.m).unwrap().profile_id;
        g.profiles.plotter(profile).unwrap().blade_offset_mm
    }

    /// Another blade of the machine than `id`.
    fn other_blade(&self, id: &str) -> String {
        let g = self.s.lock().unwrap();
        let tools = &g.machines.get(&self.m).unwrap().tools;
        let other = tools.iter().find(|t| t.is_blade() && t.id != id);
        other.unwrap().id.clone()
    }

    /// Step `i` names the tool `id`, and nothing else of it changes.
    fn pick_by_hand(&self, i: usize, id: &str) {
        let mut g = self.s.lock().unwrap();
        g.doc_mut().document.job.steps[i].tool_id = Some(id.into());
    }

    fn step(&self) -> Step {
        self.s.lock().unwrap().doc().document.job.steps[0].clone()
    }

    fn set(&self, params: serde_json::Value) {
        let mut params = params;
        params["id"] = json!(self.step().id.0);
        run(&self.s, "steps.set", params);
    }

    /// What a project of another computer holds: a picked tool this
    /// machine does not have.
    fn foreign(&self, id: &str, name: &str, like: ToolLike) {
        let mut g = self.s.lock().unwrap();
        let doc = g.doc_mut();
        let step = &mut doc.document.job.steps[0];
        step.tool_id = Some(id.into());
        step.tool_name = name.into();
        step.tool_like = Some(like);
        let note = format!("seen {}", doc.revision());
        drop(g);
        // A command makes the window read the project again.
        self.set(json!({ "note": note }));
    }

    /// A cut of the step's material with the tool `name` on `date`, rated
    /// "Worked".
    fn worked(&self, name: &str, date: &str) {
        let blade = self.tool(name);
        let step = self.step();
        let mut g = self.s.lock().unwrap();
        let profile = g.machines.get(&self.m).unwrap().profile_id.clone();
        let id = cutlog::new_id();
        let entry = json!({
            "id": id, "date": date, "document": "square",
            "plotter_id": profile, "plotter": profile,
            "material_id": step.material_id, "material": step.material_name,
            "mat_id": "cameo-12x12", "mat": "Mat", "speed": 5, "force": 12, "passes": 1,
            "strategy": "quality",
            "size": { "bytes": 10, "toolpaths": 1, "cut_mm": 80.0, "travel_mm": 1.0 },
            "target": { "kind": "usb" }, "machine_id": self.m, "end": { "state": "done" },
            "steps": [{
                "name": "Cut", "tool": "blade",
                "material_id": step.material_id, "material": step.material_name,
                "speed": 5, "force": 12, "passes": 1, "state": "done",
                "blade": blade.id, "blade_name": blade.name,
            }],
        });
        let entry: cutlog::CutEntry = serde_json::from_value(entry).unwrap();
        cutlog::append(self.dir.path(), &entry).unwrap();
        let answer = StepAnswer {
            step: 0,
            through: Through::Yes,
            backing: Some(Backing::No),
            something_else: false,
            blade_depth: None,
        };
        g.record_rating(&id, &[answer], "", false).unwrap();
    }

    fn window(&self) -> AppHarness {
        self.window_on(Workspace::Prepare, [1400.0, 1000.0])
    }

    fn window_on(&self, workspace: Workspace, size: [f32; 2]) -> AppHarness {
        if workspace == Workspace::Layout {
            // The Job card shows while no object is selected.
            common::select_none(&self.s);
        }
        let mut h = harness_sized(&self.dir, self.s.clone(), size, 8, |a| a);
        h.ctx
            .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
        app_mut(&mut h).ui.workspace = workspace;
        settle(&mut h);
        h
    }

    /// Sends the job and returns the check it waits at.
    fn check(&self) -> (JobId, Check) {
        let id = send(&self.s, &self.m);
        let runner = self.s.lock().unwrap().jobs.clone();
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            match runner.get(id).unwrap().state {
                JobState::Waiting(c) => return (id, c),
                state => assert!(Instant::now() < until, "no check: {state:?}"),
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

fn settle(h: &mut AppHarness) {
    h.run_plan();
    h.run_plan();
    wait_until(h, |a| a.ui.cut.planning() || a.ui.cut.estimating());
}

/// The closed list `name`: what it shows.
fn shown(h: &AppHarness, name: &str) -> Option<String> {
    let list = h.query_by_role_and_label(Role::ComboBox, name)?;
    Some(list.accesskit_node().value().unwrap_or_default())
}

fn open(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::ComboBox, name).click();
    settle(h);
}

/// The entry `text` of the open list.
fn pick(h: &mut AppHarness, text: &str) {
    let marked = format!("{text}, in the machine");
    h.query_all_by_role(Role::Button)
        .find(|n| {
            let l = n.accesskit_node().label().unwrap_or_default();
            l == text || l == marked
        })
        .unwrap_or_else(|| panic!("no entry {text}"))
        .click();
    settle(h);
}

fn says(h: &AppHarness, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.query_all_by_label_contains(text).next().is_some()
}

/// Whether a text painted last frame holds `text`.
fn painted(h: &AppHarness, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    common::painted(h).iter().any(|s| match s {
        egui::Shape::Text(t) => t.galley.text().contains(text),
        _ => false,
    })
}

/// The hover card of `role` `label` says `text`.
fn card_says(h: &mut AppHarness, role: Role, label: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.hover_at(egui::pos2(1.0, 1.0));
    settle(h);
    let before = h.query_all_by_label_contains(text).count();
    let at = h.get_by_role_and_label(role, label).rect().center();
    h.hover_at(at);
    settle(h);
    h.query_all_by_label_contains(text).count() > before
}

fn angle(deg: f64, offset: f64) -> ToolLike {
    ToolLike {
        angle_deg: Some(deg),
        offset_mm: Some(offset),
        ..ToolLike::default()
    }
}

#[test]
fn a_similar_tool_is_named() {
    let t = setup();
    t.blade(60.0, 0.4);
    t.foreign("blade-gone", "60° blade fine", angle(60.0, 0.4));
    let line = "This project used 60° blade fine. 60° blade is the closest one here.";
    let mut h = t.window();
    assert!(shown(&h, "Blade").unwrap().starts_with("60° blade"));
    h.get_by_label(line);
    let (_, check) = t.check();
    assert_eq!(check.tool.name(), Some("60° blade"));
    assert!(
        check
            .hand_actions
            .iter()
            .any(|a| a.contains("put in the 60° blade")),
        "{:?}",
        check.hand_actions
    );
    // Picking any entry removes the line: the similar one itself too.
    for entry in ["60° blade", "45° blade, set to 3", "Automatic"] {
        t.foreign("blade-gone", "60° blade fine", angle(60.0, 0.4));
        settle(&mut h);
        h.get_by_label(line);
        open(&mut h, "Blade");
        pick(&mut h, entry);
        assert!(h.query_by_label(line).is_none(), "{entry}");
    }
    // Same name and same angle: nothing to say.
    t.foreign("blade-gone", "60° blade", angle(60.0, 0.4));
    settle(&mut h);
    assert!(shown(&h, "Blade").unwrap().starts_with("60° blade"));
    assert!(!says(&h, "This project used"));
}

#[test]
fn one_blade_shows_the_cap_as_before() {
    let t = setup();
    let h = t.window();
    assert!(shown(&h, "Blade").is_none(), "no list");
    let row = h.get_by_role_and_label(Role::TextInput, "Blade");
    assert_eq!(row.accesskit_node().value().as_deref(), Some("blade 3"));
}

/// The rect of the Material group's footer and of the Speed field: the
/// group keeps its place and size.
fn group_place(h: &AppHarness) -> (egui::Rect, egui::Rect) {
    let name = footer_name(BarGroup::Material);
    let footer = h.get_by_role_and_label(Role::Button, &name).rect();
    let speed = h.get_by_role_and_label(Role::TextInput, "Speed").rect();
    (footer, speed)
}

#[test]
fn two_blades_are_a_list_in_the_same_place() {
    let t = setup();
    let one = group_place(&t.window());
    t.blade(60.0, 0.4);
    let mut h = t.window();
    assert_eq!(group_place(&h), one);
    assert_eq!(shown(&h, "Blade").as_deref(), Some("45° blade, set to 3"));
    open(&mut h, "Blade");
    let entry =
        |h: &AppHarness, text: &str| h.get_by_role_and_label(Role::Button, text).rect().top();
    let first = entry(&h, "Automatic");
    let marked = entry(&h, "45° blade, set to 3, in the machine");
    // An added blade has no numbered cap: its name only.
    let added = entry(&h, "60° blade");
    assert!(first < marked && marked < added);
    pick(&mut h, "60° blade");
    assert_eq!(t.step().tool_id, Some(t.tool("60° blade").id));
    assert_eq!(shown(&h, "Blade").as_deref(), Some("60° blade"));
    // One undo step.
    run(&t.s, "edit.undo", json!({}));
    settle(&mut h);
    assert_eq!(t.step().tool_id, None);
    assert_eq!(shown(&h, "Blade").as_deref(), Some("45° blade, set to 3"));
}

#[test]
fn a_pen_step_lists_pens() {
    let t = setup();
    t.set(json!({ "tool": "pen" }));
    let h = t.window();
    // Without a named pen: the row of today, dimmed.
    assert!(shown(&h, "Pen").is_none());
    let row = h.get_by_role_and_label(Role::TextInput, "Blade");
    assert!(row.accesskit_node().is_disabled());
    drop(h);

    t.pen(FINE, 5, 10);
    let mut h = t.window();
    assert!(
        h.query_by_role_and_label(Role::TextInput, "Blade")
            .is_none()
    );
    assert_eq!(shown(&h, "Pen").as_deref(), Some("Another pen"));
    open(&mut h, "Pen");
    let other = h
        .get_by_role_and_label(Role::Button, "Another pen")
        .rect()
        .top();
    let fine = h.get_by_role_and_label(Role::Button, FINE).rect().top();
    assert!(fine < other);
    pick(&mut h, FINE);
    assert_eq!(t.step().tool_id, Some(t.tool(FINE).id));
    assert_eq!((t.step().speed, t.step().force), (Some(5), Some(10)));
    assert_eq!(shown(&h, "Pen").as_deref(), Some(FINE));
    open(&mut h, "Pen");
    pick(&mut h, "Another pen");
    assert_eq!(t.step().tool_id, None);
}

#[test]
fn the_card_says_why_this_blade() {
    let t = setup();
    let sixty = t.blade(60.0, 0.4);
    let mut h = t.window();
    let automatic = "It is on Automatic, so this step cuts with the 45° blade";
    assert!(card_says(&mut h, Role::ComboBox, "Blade", automatic));
    let cap = "Turn the blade's cap to 3 before you cut";
    assert!(card_says(&mut h, Role::ComboBox, "Blade", cap));
    t.set(json!({ "tool_id": sixty }));
    settle(&mut h);
    let picked = "The 60° blade is picked for this step.";
    assert!(card_says(&mut h, Role::ComboBox, "Blade", picked));
    drop(h);
    // One blade and a pen: no list, and the card names the blade.
    let t = setup();
    t.pen(FINE, 5, 10);
    let mut h = t.window();
    assert!(shown(&h, "Blade").is_none());
    let only = "The Ratchet blade is the only blade of this machine.";
    assert!(card_says(&mut h, Role::TextInput, "Blade", only));
}

#[test]
fn a_typed_force_names_its_blade() {
    let t = setup();
    let sixty = t.blade(60.0, 0.4);
    t.set(json!({ "force": 14 }));
    let mut h = t.window();
    assert!(!says(&h, "set for the"));
    t.set(json!({ "tool_id": sixty }));
    settle(&mut h);
    let line = "Your setting: force 14, set for the 45° blade";
    h.get_by_label(line);
    drop(h);
    let file = t.dir.path().join("typed.flatcraft");
    run(&t.s, "project.save", json!({ "path": file }));
    run(&t.s, "project.open", json!({ "path": file }));
    let h = t.window_on(Workspace::Layout, [1400.0, 1100.0]);
    h.get_by_label(line);
}

#[test]
fn the_first_guess_is_said() {
    let t = setup();
    let sixty = t.blade(60.0, 0.4);
    t.set(json!({ "tool_id": sixty }));
    let h = t.window_on(Workspace::Layout, [1400.0, 1100.0]);
    h.get_by_label("A first guess, made for another blade. Try a small test cut.");
}

#[test]
fn a_pen_that_differs_has_two_buttons() {
    let t = setup();
    let fine = t.pen(FINE, 5, 10);
    t.set(json!({ "tool": "pen", "tool_id": fine }));
    let mut h = t.window();
    let button =
        |h: &AppHarness, label: &str| h.query_by_role_and_label(Role::Button, label).is_some();
    assert!(!button(&h, USE_PEN) && !button(&h, KEEP));
    t.set(json!({ "force": 12 }));
    settle(&mut h);
    h.get_by_label("This step draws at speed 5, force 12. Fineliner 0.4 has speed 5, force 10.");
    h.get_by_role_and_label(Role::Button, KEEP).click();
    settle(&mut h);
    assert_eq!(t.tool(FINE).force, Some(12));
    assert_eq!(t.step().force, Some(12));
    assert!(!button(&h, KEEP));
    t.set(json!({ "force": 14 }));
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, USE_PEN).click();
    settle(&mut h);
    assert_eq!(t.step().force, Some(12));
    assert_eq!(t.tool(FINE).force, Some(12));
    assert!(!button(&h, USE_PEN));
}

/// A number typed in the bar and not left yet counts for "Keep for this
/// pen" too.
#[test]
fn a_typed_value_counts_for_keep() {
    let t = setup();
    let fine = t.pen(FINE, 5, 10);
    t.set(json!({ "tool": "pen", "tool_id": fine, "force": 12 }));
    let mut h = t.window();
    let field = "Force (modified)";
    h.get_by_role_and_label(Role::TextInput, field).click();
    settle(&mut h);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    settle(&mut h);
    h.get_by_role_and_label(Role::TextInput, field)
        .type_text("15");
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, KEEP).click();
    settle(&mut h);
    assert_eq!(t.step().force, Some(15));
    assert_eq!(t.tool(FINE).force, Some(15));
}

/// The day of the cuts the tests log.
const THEN: &str = "2019-06-15T12:00:00Z";

/// Automatic follows a cut that worked: the row names the blade, the card
/// says why, and the start check asks for the change.
#[test]
fn the_card_names_the_cut_that_worked() {
    let t = setup();
    t.blade(60.0, 0.4);
    let mut h = t.window();
    assert_eq!(shown(&h, "Blade").as_deref(), Some("45° blade, set to 3"));
    open(&mut h, "Blade");
    let before = "it takes the blade that was last in the machine, now the 45° blade.";
    assert!(card_says(&mut h, Role::Button, "Automatic", before));
    h.key_press(Key::Escape);
    settle(&mut h);
    // The open window follows the rating.
    t.worked("60° blade", THEN);
    settle(&mut h);
    assert_eq!(shown(&h, "Blade").as_deref(), Some("60° blade"));
    let why = format!(
        "{} worked with the 60° blade on 15 Jun 2019.",
        t.step().material_name
    );
    assert!(card_says(&mut h, Role::ComboBox, "Blade", &why));
    assert!(!painted(&h, "This project used"));
    open(&mut h, "Blade");
    let takes = "it takes the blade this material was last cut well with. ";
    let takes = format!("{takes}{why} Use it to cut the way that worked.");
    assert!(card_says(&mut h, Role::Button, "Automatic", &takes));
    pick(&mut h, "45° blade, set to 3");
    // With the other one picked its card still says what Automatic takes.
    open(&mut h, "Blade");
    assert!(card_says(&mut h, Role::Button, "Automatic", &why));
    pick(&mut h, "Automatic");
    assert_eq!(shown(&h, "Blade").as_deref(), Some("60° blade"));
    let (_, check) = t.check();
    let asked = "Take out the 45° blade and put in the 60° blade.";
    assert!(
        check.hand_actions.iter().any(|a| a.contains(asked)),
        "{:?}",
        check.hand_actions
    );
    // With one blade nothing of it shows.
    let t = setup();
    t.pen(FINE, 5, 10);
    t.worked("Ratchet blade", THEN);
    let mut h = t.window();
    assert!(shown(&h, "Blade").is_none());
    let only = "The Ratchet blade is the only blade of this machine.";
    assert!(card_says(&mut h, Role::TextInput, "Blade", only));
    assert!(!card_says(
        &mut h,
        Role::TextInput,
        "Blade",
        " worked with "
    ));
}

/// The name Prepare shows, the one the start check asks for and the tool
/// the job was made with are one, however the step came to its tool.
#[test]
fn the_name_shown_is_the_tool_the_job_uses() {
    type Make = fn(&Setup);
    fn two(t: &Setup) {
        t.blade(60.0, 0.4);
    }
    fn pens(t: &Setup) {
        t.pen(FINE, 5, 10);
        t.pen(BROAD, 3, 20);
    }
    fn pen_step(t: &Setup, name: &str, like: ToolLike) {
        t.set(json!({ "tool": "pen" }));
        t.foreign("pen-gone", name, like);
    }
    let situations: [(&str, Make, &str, Option<&str>); 16] = [
        ("an old project", two, "Blade", Some("45° blade")),
        (
            "an old project, the other blade is in",
            |t| {
                two(t);
                t.put_in("60° blade");
            },
            "Blade",
            Some("60° blade"),
        ),
        (
            "picked",
            |t| {
                two(t);
                t.set(json!({ "tool_id": t.tool("60° blade").id }));
            },
            "Blade",
            Some("60° blade"),
        ),
        (
            "picked, then another one put in",
            |t| {
                two(t);
                t.set(json!({ "tool_id": t.tool("45° blade").id }));
                t.put_in("60° blade");
            },
            "Blade",
            Some("45° blade"),
        ),
        (
            "a removed blade with one like it",
            |t| {
                two(t);
                let gone = t.blade(30.0, 0.3);
                t.set(json!({ "tool_id": gone }));
                t.s.lock().unwrap().remove_tool(&t.m, &gone).unwrap();
                t.foreign(&gone, "My blade", angle(60.0, 0.4));
            },
            "Blade",
            Some("60° blade"),
        ),
        (
            "a blade nothing here is like",
            |t| {
                two(t);
                t.put_in("60° blade");
                t.foreign("blade-gone", "Kraft blade", angle(30.0, 0.3));
            },
            "Blade",
            Some("60° blade"),
        ),
        (
            "the material worked with the other blade",
            |t| {
                two(t);
                t.worked("60° blade", THEN);
            },
            "Blade",
            Some("60° blade"),
        ),
        (
            "worked with the other blade, then with this one",
            |t| {
                two(t);
                t.worked("60° blade", THEN);
                t.worked("45° blade", THEN);
                t.put_in("60° blade");
            },
            "Blade",
            Some("45° blade"),
        ),
        (
            "worked with the other blade, and this one picked",
            |t| {
                two(t);
                t.worked("60° blade", THEN);
                t.set(json!({ "tool_id": t.tool("45° blade").id }));
            },
            "Blade",
            Some("45° blade"),
        ),
        (
            "worked with a removed blade, one like it is here",
            |t| {
                let gone = t.blade(60.0, 0.5);
                t.worked("60° blade", THEN);
                let mut g = t.s.lock().unwrap();
                g.remove_tool(&t.m, &gone).unwrap();
                drop(g);
                t.blade(30.0, 0.3);
                two(t);
            },
            "Blade",
            Some("60° blade"),
        ),
        (
            "a blade nothing here is like, and one that worked",
            |t| {
                two(t);
                t.worked("60° blade", THEN);
                t.foreign("blade-gone", "Kraft blade", angle(30.0, 0.3));
            },
            "Blade",
            Some("60° blade"),
        ),
        (
            "a picked pen",
            |t| {
                pens(t);
                t.set(json!({ "tool": "pen", "tool_id": t.tool(FINE).id }));
                t.put_in(BROAD);
            },
            "Pen",
            Some(FINE),
        ),
        (
            "no pen picked",
            |t| {
                pens(t);
                t.set(json!({ "tool": "pen" }));
            },
            "Pen",
            None,
        ),
        (
            "a similar pen by name",
            |t| {
                pens(t);
                pen_step(t, "fineliner  0.4", ToolLike::default());
            },
            "Pen",
            Some(FINE),
        ),
        (
            "a similar pen by values",
            |t| {
                pens(t);
                pen_step(
                    t,
                    "Old brush",
                    ToolLike {
                        speed: Some(3),
                        force: Some(20),
                        ..ToolLike::default()
                    },
                );
            },
            "Pen",
            Some(BROAD),
        ),
        (
            "a pen that is not here",
            |t| {
                pens(t);
                pen_step(t, "Gold marker", ToolLike::default());
            },
            "Pen",
            Some("Gold marker"),
        ),
    ];
    for (what, make, row, expected) in situations {
        let t = steered_setup();
        make(&t);
        let h = t.window();
        let shown = shown(&h, row).unwrap_or_else(|| panic!("{what}: no list"));
        let (id_of_job, check) = t.check();
        let id = id_of_job;
        assert_eq!(check.tool.name(), expected, "{what}: the check");
        let want = match (expected, check.tool.setting()) {
            (Some(name), Some(n)) => format!("{name}, set to {n}"),
            (Some(name), None) => name.to_string(),
            (None, _) => "Another pen".into(),
        };
        assert_eq!(shown, want, "{what}: Prepare");
        let runner = t.s.lock().unwrap().jobs.clone();
        let frozen = runner.frozen(id).unwrap();
        let used = frozen.steps[0].tool_id.clone();
        let listed = expected.and_then(|name| {
            let g = t.s.lock().unwrap();
            let tools = &g.machines.get(&t.m).unwrap().tools;
            tools.iter().find(|x| x.name == name).map(|x| x.id.clone())
        });
        assert_eq!(used, listed, "{what}: the job");
        // The bytes are those of the same step with that tool picked, its
        // offset with them, and they set the step's force.
        let sent = bytes(&frozen.steps[0]);
        forced(&sent, frozen.steps[0].force, what);
        let Some(id) = listed else { continue };
        let offset = t.tool(expected.unwrap()).offset_mm;
        let pen = row == "Pen";
        assert_eq!(
            frozen.steps[0].offset_mm,
            offset.filter(|mm| !pen && *mm != t.preset_offset()),
            "{what}: the offset"
        );
        let cancel = |job| {
            runner.cancel(job);
        };
        cancel(id_of_job);
        t.pick_by_hand(0, &id);
        let (again, _) = t.check();
        let same = runner.frozen(again).unwrap();
        assert_eq!(bytes(&same.steps[0]), sent, "{what}: the bytes");
        cancel(again);
        if !pen {
            let other = t.other_blade(&id);
            t.pick_by_hand(0, &other);
            let (with_other, _) = t.check();
            let other = runner.frozen(with_other).unwrap();
            assert_ne!(bytes(&other.steps[0]), sent, "{what}: the offset counts");
        }
    }
}

fn bytes(step: &FrozenStep) -> Vec<u8> {
    match &step.payload {
        Payload::Commands(c) => c.bytes.clone(),
        other => panic!("{other:?}"),
    }
}

/// `bytes` set the force `force`.
fn forced(bytes: &[u8], force: u8, what: &str) {
    let want = format!("FX{force}");
    let sent = gpgl::decode(bytes);
    let forces: Vec<&str> = (sent.iter())
        .filter(|c| c.raw.starts_with("FX"))
        .map(|c| c.raw.split(',').next().unwrap())
        .collect();
    assert!(!forces.is_empty(), "{what}: no force");
    assert!(forces.iter().all(|f| *f == want), "{what}: {forces:?}");
}

/// A pen step and two blade steps in one job: each is cut or drawn with its
/// own tool, offset and force, and a change of one pick changes only its
/// step.
#[test]
fn a_job_of_three_tools_keeps_each_step_to_its_own() {
    let t = steered_setup();
    let sixty = t.blade(60.0, 0.4);
    let fine = t.pen(FINE, 5, 11);
    let first = t.tool("45° blade").id;
    t.set(json!({ "tool": "pen", "tool_id": fine }));
    let mut steps = Vec::new();
    for (blade, force) in [(&first, 9), (&sixty, 17)] {
        let last =
            t.s.lock()
                .unwrap()
                .doc()
                .document
                .job
                .steps
                .last()
                .unwrap()
                .id
                .0;
        let what = json!({ "tool": "blade", "after": last });
        let id = run(&t.s, "steps.add", what)["id"].as_u64().unwrap();
        run(
            &t.s,
            "steps.set",
            json!({ "id": id, "tool_id": blade, "force": force }),
        );
        common::square_in_step(&mut t.s.lock().unwrap(), id as u32);
        steps.push(id);
    }
    let runner = t.s.lock().unwrap().jobs.clone();
    let frozen = |t: &Setup| {
        let (id, _) = t.check();
        let job = runner.frozen(id).unwrap();
        runner.cancel(id);
        job
    };
    let job = frozen(&t);
    let tools: Vec<_> = job.steps.iter().map(|s| s.tool_id.clone()).collect();
    assert_eq!(
        tools,
        [Some(fine), Some(first.clone()), Some(sixty.clone())]
    );
    let offsets: Vec<Option<f64>> = job.steps.iter().map(|s| s.offset_mm).collect();
    assert_eq!(offsets, [None, None, Some(0.4)]);
    for (step, force) in job.steps.iter().zip([11, 9, 17]) {
        forced(&bytes(step), force, &step.step.name);
    }
    // The two blades change places.
    t.pick_by_hand(1, &sixty);
    t.pick_by_hand(2, &first);
    let swapped = frozen(&t);
    assert_eq!(bytes(&swapped.steps[0]), bytes(&job.steps[0]), "the pen");
    for i in [1, 2] {
        assert_ne!(bytes(&swapped.steps[i]), bytes(&job.steps[i]), "step {i}");
    }
}

/// A machine that is not the test machine keeps its own list: the one the
/// job goes to counts.
#[test]
fn the_list_is_that_of_the_machine_the_job_goes_to() {
    let t = setup();
    t.blade(60.0, 0.4);
    let other = add_machine(&t.s, "silhouette-cameo-2", "Kitchen", None);
    run(
        &t.s,
        "job.set_plotter",
        json!({ "id": "silhouette-cameo-2" }),
    );
    let doc = t.s.lock().unwrap().doc().id();
    t.s.lock().unwrap().pick_machine(doc, Some(other));
    let h = t.window();
    assert!(shown(&h, "Blade").is_none());
}

/// While the machine cuts, its tools are not changed from here either; the
/// step can still take the pen's values.
#[test]
fn keep_is_dimmed_while_the_machine_runs_a_job() {
    let t = setup();
    let hold = Hold::default();
    t.s.lock().unwrap().use_transports(Box::new(hold.clone()));
    let _go = LetGo(hold);
    let fine = t.pen(FINE, 5, 10);
    t.set(json!({ "tool": "pen", "tool_id": fine }));
    let mut h = t.window();
    let job = send(&t.s, &t.m);
    held::runner(&t.s).start(job, Origin::User, false).unwrap();
    held::step_until(&mut h, "the job runs", |_| {
        matches!(held::job(&t.s, job).state, JobState::Running { .. })
    });
    t.set(json!({ "force": 12 }));
    settle(&mut h);
    let off = |h: &AppHarness, label: &str| {
        h.get_by_role_and_label(Role::Button, label)
            .accesskit_node()
            .is_disabled()
    };
    assert!(off(&h, KEEP) && !off(&h, USE_PEN));
    let why = "A job is running on this machine.";
    assert!(card_says(&mut h, Role::Button, KEEP, why));
}

/// In a narrow window the Material group is one button, and the list in
/// its popup picks all the same.
#[test]
fn the_list_picks_in_a_narrow_window_too() {
    let t = setup();
    t.blade(60.0, 0.4);
    let mut h = t.window_on(Workspace::Prepare, [900.0, 700.0]);
    assert!(shown(&h, "Blade").is_none(), "the group is folded");
    h.get_by_role_and_label(Role::Button, "Material").click();
    settle(&mut h);
    open(&mut h, "Blade");
    pick(&mut h, "60° blade");
    assert_eq!(t.step().tool_id, Some(t.tool("60° blade").id));
}

/// The line about another tool than the project's is cleared with a button
/// when there is no list to pick from.
#[test]
fn a_line_without_a_list_takes_the_tool_with_a_button() {
    let t = setup();
    t.pen(FINE, 5, 10);
    t.foreign("blade-gone", "Kraft blade", angle(30.0, 0.3));
    let mut h = t.window();
    assert!(shown(&h, "Blade").is_none(), "no list");
    let line = "This project used Kraft blade. This machine has no blade like it, so the step cuts with the Ratchet blade.";
    assert!(card_says(&mut h, Role::Label, line, NO_OTHER));
    h.get_by_role_and_label(Role::Button, USE_THIS).click();
    settle(&mut h);
    assert_eq!(t.step().tool_id, Some(t.tool("Ratchet blade").id));
    assert!(h.query_by_label(line).is_none());
    run(&t.s, "edit.undo", json!({}));
    settle(&mut h);
    assert_eq!(t.step().tool_id.as_deref(), Some("blade-gone"));
    drop(h);

    // A pen step on a machine without pens.
    let t = setup();
    t.blade(60.0, 0.4);
    t.set(json!({ "tool": "pen" }));
    t.foreign("pen-gone", "Gold marker", ToolLike::default());
    let mut h = t.window();
    let line =
        "This machine has no pen like Gold marker. The step draws with its own speed and force.";
    assert!(card_says(&mut h, Role::Label, line, NO_OTHER));
    let values = (t.step().speed, t.step().force);
    h.get_by_role_and_label(Role::Button, USE_THIS).click();
    settle(&mut h);
    assert_eq!(t.step().tool_id, None);
    assert_eq!((t.step().speed, t.step().force), values);
    assert!(h.query_by_label(line).is_none());
}

/// With a list the card sends the person to it, without a button.
#[test]
fn a_line_with_a_list_has_no_button() {
    let t = setup();
    t.blade(60.0, 0.4);
    t.foreign("blade-gone", "Kraft blade", angle(30.0, 0.3));
    let h = t.window();
    assert!(says(&h, "This project used Kraft blade."));
    assert!(h.query_by_role_and_label(Role::Button, USE_THIS).is_none());
}

/// The values of a picked pen are not changed from the material's: they
/// are compared with the pen.
#[test]
fn a_picked_pens_values_are_not_marked_changed() {
    let t = setup();
    let fine = t.pen(FINE, 4, 9);
    t.set(json!({ "tool": "pen", "tool_id": fine }));
    let has =
        |h: &AppHarness, label: &str| h.query_by_role_and_label(Role::TextInput, label).is_some();
    let h = t.window();
    assert!(has(&h, "Speed") && has(&h, "Force"));
    drop(h);
    // The Job card: each row, and the folded section's line.
    let fold = |h: &mut AppHarness| {
        // Off any card first: it may lie over the header.
        h.hover_at(egui::pos2(1.0, 1.0));
        settle(h);
        h.get_by_label("Cut values").click();
        settle(h);
    };
    let mut h = t.window_on(Workspace::Layout, [1400.0, 1100.0]);
    let same = "Unchanged: Fineliner 0.4 says 9 too.";
    assert!(card_says(&mut h, Role::TextInput, "Force", same));
    h.hover_at(egui::pos2(1.0, 1.0));
    fold(&mut h);
    // Nothing follows the passes: no "changed".
    assert!(common::painted(&h).iter().any(|s| matches!(s,
        egui::Shape::Text(t) if t.galley.text() == "Speed 4 · Force 9 · 1 pass")));
    fold(&mut h);
    drop(h);
    t.set(json!({ "force": 12 }));
    let mut h = t.window();
    assert!(has(&h, "Speed") && has(&h, "Force (modified)"));
    let says_pen = "Fineliner 0.4 says 9";
    assert!(card_says(
        &mut h,
        Role::TextInput,
        "Force (modified)",
        says_pen
    ));
    drop(h);
    let mut h = t.window_on(Workspace::Layout, [1400.0, 1100.0]);
    let off = "Changed: Fineliner 0.4 says 9.";
    assert!(card_says(&mut h, Role::TextInput, "Force (modified)", off));
    h.hover_at(egui::pos2(1.0, 1.0));
    fold(&mut h);
    // Cut short on its one line: something follows the passes.
    assert!(painted(&h, "Speed 4 · Force 12 · 1 pass · "));
}

#[test]
fn typed_values_of_another_blade_have_one_line() {
    let t = setup();
    let sixty = t.blade(60.0, 0.4);
    let other = "Your setting: force 14, set for the 45° blade";
    t.set(json!({ "force": 14 }));
    t.set(json!({ "tool_id": sixty }));
    let mut h = t.window_on(Workspace::Layout, [1400.0, 1100.0]);
    h.get_by_label(other);
    assert!(!says(&h, "This job"), "one line about these values");
    assert!(card_says(
        &mut h,
        Role::Label,
        other,
        "in the Material list"
    ));
    let back = "Back to the suggestion";
    assert!(h.query_by_role_and_label(Role::Button, back).is_some());
    drop(h);
    // The number the material gives anyway: typed for the other blade, so
    // it can be put back all the same.
    t.set(json!({ "force": null, "tool_id": null }));
    let force = {
        let g = t.s.lock().unwrap();
        let step = &g.doc().document.job.steps[0];
        let to = g.destination(g.doc().id()).unwrap();
        let m = g.resolve_material(step, &to.plotter, to.machine_id());
        m.unwrap().force
    };
    t.set(json!({ "force": force }));
    t.set(json!({ "tool_id": sixty }));
    let h = t.window_on(Workspace::Layout, [1400.0, 1100.0]);
    h.get_by_label(&format!(
        "Your setting: force {force}, set for the 45° blade"
    ));
    assert!(h.query_by_role_and_label(Role::Button, back).is_some());
}

#[test]
fn a_named_pen_has_no_line_about_this_job() {
    let t = setup();
    let fine = t.pen(FINE, 4, 9);
    t.set(json!({ "tool": "pen", "tool_id": fine }));
    let h = t.window_on(Workspace::Layout, [1400.0, 1100.0]);
    h.get_by_label("Fineliner 0.4: speed 4, force 9");
    assert!(!says(&h, "This job"));
}

/// A click on the picked entry changes nothing: a pick of the pen again
/// would write its speed and force over the typed ones.
#[test]
fn a_click_on_the_picked_pen_keeps_the_typed_values() {
    let t = setup();
    let fine = t.pen(FINE, 5, 10);
    t.set(json!({ "tool": "pen", "tool_id": fine }));
    t.set(json!({ "force": 12 }));
    let mut h = t.window();
    open(&mut h, "Pen");
    pick(&mut h, FINE);
    assert_eq!(t.step().force, Some(12));
}

/// The open list marks the picked entry and the tool that is in; with a
/// pen in the machine no blade is marked.
#[test]
fn the_open_list_marks_the_picked_and_the_tool_in() {
    let t = setup();
    let sixty = t.blade(60.0, 0.4);
    t.pen(FINE, 5, 10);
    t.set(json!({ "tool_id": sixty }));
    let mut h = t.window();
    open(&mut h, "Blade");
    let on = |h: &AppHarness, text: &str| {
        let n = h.get_by_role_and_label(Role::Button, text);
        n.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    let first = "45° blade, set to 3, in the machine";
    assert!(on(&h, "60° blade"));
    assert!(!on(&h, first) && !on(&h, "Automatic"));
    let card = "It is in the machine now.";
    assert!(card_says(&mut h, Role::Button, first, card));
    let asks = "The start check asks you to put it in.";
    assert!(card_says(&mut h, Role::Button, "60° blade", asks));
    drop(h);
    t.put_in(FINE);
    let mut h = t.window();
    open(&mut h, "Blade");
    assert!(!says(&h, "in the machine"));
}

#[test]
fn a_pen_that_differs_only_in_speed_has_its_buttons() {
    let t = setup();
    let fine = t.pen(FINE, 5, 10);
    t.set(json!({ "tool": "pen", "tool_id": fine }));
    t.set(json!({ "speed": 6 }));
    let h = t.window();
    h.get_by_role_and_label(Role::Button, USE_PEN);
    h.get_by_role_and_label(Role::Button, KEEP);
}

#[test]
fn keep_is_dimmed_while_another_window_sends() {
    let t = setup();
    let fine = t.pen(FINE, 5, 10);
    t.set(json!({ "tool": "pen", "tool_id": fine, "force": 12 }));
    // A mark on disk is what makes this window look at the lock.
    let mut all = Machines::read(t.dir.path()).unwrap();
    all.set_marks(t.dir.path(), &t.m, false, Some(EjectReason::EndNotSeen))
        .unwrap();
    let _other = hold_sending_lock(t.dir.path(), &t.m);
    {
        let mut g = t.s.lock().unwrap();
        g.machines = Machines::read(t.dir.path()).unwrap();
    }
    let mut h = t.window();
    let keep = h.get_by_role_and_label(Role::Button, KEEP);
    assert!(keep.accesskit_node().is_disabled());
    let why = "A job is running on this machine.";
    assert!(card_says(&mut h, Role::Button, KEEP, why));
}

/// Another window's sending lock on the machine `id`.
fn hold_sending_lock(dir: &std::path::Path, id: &MachineId) -> std::fs::File {
    let path = flatcraft_engine::locks::sending_lock_path(dir, id);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut open = std::fs::OpenOptions::new();
    let f = open.write(true).create(true).truncate(false).open(&path);
    let f = f.unwrap();
    f.lock().unwrap();
    f
}

/// A force ladder is for the blade of the active step: another active step
/// asks for its page again.
#[test]
fn the_page_of_a_ladder_follows_the_blade_of_the_active_step() {
    let t = setup();
    let sixty = t.blade(60.0, 0.4);
    let first = t.step().id.0;
    let mut g = t.s.lock().unwrap();
    let mut run = |id: &str, p| g.execute(id, p, Origin::User).unwrap();
    let new = json!({ "after": first });
    let second = run("steps.add", new)["id"].clone();
    let paper = "copy-paper";
    for id in [json!(first), second.clone()] {
        run("steps.set", json!({ "id": id, "material_id": paper }));
    }
    run("steps.set", json!({ "id": second, "tool_id": sixty }));
    run("steps.show", json!({ "id": first, "active": true }));
    let mut pages = flatcraft::ui::materials::LadderPages::default();
    for _ in 0..2 {
        assert!(pages.get(&g, paper, None, false).is_some());
    }
    assert_eq!(pages.builds, 1);
    g.execute(
        "steps.show",
        json!({ "id": second, "active": true }),
        Origin::User,
    )
    .unwrap();
    pages.get(&g, paper, None, false);
    assert_eq!(pages.builds, 2);
}

/// Materials has the numbers of the blade a step with Automatic uses, names
/// it when the machine has several, and saves for it.
#[test]
fn materials_names_the_blade_of_its_numbers() {
    let t = setup();
    let id = t.step().material_id;
    let mut h = t.window();
    app_mut(&mut h).ui.workspace = Workspace::Materials;
    app_mut(&mut h).ui.materials.show(Some(id.clone()));
    settle(&mut h);
    assert!(!painted(&h, "Numbers for the"), "one blade");
    let sixty = t.blade(60.0, 0.4);
    settle(&mut h);
    assert!(painted(&h, "Numbers for the 45° blade"));
    t.worked("60° blade", THEN);
    settle(&mut h);
    assert!(painted(&h, "Numbers for the 60° blade"));
    assert!(!painted(&h, "Numbers for the 45° blade"));
    let line = "Numbers for the 60° blade";
    assert!(card_says(&mut h, Role::Label, line, text::FOR_BLADE_HINT));
    // The row says it on the numbers.
    let st = &app_mut(&mut h).ui.materials;
    let cell = st.cell_text(&id, Column::Suggests).unwrap();
    assert_ne!(cell, text::NONE);
    let cards = |h: &AppHarness| h.query_all_by_label_contains(line).count();
    h.hover_at(egui::pos2(1.0, 1.0));
    settle(&mut h);
    let before = cards(&h);
    // The list is left of the details, which may say the same numbers.
    let at = (h.query_all_by_label(&cell).map(|n| n.rect().center()))
        .min_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap();
    h.hover_at(at);
    settle(&mut h);
    assert!(cards(&h) > before, "the card of {cell}");
    // They go on a step with Automatic, for the blade it cuts with.
    h.get_by_role_and_label(Role::Button, text::HIGHER).click();
    settle(&mut h);
    assert!(t.step().force.is_some());
    assert_eq!(t.step().values_for.as_deref(), Some(&*sixty));
    // A result written down by hand counts for it, too.
    h.get_by_role_and_label(Role::Button, text::ADD_RESULT)
        .click();
    settle(&mut h);
    h.get_by_role_and_label(Role::RadioButton, text::THROUGH_NO)
        .click();
    settle(&mut h);
    assert_eq!(shown(&h, text::ADD_BLADE).as_deref(), Some("60° blade"));
    h.get_by_role_and_label(Role::Button, text::ADD_CONFIRM)
        .click();
    settle(&mut h);
    {
        let g = t.s.lock().unwrap();
        let log = g.cut_log();
        assert_eq!(log.records().last().unwrap().record.blade, sixty);
    }
    // A step that picks the other one takes none of them.
    t.set(json!({ "force": null }));
    t.set(json!({ "tool_id": t.tool("45° blade").id }));
    settle(&mut h);
    let why = text::other_blade("60° blade", "45° blade");
    assert!(card_says(&mut h, Role::Button, text::HIGHER, &why));
}

/// Materials on the material of the step.
fn materials_of(t: &Setup) -> AppHarness {
    let mut h = t.window();
    app_mut(&mut h).ui.workspace = Workspace::Materials;
    app_mut(&mut h)
        .ui
        .materials
        .show(Some(t.step().material_id));
    settle(&mut h);
    h
}

/// The cards of the ladders say so when they use another blade than the
/// numbers beside them are for.
#[test]
fn the_ladder_cards_name_a_picked_blade() {
    let t = setup();
    let line = "It uses the 60° blade, the one picked for your step.";
    let sixty = t.blade(60.0, 0.4);
    let mut h = materials_of(&t);
    for button in [text::LADDER, text::NARROW] {
        assert!(!card_says(&mut h, Role::Button, button, "It uses the"));
    }
    t.set(json!({ "tool_id": sixty }));
    settle(&mut h);
    assert!(painted(&h, "Numbers for the 45° blade"));
    for button in [text::LADDER, text::NARROW] {
        assert!(card_says(&mut h, Role::Button, button, line), "{button}");
    }
    app_mut(&mut h).ui.materials.show(Some("vellum".into()));
    settle(&mut h);
    assert!(!card_says(
        &mut h,
        Role::Button,
        text::LADDER,
        "It uses the"
    ));
}

/// A result of a cut made elsewhere may be of the other blade: the values
/// follow the choice until the person types one.
#[test]
fn a_result_can_be_of_another_blade() {
    let t = setup();
    let mut h = materials_of(&t);
    h.get_by_role_and_label(Role::Button, text::ADD_RESULT)
        .click();
    settle(&mut h);
    assert_eq!(shown(&h, text::ADD_BLADE), None, "one blade");
    drop(h);
    t.blade(60.0, 0.4);
    let ratchet = t.tool("45° blade").id;
    t.worked("60° blade", THEN);
    let mut h = materials_of(&t);
    h.get_by_role_and_label(Role::Button, text::ADD_RESULT)
        .click();
    settle(&mut h);
    let value = |h: &AppHarness, name: &str| {
        let field = h.get_by_role_and_label(Role::TextInput, name);
        let n = field.accesskit_node();
        (n.value().unwrap_or_default(), n.is_disabled())
    };
    assert_eq!(shown(&h, text::ADD_BLADE).as_deref(), Some("60° blade"));
    assert!(card_says(
        &mut h,
        Role::ComboBox,
        text::ADD_BLADE,
        text::ADD_BLADE_HINT
    ));
    let sixty = value(&h, text::ADD_FORCE);
    assert!(value(&h, text::ADD_DEPTH).1, "no cap to turn");
    open(&mut h, text::ADD_BLADE);
    pick(&mut h, "45° blade");
    let first = value(&h, text::ADD_FORCE);
    assert_ne!(first, sixty, "the numbers of the other blade");
    assert!(!value(&h, text::ADD_DEPTH).1);
    assert_ne!(value(&h, text::ADD_DEPTH).0, "");
    // What was typed stays, the rest follows.
    h.get_by_role_and_label(Role::TextInput, text::ADD_FORCE)
        .click();
    settle(&mut h);
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.get_by_role_and_label(Role::TextInput, text::ADD_FORCE)
        .type_text("17");
    settle(&mut h);
    open(&mut h, text::ADD_BLADE);
    pick(&mut h, "60° blade");
    assert_eq!(value(&h, text::ADD_FORCE).0, "17");
    assert!(value(&h, text::ADD_DEPTH).1);
    open(&mut h, text::ADD_BLADE);
    pick(&mut h, "45° blade");
    h.get_by_role_and_label(Role::RadioButton, text::THROUGH_NO)
        .click();
    settle(&mut h);
    h.get_by_role_and_label(Role::Button, text::ADD_CONFIRM)
        .click();
    settle(&mut h);
    let g = t.s.lock().unwrap();
    let log = g.cut_log();
    let last = &log.records().last().unwrap().record;
    assert_eq!((&last.blade, last.cut[0].force), (&ratchet, 17));
}

/// A pen cuts nothing: the Plan panel has words for a pen, what is only for
/// a cut is dimmed and says why, and nothing on the mat is hatched as waste.
#[test]
fn the_plan_of_a_pen_step_speaks_of_drawing() {
    let t = setup();
    t.set(json!({ "tool": "pen" }));
    let mut h = t.window();
    let label = |h: &AppHarness, name: &str| h.query_all_by_label(name).next().is_some();
    assert!(label(&h, "Drawn length") && !label(&h, "Cut length"));
    assert!(says(&h, "Numbers show the order,"));
    assert!(says(&h, "It didn't draw right..."));
    let nothing = "Nothing is cut out, so there is nothing to keep or to throw away.";
    for (role, name) in [
        (Role::Label, "Kept"),
        (Role::Label, "Waste"),
        (Role::CheckBox, "Kept and waste"),
    ] {
        // No card of the row before, which has the same words.
        h.hover_at(egui::pos2(1.0, 1.0));
        settle(&mut h);
        let node = h.get_by_role_and_label(role, name);
        assert!(node.accesskit_node().is_disabled(), "{name}");
        assert!(card_says(&mut h, role, name, nothing), "{name}");
    }
    // Weeding is off for a pen, and cannot be turned on.
    let weed = "there is no cut order or weeding to set";
    for name in ["Weed paths", "Weed box and lines"] {
        assert!(card_says(&mut h, Role::Label, name, weed), "{name}");
    }
    assert_eq!(app(&h).ui.cut.kept.made, 0, "no kept part and no waste");
    // Layout shows none either.
    app_mut(&mut h).ui.prepare.show_kept_waste = true;
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    settle(&mut h);
    assert_eq!(app(&h).ui.cut.kept.made, 0, "in Layout");
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    t.set(json!({ "tool": "blade" }));
    settle(&mut h);
    assert!(label(&h, "Cut length") && !label(&h, "Drawn length"));
    assert!(app(&h).ui.cut.kept.made > 0, "a blade cuts parts out");
}

/// The Job card in Layout names the values of a pen step, and no blade
/// setting: a pen has none to miss.
#[test]
fn the_job_card_of_a_pen_step_names_no_blade_setting() {
    let t = setup();
    t.set(json!({ "tool": "pen" }));
    let h = t.window_on(Workspace::Layout, [1400.0, 1000.0]);
    assert!(says(&h, "This job: speed 5, force 10 (set by hand)"));
    assert!(!says(&h, "no blade setting"));
}
