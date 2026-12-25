//! A test cut when the open document has no room for it: whether a test
//! fits ([`TestRoom`], judged per test) and the new project that takes it
//! instead ([`open`]), with the machine, the mat and the material of the
//! design. The design itself is never changed, and nothing is sent.

use flatcraft_core::document::{JobSettings, ObjectId, Step, StepColour, Tool};
use flatcraft_device::PlotterProfile;
use kurbo::{Rect, Vec2};
use serde_json::json;

use crate::job::JobInput;
use crate::machines::MachineId;
use crate::materials::ladder_page;
use crate::session::{CommandError, DocState, Origin, Session};
use crate::troubleshoot::free_spot_for;

/// A test to cut before the design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MatTest {
    /// The peel test: it checks the values the design's step cuts with.
    Peel,
    /// A force ladder for `material` (see `materials.force_ladder`): it
    /// finds the force itself.
    Ladder {
        material: String,
        machine: Option<MachineId>,
        narrow: bool,
    },
}

/// Where a test can go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestRoom {
    /// On a free spot of the open document.
    Here,
    /// The mat is too full, but an empty one has room.
    NewProject,
    /// It does not even fit on the empty mat.
    Nowhere,
}

/// Where a test on a page `page` can go on the mat of `job`, with the
/// boxes `taken` on it. A job without a cutting area gives
/// [`TestRoom::Here`]: the command says what is wrong.
pub fn room_for(
    plotter: &PlotterProfile,
    job: &JobSettings,
    taken: &[Rect],
    page: Vec2,
) -> TestRoom {
    if free_spot_for(plotter, job, taken, page).is_some() {
        TestRoom::Here
    } else if free_spot_for(plotter, job, &[], page).is_some() {
        TestRoom::NewProject
    } else if crate::troubleshoot::cutting_area(plotter, job).is_none() {
        TestRoom::Here
    } else {
        TestRoom::Nowhere
    }
}

/// Where `test` can go from the active document. The refusals that have
/// nothing to do with room (an export machine, another machine than the
/// job's, a full job) are errors, never a [`TestRoom`].
pub fn room(s: &Session, test: &MatTest) -> Result<TestRoom, CommandError> {
    let page = page(s, test)?;
    let input = JobInput::of(s)?;
    Ok(room_for(
        &input.plotter,
        &input.job,
        &input.taken_boxes(),
        page,
    ))
}

fn page(s: &Session, test: &MatTest) -> Result<Vec2, CommandError> {
    match test {
        MatTest::Peel => Ok(crate::patterns::peel_page()),
        MatTest::Ladder {
            material,
            machine,
            narrow,
        } => ladder_page(s, material, machine.as_ref(), *narrow),
    }
}

/// The new project [`open`] made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestProject {
    pub doc_id: u64,
    /// The test's object, selected.
    pub object: ObjectId,
    /// The name of the material it tests.
    pub material: String,
}

/// Opens a new project with `test` in it and makes it the active
/// document. It takes the job of the active document (the plotter, the
/// mat and how the cut is mirrored) with one step for the material of its
/// active step, by id, type and name, so a material that is not on this
/// computer keeps its label. For the peel test that step also has the
/// tool, blade setting, speed, force and passes of the design's; a force
/// ladder is the only step ([`ladder_alone`]). A refusal leaves the open
/// documents and the active one as they were.
pub fn open(s: &mut Session, test: &MatTest) -> Result<TestProject, CommandError> {
    // What the design refuses for another reason than room (a full job)
    // stays refused: the new project would not.
    page(s, test)?;
    let design = &s.doc().document;
    let from = design
        .job
        .step(design.active_step())
        .unwrap_or_else(|| design.job.primary())
        .clone();
    let job = design.job.clone();
    let here = s.step_material(&from);
    let mut new = s.new_doc_state();
    let mut step = new.document.job.primary().clone();
    if *test == MatTest::Peel {
        take_label(&mut step, &from);
        take_values(&mut step, &from);
    } else {
        // A ladder of the design's material is for the blade picked there.
        step.material_id.clone_from(&from.material_id);
        if from.tool == Tool::Blade {
            step.take_tool(&from);
        }
    }
    let mirror = job.mirror;
    new.document.job = JobSettings {
        steps: vec![step],
        ..job
    };
    let MatTest::Ladder { material, .. } = test else {
        let (doc_id, object) = in_project(s, Some(new), |s| {
            add(
                s,
                "tools.test_patterns",
                json!({ "preset": "peel_test", "place": "free_spot" }),
            )
        })?;
        return Ok(TestProject {
            doc_id,
            object,
            material: here.map_or(from.material_name, |m| m.display_name()),
        });
    };
    // Materials can ask for another material than the design's:
    // then neither the label nor the mirror answer is about it.
    let same = here.is_some_and(|m| m.id == *material);
    in_project(s, Some(new), |s| {
        let object = ladder_alone(s, test)?;
        let job = &mut s.doc_mut().document.job;
        if same {
            take_label(job.primary_mut(), &from);
        }
        // A new step cut from the back forgets the answer.
        job.mirror = mirror.filter(|_| same);
        job.mirror_for_plain &= job.mirror.is_some();
        Ok(object)
    })
    .and_then(|made| ladder_project(s, made, material))
}

