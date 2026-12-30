//! The Job card's material lines ("Your setting", "FlatCraft suggests",
//! "This job"), Lower / Standard / Higher and "Save as my setting" in its
//! Advanced part, the force ladder in the test cut hint, and the material
//! picker with its search, Recent and Tried on this machine, on the Job
//! card and the Cut bar, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::inspector::job;
use flatcraft::ui::materials;
use flatcraft::ui::materials_window::text;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::{
    self as engine_materials, Backing, CutValues, StepAnswer, Through,
};
use flatcraft_engine::session::Origin;
use flatcraft_materials::setting::SettingState;
use flatcraft_materials::suggest::{Suggestion, lower_standard_higher};
use flatcraft_mcp::SharedSession;
use serde_json::json;

fn tall(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    let h = harness_sized(dir, s.clone(), [1400.0, 1200.0], 8, |a| a);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    h
}

/// Prepare's Job panel (nothing selected).
fn job_panel(h: &mut AppHarness, s: &SharedSession) {
    select_none(s);
    to_layout(h);
    h.run_plan();
}

fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
}

fn run(s: &SharedSession, cmd: &str, params: serde_json::Value) -> serde_json::Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

/// The first seeded machine: File Output, a Cameo 2 by its preset, the
/// machine of the document's plotter.
fn file_output(s: &SharedSession) -> MachineId {
    s.lock().unwrap().machines.list[0].id.clone()
}

fn save_setting(s: &SharedSession, material: &str, force: u8, depth: Option<u8>) {
    let m = file_output(s);
    s.lock()
        .unwrap()
        .save_as_my_setting(
            material,
            &m,
            CutValues {
                speed: 5,
                force,
                passes: 1,
                blade_depth: depth,
            },
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
        )
        .unwrap();
}

/// What the Job card's lines read now, from the engine.
fn lines(s: &SharedSession) -> engine_materials::JobCardLines {
    let g = s.lock().unwrap();
    let doc = &g.doc().document;
    let step = doc.job.step(doc.active_step()).unwrap().clone();
    let plotter = g.profiles.plotter(&doc.job.plotter_id).unwrap();
    engine_materials::job_card_lines(&g, &step, &plotter, None)
}

fn suggestion(s: &SharedSession) -> Suggestion {
    lines(s).suggestion.expect("a suggestion")
}

fn active_step(s: &SharedSession) -> flatcraft_core::document::Step {
    let g = s.lock().unwrap();
    let doc = &g.doc().document;
    doc.job.step(doc.active_step()).unwrap().clone()
}

/// True when some node's label or value contains `text`.
fn shows(h: &AppHarness, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.root().children_recursive().any(|n| {
        let a = n.accesskit_node();
        a.label().is_some_and(|l| l.contains(text)) || a.value().is_some_and(|v| v.contains(text))
    })
}

/// The text of every node: its label, else its value (a label's text).
fn texts(h: &AppHarness) -> Vec<String> {
    h.root()
        .children_recursive()
        .filter_map(|n| {
            let a = n.accesskit_node();
            a.label().or(a.value())
        })
        .collect()
}

/// True when some node's text starts with `text`.
fn line_starting(h: &AppHarness, text: &str) -> bool {
    texts(h).iter().any(|l| l.starts_with(text))
}

/// Hovers the node `role` named `name`, and tells whether a shown text
/// contains `text`; then moves the pointer away.
fn card_says(h: &mut AppHarness, role: Role, name: &str, text: &str) -> bool {
    h.get_by_role_and_label(role, name).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(role, name).hover();
    h.run_plan();
    h.run_plan();
    let found = common::cards_saying(h, text) > 0;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    found
}

fn disabled(h: &AppHarness, name: &str) -> bool {
    h.get_by_role_and_label(Role::Button, name)
        .accesskit_node()
        .is_disabled()
}

fn press(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::Button, name).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_plan();
}

fn open_picker(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::ComboBox, "Material").click();
    h.run_plan();
}

fn close_picker(h: &mut AppHarness) {
    h.key_press(egui::Key::Escape);
    h.run_plan();
}

fn undo_steps(s: &SharedSession) -> usize {
    undo_len(s)
}

#[test]
fn without_a_setting_only_the_suggestion_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let line = "Suggested: speed 10 · force 15 · 1 pass";
    assert_eq!(job::suggestion_line(&suggestion(&s)), line);
    h.get_by_label(line);
    assert!(!line_starting(&h, "Your setting:"));
    assert!(!line_starting(&h, "This job:"));
    // The job cuts with the suggestion: "In use" says so in Use this's
    // place, and nothing looks unavailable.
    assert!(
        h.query_by_role_and_label(Role::Button, text::USE_THIS)
            .is_none()
    );
    let chip = h.get_by_role_and_label(Role::Label, text::IN_USE);
    assert!(!chip.accesskit_node().is_disabled());
    // A status, not a button: no fill and no edge under it.
    let at = chip.rect();
    let boxed = common::painted(&h).iter().any(|sh| match sh {
        egui::Shape::Rect(r) => {
            at.expand(flatcraft::ui::metrics::SPACE_4)
                .contains_rect(r.rect)
                && r.rect.intersects(at)
                && (r.fill.a() > 0 || r.stroke.width > 0.0)
        }
        _ => false,
    });
    assert!(!boxed, "In use is drawn like a button");
    assert!(card_says(
        &mut h,
        Role::Label,
        text::IN_USE,
        text::IN_USE_HINT
    ));
    assert!(!text::IN_USE_HINT.contains('\u{2014}'));
}

