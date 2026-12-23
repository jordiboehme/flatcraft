//! The Material card on the left of Prepare: the values the job is sent
//! with, the last good cut on this machine, the force ladder and the way to
//! Materials, driven through egui_kittest.

mod common;
use common::RunPlan as _;

use common::held::{add_machine, run};
use common::last_good::good_cut;
use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::cut_bar::{self, CutValue};
use flatcraft::ui::inspector::job;
use flatcraft::ui::material_card::{self, good_line};
use flatcraft::ui::materials_window::text;
use flatcraft::ui::rails::{self, SidePanel};
use flatcraft::ui::{Workspace, cut, metrics, panel};
use flatcraft_engine::cutlog::CutEntry;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::{self as engine_materials, CutValues};
use flatcraft_mcp::SharedSession;
use serde_json::json;

const CARD: &str = "cardstock-light";
const CAMEO: &str = "silhouette-cameo-2";
const JINKA: &str = "jinka-xl-pro-1351";
const EXPORT: &str = "cricut-design-space-svg";

/// Prepare in a window `w` wide, with quick hover cards.
fn prepare_at(dir: &tempfile::TempDir, s: &SharedSession, w: f32) -> AppHarness {
    let mut h = harness_sized(dir, s.clone(), [w, 900.0], 8, |a| a);
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    wait_for_workers(&mut h);
    h.run_plan();
    h
}

fn prepare(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    prepare_at(dir, s, 1400.0)
}

/// A square in cardstock, with a setting of speed 3, force 18, 1 pass and
/// blade 3.
fn card_design(s: &SharedSession) {
    import_square(s);
    run(s, "job.set_material", json!({ "id": CARD }));
    let mut g = s.lock().unwrap();
    let m = g.machines.list[0].id.clone();
    save(&mut g, &m, 18);
}

fn save(g: &mut flatcraft_engine::session::Session, m: &MachineId, force: u8) {
    let v = CutValues {
        speed: 3,
        force,
        passes: 1,
        blade_depth: Some(3),
    };
    let from = engine_materials::SaveFrom::Job { force_typed: false };
    g.save_as_my_setting(CARD, m, v, from).unwrap();
}

/// Where the card or its rail stands.
fn area(h: &AppHarness) -> egui::Rect {
    let c = app(h).ui.cut.canvas_rect;
    let window = h.ctx.content_rect();
    egui::Rect::from_min_max(
        egui::pos2(0.0, c.top()),
        egui::pos2(c.left(), window.bottom()),
    )
}

/// A text of the card, with its place and whether it is dimmed.
#[derive(Debug, Clone)]
struct Line {
    text: String,
    role: Role,
    at: egui::Rect,
    dimmed: bool,
}

/// The texts and buttons of the card, from top to bottom.
fn lines(h: &AppHarness) -> Vec<Line> {
    let area = area(h);
    let mut out: Vec<Line> = h
        .root()
        .children_recursive()
        .filter(|n| n.accesskit_node().bounding_box().is_some())
        .filter(|n| area.contains(n.rect().center()))
        .filter_map(|n| {
            let a = n.accesskit_node();
            Some(Line {
                text: a.label().or(a.value()).filter(|t| !t.is_empty())?,
                role: a.role(),
                at: n.rect(),
                dimmed: a.is_disabled(),
            })
        })
        .collect();
    out.sort_by(|a, b| {
        (a.at.top(), a.at.left())
            .partial_cmp(&(b.at.top(), b.at.left()))
            .unwrap()
    });
    out
}

/// The value of the row `label`, and whether it is dimmed.
fn row(h: &AppHarness, label: &str) -> Option<(String, bool)> {
    let all = lines(h);
    let l = all
        .iter()
        .find(|l| l.text == label && l.role == Role::Label)?;
    let v = all
        .iter()
        .find(|v| (v.at.top() - l.at.top()).abs() < 1.0 && v.at.left() > l.at.left())?;
    assert_eq!(v.dimmed, l.dimmed, "{label}");
    Some((v.text.clone(), v.dimmed))
}

