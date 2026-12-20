//! Steps in the job settings.

use flatcraft_core::document::{
    Document, JobSettings, Projection, Source, Step, StepColour, StepId, Tool,
};
use flatcraft_core::project::{self, ProjectError};

fn doc() -> Document {
    Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"))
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

fn svg() -> Source {
    Source::Svg {
        name: "a.svg".into(),
        bytes: b"<svg/>".to_vec().into(),
    }
}

#[test]
fn new_step_copies_the_active_steps_settings() {
    let mut job = JobSettings::single("cameo2", "adhesive-vinyl-permanent", "a4");
    job.primary_mut().force = Some(12);
    job.primary_mut().blade_setting = Some(3);
    job.primary_mut().note = "keep".into();
    let step = job.new_step(StepId(1));
    assert_eq!(step.id, StepId(2));
    assert_eq!(step.name, "Step 2");
    assert_eq!(step.material_id, "adhesive-vinyl-permanent");
    assert_eq!(step.force, Some(12));
    assert_eq!(step.blade_setting, Some(3));
    assert_eq!(step.tool, Tool::Blade);
    assert_eq!(step.note, "");
    assert!(step.pause_before);
    assert!(step.mat_stays_loaded);
    assert_eq!(step.colour, StepColour(1));
}

#[test]
fn a_step_starts_without_a_material_colour_and_a_new_step_does_not_take_one() {
    let mut job = JobSettings::single("cameo2", "adhesive-vinyl-permanent", "a4");
    assert_eq!(job.primary().material_colour, None);
    assert_eq!(Step::new(StepId(2), "Two", "x").material_colour, None);
    // The sheet of the next step is often another one: the colour is
    // picked for each step.
    job.primary_mut().material_colour = Some([0xF4, 0xC4, 0x30]);
    assert_eq!(job.new_step(StepId(1)).material_colour, None);
}

#[test]
fn next_colour_skips_used_colours() {
    let mut job = JobSettings::single("cameo2", "adhesive-vinyl-permanent", "a4");
    for (id, colour) in [(2, 1), (3, 3)] {
        let mut s = Step::new(StepId(id), format!("Step {id}"), "adhesive-vinyl-permanent");
        s.colour = StepColour(colour);
        job.steps.push(s);
    }
    assert_eq!(job.next_colour(), StepColour(2));
    assert_eq!(job.index_of(StepId(3)), Some(2));
    assert_eq!(job.index_of(StepId(9)), None);
}

#[test]
fn step_names_fill_the_smallest_gap() {
    let mut job = JobSettings::single("cameo2", "adhesive-vinyl-permanent", "a4");
    job.steps
        .push(Step::new(StepId(2), "Step 3", "adhesive-vinyl-permanent"));
    assert_eq!(job.new_step(StepId(1)).name, "Step 2");
    assert_eq!(job.new_step(StepId(1)).id, StepId(3));
}

#[test]
fn one_step_projects_write_no_new_keys() {
    let mut doc = doc();
    doc.add("a".into(), svg(), Vec::new());
    let json = project::to_value(&doc).unwrap().to_string();
    for key in [
        "\"step\"",
        "\"colour\"",
        "\"pause_before\"",
        "\"blade_setting\"",
        "\"projection\"",
        "\"step_view\"",
    ] {
        assert!(!json.contains(key), "{key} in {json}");
    }
}

#[test]
fn steps_and_projections_round_trip() {
    let mut doc = doc();
    let mut pen = Step::new(StepId(2), "Draw", "copy-paper");
    pen.tool = Tool::Pen;
    pen.pause_before = false;
    pen.blade_setting = Some(6);
    pen.colour = StepColour(4);
    doc.job.steps.push(pen);
    let a = doc.add("a".into(), svg(), Vec::new());
    let b = doc.add("b".into(), svg(), Vec::new());
    doc.get_mut(b).unwrap().step = StepId(2);
    doc.get_mut(b).unwrap().projection = Some(Projection { source: a });
    doc.step_view.active = StepId(2);
    doc.step_view.hidden.insert(StepId(1));

    let archive = project::to_archive(&doc, None).unwrap();
    let (back, _) = project::load_report_bytes(&archive.to_bytes().unwrap()).unwrap();
    assert_eq!(back.job, doc.job);
    assert_eq!(back.step_view, doc.step_view);
    assert_eq!(back.get(a).unwrap().step, StepId(1));
    assert_eq!(back.get(a).unwrap().projection, None);
    assert_eq!(back.get(b).unwrap().step, StepId(2));
    assert_eq!(
        back.get(b).unwrap().projection,
        Some(Projection { source: a })
    );
    assert_eq!(back.active_step(), StepId(2));
}

#[test]
fn an_unknown_active_step_falls_back_to_the_first_step() {
    let mut doc = doc();
    doc.step_view.active = StepId(42);
    assert_eq!(doc.active_step(), doc.first_step());
}

#[test]
fn new_objects_go_into_the_active_step() {
    let mut doc = doc();
    let mut two = Step::new(StepId(2), "Step 2", "cardstock-light");
    two.colour = StepColour(1);
    doc.job.steps.push(two);
    doc.step_view.active = StepId(2);
    let a = doc.add("a".into(), svg(), Vec::new());
    assert_eq!(doc.get(a).unwrap().step, StepId(2));
}

#[test]
fn a_first_step_whose_id_is_not_1_holds_the_objects_of_the_file() {
    let mut doc = doc();
    doc.job.steps[0].id = StepId(5);
    doc.step_view.active = StepId(5);
    let a = doc.add("a".into(), svg(), Vec::new());
    assert_eq!(doc.get(a).unwrap().step, StepId(5));
    let archive = project::to_archive(&doc, None).unwrap();
    // The first step is not written, on the object nor as the view.
    assert!(archive.project["objects"][0].get("step").is_none());
    assert!(archive.project.get("step_view").is_none());
    let (back, _) = project::load_report_bytes(&archive.to_bytes().unwrap()).unwrap();
    assert_eq!(back.get(a).unwrap().step, StepId(5));
    assert_eq!(back.active_step(), StepId(5));
}