/// Values set by hand without a setting: Use this puts the suggestion's
/// values back, so it works (Back to the suggestion clears them).
#[test]
fn by_hand_without_a_setting_use_this_works() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let step = active_step(&s).id.0;
    run(&s, "steps.set", json!({ "id": step, "force": 21 }));
    h.run_plan();
    assert!(h.query_by_label(text::IN_USE).is_none());
    assert!(!disabled(&h, text::USE_THIS));
    press(&mut h, text::USE_THIS);
    assert_eq!(active_step(&s).force, Some(suggestion(&s).force));
}

#[test]
fn with_a_setting_both_lines_and_use_this() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    save_setting(&s, "copy-paper", 16, Some(2));
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let setting = match lines(&s).setting {
        SettingState::Active(set) => set,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        job::setting_line(&setting),
        "Your setting: speed 5 · force 16 · 1 pass"
    );
    let first = h.get_by_label(&job::setting_line(&setting)).rect();
    let second = h
        .get_by_label(&job::suggestion_line(&suggestion(&s)))
        .rect();
    assert!(first.min.y < second.min.y, "your setting comes first");
    assert!(!line_starting(&h, "This job:"));
    assert!(!disabled(&h, text::USE_THIS));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::USE_THIS,
        "Try the suggestion for this step. If it works, it becomes your setting."
    ));
    assert!(card_says(
        &mut h,
        Role::Label,
        &job::setting_line(&setting),
        text::SETTING_HINT
    ));
}

#[test]
fn use_this_sets_the_overrides_and_a_worked_rating_makes_it_the_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    // Two that worked: the setting is the newer one, the suggestion lies
    // between them.
    save_setting(&s, "copy-paper", 14, Some(2));
    save_setting(&s, "copy-paper", 18, Some(2));
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let sug = suggestion(&s);
    assert_ne!(sug.force, 18);
    let before = undo_steps(&s);
    press(&mut h, text::USE_THIS);
    let step = active_step(&s);
    assert_eq!(
        (step.speed, step.force, step.passes),
        (Some(sug.speed), Some(sug.force), Some(sug.passes))
    );
    assert_eq!(undo_steps(&s), before + 1, "one undo step");
    h.run_plan();
    h.get_by_label(&job::this_job_line(sug.speed, sug.force));
    h.get_by_role_and_label(Role::Button, job::BACK_TO_SETTING);
    // Cut it, and it worked: the newest worked cut is the setting now.
    run(&s, "job.send", json!({}));
    let entry = s.lock().unwrap().cut_log().entries.last().unwrap().clone();
    s.lock()
        .unwrap()
        .record_rating(
            &entry.id,
            &[StepAnswer {
                step: 0,
                through: Through::Yes,
                backing: Some(Backing::No),
                something_else: false,
                blade_depth: None,
            }],
            "",
            false,
        )
        .unwrap();
    h.run_plan();
    h.run_plan();
    let setting = match lines(&s).setting {
        SettingState::Active(set) => set,
        other => panic!("{other:?}"),
    };
    assert_eq!(setting.force, sug.force);
    h.get_by_label(&job::setting_line(&setting));
    // The untitled document keeps its overrides, but they equal the
    // setting now: no "This job" line.
    assert!(!line_starting(&h, "This job:"));
    assert!(h.query_by_label(job::BACK_TO_SETTING).is_none());
}

#[test]
fn values_set_by_hand_show_this_job_and_back_to_my_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    // No setting: back to the suggestion.
    run(&s, "job.set_overrides", json!({ "force": 14 }));
    h.run_plan();
    h.get_by_label(&job::this_job_line(10, 14));
    assert_eq!(
        job::this_job_line(10, 14),
        "This job: speed 10, force 14 (set by hand)"
    );
    assert!(card_says(
        &mut h,
        Role::Button,
        job::BACK_TO_SUGGESTION,
        job::BACK_TO_SUGGESTION_HINT
    ));
    let before = undo_steps(&s);
    press(&mut h, job::BACK_TO_SUGGESTION);
    assert_eq!(active_step(&s).force, None);
    assert_eq!(undo_steps(&s), before + 1);
    assert!(!line_starting(&h, "This job:"));
    // With a setting: back to it, with its values in the card. The
    // step's own passes and blade setting count as set by hand too, and
    // the button puts them back as well, in one undo step.
    save_setting(&s, "copy-paper", 16, Some(2));
    let id = active_step(&s).id.0;
    run(&s, "job.set_overrides", json!({ "force": 11 }));
    run(
        &s,
        "steps.set",
        json!({ "id": id, "passes": 2, "blade_setting": 3 }),
    );
    h.run_plan();
    let now = texts(&h)
        .into_iter()
        .find(|l| l.starts_with("This job:"))
        .expect("the This job line");
    assert_eq!(
        now,
        "This job: speed 10, force 11, 2 passes, blade 3 (set by hand)"
    );
    assert!(!line_starting(&h, "Your setting:"));
    assert!(card_says(
        &mut h,
        Role::Button,
        job::BACK_TO_SETTING,
        "speed 5, force 16, 1 pass, blade 2"
    ));
    let before = undo_steps(&s);
    press(&mut h, job::BACK_TO_SETTING);
    let step = active_step(&s);
    assert_eq!(
        (step.speed, step.force, step.passes, step.blade_setting),
        (None, None, None, None)
    );
    assert_eq!(undo_steps(&s), before + 1, "one undo step");
    assert!(!line_starting(&h, "This job:"));
    h.get_by_label("Your setting: speed 5 · force 16 · 1 pass");
}

