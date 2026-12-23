//! What differs from the last good cut: a step as it would cut now against
//! the last good cut of its material on the same machine and of the same
//! cut intent ([`CutLog::last_good_here`]), the line that says so and the
//! `steps.apply` params that put the good values back. Pure functions:
//! nothing here reads a file or the clock.
//!
//! HPGL (ruling X2): an HPGL job never sends force, and sends a speed only
//! as its preset's `VS`. When the step now or the good cut is HPGL, force
//! is never compared, speed only as two sent `VS` values, and the params
//! never put force or speed back.

use flatcraft_core::document::Tool;
use flatcraft_materials::facts::CutIntent;
use serde_json::{Value, json};

use crate::cutlog::{CutEntry, CutLanguage, CutLog};
use crate::jobs::state::FrozenStep;
use crate::machines::MachineId;

/// One step as it would cut now.
#[derive(Debug, Clone, PartialEq)]
pub struct StepNow {
    pub step_id: u32,
    pub name: String,
    pub material_id: String,
    pub speed: u8,
    pub force: u8,
    pub passes: u32,
    pub blade: Option<String>,
    pub blade_depth: Option<u8>,
    /// Kiss or Through, when the step's material says.
    pub cut_intent: Option<CutIntent>,
    /// The plotter language of the job's preset (ruling X2).
    pub language: CutLanguage,
    /// The VS the preset would send now; `None` for GPGL and for an HPGL
    /// preset without `speed`.
    pub hpgl_speed: Option<u16>,
}

impl StepNow {
    /// `None` for a pen step and for a force ladder run. A frozen step
    /// does not know its job's preset: `language` is GPGL and
    /// `hpgl_speed` `None`, and the caller sets both from the job's
    /// profile.
    pub fn from_frozen(s: &FrozenStep) -> Option<Self> {
        if s.step.tool == Tool::Pen || s.ladder.is_some() {
            return None;
        }
        Some(Self {
            step_id: s.step.id.0,
            name: s.step.name.clone(),
            material_id: s.step.material_id.clone(),
            speed: s.speed,
            force: s.force,
            passes: s.passes,
            blade: s.blade.clone(),
            blade_depth: s.blade_depth,
            cut_intent: s.cut_intent,
            language: CutLanguage::Gpgl,
            hpgl_speed: None,
        })
    }
}

/// What differs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What {
    Force,
    Speed,
    Passes,
    Blade,
    BladeDepth,
}

impl What {
    /// The word of the line, lower case.
    fn word(self) -> &'static str {
        match self {
            What::Force => "force",
            What::Speed => "speed",
            What::Passes => "passes",
            What::Blade => "blade",
            What::BladeDepth => "blade depth",
        }
    }
}

/// One value now and in the last good cut, as the line shows them.
#[derive(Debug, Clone, PartialEq)]
pub struct Difference {
    pub what: What,
    pub now: String,
    pub good: String,
}

/// A step that differs from its last good cut.
#[derive(Debug, Clone, PartialEq)]
pub struct StepRecall {
    pub step_id: u32,
    pub name: String,
    pub good: Box<CutEntry>,
    /// In the order Force, Speed, Passes, Blade, BladeDepth; never empty.
    pub differences: Vec<Difference>,
    /// The plotter language of the step now (ruling X2): with the good
    /// cut's, it tells whether force and speed may be put back.
    pub language: CutLanguage,
}

impl StepRecall {
    /// The step now or the good cut is HPGL: force and speed are never
    /// put back.
    pub fn hpgl(&self) -> bool {
        self.language == CutLanguage::Hpgl || self.good.language == CutLanguage::Hpgl
    }

    fn differs(&self, what: What) -> bool {
        self.differences.iter().any(|d| d.what == what)
    }
}

