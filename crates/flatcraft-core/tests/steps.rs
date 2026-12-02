//! Steps in the job settings.

use flatcraft_core::document::{Document, JobSettings, Step, StepId, Tool};
use flatcraft_core::project::{self, ProjectError};

fn doc() -> Document {
    Document::new(JobSettings::single("cameo2", "cardstock", "a4"))
}

#[test]
fn a_new_document_has_one_blade_step_named_step_1() {
    let doc = doc();
    assert_eq!(doc.job.steps.len(), 1);
    let step = doc.job.primary();
    assert_eq!(step.tool, Tool::Blade);
    assert_eq!(step.name, "Step 1");
    assert!(step.mat_stays_loaded);
    assert_eq!(doc.job.step(step.id), Some(step));
    assert_eq!(doc.job.step(StepId(99)), None);
}

#[test]
fn steps_round_trip_through_project_json() {
    let mut doc = doc();
    doc.job.primary_mut().speed = Some(4);
    let mut pen = Step::new(StepId(2), "Draw", "copy-paper");
    pen.tool = Tool::Pen;
    pen.note = "Put the pen in the holder".into();
    pen.mat_stays_loaded = false;
    doc.job.steps.push(pen);

    let archive = project::to_archive(&doc, None).unwrap();
    let (back, _) = project::load_report_bytes(&archive.to_bytes().unwrap()).unwrap();
    assert_eq!(back.job, doc.job);
    assert_eq!(back.job.steps[1].tool, Tool::Pen);
}

#[test]
fn a_project_without_steps_is_refused() {
    let mut archive = project::to_archive(&doc(), None).unwrap();
    archive.project["job"]["steps"] = serde_json::json!([]);
    let e = project::load_report_bytes(&archive.to_bytes().unwrap()).unwrap_err();
    assert!(matches!(e, ProjectError::NoSteps), "{e:?}");
    assert!(e.to_string().contains("steps"), "{e}");
}