/// The force ladder `test` as a project of its own, with no design it is
/// for (Home): the untouched document that is open takes it, or a new one,
/// on the plotter of the ladder's machine. A refusal leaves everything as
/// it was.
pub fn open_from_home(s: &mut Session, test: &MatTest) -> Result<TestProject, CommandError> {
    let MatTest::Ladder {
        material, machine, ..
    } = test
    else {
        return Err(CommandError::InvalidParams(
            "only a force ladder starts a project from Home".into(),
        ));
    };
    let new = (!s.doc().is_pristine()).then(|| s.new_doc_state());
    in_project(s, new, |s| {
        let now = &s.doc().document.job.plotter_id;
        let plotter = machine
            .as_ref()
            .and_then(|id| s.machines.get(id))
            .map(|m| m.profile_id.clone())
            .filter(|p| flatcraft_device::imitated_or_self(now) != p);
        if let Some(p) = plotter {
            s.execute("job.set_plotter", json!({ "id": p }), Origin::User)?;
        }
        ladder_alone(s, test)
    })
    .and_then(|made| ladder_project(s, made, material))
}

fn ladder_project(
    s: &Session,
    (doc_id, object): (u64, ObjectId),
    material: &str,
) -> Result<TestProject, CommandError> {
    Ok(TestProject {
        doc_id,
        object,
        material: crate::commands::profiles::material_label(s, material)?.name,
    })
}

/// Adds the force ladder `test` to the active document, which is empty,
/// and takes the empty steps away: the ladder's step is the only one, and
/// the active one. Undo has nothing to take back, or it would bring the
/// empty step back; closing the project does that.
fn ladder_alone(s: &mut Session, test: &MatTest) -> Result<ObjectId, CommandError> {
    let MatTest::Ladder {
        material,
        machine,
        narrow,
    } = test
    else {
        return Err(CommandError::InvalidParams("not a force ladder".into()));
    };
    let object = add(
        s,
        "materials.force_ladder",
        json!({ "id": material, "machine": machine, "narrow": narrow }),
    )?;
    let st = s.doc_mut();
    let mut doc = st.document.clone();
    let step = doc
        .get(object)
        .map(|o| o.step)
        .ok_or_else(|| CommandError::Failed("the test was not added".into()))?;
    doc.job.steps.retain(|x| x.id == step);
    doc.job.primary_mut().colour = StepColour::default();
    doc.step_view.active = step;
    st.set_document(doc);
    st.undo = Default::default();
    Ok(object)
}

/// Writes the material of `from` into `step`, as `from` names it.
fn take_label(step: &mut Step, from: &Step) {
    step.material_id.clone_from(&from.material_id);
    step.material_type.clone_from(&from.material_type);
    step.material_name.clone_from(&from.material_name);
}

/// The values the design's step cuts with.
fn take_values(step: &mut Step, from: &Step) {
    step.take_tool(from);
    step.blade_setting = from.blade_setting;
    step.speed = from.speed;
    step.force = from.force;
    step.passes = from.passes;
    step.values_for.clone_from(&from.values_for);
}

/// Runs `command`, which adds the test, in the active document.
fn add(
    s: &mut Session,
    command: &str,
    params: serde_json::Value,
) -> Result<ObjectId, CommandError> {
    s.execute(command, params, Origin::User).and_then(|v| {
        v["id"]
            .as_u64()
            .map(ObjectId)
            .ok_or_else(|| CommandError::Failed("the test was not added".into()))
    })
}

/// Runs `fill` in the project `new`, opened for it, or without one in the
/// active document, which nobody has touched. When it fails, `new` is gone
/// again and the document that was active still is, as it was.
fn in_project(
    s: &mut Session,
    new: Option<DocState>,
    fill: impl FnOnce(&mut Session) -> Result<ObjectId, CommandError>,
) -> Result<(u64, ObjectId), CommandError> {
    let active = s.active;
    let untouched = new.is_none().then(|| s.doc().document.clone());
    if let Some(new) = new {
        s.docs.push(new);
        s.active = s.docs.len() - 1;
    }
    let doc_id = s.doc().id();
    let filled = fill(s);
    if filled.is_err() {
        if let Some(document) = untouched {
            let st = s.doc_mut();
            st.set_document(document);
            st.selection.clear();
            st.undo = Default::default();
            st.dirty = false;
        } else {
            s.docs.retain(|d| d.id() != doc_id);
            s.active = active;
        }
    }
    filled.map(|object| (doc_id, object))
}
