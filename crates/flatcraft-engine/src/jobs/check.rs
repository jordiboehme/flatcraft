//! The start check of a knife step: its lines and what changed.

use flatcraft_core::document::Tool;

use super::state::{Check, CheckReason, FrozenJob, Setup, ToolLine};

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
    }
}

/// The sentences of what changes from `before` to step `i` of `job`: tool,
/// blade setting, material and mat, in that order. Nothing is said about
/// what `before` does not know.
pub fn changes(before: &Setup, job: &FrozenJob, i: usize) -> Vec<String> {
    let step = &job.steps[i];
    let mut out = Vec::new();
    let tool = step.tool.tool();
    let tool_changed = before.tool.is_some_and(|t| t != tool);
    if tool_changed {
        out.push(match &step.tool {
            ToolLine::Blade { setting: Some(n) } => {
                format!("The pen comes out, the blade goes in (set to {n}).")
            }
            ToolLine::Blade { setting: None } => "The pen comes out, the blade goes in.".into(),
            ToolLine::Pen => "The blade comes out, the pen goes in.".into(),
        });
    }
    if !tool_changed
        && tool == Tool::Blade
        && let (Some(a), Some(b)) = (before.blade.as_deref(), step.tool.setting())
        && a != b
    {
        out.push(format!("The blade setting changes from {a} to {b}."));
    }
    if let Some(a) = &before.material_id
        && *a != step.step.material_id
    {
        let a = before.material.as_deref().unwrap_or(a);
        out.push(format!(
            "The material changes from {a} to {}.",
            step.material
        ));
    }
    if let Some(a) = &before.mat_id
        && *a != job.mat_id
    {
        let a = before.mat.as_deref().unwrap_or(a);
        out.push(format!("The mat changes from {a} to {}.", job.mat));
    }
    out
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
    let changes = if i == 0 {
        changes(before, job, 0)
    } else {
        changes(&setup_after(job, i - 1), job, i)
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
        changes,
        note: step.step.note.clone(),
    }
}