#[test]
fn the_reason_line_after_a_setting_ended() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let machine = file_output(&s);
    let line = |id: &str, result: &str, at: &str| {
        json!({
            "kind": "result",
            "record": {
                "schema": 1, "app": "0.1.0", "type": "copy-paper",
                "machine": "silhouette-cameo-2", "mapping": "2026-11-30",
                "blade": "silhouette-ratchet", "blade_depth": 2,
                "cut_intent": "through", "date": "2026-12", "origin": "send",
                "cut": [{ "speed": 5, "force": 12, "passes": 1, "result": result }],
            },
            "local": {
                "id": id, "machine_id": machine.0, "material": "copy-paper", "at": at,
            },
        })
    };
    std::fs::write(
        dir.path().join(flatcraft_engine::cutlog::FILE),
        format!(
            "{}\n{}\n",
            line("r1", "worked", "2026-12-01T10:00:00Z"),
            line("r2", "too_shallow", "2026-12-02T10:00:00Z")
        ),
    )
    .unwrap();
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let reason = "Force 12 was too shallow last time, so FlatCraft suggests a new value.";
    assert!(matches!(lines(&s).setting, SettingState::Ended { .. }));
    h.get_by_label(reason);
    assert!(!line_starting(&h, "Your setting:"));
    assert!(line_starting(&h, "Suggested:"));
    assert!(card_says(&mut h, Role::Label, reason, job::ENDED_HINT));
}

#[test]
fn export_machines_show_neither_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    assert!(!line_starting(&h, "Suggested:"));
    assert!(!line_starting(&h, "Your setting:"));
    assert!(!line_starting(&h, "This job:"));
    assert!(h.query_by_label(text::USE_THIS).is_none());
    // The tips stay.
    h.get_by_label(flatcraft::ui::settings::TIPS_HEADING);
}

/// On an HPGL machine the Job card's Speed and Force stay, dimmed, show
/// what the file holds and say why; on the GPGL File Output they work.
#[test]
fn hpgl_job_card_dims_speed_and_force_with_reasons() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let field = |h: &AppHarness, name: &str| {
        let n = h.get_by_role_and_label(Role::TextInput, name);
        let a = n.accesskit_node();
        (a.is_disabled(), a.value())
    };
    assert_eq!(
        s.lock().unwrap().doc().document.job.plotter_id,
        "file-output-gpgl-cameo2"
    );
    for name in ["Speed", "Force", "Passes"] {
        assert!(!field(&h, name).0, "{name}");
    }
    // The File Output machine's Format decides what is written.
    file_output_format(&s, "file-output-hpgl");
    run(&s, "job.set_plotter", json!({ "id": "file-output-hpgl" }));
    h.run_plan();
    assert_eq!(field(&h, "Speed"), (true, Some("-".into())));
    assert_eq!(field(&h, "Force"), (true, Some("-".into())));
    assert!(!field(&h, "Passes").0);
    assert!(card_says(
        &mut h,
        Role::TextInput,
        "Force",
        "An HPGL file has no force in it. Set the force on your cutter."
    ));
    assert!(card_says(
        &mut h,
        Role::TextInput,
        "Speed",
        "This file sends no speed, so your cutter uses its own."
    ));
    assert!(card_says(
        &mut h,
        Role::TextInput,
        "Speed",
        flatcraft::ui::cut_bar::HPGL_CARD
    ));
    file_output_format(&s, "file-output-gpgl-cameo2");
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    h.run_plan();
    for name in ["Speed", "Force"] {
        assert!(!field(&h, name).0, "{name}");
    }
}

/// Folded on an HPGL machine, the Cut values summary shows what the file
/// holds: "-" for a speed and a force the file leaves out, even with
/// overrides on the step, and no "changed" for them.
#[test]
fn hpgl_cut_values_summary_shows_what_the_file_holds() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    // The File Output machine's Format decides what is written.
    file_output_format(&s, "file-output-hpgl");
    run(&s, "job.set_plotter", json!({ "id": "file-output-hpgl" }));
    run(&s, "job.set_overrides", json!({ "speed": 3, "force": 12 }));
    h.run_plan();
    press(&mut h, "Cut values");
    // The summary is painted in the folded header.
    let painted = common::painted_texts(&h);
    let summary = painted
        .iter()
        .find(|t| t.starts_with("Speed ") && t.contains(" · Force "))
        .unwrap_or_else(|| panic!("no summary in {painted:?}"));
    assert!(summary.starts_with("Speed - · Force - · "), "{summary}");
    assert!(!summary.contains("changed"), "{summary}");
}