/// The differences of `now` from the good cut `good`, in line order.
fn differences(
    now: &StepNow,
    good: &CutEntry,
    blade_name: &dyn Fn(&str) -> String,
) -> Vec<Difference> {
    let mut out = Vec::new();
    // The values differ when their texts do, but two blades by their ids.
    let mut push = |what: What, now: String, good: String| {
        if what == What::Blade || now != good {
            out.push(Difference { what, now, good });
        }
    };
    let hpgl = now.language == CutLanguage::Hpgl || good.language == CutLanguage::Hpgl;
    if hpgl {
        // Force was never sent; speed only as the preset's VS.
        if let (Some(n), Some(g)) = (now.hpgl_speed, good.hpgl_speed) {
            push(What::Speed, n.to_string(), g.to_string());
        }
    } else {
        push(What::Force, now.force.to_string(), good.force.to_string());
        push(What::Speed, now.speed.to_string(), good.speed.to_string());
    }
    push(
        What::Passes,
        now.passes.to_string(),
        good.passes.to_string(),
    );
    if let (Some(n), Some(g)) = (&now.blade, &good.blade)
        && n != g
    {
        push(What::Blade, blade_name(n), blade_name(g));
    }
    if let (Some(n), Some(g)) = (now.blade_depth, good.blade_depth) {
        push(What::BladeDepth, n.to_string(), g.to_string());
    }
    out
}

/// The steps of `steps` that differ from their material's last good cut on
/// `machine` with the preset `plotter_id` ([`CutLog::last_good_here`]: the
/// same cut intent when both sides have one). A step with no such cut, or
/// with nothing different, gives nothing. `blade_name` turns a blade id
/// into its name.
pub fn recall(
    log: &CutLog,
    plotter_id: &str,
    machine: &MachineId,
    steps: &[StepNow],
    blade_name: &dyn Fn(&str) -> String,
) -> Vec<StepRecall> {
    steps
        .iter()
        .filter_map(|s| {
            let good = log.last_good_here(&s.material_id, plotter_id, machine, s.cut_intent)?;
            let differences = differences(s, good, blade_name);
            (!differences.is_empty()).then(|| StepRecall {
                step_id: s.step_id,
                name: s.name.clone(),
                good: Box::new(good.clone()),
                differences,
                language: s.language,
            })
        })
        .collect()
}

/// True when the blade differs in any recall: force and depth of one blade
/// do not carry over to another.
pub fn blade_differs(recalls: &[StepRecall]) -> bool {
    recalls.iter().any(|r| r.differs(What::Blade))
}

/// The `steps.apply` params that put the good values back: speed, force,
/// passes, and `blade_setting` when the blade depth differs. `None`
/// whenever the blade differs in any recall: force and depth of one blade
/// do not carry over to another. For an HPGL step (now or then) force and
/// speed are never put back, and the step is left out when neither its
/// passes nor its depth differ. `None` when no step is left.
pub fn use_params(recalls: &[StepRecall]) -> Option<Value> {
    if blade_differs(recalls) {
        return None;
    }
    let steps: Vec<Value> = recalls
        .iter()
        .filter_map(|r| {
            let depth = r.differs(What::BladeDepth);
            let mut item = json!({ "id": r.step_id });
            if r.hpgl() {
                if !depth && !r.differs(What::Passes) {
                    return None;
                }
            } else {
                item["speed"] = json!(r.good.speed);
                item["force"] = json!(r.good.force);
            }
            item["passes"] = json!(r.good.passes);
            if depth && let Some(d) = r.good.blade_depth {
                item["blade_setting"] = json!(d);
            }
            Some(item)
        })
        .collect();
    (!steps.is_empty()).then(|| json!({ "steps": steps }))
}

/// The text of one step: "Force 18 (last good: 14), speed 5 (last good:
/// 3)"; with `several` the step name goes first: "Cut: Force 18 (last
/// good: 14)".
pub fn line(r: &StepRecall, several: bool) -> String {
    let parts: Vec<String> = r
        .differences
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let word = d.what.word();
            let word = if i == 0 {
                let mut c = word.chars();
                c.next()
                    .map(|f| f.to_uppercase().chain(c).collect())
                    .unwrap_or_default()
            } else {
                word.to_string()
            };
            format!("{word} {} (last good: {})", d.now, d.good)
        })
        .collect();
    let text = parts.join(", ");
    if several {
        format!("{}: {text}", r.name)
    } else {
        text
    }
}
