//! Every short sequence of picks, tool switches, typed values and material
//! picks on one step, on a machine with two blades and two pens: no step
//! ever ends up with a force that was made for another tool. A cut rated
//! "Worked" leads a step without a pick to its blade.

use crate::common;

use std::io::Write as _;

use common::{dirs, import_svg, rate_all, run, session};
use flatcraft_core::document::{Step, StepId, Tool};
use flatcraft_device::PlotterProfile;
use flatcraft_engine::cutlog;
use flatcraft_engine::machine_tools::{NewTool, ToolChange, is_in_now};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::session::{Origin, Session};
use flatcraft_materials::record::CutResult;
use serde_json::{Value, json};

const GPGL: &str = "file-output-gpgl-cameo2";

/// The forces say where they come from.
const PICKED_PEN: u8 = 7;
const LAST_PEN: u8 = 9;
const PICKED_SPEED: u8 = 3;
const LAST_SPEED: u8 = 4;
const TYPED_FOR_A: u8 = 21;
const TYPED_FOR_B: u8 = 22;
const TYPED_FOR_PEN: u8 = 23;
const KEPT: u8 = 27;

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
    /// A force typed for the picked pen, then "Keep for this pen".
    Keep,
    /// A cut of the step's material with blade A is rated "Worked".
    RateA,
    RateB,
    /// A square of a force ladder with blade B is rated "Worked".
    LadderB,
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

/// Things that write a file each time.
const SLOW: [Do; 4] = [Do::Keep, Do::RateA, Do::RateB, Do::LadderB];