#[test]
fn lower_standard_higher_and_save_as_my_setting_sit_in_advanced() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    // Folded away with the rest of Advanced.
    assert!(h.query_by_label(text::HIGHER).is_none());
    assert!(h.query_by_label(text::SAVE_SETTING).is_none());
    press(&mut h, "Advanced");
    let sug = suggestion(&s);
    let lsh = {
        let g = s.lock().unwrap();
        let p = g
            .profiles
            .plotter(&g.doc().document.job.plotter_id)
            .unwrap();
        lower_standard_higher(&sug, p.force_range)
    };
    for (name, force) in [
        (text::LOWER, lsh[0]),
        (text::STANDARD, lsh[1]),
        (text::HIGHER, lsh[2]),
    ] {
        assert!(card_says(&mut h, Role::Button, name, text::LSH_HINT));
        assert!(card_says(
            &mut h,
            Role::Button,
            name,
            &format!("{name}: force {force}.")
        ));
    }
    // The buttons set the machine's own numbers, whatever the window shows.
    assert!(text::LSH_HINT.contains("even when Materials shows grams"));
    let before = undo_steps(&s);
    press(&mut h, text::HIGHER);
    let step = active_step(&s);
    assert_eq!(
        (step.speed, step.force, step.passes),
        (Some(sug.speed), Some(lsh[2]), Some(sug.passes))
    );
    assert_eq!(undo_steps(&s), before + 1);
    assert!(card_says(
        &mut h,
        Role::Button,
        text::SAVE_SETTING,
        text::SAVE_SETTING_HINT
    ));
    press(&mut h, text::SAVE_SETTING);
    h.run_plan();
    match lines(&s).setting {
        SettingState::Active(set) => {
            assert_eq!(
                (set.speed, set.force, set.passes),
                (sug.speed, lsh[2], sug.passes)
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(shows(&h, &text::saved_setting("Copy paper")));
    // An export machine: dimmed, and the cards say why.
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    h.run_plan();
    assert!(disabled(&h, text::HIGHER));
    assert!(disabled(&h, text::SAVE_SETTING));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::SAVE_SETTING,
        engine_materials::ADD_NEEDS_MACHINE
    ));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::HIGHER,
        job::NO_SUGGESTION_WHY
    ));
}

/// Two steps with the same material and two blades: the lines, the picker
/// and "Save as my setting" are about the blade of the step on the card.
#[test]
fn the_card_follows_the_blade_of_its_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let m = file_output(&s);
    let sixty = {
        let mut g = s.lock().unwrap();
        let new = flatcraft_engine::machine_tools::NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.4,
            name: "60".into(),
        };
        let sixty = g.add_tool(&m, new, None).unwrap();
        let v = CutValues {
            speed: 5,
            force: 17,
            passes: 1,
            blade_depth: None,
        };
        let from = engine_materials::SaveFrom::Job { force_typed: false };
        g.save_step_setting("copy-paper", &m, Some(&sixty), v, from)
            .unwrap();
        sixty
    };
    run(&s, "steps.add", json!({}));
    s.lock().unwrap().doc_mut().document.job.steps[1].tool_id = Some(sixty.clone());
    let show = |id: u32| run(&s, "steps.show", json!({ "id": id, "active": true }));
    let mut cache = materials::CardsCache::default();
    let mut paper = || {
        let g = s.lock().unwrap();
        let doc = &g.doc().document;
        let plotter = g.profiles.plotter(&doc.job.plotter_id).unwrap();
        let step = doc.job.step(doc.active_step()).unwrap();
        let log = g.cut_log();
        let lines = cache.lines(&g, step, Some(&plotter), Some(&m), &log);
        let cards = cache.get(&g, Some(&plotter), Some(&m), &log);
        let card = cards.iter().find(|c| c.id == "copy-paper").unwrap();
        let set = matches!(lines.setting, SettingState::Active(_));
        (set, card.profile.as_ref().unwrap().force)
    };
    for _ in 0..2 {
        show(1);
        assert_eq!(paper(), (false, 15));
        show(2);
        assert_eq!(paper(), (true, 17));
    }
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    press(&mut h, "Advanced");
    press(&mut h, text::SAVE_SETTING);
    h.run_plan();
    let log = s.lock().unwrap().cut_log();
    assert_eq!(log.records().len(), 2);
    assert_eq!(log.records()[1].record.blade, sixty);
    assert_eq!(log.records()[1].record.cut[0].force, 17);
}

