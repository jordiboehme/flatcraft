//! A project of one step that draws with a pen: all is as for the pen step
//! of a project with several.

use crate::common;

use common::{dirs, import_svg, run, session};
use flatcraft_core::document::{StepId, Tool};
use flatcraft_engine::jobs::freeze;
use flatcraft_engine::session::Session;
use serde_json::{Value, json};

const GPGL: &str = "file-output-gpgl-cameo2";
/// Two squares that lie over each other: a cut joins them into one outline,
/// a pen draws both.
const TWO: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="40mm" viewBox="0 0 40 40"><rect width="20" height="20" fill="#000"/><rect x="10" y="10" width="20" height="20" fill="#000"/></svg>"##;

fn design(s: &mut Session) -> u64 {
    let id = import_svg(s, "two", TWO);
    run(s, "job.set_plotter", json!({ "id": GPGL }));
    run(s, "job.set_weeding", json!({ "box": true }));
    id
}

fn frozen(s: &Session) -> flatcraft_engine::jobs::FrozenJob {
    let m = s.machines.for_profile(GPGL).unwrap();
    freeze(s, s.doc().id(), m, None, None).unwrap()
}

fn exported(s: &mut Session, dir: &std::path::Path, name: &str) -> String {
    let path = dir.join(name);
    let all = json!({ "path": path, "format": "svg", "scope": "all" });
    run(s, "document.export", all);
    std::fs::read_to_string(path).unwrap()
}

#[test]
fn one_pen_step_draws_as_one_of_several() {
    let d = dirs();
    let out = tempfile::tempdir().unwrap();
    // One step, turned into a pen step.
    let mut one = session(&d);
    design(&mut one);
    let undo = |s: &mut Session| run(s, "steps.list", json!({}))["steps"][0]["tool"].clone();
    run(&mut one, "steps.set", json!({ "id": 1, "tool": "pen" }));
    assert_eq!(undo(&mut one), json!("pen"));
    // The same with an empty step after it.
    let mut two = session(&d);
    design(&mut two);
    run(&mut two, "steps.set", json!({ "id": 1, "tool": "pen" }));
    run(
        &mut two,
        "steps.add",
        json!({ "tool": "blade", "after": 1 }),
    );

    let (a, b) = (frozen(&one), frozen(&two));
    assert_eq!((a.steps.len(), b.steps.len()), (1, 1));
    let (a, b) = (&a.steps[0], &b.steps[0]);
    assert_eq!(a.tool.tool(), Tool::Pen);
    assert_eq!((a.speed, a.force, a.passes), (b.speed, b.force, b.passes));
    assert_eq!((a.offset_mm, &a.blade, a.blade_depth), (None, &None, None));
    assert_eq!(a.summary.cut_mm, b.summary.cut_mm);
    assert_eq!(a.bounds, b.bounds);
    let text = |p: &flatcraft_engine::jobs::Payload| format!("{p:?}");
    assert_eq!(text(&a.payload), text(&b.payload));

    let preview = |s: &mut Session| -> Value {
        let mut v = run(s, "job.preview", json!({ "step": 1 }));
        v.as_object_mut().unwrap().remove("png_path");
        v
    };
    assert_eq!(preview(&mut one)["cut_mm"], preview(&mut two)["cut_mm"]);
    // The file for another app has both squares too.
    let x = exported(&mut one, out.path(), "one.svg");
    let y = exported(&mut two, out.path(), "two.svg");
    assert_eq!(x, y);
    assert_eq!(StepId(1), one.doc().document.job.primary().id);
}

/// One undo step, and back to the blade.
#[test]
fn an_agent_turns_the_only_step_into_a_pen_step_and_back() {
    let d = dirs();
    let mut s = session(&d);
    design(&mut s);
    let set = |s: &mut Session, tool: &str| {
        let what = json!({ "id": 1, "tool": tool });
        s.execute("steps.set", what, flatcraft_engine::session::Origin::Agent)
            .unwrap()
    };
    assert_eq!(set(&mut s, "pen")["tool"], "pen");
    assert_eq!(s.doc().document.job.primary().tool, Tool::Pen);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.job.primary().tool, Tool::Blade);
    set(&mut s, "pen");
    assert_eq!(set(&mut s, "blade")["tool"], "blade");
}
