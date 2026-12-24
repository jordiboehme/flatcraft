//! Every short sequence of picks, tool switches, typed values and material
//! picks on one step, on a machine with two blades and two pens: no step
//! ever ends up with a force that was made for another tool.

use crate::common;

use common::{dirs, run, session};
use flatcraft_core::document::{Step, Tool};
use flatcraft_device::PlotterProfile;
use flatcraft_engine::machine_tools::{NewTool, is_in_now};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::session::{Origin, Session};
use serde_json::{Value, json};

const GPGL: &str = "file-output-gpgl-cameo2";

/// The forces say where they come from.
const PICKED_PEN: u8 = 7;
const LAST_PEN: u8 = 9;
const TYPED_FOR_A: u8 = 21;
const TYPED_FOR_B: u8 = 22;
const TYPED_FOR_PEN: u8 = 23;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Do {
    PickA,
    PickB,
    PickPen,
    PickNone,
    ToolBlade,
    ToolPen,
    Type,
    Null,
    Material,
    Undo,
    OtherBlade,
}

const ALL: [Do; 11] = [
    Do::PickA,
    Do::PickB,
    Do::PickPen,
    Do::PickNone,
    Do::ToolBlade,
    Do::ToolPen,
    Do::Type,
    Do::Null,
    Do::Material,
    Do::Undo,
    Do::OtherBlade,
];

struct Walk {
    s: Session,
    m: MachineId,
    a: String,
    b: String,
    pen: String,
    preset: PlotterProfile,
    /// The blade B went in since the last [`Walk::fresh`].
    other_in: bool,
}

impl Walk {
    /// A new design with one blade step of copy paper, and blade A in the
    /// machine.
    fn fresh(&mut self) {
        if std::mem::take(&mut self.other_in) {
            self.put_in(&self.a.clone());
        }
        run(&mut self.s, "document.new", json!({}));
        run(
            &mut self.s,
            "document.close",
            json!({ "index": 0, "discard_changes": true }),
        );
        run(&mut self.s, "job.set_plotter", json!({ "id": GPGL }));
        run(
            &mut self.s,
            "job.set_material",
            json!({ "id": "copy-paper" }),
        );
    }

    /// The blade `id` goes into the machine: in memory only, writing the
    /// machines file for each sequence would take most of the time.
    fn put_in(&mut self, id: &str) {
        let mut all = self.s.machines.list.iter_mut();
        let machine = all.find(|x| x.id == self.m).unwrap();
        is_in_now(machine, id).unwrap();
    }

    fn step(&self) -> Step {
        self.s.doc().document.job.primary().clone()
    }

    /// The tool the step uses, and whether something is said about its
    /// values. Straight from the engine: `steps.list` would resolve every
    /// material too, thousands of times.
    fn uses(&self, step: &Step) -> (String, bool) {
        let machine = Some(&self.m);
        let tool = self.s.tool_of(step, &self.preset, machine);
        let note = self.s.values_note(step, &self.preset, machine).1;
        (tool.id.unwrap_or_default(), note.is_some())
    }

    fn set(&mut self, mut what: Value) {
        what["id"] = json!(1);
        // A pick the step cannot take is refused and changes nothing.
        let _ = self.s.execute("steps.set", what, Origin::User);
    }

    fn apply(&mut self, what: Do) {
        match what {
            Do::PickA => self.set(json!({ "tool_id": self.a })),
            Do::PickB => self.set(json!({ "tool_id": self.b })),
            Do::PickPen => self.set(json!({ "tool_id": self.pen })),
            Do::PickNone => self.set(json!({ "tool_id": null })),
            Do::ToolBlade => self.set(json!({ "tool": "blade" })),
            Do::ToolPen => self.set(json!({ "tool": "pen" })),
            Do::Type => {
                let step = self.step();
                let force = if step.tool == Tool::Pen {
                    TYPED_FOR_PEN
                } else if self.uses(&step).0 == self.b {
                    TYPED_FOR_B
                } else {
                    TYPED_FOR_A
                };
                self.set(json!({ "force": force }));
            }
            Do::Null => self.set(json!({ "force": null })),
            Do::Material => {
                run(
                    &mut self.s,
                    "job.set_material",
                    json!({ "id": "cardstock-heavy" }),
                );
            }
            Do::Undo => {
                let _ = self.s.execute("edit.undo", json!({}), Origin::User);
            }
            Do::OtherBlade => {
                self.put_in(&self.b.clone());
                self.other_in = true;
            }
        }
    }