#[test]
fn the_picker_shows_recent_and_tried_only_when_not_empty() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    open_picker(&mut h);
    assert!(h.query_by_label(materials::RECENT).is_none());
    assert!(h.query_by_label(text::TRIED_HERE).is_none());
    h.get_by_label(text::BROWSE);
    close_picker(&mut h);
    // A cut, and a setting saved on this machine.
    run(&s, "job.send", json!({}));
    save_setting(&s, "kraft-paper", 12, None);
    h.run_plan();
    open_picker(&mut h);
    let recent = h.get_by_label(materials::RECENT).rect();
    let tried = h.get_by_label(text::TRIED_HERE).rect();
    let vinyl = h.get_by_label("Vinyl").rect();
    assert!(recent.min.y < tried.min.y && tried.min.y < vinyl.min.y);
    // Copy paper under Recent and in its group; Kraft paper under Tried
    // and in its group: an entry shows only its name.
    assert_eq!(h.query_all_by_label("Copy paper").count(), 2);
    assert_eq!(h.query_all_by_label("Kraft paper").count(), 2);
    let copy_y: Vec<f32> = h
        .query_all_by_label("Copy paper")
        .map(|n| n.rect().min.y)
        .collect();
    assert!(copy_y.iter().any(|y| *y > recent.min.y && *y < tried.min.y));
    // Typing filters every part of the list.
    h.get_by_role_and_label(Role::TextInput, materials::PICKER_SEARCH)
        .type_text("651");
    h.run_plan();
    h.get_by_label("ORACAL 651 (EU)");
    h.get_by_label("ORACAL 651 (US)");
    assert!(h.query_by_label("Copy paper").is_none());
    assert!(h.query_by_label("ORACAL 641").is_none());
    assert!(h.query_by_label(materials::RECENT).is_none());
    // Picking from the filtered list sets the material and closes it.
    h.get_by_label("ORACAL 651 (EU)").click();
    h.run_plan();
    assert_eq!(active_step(&s).material_id, "orafol-oracal-651-eu");
    assert!(h.query_by_label("ORACAL 651 (US)").is_none());
    // Browse materials... is the last entry.
    open_picker(&mut h);
    h.get_by_label(text::BROWSE);
    h.get_by_role_and_label(Role::TextInput, materials::PICKER_SEARCH);
    assert!(card_says(
        &mut h,
        Role::TextInput,
        materials::PICKER_SEARCH,
        materials::PICKER_SEARCH_HINT
    ));
}

#[test]
fn the_picker_entry_card_shows_the_values_for_the_active_machine() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    open_picker(&mut h);
    h.get_by_label("Kraft paper").scroll_to_me();
    h.run_plan();
    h.get_by_label("Kraft paper").hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, "FlatCraft suggests speed"));
    assert!(shows(&h, materials::NEVER_CUT_TEXT));
    close_picker(&mut h);
    save_setting(&s, "kraft-paper", 12, None);
    h.run_plan();
    open_picker(&mut h);
    // A new look starts at the top: Tried on this machine is in view.
    let top = h
        .get_by_role_and_label(Role::TextInput, materials::PICKER_SEARCH)
        .rect();
    let tried = h.get_by_label(text::TRIED_HERE).rect();
    assert!(tried.min.y > top.min.y, "the list starts at the top again");
    // Under Tried on this machine (first) and in its group.
    let first = h.query_all_by_label("Kraft paper").next().unwrap().rect();
    h.hover_at(first.center());
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, "Your setting: speed 5, force 12, 1 pass."));
}

/// Plan-1 carry: the card of a product (indented) or a type opens beside
/// the list, never over it.
#[test]
fn the_picker_card_sits_beside_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    open_picker(&mut h);
    let list = ["Adhesive vinyl (permanent)", "ORACAL 641", "ORACAL 951"]
        .iter()
        .map(|l| h.get_by_label(l).rect())
        .reduce(|a, b| a.union(b))
        .unwrap();
    for entry in ["ORACAL 641", "Adhesive vinyl (permanent)"] {
        h.get_by_label(entry).hover();
        h.run_plan();
        h.run_plan();
        let card = h
            .root()
            .children_recursive()
            .find(|n| {
                let a = n.accesskit_node();
                [a.label(), a.value()]
                    .into_iter()
                    .flatten()
                    .any(|l| l.contains(materials::NEVER_CUT_TEXT))
            })
            .unwrap_or_else(|| panic!("the card of {entry}"))
            .rect();
        assert!(
            !card.intersects(list),
            "the card of {entry} {card:?} covers the list {list:?}"
        );
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }
}

#[test]
fn the_test_cut_hint_has_a_force_ladder_button() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    to_cut(&mut h);
    h.get_by_label(materials::TEST_CUT_TITLE);
    assert!(!disabled(&h, text::LADDER));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::LADDER,
        text::LADDER_HINT
    ));
    let steps = s.lock().unwrap().doc().document.job.steps.len();
    press(&mut h, text::LADDER);
    let g = s.lock().unwrap();
    let job = &g.doc().document.job;
    assert_eq!(job.steps.len(), steps + 1, "the ladder's own step");
    drop(g);
    // On an export machine it stays, dimmed, and says why.
    run(&s, "edit.undo", json!({}));
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    h.run_plan();
    h.get_by_label(materials::TEST_CUT_TITLE);
    assert!(disabled(&h, text::LADDER));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::LADDER,
        engine_materials::LADDER_NEEDS_MACHINE
    ));
}

#[test]
fn the_test_cut_card_waits_in_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    // Prepare stays calm: no card, the Material row's card says it waits.
    assert!(h.query_by_label(materials::TEST_CUT_TITLE).is_none());
    let ctx = h.ctx.clone();
    let name = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx)
        .material
        .expect("a material")
        .name;
    assert!(card_says(
        &mut h,
        Role::ComboBox,
        "Material",
        &materials::test_cut_note(&name)
    ));
    to_cut(&mut h);
    h.get_by_label(materials::TEST_CUT_TITLE);
}