fn values(h: &AppHarness) -> [(String, bool); 4] {
    ["Speed", "Force", "Passes", "Blade"]
        .map(|n| row(h, n).unwrap_or_else(|| panic!("no {n} in {:#?}", lines(h))))
}

fn on(v: &str) -> (String, bool) {
    (v.to_string(), false)
}

fn dimmed(v: &str) -> (String, bool) {
    (v.to_string(), true)
}

fn find(h: &AppHarness, what: &str) -> Option<Line> {
    lines(h).into_iter().find(|l| l.text == what)
}

fn starts(h: &AppHarness, what: &str) -> Option<Line> {
    lines(h).into_iter().find(|l| l.text.starts_with(what))
}

fn button(h: &AppHarness, name: &str) -> Line {
    let mut all = lines(h).into_iter();
    all.find(|l| l.role == Role::Button && l.text == name)
        .unwrap_or_else(|| panic!("no button {name} in {:#?}", lines(h)))
}

/// Whether the hover card of `what` says `text`.
fn says(h: &mut AppHarness, what: &Line, text: &str) -> bool {
    h.hover_at(what.at.center());
    h.run_plan();
    h.run_plan();
    let found = h.query_all_by_label_contains(text).count() > 0;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    found
}

fn press(h: &mut AppHarness, name: &str) {
    let b = button(h, name);
    assert!(!b.dimmed, "{name} can be pressed");
    click_at(h, b.at.center());
    h.run_plan();
}

fn notices(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

fn step(s: &SharedSession) -> flatcraft_core::document::Step {
    let g = s.lock().unwrap();
    let doc = &g.doc().document;
    doc.job.step(doc.active_step()).unwrap().clone()
}

/// What the plan of the active step is sent with.
fn planned(h: &mut AppHarness) -> (u8, u8, u32) {
    let ctx = h.ctx.clone();
    let sn = flatcraft::ui::prepare::snapshot_with(app_mut(h), &ctx, true);
    let input = sn.step_input.unwrap().unwrap();
    let (st, m) = (input.job.primary(), &input.material);
    let passes = if input.pen() {
        1
    } else {
        st.passes.unwrap_or(m.passes)
    };
    (
        st.speed.unwrap_or(m.speed),
        st.force.unwrap_or(m.force),
        passes,
    )
}

fn set_step(s: &SharedSession, params: serde_json::Value) {
    run(s, "steps.set", params);
}

// ------------------------------------------------- the values

#[test]
fn the_card_shows_what_the_step_cuts_with() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    card_design(&s);
    let mut h = prepare(&dir, &s);
    let name = s.lock().unwrap().materials.data.material_ref(CARD).unwrap();
    find(&h, &name.display_name()).expect("the material's name");
    assert_eq!(values(&h), [on("3"), on("18"), on("1"), on("blade 3")]);
    assert_eq!(planned(&mut h), (3, 18, 1), "what is sent");
    assert!(starts(&h, "Your setting: speed 3 \u{b7} force 18").is_some());

    // A force by hand shows at once: the next frame has it.
    run(&s, "job.set_overrides", json!({ "force": 21 }));
    h.step();
    assert_eq!(row(&h, "Force"), Some(on("21")));
    h.run_plan();
    assert!(starts(&h, "This job: speed 3, force 21").is_some());

    // The other step's material and values after a switch, and its colour.
    let first = step(&s).id.0;
    run(&s, "steps.add", json!({}));
    let second = s.lock().unwrap().doc().document.job.steps[1].id.0;
    run(&s, "steps.show", json!({ "id": second, "active": true }));
    run(
        &s,
        "job.set_material",
        json!({ "id": "copy-paper", "step": second }),
    );
    set_step(&s, json!({ "id": second, "material_colour": "#D62828" }));
    h.run_plan();
    find(&h, "Copy paper").expect("the other step's material");
    let now = planned(&mut h);
    let shown = values(&h);
    assert_eq!(
        [&shown[0].0, &shown[1].0, &shown[2].0].map(|v| v.parse::<u32>().unwrap()),
        [u32::from(now.0), u32::from(now.1), now.2]
    );
    let red = egui::Color32::from_rgb(0xD6, 0x28, 0x28);
    let square = |h: &AppHarness| {
        painted_in(h, area(h))
            .iter()
            .any(|x| matches!(x, egui::Shape::Rect(r) if r.fill == red))
    };
    assert!(square(&h), "the sheet's colour");
    run(&s, "steps.show", json!({ "id": first, "active": true }));
    h.run_plan();
    assert_eq!(row(&h, "Force"), Some(on("21")));
    assert!(!square(&h), "this step names none");
}