struct Walk {
    /// The log of a cut of copy paper rated "Worked", its blade and its entry
    /// id. A rating of the walk writes these lines for another material and
    /// blade, as another window would: rating thousands of cuts takes long.
    cut: (String, String, String),
    /// The same of a force ladder with one square rated "Worked".
    ladder: (String, String, String),
    /// The material and the blade of each cut rated since the last
    /// [`Walk::fresh`].
    rated: Vec<(String, String)>,
    /// The pen "Keep for this pen" kept [`KEPT`] for since the last
    /// [`Walk::fresh`], with its force of before.
    kept: Option<(String, u8)>,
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
        if let Some((pen, force)) = self.kept.take() {
            let force = ToolChange::Force(force);
            self.s.change_tool(&self.m, &pen, force).unwrap();
        }
        if std::mem::take(&mut self.other_in) {
            self.put_in(&self.a.clone());
        }
        if !self.rated.is_empty() {
            self.rated.clear();
            std::fs::remove_file(cutlog::path(&self.s.config_dir)).unwrap();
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

    /// A cut of the step's material with the blade `id`, or a force ladder of
    /// it, rated "Worked".
    fn rate(&mut self, id: String, ladder: bool) {
        let material = self.step().material_id;
        let (cut, blade, entry) = if ladder { &self.ladder } else { &self.cut };
        let lines = (cut.replace("copy-paper", &material))
            .replace(blade, &id)
            .replace(entry, &cutlog::new_id());
        let log = cutlog::path(&self.s.config_dir);
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .unwrap();
        log.write_all(lines.as_bytes()).unwrap();
        self.rated.push((material, id));
    }

    /// The blade a step of `material` without a pick has to take.
    fn automatic(&self, material: &str) -> &str {
        let of_it = |r: &&(String, String)| r.0 == material;
        let in_it = if self.other_in { &self.b } else { &self.a };
        self.rated.iter().rev().find(of_it).map_or(in_it, |r| &r.1)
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
            Do::Keep => {
                let step = self.step();
                let Some(pen) = step.tool_id.filter(|_| step.tool == Tool::Pen) else {
                    return;
                };
                self.set(json!({ "force": KEPT }));
                let force = if pen == self.pen {
                    PICKED_PEN
                } else {
                    LAST_PEN
                };
                let doc = self.s.doc().id();
                self.s.keep_for_pen(doc, StepId(1)).unwrap();
                self.kept = Some((pen, force));
                // Keeping reads the machines file again.
                if self.other_in {
                    self.put_in(&self.b.clone());
                }
            }
            Do::RateA => self.rate(self.a.clone(), false),
            Do::RateB => self.rate(self.b.clone(), false),
            Do::LadderB => self.rate(self.b.clone(), true),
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

    /// What `what` did to the step `before` that it must not.
    fn broke(&self, what: Do, before: &Step) -> Option<String> {
        let now = self.step();
        let picked = |s: &Step| s.tool == Tool::Pen && s.tool_id.is_some();
        let of = |s: &Step| (s.speed, s.force);
        if what == Do::Material && picked(before) && of(&now) != of(before) {
            return Some(format!(
                "a material changed a picked pen from {:?} to {:?}",
                of(before),
                of(&now)
            ));
        }
        // The speed of the other pen is never taken along.
        let speed = if now.tool_id.as_ref() == Some(&self.pen) {
            PICKED_SPEED
        } else {
            LAST_SPEED
        };
        (picked(&now) && now.speed != Some(speed))
            .then(|| format!("a picked pen with speed {:?}", now.speed))
    }

    /// What is wrong with the step now.
    fn wrong(&mut self) -> Option<String> {
        let step = self.step();
        let force = step.force;
        let picked = step.tool_id.as_deref();
        if step.tool == Tool::Pen {
            let fits = match (force, picked) {
                (Some(TYPED_FOR_PEN), _) => true,
                (Some(KEPT), Some(id)) => self.kept.as_ref().is_some_and(|k| k.0 == id),
                (Some(f), Some(id)) if id == self.pen => f == PICKED_PEN,
                (Some(f), Some(_)) => f == LAST_PEN,
                (None, Some(_)) => false,
                // A pen nobody picked: its own value, or the material's
                // when the person asks for that.
                (Some(f), None) => [PICKED_PEN, LAST_PEN, KEPT, 10].contains(&f),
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
        let wanted = self.automatic(&step.material_id);
        if picked.is_none() && uses != wanted {
            return Some(format!("no pick uses {uses} and not {wanted}"));
        }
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
        numbered_cap: false,
        angle_deg: 60.0,
        offset_mm: 0.4,
        name: "60° blade".into(),
    };
    let b = s.add_tool(&m, blade, Some(45.0)).unwrap();
    let a = s.machines.get(&m).unwrap().tools[0].id.clone();
    let mut add_pen = |name: &str, speed, force| {
        let pen = NewTool::Pen {
            name: name.into(),
            speed,
            force,
        };
        s.add_tool(&m, pen, None).unwrap()
    };
    let pen = add_pen("Gel", PICKED_SPEED, PICKED_PEN);
    let last = add_pen("Fineliner", LAST_SPEED, LAST_PEN);
    s.put_tool_in(&m, &last).unwrap();
    s.put_tool_in(&m, &a).unwrap();
    let preset = s.profiles.plotter(GPGL).unwrap();
    let square = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect width="20" height="20"/></svg>"#;
    import_svg(&mut s, "square", square);
    run(&mut s, "job.set_plotter", json!({ "id": GPGL }));
    run(&mut s, "job.set_material", json!({ "id": "copy-paper" }));
    run(&mut s, "job.send", json!({}));
    let entry = s.cut_log().entries[0].id.clone();
    rate_all(&mut s, &entry, true, "").unwrap();
    let log = cutlog::path(&s.config_dir);
    let cut = (std::fs::read_to_string(&log).unwrap(), a.clone(), entry);
    std::fs::remove_file(&log).unwrap();
    run(
        &mut s,
        "materials.force_ladder",
        json!({ "id": "copy-paper" }),
    );
    run(
        &mut s,
        "steps.remove",
        json!({ "id": 1, "objects": "delete" }),
    );
    run(&mut s, "job.send", json!({}));
    let entry = s.cut_log().entries[0].clone();
    let square = (entry.steps[3].force, Some(CutResult::Worked));
    s.record_ladder(&entry.id, 0, &[square], "").unwrap();
    let ladder = (std::fs::read_to_string(&log).unwrap(), a.clone(), entry.id);
    std::fs::remove_file(log).unwrap();
    let walk = Walk {
        cut,
        ladder,
        rated: Vec::new(),
        s,
        m,
        a,
        b,
        pen,
        preset,
        other_in: false,
        kept: None,
    };
    (d, walk)
}

/// Every sequence of four things, and of three with one of [`SLOW`].
#[test]
fn no_sequence_leaves_a_step_with_the_force_of_another_tool() {
    let with_slow = [&ALL[..], &SLOW].concat();
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let four = (ALL.chunks(3)).map(|firsts| scope.spawn(|| sequences(firsts, &ALL, 4)));
        let mut parts: Vec<_> = four.collect();
        let three = with_slow.chunks(5);
        parts.extend(three.map(|firsts| scope.spawn(|| sequences(firsts, &with_slow, 3))));
        (parts.into_iter())
            .flat_map(|p| p.join().unwrap())
            .collect()
    });
    // One line for each kind of fault.
    let mut kinds: Vec<&String> = Vec::new();
    for line in &wrong {
        let why = |l: &str| l.split_once(": ").map(|x| x.1.to_string());
        if !kinds.iter().any(|k| why(k) == why(line)) {
            kinds.push(line);
        }
    }
    assert!(
        wrong.is_empty(),
        "{} sequences:\n{}",
        wrong.len(),
        kinds
            .iter()
            .take(30)
            .map(|l| l.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// The faults of every sequence of `length` of `actions` that starts with
/// one of `firsts`. With [`SLOW`] ones among them only the sequences that
/// have one, the others are walked without.
fn sequences(firsts: &[Do], actions: &[Do], length: u32) -> Vec<String> {
    let (_d, mut w) = walk();
    let mut wrong = Vec::new();
    let slow = |did: &[Do]| did.iter().any(|a| SLOW.contains(a));
    for &first in firsts {
        for mut n in 0..actions.len().pow(length - 1) {
            let mut did = vec![first];
            for _ in 1..length {
                did.push(actions[n % actions.len()]);
                n /= actions.len();
            }
            if slow(actions) && !slow(&did) {
                continue;
            }
            w.fresh();
            for (i, &what) in did.iter().enumerate() {
                let before = w.step();
                w.apply(what);
                if let Some(why) = w.broke(what, &before).or_else(|| w.wrong()) {
                    wrong.push(format!("{:?}: {why}", &did[..=i]));
                    break;
                }
            }
        }
    }
    wrong
}
