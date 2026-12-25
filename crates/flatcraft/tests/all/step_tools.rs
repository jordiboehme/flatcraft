//! Picking the tool of a step in Prepare, why FlatCraft chose one, and the
//! name the start check asks for. What the window names must be what the
//! job cuts or draws with.

use crate::common;
use common::held::{self, Hold, LetGo, add_machine, run, send, test_machine};
use common::{AppHarness, RunPlan, app_mut, harness_sized, import_square, session, wait_until};

use std::time::{Duration, Instant};

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::cut_bar::{BarGroup, footer_name};
use flatcraft_core::document::{Step, ToolLike};
use flatcraft_engine::jobs::JobId;
use flatcraft_engine::jobs::state::{Check, JobState};
use flatcraft_engine::machine_tools::{MachineTool, NewTool};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

const FINE: &str = "Fineliner 0.4";
const BROAD: &str = "Brush 1.0";
const USE_PEN: &str = "Use the pen's";
const KEEP: &str = "Keep for this pen";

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

impl Setup {
    /// Adds a blade of `angle`. The blade that is there is the 45° blade.
    fn blade(&self, angle: f64, offset: f64) -> String {
        let new = NewTool::Blade {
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
    h.query_all_by_label_contains(text).next().is_some()
}

/// The hover card of `role` `label` says `text`.
fn card_says(h: &mut AppHarness, role: Role, label: &str, text: &str) -> bool {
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
    let situations: [(&str, Make, &str, Option<&str>); 11] = [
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
        let t = setup();
        make(&t);
        let h = t.window();
        let shown = shown(&h, row).unwrap_or_else(|| panic!("{what}: no list"));
        let (id, check) = t.check();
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