/// Two machines of one model: every number is the picked one's.
#[test]
fn the_card_is_for_the_machine_the_job_goes_to() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let kitchen = add_machine(&s, CAMEO, "Kitchen", None);
    let garage = add_machine(&s, CAMEO, "Garage", None);
    import_square(&s);
    run(&s, "job.set_plotter", json!({ "id": CAMEO }));
    run(&s, "job.set_material", json!({ "id": CARD }));
    {
        let mut g = s.lock().unwrap();
        save(&mut g, &kitchen, 11);
        save(&mut g, &garage, 17);
    }
    good_cut(
        dir.path(),
        "k",
        CAMEO,
        11,
        1,
        json!({ "machine_id": kitchen.0 }),
    );
    let doc = s.lock().unwrap().doc().id();
    s.lock().unwrap().pick_machine(doc, Some(kitchen.clone()));
    let mut h = prepare(&dir, &s);
    assert_eq!(row(&h, "Force"), Some(on("11")));
    assert!(starts(&h, "Last good cut: 3 Dec 2026, speed 3, force 11").is_some());
    s.lock().unwrap().pick_machine(doc, Some(garage));
    h.run_plan();
    assert_eq!(row(&h, "Force"), Some(on("17")));
    assert_eq!(planned(&mut h).1, 17, "what is sent");
    // The Kitchen's cut is not one on this machine.
    assert!(find(&h, material_card::NO_GOOD).is_some());
}

/// No line of the card names a speed or a force.
fn no_speed_or_force(h: &AppHarness) {
    for l in lines(h) {
        let t = l.text.to_lowercase();
        let named = ["speed ", "force "].iter().any(|w| {
            t.match_indices(w)
                .any(|(i, _)| t[i + w.len()..].starts_with(|c: char| c.is_ascii_digit()))
        });
        assert!(!named, "{l:?}");
    }
}