    /// What is wrong with the step now.
    fn wrong(&mut self) -> Option<String> {
        let step = self.step();
        let force = step.force;
        let picked = step.tool_id.as_deref();
        if step.tool == Tool::Pen {
            let fits = match (force, picked) {
                (Some(TYPED_FOR_PEN), _) => true,
                (Some(f), Some(id)) if id == self.pen => f == PICKED_PEN,
                (Some(f), Some(_)) => f == LAST_PEN,
                (None, Some(_)) => false,
                // A pen nobody picked: its own value, or the material's
                // when the person asks for that.
                (Some(f), None) => [PICKED_PEN, LAST_PEN, 10].contains(&f),
                (None, None) => true,
            };
            let speed_missing = picked.is_some() && step.speed.is_none();
            return (!fits || speed_missing).then(|| {
                format!(
                    "pen {picked:?} with force {force:?}, speed {:?}",
                    step.speed
                )
            });
        }
        let (uses, noted) = self.uses(&step);
        let fits = match force {
            None => true,
            Some(TYPED_FOR_A) => uses == self.a || noted,
            Some(TYPED_FOR_B) => uses == self.b || noted,
            Some(_) => false,
        };
        (!fits).then(|| format!("blade {uses} with force {force:?}, noted: {noted}"))
    }
}

fn walk() -> (common::Dirs, Walk) {
    let d = dirs();
    let mut s = session(&d);
    let m = s.machines.for_profile(GPGL).unwrap().id.clone();
    let blade = NewTool::Blade {
        angle_deg: 60.0,
        offset_mm: 0.4,
        name: "60° blade".into(),
    };
    let b = s.add_tool(&m, blade, Some(45.0)).unwrap();
    let a = s.machines.get(&m).unwrap().tools[0].id.clone();
    let mut add_pen = |name: &str, force| {
        let pen = NewTool::Pen {
            name: name.into(),
            speed: 3,
            force,
        };
        s.add_tool(&m, pen, None).unwrap()
    };
    let pen = add_pen("Gel", PICKED_PEN);
    let last = add_pen("Fineliner", LAST_PEN);
    s.put_tool_in(&m, &last).unwrap();
    s.put_tool_in(&m, &a).unwrap();
    let preset = s.profiles.plotter(GPGL).unwrap();
    let walk = Walk {
        s,
        m,
        a,
        b,
        pen,
        preset,
        other_in: false,
    };
    (d, walk)
}

/// Every sequence of four things.
#[test]
fn no_sequence_leaves_a_step_with_the_force_of_another_tool() {
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let parts: Vec<_> = (ALL.chunks(3))
            .map(|firsts| scope.spawn(|| sequences(firsts)))
            .collect();
        (parts.into_iter())
            .flat_map(|p| p.join().unwrap())
            .collect()
    });
    assert!(
        wrong.is_empty(),
        "{} sequences, of each part the first of a kind:\n{}",
        wrong.len(),
        wrong
            .iter()
            .take(30)
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// The faults of every sequence that starts with one of `firsts`.
fn sequences(firsts: &[Do]) -> Vec<String> {
    let (_d, mut w) = walk();
    let mut wrong = Vec::new();
    for &first in firsts {
        for n in 0..ALL.len().pow(3) {
            let k = ALL.len();
            let did = [first, ALL[n / (k * k)], ALL[n / k % k], ALL[n % k]];
            w.fresh();
            for (i, what) in did.into_iter().enumerate() {
                w.apply(what);
                if let Some(why) = w.wrong() {
                    wrong.push(format!("{:?}: {why}", &did[..=i]));
                    break;
                }
            }
        }
    }
    wrong
}
