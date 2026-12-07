//! The start check of a step: what the person does by hand, what
//! FlatCraft changes on its own, and its lines.

use flatcraft_core::document::{CutStrategy, Tool};

use super::state::{Change, ChangeKind, Check, CheckReason, FrozenJob, Setup, ToolLine};

/// The mat line of a step whose step before keeps the mat loaded. It is
/// said only along with another hand action: alone it asks nothing.
pub const LEAVE_MAT: &str = "Leave the mat in the machine.";

/// What a machine holds after step `i` of `job` ran.
pub fn setup_after(job: &FrozenJob, i: usize) -> Setup {
    let s = &job.steps[i];
    Setup {
        tool: Some(s.tool.tool()),
        blade: s.tool.setting().map(str::to_string),
        material_id: Some(s.step.material_id.clone()),
        material: Some(s.material.clone()),
        mat_id: Some(job.mat_id.clone()),
        mat: Some(job.mat.clone()),
        speed: Some(s.speed),
        force: Some(s.force),
        passes: Some(s.passes),
        strategy: Some(s.step.strategy),
    }
}

/// The step a list of hand actions is worked out for.
pub(crate) struct Next<'a> {
    pub note: &'a str,
    pub tool: &'a ToolLine,
    pub material_id: &'a str,
    /// The material's name.
    pub material: &'a str,
    /// The mat's name.
    pub mat: &'a str,
    /// Whether the step before keeps the mat loaded; `None` for the first
    /// step.
    pub mat_kept: Option<bool>,
}

/// The hand actions of `next` after `before`, in order: the note as
/// written, the tool swap, the blade cap, the material and the mat. Only
/// those that apply; nothing is said about what `before` does not know.
pub(crate) fn actions(before: &Setup, next: &Next<'_>) -> Vec<String> {
    let mut out = Vec::new();
    let note = next.note.trim();
    if !note.is_empty() {
        out.push(note.to_string());
    }
    let tool = next.tool.tool();
    let tool_changed = before.tool.is_some_and(|t| t != tool);
    if tool_changed {
        out.push(match next.tool {
            ToolLine::Blade { setting: Some(n) } => {
                format!("Take out the pen and put in the blade (set to {n}).")
            }
            ToolLine::Blade { setting: None } => {
                "Take out the pen and put in the blade.".to_string()
            }
            ToolLine::Pen => "Take out the blade and put in the pen.".to_string(),
        });
    }
    if !tool_changed
        && tool == Tool::Blade
        && let (Some(a), Some(b)) = (before.blade.as_deref(), next.tool.setting())
        && a != b
    {
        out.push(format!("Turn the blade cap from {a} to {b}."));
    }
    if let Some(a) = &before.material_id
        && a != next.material_id
    {
        if next.mat_kept == Some(true) {
            out.push(format!("The sheet is now {}.", next.material));
        } else {
            let a = before.material.as_deref().unwrap_or(a);
            out.push(format!("Load {} instead of {a}.", next.material));
        }
    }
    match next.mat_kept {
        Some(true) if !out.is_empty() => out.push(LEAVE_MAT.to_string()),
        Some(false) => out.push(format!(
            "Unload the mat, then load it again with {}.",
            next.mat
        )),
        _ => {}
    }
    out
}

/// What the person does by hand before step `i` of `job`, with `before`
/// what the machine holds then ([`actions`]).
pub fn hand_actions(before: &Setup, job: &FrozenJob, i: usize) -> Vec<String> {
    let step = &job.steps[i];
    actions(
        before,
        &Next {
            note: &step.step.note,
            tool: &step.tool,
            material_id: &step.step.material_id,
            material: &step.material,
            mat: &job.mat,
            mat_kept: (i > 0).then(|| job.steps[i - 1].step.mat_stays_loaded),
        },
    )
}

/// What FlatCraft changes on its own from `before` to step `i` of `job`:
/// force, speed, passes and strategy, in that order, only those that
/// differ and that `before` knows.
pub fn machine_changes(before: &Setup, job: &FrozenJob, i: usize) -> Vec<Change> {
    let step = &job.steps[i];
    let mut out = Vec::new();
    let mut put = |what, from: Option<String>, to: String| {
        if let Some(from) = from
            && from != to
        {
            out.push(Change { what, from, to });
        }
    };
    put(
        ChangeKind::Force,
        before.force.map(|v| v.to_string()),
        step.force.to_string(),
    );
    put(
        ChangeKind::Speed,
        before.speed.map(|v| v.to_string()),
        step.speed.to_string(),
    );
    put(
        ChangeKind::Passes,
        before.passes.map(|v| v.to_string()),
        step.passes.to_string(),
    );
    put(
        ChangeKind::Strategy,
        before.strategy.map(strategy),
        strategy(step.step.strategy),
    );
    out
}

fn strategy(s: CutStrategy) -> String {
    crate::troubleshoot::strategy_name(s).to_string()
}

/// True when step `i` (after the first) of `job` starts by itself after
/// the step before: its pause is off and it asks nothing of the person.
pub fn starts_by_itself(job: &FrozenJob, i: usize) -> bool {
    i > 0
        && !job.steps[i].step.pause_before
        && hand_actions(&setup_after(job, i - 1), job, i).is_empty()
}

/// "{name} is hidden in the window, but it is still cut."
pub fn hidden_line(name: &str) -> String {
    format!("{name} is hidden in the window, but it is still cut.")
}

/// "{name} has nothing to cut, so it is left out."
pub fn left_out_line(name: &str) -> String {
    format!("{name} has nothing to cut, so it is left out.")
}

/// The check before step `i` of `job` on the machine `machine` (its name),
/// with `before` what the machine held before the job (for step 0).
pub fn build(
    reason: CheckReason,
    job: &FrozenJob,
    machine: &str,
    connected: bool,
    i: usize,
    before: &Setup,
) -> Check {
    let step = &job.steps[i];
    let before = if i == 0 {
        before.clone()
    } else {
        setup_after(job, i - 1)
    };
    // The start check names every hidden step and every step left out;
    // a later check its own step when it is hidden.
    let info = if i == 0 {
        job.steps
            .iter()
            .filter(|s| s.hidden)
            .map(|s| hidden_line(&s.step.name))
            .chain(job.left_out.iter().map(|n| left_out_line(n)))
            .collect()
    } else if step.hidden {
        vec![hidden_line(&step.step.name)]
    } else {
        Vec::new()
    };
    Check {
        reason,
        job: job.name.clone(),
        machine: machine.to_string(),
        model: job.profile.model.clone(),
        connected,
        test_machine: job.profile.transport == flatcraft_device::TransportSpec::Test,
        step_index: i,
        step_count: job.steps.len(),
        step_name: step.step.name.clone(),
        mat: job.mat.clone(),
        mat_stays_loaded: i > 0 && job.steps[i - 1].step.mat_stays_loaded,
        material: step.material.clone(),
        speed: step.speed,
        force: step.force,
        passes: step.passes,
        tool: step.tool.clone(),
        hand_actions: hand_actions(&before, job, i),
        machine_changes: machine_changes(&before, job, i),
        note: step.step.note.clone(),
        hidden: step.hidden,
        info,
    }
}