#[test]
fn the_card_never_shows_a_value_that_is_not_sent() {
    let dir = tempfile::tempdir().unwrap();
    // A File Output of its own that sends VS5, and one that knows the
    // Cameo's materials: the numbers would be there.
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    for (id, model) in [
        ("vs-file", ""),
        ("vs-known", "material_machine = \"silhouette-cameo-2\"\n"),
    ] {
        let text = format!(
            "id = \"{id}\"\nname = \"{id}\"\ninherits = \"file-output-hpgl\"\n{model}protocol = {{ Hpgl = {{ variant = \"Plain\", speed = 5 }} }}\n"
        );
        std::fs::write(plotters.join(format!("{id}.toml")), text).unwrap();
    }
    let s = session(&dir);
    card_design(&s);
    run(&s, "job.set_overrides", json!({ "speed": 4, "force": 21 }));
    add_machine(&s, JINKA, "Shed", None);
    add_machine(&s, EXPORT, "Cricut", None);
    let mut h = prepare(&dir, &s);
    let reason = |s: &SharedSession, v| {
        let g = s.lock().unwrap();
        let to = g.destination(g.doc().id()).unwrap();
        cut_bar::hpgl_reason(&to.plotter, v).expect("HPGL")
    };

    // An HPGL file, without a speed and with one, and a cutter over USB.
    for (preset, speed) in [
        ("file-output-hpgl", "-"),
        ("vs-file", "5"),
        ("vs-known", "5"),
        (JINKA, "-"),
    ] {
        if preset != JINKA {
            file_output_format(&s, preset);
        }
        run(&s, "job.set_plotter", json!({ "id": preset }));
        run(&s, "job.set_overrides", json!({ "speed": 4, "force": 21 }));
        h.run_plan();
        let shown = values(&h);
        assert_eq!(
            shown[..3],
            [dimmed(speed), dimmed("-"), on("1")],
            "{preset}"
        );
        no_speed_or_force(&h);
        assert!(starts(&h, "Suggested").is_none(), "{preset}");
        for (label, which) in [("Speed", CutValue::Speed), ("Force", CutValue::Force)] {
            let why = reason(&s, which);
            let line = find(&h, label).unwrap();
            assert!(says(&mut h, &line, &why), "{preset}, {label}");
        }
    }

    // An export: its app sets all of them, and nothing else is said.
    run(&s, "job.set_plotter", json!({ "id": EXPORT }));
    h.run_plan();
    for label in ["Speed", "Force", "Passes", "Blade"] {
        assert!(find(&h, label).is_none(), "{label}");
    }
    assert!(
        find(
            &h,
            "Your Cricut Design Space sets the material and the cut settings."
        )
        .is_some()
    );
    no_speed_or_force(&h);
    assert!(starts(&h, "Last good cut").is_none() && find(&h, material_card::NO_GOOD).is_none());

    // A pen: its own speed and force, one pass, no blade.
    file_output_format(&s, "file-output-gpgl-cameo2");
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    run(&s, "job.set_overrides", json!({ "passes": 2 }));
    let id = step(&s).id.0;
    set_step(&s, json!({ "id": id, "tool": "pen" }));
    set_step(&s, json!({ "id": id, "speed": 5, "force": 10 }));
    h.run_plan();
    let shown = values(&h);
    assert_eq!(shown[..3], [on("5"), on("10"), on("1")]);
    assert!(shown[3].1, "the blade is dimmed");
    assert_eq!(planned(&mut h), (5, 10, 1), "what is sent");
    let blade = find(&h, "Blade").unwrap();
    assert!(says(&mut h, &blade, job::PEN_NO_BLADE));
    let passes = find(&h, "Passes").unwrap();
    assert!(says(&mut h, &passes, material_card::PEN_ONE_PASS));
    let this_job = starts(&h, "This job: speed 5, force 10").unwrap();
    assert!(!this_job.text.contains("2 passes"), "{this_job:?}");
    assert!(
        find(&h, material_card::NO_GOOD).is_none(),
        "a pen cuts nothing"
    );
}

#[test]
fn the_rail_names_the_material_and_what_is_sent() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    card_design(&s);
    let mut h = prepare_at(&dir, &s, 1000.0);
    let name = s.lock().unwrap().materials.data.material_ref(CARD).unwrap();
    let name = name.display_name();
    let rail = |h: &AppHarness| {
        starts(h, "Open the Material panel.")
            .expect("the rail")
            .text
    };
    assert_eq!(
        rail(&h),
        format!("Open the Material panel. {name} \u{b7} speed 3 \u{b7} force 18")
    );
    file_output_format(&s, "file-output-hpgl");
    run(&s, "job.set_plotter", json!({ "id": "file-output-hpgl" }));
    h.run_plan();
    assert_eq!(rail(&h), format!("Open the Material panel. {name}"));
    // The card is one click away, and a second click of the same hand
    // presses nothing on it.
    let before = step(&s);
    let ctx = h.ctx.clone();
    ctx.options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    let at = starts(&h, "Open the Material panel.").unwrap().at.center();
    double_click_at(&mut h, at);
    h.run_plan();
    find(&h, &rails::collapse_name(SidePanel::Material)).expect("the open card");
    assert_eq!(step(&s), before);
}