#[test]
fn the_material_lines_fit_one_line_each() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    save_setting(&s, "copy-paper", 16, Some(2));
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    // The default panel width, as a person sees it.
    let setting = match lines(&s).setting {
        SettingState::Active(s) => s,
        other => panic!("no setting: {other:?}"),
    };
    for line in [
        job::setting_line(&setting),
        job::suggestion_line(&suggestion(&s)),
    ] {
        let r = h.get_by_label(&line).rect();
        assert!(r.height() < 24.0, "{line} wraps: {r:?}");
    }
}

#[test]
fn the_suggestion_card_names_the_type_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(
        &s,
        "job.set_material",
        json!({ "id": "orafol-oracal-651-eu" }),
    );
    save_setting(&s, "adhesive-vinyl-permanent", 10, Some(1));
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let sug = suggestion(&s);
    let hint = "You have a setting for Adhesive vinyl (permanent): speed 5, force 10.";
    assert_eq!(lines(&s).type_hint.as_deref(), Some(hint));
    let card = job::suggestion_card(&sug, lines(&s).type_hint.as_deref());
    assert!(card.starts_with(&job::suggestion_detail(&sug)), "{card}");
    assert!(
        card.contains(&flatcraft::ui::groups::full(text::SUGGESTION_HINT)),
        "{card}"
    );
    assert!(card.contains(&sug.based_on), "{card}");
    let notes = format!(" {} {hint}\n", sug.based_on.trim());
    assert!(
        flatcraft::ui::groups::full(&card).contains(&notes),
        "{card}"
    );
    assert!(card_says(
        &mut h,
        Role::Label,
        &job::suggestion_line(&sug),
        &flatcraft::ui::groups::full(&card)
    ));
}

#[test]
fn the_cut_bar_picker_matches_the_job_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.send", json!({}));
    save_setting(&s, "kraft-paper", 12, None);
    let mut h = tall(&dir, &s);
    to_cut(&mut h);
    open_picker(&mut h);
    h.get_by_label(materials::RECENT);
    h.get_by_label(text::TRIED_HERE);
    h.get_by_role_and_label(Role::TextInput, materials::PICKER_SEARCH);
    h.get_by_label(text::BROWSE);
    close_picker(&mut h);
    // The Material list holds the lines and the job's buttons too.
    h.get_by_label("Material list").click();
    h.run_plan();
    h.get_by_label(&job::suggestion_line(&suggestion(&s)));
    // No setting for copy paper: the job cuts with the suggestion.
    h.get_by_role_and_label(Role::Label, text::IN_USE);
    h.get_by_role_and_label(Role::Button, text::HIGHER);
    h.get_by_role_and_label(Role::Button, text::SAVE_SETTING);
}

#[test]
fn the_other_pool_note_shows_as_a_quiet_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let id = active_step(&s).id.0;
    run(&s, "steps.set", json!({ "id": id, "blade_setting": 3 }));
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    h.get_by_label("No cuts with blade 3 yet. This is FlatCraft's first guess for blade 3.");
}

#[test]
fn a_clipped_suggestion_has_a_warning_mark() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    own_type(dir.path(), "copy-paper", "own-wild-0001", "Wild", |t| {
        t.lines()
            .map(|l| {
                if l.starts_with("force = ") {
                    "force = 40"
                } else {
                    l
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
    s.lock().unwrap().reload_materials();
    run(&s, "job.set_material", json!({ "id": "own-wild-0001" }));
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    assert!(card_says(&mut h, Role::Image, text::CLIP_TITLE, "tops out"));
}

/// F18 (amended): without a suggestion (a material nobody knows on a
/// cutter FlatCraft drives) "Use this" stays visible, dimmed, with the
/// reason.
#[test]
fn without_a_suggestion_use_this_is_dimmed_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let types = dir
        .path()
        .join(flatcraft_materials::own::OWN_DIR)
        .join("types");
    std::fs::create_dir_all(&types).unwrap();
    std::fs::write(
        types.join("own-mystery-foil.toml"),
        "id = \"own-mystery-foil\"\nname = \"Mystery foil\"\ngroup = \"other\"\n\
         cut_intent = \"kiss\"\nbacking = true\ncut_from_back = false\nmat_tack = \"light\"\n\
         overcut_mm = 0.5\ncorner_mode = \"Arc\"\ntrack_enhancing = false\n\
         reverse_alternate_passes = false\ntips = \"\"\n",
    )
    .unwrap();
    let s = session(&dir);
    run(&s, "job.set_material", json!({ "id": "own-mystery-foil" }));
    assert!(lines(&s).suggestion.is_none());
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    assert!(!line_starting(&h, "Suggested:"));
    assert!(disabled(&h, text::USE_THIS));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::USE_THIS,
        job::NO_SUGGESTION_WHY
    ));
}

/// Review fix: a material nobody knows has only invented values (the
/// plotter's lowest), so "Save as my setting" stays dimmed until the
/// person types a force; it never saves them as a worked setting.
#[test]
fn save_as_my_setting_never_saves_invented_values() {
    let dir = tempfile::tempdir().unwrap();
    mystery_foil(&dir);
    let s = session(&dir);
    run(&s, "job.set_material", json!({ "id": "own-mystery-foil" }));
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    press(&mut h, "Advanced");
    assert!(disabled(&h, text::SAVE_SETTING));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::SAVE_SETTING,
        engine_materials::NOTHING_TO_SAVE
    ));
    assert!(!engine_materials::NOTHING_TO_SAVE.contains('\u{2014}'));
    // A force typed by hand is the person's own: it can be saved.
    run(&s, "job.set_overrides", json!({ "force": 9 }));
    h.run_plan();
    assert!(!disabled(&h, text::SAVE_SETTING));
}

