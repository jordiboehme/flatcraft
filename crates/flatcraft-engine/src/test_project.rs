//! A test cut when the open document has no room for it: whether a test
//! fits ([`TestRoom`], judged per test) and the new project that takes it
//! instead ([`open`]), with the machine, the mat and the material of the
//! design. The design itself is never changed, and nothing is sent.

use flatcraft_core::document::{JobSettings, ObjectId, Step};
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
/// tool, blade setting, speed, force and passes of the design's. A refusal
/// leaves the open documents and the active one as they were.
pub fn open(s: &mut Session, test: &MatTest) -> Result<TestProject, CommandError> {
    // What the design refuses for another reason than room (a full job)
    // stays refused: the new project would not.
    page(s, test)?;
    let design = &s.doc().document;
    let from = design
        .job
        .step(design.active_step())
        .unwrap_or_else(|| design.job.primary());
    let here = s.step_material(from);
    let mut new = s.new_doc_state();
    let mut step = new.document.job.primary().clone();
    step.material_id = from.material_id.clone();
    step.material_type = from.material_type.clone();
    step.material_name = from.material_name.clone();
    let (command, params, material) = match test {
        MatTest::Peel => {
            take_values(&mut step, from);
            (
                "tools.test_patterns",
                json!({ "preset": "peel_test", "place": "free_spot" }),
                here.map_or_else(|| from.material_name.clone(), |m| m.display_name()),
            )
        }
        MatTest::Ladder {
            material,
            machine,
            narrow,
        } => {
            let label = crate::commands::profiles::material_label(s, material)?;
            // The Materials window can ask for another material than the
            // design's.
            if here.is_none_or(|m| m.id != label.id) {
                crate::commands::profiles::put_label(&mut step, &label);
            }
            (
                "materials.force_ladder",
                json!({ "id": material, "machine": machine, "narrow": narrow }),
                label.name,
            )
        }
    };
    new.document.job = JobSettings {
        steps: vec![step],
        ..design.job.clone()
    };
    let doc_id = new.id();
    let object = add_to(s, new, command, params)?;
    Ok(TestProject {
        doc_id,
        object,
        material,
    })
}

/// The values the design's step cuts with.
fn take_values(step: &mut Step, from: &Step) {
    step.tool = from.tool;
    step.blade_setting = from.blade_setting;
    step.speed = from.speed;
    step.force = from.force;
    step.passes = from.passes;
}

/// Opens `new` and runs `command`, which adds the test, in it. When that
/// fails, `new` is gone again and the document that was active still is.
fn add_to(
    s: &mut Session,
    new: DocState,
    command: &str,
    params: serde_json::Value,
) -> Result<ObjectId, CommandError> {
    let (active, doc_id) = (s.active, new.id());
    s.docs.push(new);
    s.active = s.docs.len() - 1;
    let added = s.execute(command, params, Origin::User).and_then(|v| {
        v["id"]
            .as_u64()
            .map(ObjectId)
            .ok_or_else(|| CommandError::Failed("the test was not added".into()))
    });
    if added.is_err() {
        s.docs.retain(|d| d.id() != doc_id);
        s.active = active;
    }
    added
}