#[test]
fn without_a_material_the_card_says_what_to_do() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    let own = plotters.join("gone.toml");
    std::fs::write(
        &own,
        "id = \"gone\"\nname = \"Gone\"\ninherits = \"silhouette-cameo-2\"\n",
    )
    .unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_plotter", json!({ "id": "gone" }));
    let mut h = prepare(&dir, &s);
    assert!(find(&h, text::USE_THIS).is_some() || find(&h, text::IN_USE).is_some());
    // The plotter preset is gone: a material is picked, a machine is not.
    std::fs::remove_file(&own).unwrap();
    s.lock().unwrap().profiles.reload().unwrap();
    h.run_plan();
    assert!(find(&h, cut::NO_PLOTTER).is_some(), "{:#?}", lines(&h));
    assert!(find(&h, material_card::PICK_FIRST).is_none());
    assert!(find(&h, cut_bar::EDIT_MATERIAL).is_none(), "nothing else");
    // Neither the material nor the default one is on this computer.
    run(&s, "job.set_plotter", json!({ "id": CAMEO }));
    {
        let mut g = s.lock().unwrap();
        g.prefs.default_material = "no-such".into();
        let st = g.doc_mut().document.job.primary_mut();
        st.material_id = "nowhere".into();
        st.material_type = String::new();
        st.material_name = String::new();
    }
    h.run_plan();
    assert!(
        find(&h, material_card::PICK_FIRST).is_some(),
        "{:#?}",
        lines(&h)
    );
    assert!(find(&h, cut_bar::EDIT_MATERIAL).is_none(), "nothing else");
}

// ------------------------------------------------- the last good cut

#[test]
fn the_last_good_cut_is_one_on_this_machine() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    run(&s, "job.set_material", json!({ "id": CARD }));
    let mut h = prepare(&dir, &s);
    let none = find(&h, material_card::NO_GOOD).expect("the text without one");
    assert!(says(&mut h, &none, material_card::NO_GOOD_CARD));

    let here = "file-output-gpgl-cameo2";
    good_cut(dir.path(), "good", here, 18, 1, json!({}));
    good_cut(
        dir.path(),
        "elsewhere",
        "silhouette-cameo-4",
        30,
        1,
        json!({}),
    );
    // A newer one here that was rated bad.
    good_cut(dir.path(), "bad", here, 9, 1, json!({}));
    let path = flatcraft_engine::cutlog::path(dir.path());
    let log = std::fs::read_to_string(&path).unwrap();
    let mut all: Vec<String> = log.lines().map(str::to_string).collect();
    let last = all.last_mut().unwrap();
    *last = last.replace("\"worked\"", "\"too_shallow\"");
    std::fs::write(&path, all.join("\n") + "\n").unwrap();
    wait_until(&mut h, |a| {
        a.session.lock().unwrap().cut_log().entries.len() < 3
    });
    h.run_plan();
    let line = starts(&h, "Last good cut").expect("the line");
    assert_eq!(
        line.text,
        "Last good cut: 3 Dec 2026, speed 3, force 18, 1 pass"
    );
    let card = "Your newest cut of this material on this machine that you rated Worked: \"Fox\".";
    assert!(says(&mut h, &line, card));
}

/// A cut on an HPGL cutter got no force and no speed: only the day and the
/// passes are known. Such a cutter has no material machine, and its good
/// cuts count all the same.
#[test]
fn a_good_cut_on_an_hpgl_cutter_names_no_force() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let shed = add_machine(&s, JINKA, "Shed", None);
    import_square(&s);
    run(&s, "job.set_plotter", json!({ "id": JINKA }));
    run(&s, "job.set_material", json!({ "id": CARD }));
    let extra = json!({ "language": "hpgl", "machine_id": shed.0 });
    good_cut(dir.path(), "good", JINKA, 18, 2, extra);
    // As FlatCraft writes it: no model for this cutter.
    let path = flatcraft_engine::cutlog::path(dir.path());
    let log = std::fs::read_to_string(&path).unwrap();
    let log = log.replace("\"machine\":\"silhouette-cameo-2\"", "\"machine\":\"\"");
    std::fs::write(&path, log).unwrap();
    let h = prepare(&dir, &s);
    let line = starts(&h, "Last good cut").expect("the line").text;
    assert_eq!(line, "Last good cut: 3 Dec 2026, 2 passes");
    no_speed_or_force(&h);
    let e: CutEntry = s.lock().unwrap().cut_log().entries[0].clone();
    assert_eq!(good_line(&e), line);
}