/// Review fix: with your setting active, the card promised "No test cut
/// needed", so the test cut hint stays away.
#[test]
fn no_test_cut_hint_while_your_setting_is_active() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    to_cut(&mut h);
    h.get_by_label(materials::TEST_CUT_TITLE);
    save_setting(&s, "copy-paper", 12, None);
    h.run_plan();
    assert!(matches!(lines(&s).setting, SettingState::Active(_)));
    assert!(h.query_by_label(materials::TEST_CUT_TITLE).is_none());
}

/// Review fix: the clip mark sits on the suggestion line (spec Part 4),
/// not in the buttons row.
#[test]
fn the_clip_mark_sits_on_the_suggestion_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    wild_type(&dir);
    s.lock().unwrap().reload_materials();
    run(&s, "job.set_material", json!({ "id": "own-wild-0001" }));
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let mark = h
        .get_by_role_and_label(Role::Image, text::CLIP_TITLE)
        .rect();
    let line = h
        .get_by_label(&job::suggestion_line(&suggestion(&s)))
        .rect();
    // No setting: "In use" stands in Use this's place.
    let button = h.get_by_role_and_label(Role::Label, text::IN_USE).rect();
    assert!(
        mark.center().y >= line.min.y && mark.center().y <= line.max.y,
        "mark {mark:?} on the line {line:?}"
    );
    assert!(mark.max.y <= button.min.y, "above the buttons {button:?}");
}

/// Review fix: a material that is not on this computer shows the quiet
/// line that says what stands in for it.
#[test]
fn a_missing_material_shows_its_quiet_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    {
        let mut g = s.lock().unwrap();
        let step = g.doc_mut().document.job.primary_mut();
        step.material_id = "gone-0001".into();
        step.material_name = "Gone foil".into();
        step.material_type = "copy-paper".into();
    }
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let line = "Gone foil is not on this computer. Using Copy paper instead.";
    assert!(line_starting(&h, line));
    assert!(card_says(&mut h, Role::Label, line, job::QUIET_NOTE_HINT));
}

/// An own type FlatCraft knows nothing about.
fn mystery_foil(dir: &tempfile::TempDir) {
    let types = dir
        .path()
        .join(flatcraft_materials::own::OWN_DIR)
        .join("types");
    std::fs::create_dir_all(&types).unwrap();
    std::fs::write(
        types.join("own-mystery-foil.toml"),
        "id = \"own-mystery-foil\"\nname = \"Mystery foil\"\ngroup = \"other\"\n\
         cut_intent = \"kiss\"\nbacking = true\ncut_from_back = false\nmat_tack = \"light\"\n\
         overcut_mm = 0.5\ncorner_mode = \"Arc\"\ntrack_enhancing = false\n\
         reverse_alternate_passes = false\ntips = \"\"\n",
    )
    .unwrap();
}

