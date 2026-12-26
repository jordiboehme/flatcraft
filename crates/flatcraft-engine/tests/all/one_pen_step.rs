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

fn exported(s: &mut Session, dir: &std::path::Path, format: &str) -> Vec<u8> {
    let path = dir.join(format!("two.{format}"));
    let all = json!({ "path": path, "format": format, "scope": "all" });
    run(s, "document.export", all);
    std::fs::read(path).unwrap()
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
    // The files for other apps have both squares too, not the one outline
    // of a blade.
    let mut cut = session(&d);
    design(&mut cut);
    for format in ["svg", "dxf", "pdf"] {
        let x = exported(&mut one, out.path(), format);
        assert!(x == exported(&mut two, out.path(), format), "{format}");
        assert!(x != exported(&mut cut, out.path(), format), "{format}");
    }
    assert_eq!(StepId(1), one.doc().document.job.primary().id);
}

/// One undo step, and back to the blade with the values of before.
#[test]
fn an_agent_turns_the_only_step_into_a_pen_step_and_back() {
    let d = dirs();
    let mut s = session(&d);
    design(&mut s);
    run(
        &mut s,
        "job.set_material",
        json!({ "id": "cardstock-light" }),
    );
    let set = |s: &mut Session, tool: &str| {
        let what = json!({ "id": 1, "tool": tool });
        s.execute("steps.set", what, flatcraft_engine::session::Origin::Agent)
            .unwrap()
    };
    let cuts_with = |s: &Session| {
        let step = &frozen(s).steps[0];
        (step.speed, step.force, step.passes, step.blade_depth)
    };
    let before = cuts_with(&s);
    assert_ne!((before.0, before.1), (5, 10), "not those of a pen");
    assert_eq!(set(&mut s, "pen")["tool"], "pen");
    assert_eq!(s.doc().document.job.primary().tool, Tool::Pen);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(s.doc().document.job.primary().tool, Tool::Blade);
    set(&mut s, "pen");
    assert_eq!(set(&mut s, "blade")["tool"], "blade");
    assert_eq!(cuts_with(&s), before);
}