// ------------------------------------------------- the buttons

/// A design of one rectangle in the corner of the 12x12 mat, `w` x `h` mm.
fn design(s: &SharedSession, w: f64, h: f64) {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="300mm" height="300mm" viewBox="0 0 300 300"><rect x="6" y="6" width="{w}" height="{h}"/></svg>"#
    );
    run(s, "object.import_svg", json!({ "svg": svg, "name": "d" }));
    run(s, "job.set_material", json!({ "id": "copy-paper" }));
}

fn docs_and_steps(s: &SharedSession) -> (usize, usize) {
    let g = s.lock().unwrap();
    (g.docs.len(), g.docs[0].document.job.steps.len())
}

#[test]
fn the_ladder_button_adds_a_ladder_or_opens_a_project() {
    // Room on the mat.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    design(&s, 50.0, 50.0);
    let mut h = prepare(&dir, &s);
    press(&mut h, text::LADDER);
    assert_eq!(docs_and_steps(&s), (1, 2), "a step in the design");
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);

    // A full mat.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    design(&s, 285.0, 285.0);
    let mut h = prepare(&dir, &s);
    press(&mut h, text::LADDER_NEW);
    assert_eq!(docs_and_steps(&s), (2, 1), "a project of its own");
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
    assert!(
        s.lock().unwrap().cut_log().entries.is_empty(),
        "nothing sent"
    );

    // Why there is none.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    design(&s, 50.0, 50.0);
    add_machine(&s, EXPORT, "Cricut", None);
    add_machine(&s, JINKA, "Shed", None);
    let mut h = prepare(&dir, &s);
    let dim = |h: &mut AppHarness, why: &str| {
        h.run_plan();
        let b = button(h, text::LADDER);
        assert!(b.dimmed, "{why}");
        assert!(says(h, &b, why), "{why}");
    };
    for preset in [EXPORT, JINKA] {
        run(&s, "job.set_plotter", json!({ "id": preset }));
        dim(&mut h, engine_materials::LADDER_NEEDS_MACHINE);
    }
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    let id = step(&s).id.0;
    set_step(&s, json!({ "id": id, "tool": "pen" }));
    dim(&mut h, job::PEN_VALUES_WHY);
    set_step(&s, json!({ "id": id, "tool": "blade" }));
    while docs_and_steps(&s).1 < flatcraft_core::document::MAX_STEPS {
        run(&s, "steps.add", json!({}));
    }
    dim(&mut h, flatcraft_engine::steps::TOO_MANY);
}

#[test]
fn edit_this_material_goes_to_materials() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    card_design(&s);
    let mut h = prepare(&dir, &s);
    let b = button(&h, "Edit this material");
    let name = s.lock().unwrap().materials.data.material_ref(CARD).unwrap();
    assert!(says(
        &mut h,
        &b,
        &format!(
            "Goes to Materials with {} picked: your setting, what FlatCraft suggests, its facts and your notes. A built-in material stays as it is: make your own copy there to change its facts.",
            name.display_name()
        )
    ));
    press(&mut h, "Edit this material");
    assert_eq!(app(&h).ui.workspace, Workspace::Materials);
    assert_eq!(app(&h).ui.materials.selected.as_deref(), Some(CARD));
    assert_eq!(app(&h).ui.place, Workspace::Prepare);
    let back = h
        .get_by_role_and_label(Role::Button, "Back to Prepare")
        .rect();
    click_at(&mut h, back.center());
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
}