/// Copy paper as an own type whose start force is past the Cameo's range.
fn wild_type(dir: &tempfile::TempDir) {
    own_type(dir.path(), "copy-paper", "own-wild-0001", "Wild", |t| {
        t.lines()
            .map(|l| {
                if l.starts_with("force = ") {
                    "force = 40"
                } else {
                    l
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    });
}

/// Review fix: a search is forgotten however the list closes, also when
/// the place that holds the picker stopped drawing while it was open and
/// the list opens again in the first frame it is drawn.
#[test]
fn an_old_search_never_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cards = {
        let g = s.lock().unwrap();
        let p = g
            .profiles
            .plotter(&g.doc().document.job.plotter_id)
            .unwrap();
        materials::cards(&g, Some(&p), None, &g.cut_log())
    };
    // (drawn, open the list before drawing it, the combo's id)
    let mut h = egui_kittest::Harness::builder()
        .with_size([700.0, 700.0])
        // The bare combo has no name of its own: the app names it.
        .with_accessibility_check(false)
        .with_context_setup(flatcraft::ui::fonts::install)
        .build_ui_state(
            move |ui, st: &mut (bool, bool, Option<egui::Id>)| {
                if !st.0 {
                    return;
                }
                if std::mem::take(&mut st.1)
                    && let Some(id) = st.2
                {
                    egui::Popup::open_id(ui.ctx(), id.with("popup"));
                }
                let (r, _) = materials::grouped_combo(
                    ui,
                    egui::IdSalt::new("Material"),
                    "copy-paper",
                    "Copy paper",
                    &cards,
                    &materials::Picks::default(),
                    &flatcraft::ui::theme::Tokens::light(),
                    240.0,
                    false,
                );
                st.2 = Some(r.id);
            },
            (true, false, None),
        );
    h.run(); // run: the bare picker alone, no workers to wait for
    h.get_by_role(Role::ComboBox).click();
    h.run(); // run: the bare picker alone, no workers to wait for
    h.get_by_role_and_label(Role::TextInput, materials::PICKER_SEARCH)
        .type_text("651");
    h.run(); // run: the bare picker alone, no workers to wait for
    assert_eq!(
        h.get_by_role_and_label(Role::TextInput, materials::PICKER_SEARCH)
            .value()
            .as_deref(),
        Some("651")
    );
    // Not drawn for a frame (egui closes the list), then drawn again with
    // the list opening in that very frame.
    h.state_mut().0 = false;
    h.run(); // run: the bare picker alone, no workers to wait for
    h.state_mut().0 = true;
    h.state_mut().1 = true;
    h.run(); // run: the bare picker alone, no workers to wait for
    let field = h.get_by_role_and_label(Role::TextInput, materials::PICKER_SEARCH);
    assert_eq!(field.value().as_deref(), Some(""));
}

/// A pen draws every line once, whatever the passes say: the Cut values
/// summary and the "This job" line name the one pass that is sent.
#[test]
fn a_pen_step_says_one_pass() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    run(
        &s,
        "job.set_overrides",
        json!({ "speed": 4, "force": 11, "passes": 2 }),
    );
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let line = texts(&h)
        .into_iter()
        .find(|l| l.starts_with("This job: "))
        .expect("the line");
    assert!(line.starts_with("This job: speed 4, force 11"), "{line}");
    assert!(!line.contains("passes"), "{line}");
    let with_passes = "No cuts with 2 passes yet";
    assert!(!line_starting(&h, with_passes));
    press(&mut h, "Cut values");
    let painted = common::painted_texts(&h);
    let summary = painted
        .iter()
        .find(|t| t.starts_with("Speed ") && t.contains(" \u{b7} Force "))
        .unwrap_or_else(|| panic!("no summary in {painted:?}"));
    assert!(summary.contains("Force 11 \u{b7} 1 pass"), "{summary}");
    // A blade step says so.
    run(&s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    run(&s, "job.set_overrides", json!({ "passes": 2 }));
    h.run_plan();
    assert!(line_starting(&h, with_passes));
}

/// On a cutter whose panel sets the force, the Job card and the Material
/// group of Prepare say in one quiet line what to set there, and the picker's
/// card says it in place of a force the cutter never gets.
#[test]
fn a_cutter_with_a_panel_has_one_quiet_line() {
    use flatcraft_engine::materials::{
        NO_PANEL_VALUE, NO_PANEL_VALUE_CARD, PANEL_CARD, PANEL_TITLE,
    };
    let known = "Set on the panel: about 70 g and 200 mm/s. Let the blade stick out 0.15 mm.";
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let set = |plotter: &str, material: &str| {
        run(&s, "job.set_plotter", json!({ "id": plotter }));
        run(&s, "job.set_material", json!({ "id": material }));
    };
    set("jinka-xl-pro-721", "adhesive-vinyl-permanent");
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    assert_eq!(h.query_all_by_label(known).count(), 1);
    assert!(card_says(&mut h, Role::Label, known, PANEL_TITLE));
    assert!(card_says(&mut h, Role::Label, known, PANEL_CARD));
    set("jinka-xl-pro-721", "kraft-paper");
    h.run_plan();
    assert!(h.query_by_label(known).is_none());
    assert_eq!(h.query_all_by_label(NO_PANEL_VALUE).count(), 1);
    assert!(card_says(
        &mut h,
        Role::Label,
        NO_PANEL_VALUE,
        NO_PANEL_VALUE_CARD
    ));
    // The picker: no speed and force of another plotter.
    open_picker(&mut h);
    h.get_by_label("Vellum").scroll_to_me();
    h.run_plan();
    h.get_by_label("Vellum").hover();
    h.run_plan();
    h.run_plan();
    assert!(!shows(&h, "Starts at speed"));
    assert!(shows(&h, materials::NEVER_CUT_TEXT));
    close_picker(&mut h);
    // A pen, and every other plotter: nothing.
    run(&s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    h.run_plan();
    assert!(h.query_by_label(NO_PANEL_VALUE).is_none());
    run(&s, "steps.set", json!({ "id": 1, "tool": "blade" }));
    for plotter in ["skycut-makercraft", "silhouette-cameo-2"] {
        set(plotter, "adhesive-vinyl-permanent");
        h.run_plan();
        assert!(h.query_by_label(known).is_none(), "{plotter}");
        assert!(h.query_by_label(NO_PANEL_VALUE).is_none(), "{plotter}");
    }
}

/// The numbers of a blade cap are Silhouette's: Advanced and the picker have
/// none on an HPGL cutter.
#[test]
fn an_hpgl_cutter_has_no_number_of_a_blade_cap() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    run(&s, "job.set_plotter", json!({ "id": "skycut-makercraft" }));
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    let mut h = tall(&dir, &s);
    job_panel(&mut h, &s);
    let summary = |h: &mut AppHarness| {
        let ctx = h.ctx.clone();
        job::advanced_summary(&flatcraft::ui::prepare::snapshot(app_mut(h), &ctx))
    };
    let said = summary(&mut h);
    assert!(!said.contains("blade"), "{said}");
    open_picker(&mut h);
    h.get_by_label("Vellum").scroll_to_me();
    h.run_plan();
    h.get_by_label("Vellum").hover();
    h.run_plan();
    h.run_plan();
    assert!(shows(&h, "Starts at speed"));
    assert!(!shows(&h, "blade cap"));
    close_picker(&mut h);
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    h.run_plan();
    let said = summary(&mut h);
    assert!(said.contains("blade 2"), "{said}");
}