/// The second click of a double-click falls on a row of the list there: it
/// puts no other material on the step.
#[test]
fn a_double_click_on_edit_puts_no_material_on_the_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    card_design(&s);
    let mut h = prepare(&dir, &s);
    let ctx = h.ctx.clone();
    ctx.options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    for _ in 0..12 {
        h.step();
    }
    let at = button(&h, cut_bar::EDIT_MATERIAL).at.center();
    h.hover_at(at);
    h.step();
    double_click_at(&mut h, at);
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Materials);
    let on_a_row = h
        .query_all_by_role(Role::ListItem)
        .any(|n| n.rect().contains(at));
    assert!(on_a_row, "the second click falls on a row");
    assert_eq!(step(&s).material_id, CARD);
}

// ------------------------------------------------- what a click counts for

/// What a click on the card can change.
fn state(s: &SharedSession) -> (serde_json::Value, usize) {
    let g = s.lock().unwrap();
    let job = serde_json::to_value(&g.docs[0].document.job).unwrap();
    (job, g.docs.len())
}

/// Presses `name`, with `meanwhile` just before the press or, with `down`,
/// while the button is down. Returns what stood before the release and what
/// stands after it.
fn click_with(
    h: &mut AppHarness,
    s: &SharedSession,
    name: &str,
    down: bool,
    meanwhile: impl Fn(),
) -> ((serde_json::Value, usize), (serde_json::Value, usize)) {
    let at = button(h, name).at.center();
    h.hover_at(at);
    h.run_plan();
    if !down {
        meanwhile();
    }
    h.drag_at(at);
    h.step();
    if down {
        meanwhile();
        h.step();
    }
    let before = state(s);
    h.drop_at(at);
    h.step();
    h.step();
    (before, state(s))
}

/// An agent changes the force just before the press or while the button is
/// down: nothing is done and one notice says so. The next click counts and
/// takes the notice away.
#[test]
fn a_click_on_the_card_counts_for_what_the_person_saw() {
    for name in [text::USE_THIS, job::BACK_TO_SETTING, text::LADDER] {
        for down in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let s = session(&dir);
            card_design(&s);
            run(&s, "job.set_overrides", json!({ "force": 21 }));
            let mut h = prepare(&dir, &s);
            let agent = || {
                run(&s, "job.set_overrides", json!({ "force": 30 }));
            };
            let (before, after) = click_with(&mut h, &s, name, down, agent);
            assert_eq!(after, before, "{name}, down: {down}");
            assert_eq!(notices(&h), [text::MISSED], "{name}, down: {down}");
            h.run_plan();
            let (before, after) = click_with(&mut h, &s, name, down, || ());
            assert_ne!(after, before, "{name}: the next click counts");
            assert!(!notices(&h).contains(&text::MISSED.to_string()), "{name}");
        }
    }
}

/// "Use this" adds a line above itself, so the buttons move: a double-click
/// does what the first click said, and no more.
#[test]
fn a_double_click_on_the_card_counts_once() {
    for name in [text::USE_THIS, text::LADDER] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        card_design(&s);
        let mut h = prepare(&dir, &s);
        let ctx = h.ctx.clone();
        ctx.options_mut(|o| o.input_options.max_double_click_delay = 2.0);
        for _ in 0..12 {
            h.step();
        }
        let undo = undo_len(&s);
        let at = button(&h, name).at.center();
        h.hover_at(at);
        h.step();
        double_click_at(&mut h, at);
        h.run_plan();
        assert_eq!(undo_len(&s), undo + 1, "{name}");
        assert_eq!(notices(&h), Vec::<String>::new(), "{name}");
    }
}

/// A speed still typed in the bar is the person's own change: the click on
/// the card that ends the typing counts.
#[test]
fn a_click_out_of_a_field_of_the_bar_counts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    card_design(&s);
    let mut h = prepare(&dir, &s);
    let speed = h
        .get_by_role_and_label(Role::TextInput, "Speed")
        .rect()
        .center();
    double_click_at(&mut h, speed);
    h.run_plan();
    h.event(egui::Event::Text("7".into()));
    h.run_plan();
    // Longer than a double-click takes.
    for _ in 0..4 {
        h.step();
    }
    press(&mut h, text::USE_THIS);
    assert_eq!(notices(&h), Vec::<String>::new());
    let sug = {
        let ctx = h.ctx.clone();
        let sn = flatcraft::ui::prepare::snapshot_with(app_mut(&mut h), &ctx, false);
        sn.suggestion.unwrap()
    };
    let st = step(&s);
    assert_eq!((st.speed, st.force), (Some(sug.speed), Some(sug.force)));
}

// ------------------------------------------------- cost and place

#[test]
fn the_card_is_not_worked_out_on_every_frame() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    card_design(&s);
    let mut h = prepare(&dir, &s);
    let builds = |h: &AppHarness| {
        let c = &app(h).ui.cut;
        (c.material_card.builds(), c.recall_builds)
    };
    let before = builds(&h);
    assert!(
        before.0.0 >= 1 && before.0.1 >= 1 && before.1 >= 1,
        "{before:?}"
    );
    for i in 0..10 {
        // The pointer moves over the card and the canvas.
        h.hover_at(egui::pos2(40.0 + 60.0 * i as f32, 400.0));
        h.step();
    }
    assert_eq!(builds(&h), before);
    // A new value is worked out once.
    run(&s, "job.set_overrides", json!({ "force": 21 }));
    h.run_plan();
    assert_eq!(builds(&h).1, before.1 + 1);
    assert_eq!(builds(&h).0.0, before.0.0 + 1);
    // Folded, the ladder is not read at all.
    let panels = &mut app_mut(&mut h).ui.prepare.panels;
    panels.set_collapsed(SidePanel::Material, true);
    h.run_plan();
    let before = builds(&h).0;
    run(&s, "job.set_overrides", json!({ "force": 22 }));
    h.run_plan();
    assert_eq!(builds(&h).0, before);
}

/// The card opens, folds and is dragged wide: Send and the plan do not move,
/// and the canvas stays useful.
#[test]
fn the_card_moves_neither_send_nor_the_plan() {
    for w in [900.0, 1300.0, 1700.0] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        card_design(&s);
        let mut h = prepare_at(&dir, &s, w);
        let send = |h: &AppHarness| {
            h.get_by_role_and_label(Role::Button, "Send to File Output")
                .rect()
        };
        let set = |h: &mut AppHarness, folded: bool| {
            let panels = &mut app_mut(h).ui.prepare.panels;
            panels.set_collapsed(SidePanel::Material, folded);
            h.run_plan();
        };
        set(&mut h, true);
        let (at, right) = (send(&h), app(&h).ui.cut.canvas_rect.right());
        let folded = app(&h).ui.cut.canvas_rect.left();
        set(&mut h, false);
        assert_eq!(send(&h), at, "{w}");
        let open = app(&h).ui.cut.canvas_rect.left();
        assert_eq!(open - folded, metrics::LEFT_PANEL_W - rails::RAIL_W, "{w}");
        assert_eq!(app(&h).ui.cut.canvas_rect.right(), right, "{w}");
        // Its edge, as far as the hand goes.
        let handles = h.query_all_by_label("Resize panel").map(|n| n.rect());
        let edge = handles
            .map(|r| r.center())
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .expect("an edge to drag");
        // On the card's side: the canvas starts at the edge itself.
        let edge = edge - egui::vec2(2.0, 0.0);
        h.hover_at(edge);
        h.run_plan();
        h.drag_at(edge);
        h.run_plan();
        h.hover_at(egui::pos2(w - 10.0, edge.y));
        h.run_plan();
        h.drop_at(egui::pos2(w - 10.0, edge.y));
        h.run_plan();
        assert_eq!(send(&h), at, "{w}: dragged");
        let canvas = app(&h).ui.cut.canvas_rect;
        assert_eq!(canvas.right(), right, "{w}: dragged");
        assert!(canvas.width() >= 360.0, "{w}: {canvas:?}");
        // There is nothing to give in the smallest window.
        assert_eq!(canvas.left() > open + 8.0, w > 900.0, "{w}: {canvas:?}");
    }
    let p = panel::panel(SidePanel::Material);
    assert_eq!(p.leaves, material_card::LEAVES);
}
