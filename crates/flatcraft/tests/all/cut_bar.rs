//! The Cut bar and the one-screen Cut workspace, driven through
//! egui_kittest.

use crate::common;
use common::RunPlan;

use std::time::{Duration, Instant};

use common::{AppHarness, app, app_mut, harness, harness_sized, import_square, session, undo_len};
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::collapse::{self, Level};
use flatcraft::ui::cut_bar::{self, BarGroup};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

fn to_cut(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Prepare;
    h.run_plan();
}

/// Steps frames until `found` holds; fails after a few seconds.
fn wait(h: &mut AppHarness, what: &str, found: impl Fn(&AppHarness) -> bool) {
    let start = Instant::now();
    while !found(h) {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{what} did not show"
        );
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn no_tooltip_delay(h: &mut AppHarness) {
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
}

fn type_into(h: &mut AppHarness, label: &str, text: &str) {
    h.get_by_label(label).click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    h.get_by_label(label).type_text(text);
    h.run_plan();
    h.key_press(egui::Key::Enter);
    h.run_plan();
}

/// A square on File Output, in Cut.
fn cut_with_square() -> (tempfile::TempDir, SharedSession, AppHarness) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    (dir, s, h)
}

#[test]
fn cut_bar_has_machine_material_mirror_cut_order_weeding_show() {
    let (_d, _s, h) = cut_with_square();
    for g in cut_bar::GROUPS {
        let r = h.get_by_label(&cut_bar::footer_name(g)).rect();
        assert!(r.width() > 0.0, "{g:?}");
    }
    let names: Vec<&str> = cut_bar::GROUPS.iter().map(|g| g.title()).collect();
    assert_eq!(
        names,
        [
            "Machine",
            "Material",
            "Mirror",
            "Cut order",
            "Weeding",
            "Show"
        ]
    );
    for name in [
        "Machine",
        "Mat",
        "Material",
        "Speed",
        "Force",
        "Passes",
        "Strategy",
        "Weed box",
        "Weed lines",
    ] {
        assert!(h.query_by_label(name).is_some(), "{name}");
    }
    for name in cut_bar::SHOW_NAMES {
        let n = h.get_by_role_and_label(Role::CheckBox, name);
        assert!(n.rect().width() > 0.0, "{name}");
    }
    // Left to right, in the bar's order, with the Debug switch at the end.
    let x: Vec<f32> = cut_bar::GROUPS
        .iter()
        .map(|g| h.get_by_label(&cut_bar::footer_name(*g)).rect().left())
        .collect();
    assert!(x.windows(2).all(|w| w[0] < w[1]), "{x:?}");
    let debug = h.get_by_label("Debug panel").rect();
    assert!(debug.left() > *x.last().unwrap());
    // No step tabs any more.
    for old in ["Device & Material", "Path", "Simulate", "Send"] {
        assert!(h.query_by_role_and_label(Role::Tab, old).is_none(), "{old}");
    }
}

#[test]
fn bar_speed_writes_one_undo_step_and_shows_the_change_dot() {
    let (_d, s, mut h) = cut_with_square();
    let undo = undo_len(&s);
    type_into(&mut h, "Speed", "3");
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().speed,
        Some(3)
    );
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    // Changed from the material's value: named so, and the dot is painted
    // in the change colour beside the field.
    let f = h.get_by_label("Speed (modified)").rect();
    let changed = app(&h).tokens.changed;
    let dot = common::painted(&h).into_iter().any(|sh| match sh {
        egui::Shape::Circle(c) => {
            c.fill == changed && c.center.x > f.right() && (c.center.y - f.center().y).abs() < 4.0
        }
        _ => false,
    });
    assert!(dot, "no change dot beside Speed");
}

#[test]
fn bar_reset_returns_to_the_preset() {
    let (_d, s, mut h) = cut_with_square();
    run(&s, "job.set_overrides", json!({ "speed": 3 }));
    h.run_plan();
    let undo = undo_len(&s);
    no_tooltip_delay(&mut h);
    let at = h.get_by_label("Speed (modified)").rect().center();
    h.hover_at(at);
    wait(&mut h, "the Speed card", |h| {
        h.query_by_label("Reset speed").is_some()
    });
    // The card stays open while the pointer moves onto its button.
    let b = h.get_by_label("Reset speed").rect().center();
    let mid = at + (b - at) / 2.0;
    h.hover_at(mid);
    h.step();
    h.hover_at(b);
    h.step();
    h.get_by_label("Reset speed").click();
    h.run_plan();
    assert_eq!(s.lock().unwrap().doc().document.job.primary().speed, None);
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    assert!(h.query_by_label("Speed (modified)").is_none());
    assert!(h.query_by_label("Speed").is_some());
}

/// A session with a user plotter `auto` (inherits File Output) whose blade
/// depth is set automatically.
fn auto_blade_session(dir: &tempfile::TempDir) -> SharedSession {
    let plotters = dir.path().join("profiles").join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("auto.toml"),
        "id = \"auto\"\nname = \"Auto blade\"\ninherits = \"file-output-gpgl-cameo2\"\n[capabilities]\ntrack_enhancing = true\nregistration_marks = true\nauto_blade = true\n",
    )
    .unwrap();
    session(dir)
}

#[test]
fn blade_shows_only_without_auto_blade() {
    let dir = tempfile::tempdir().unwrap();
    let s = auto_blade_session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    // File Output imitates the Cameo 2, whose blade is set by hand: the
    // material's hint shows.
    let texts = texts_of(&common::painted(&h));
    assert!(texts.contains(&"blade 2".to_string()), "{texts:?}");
    let blade = h.get_by_label("Blade");
    assert_eq!(blade.accesskit_node().value().as_deref(), Some("blade 2"));
    run(&s, "job.set_plotter", json!({ "id": "auto" }));
    h.run_plan();
    assert!(h.query_by_label("Blade").is_none());
    assert_eq!(app(&h).ui.cut.plan.as_ref().map(|p| p.is_ok()), Some(true));
}

/// A blade without a cap with numbers has no depth to show: that of an HPGL
/// cutter.
#[test]
fn an_hpgl_cutter_shows_no_blade_depth() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let m = common::held::add_machine(&s, "jinka-xl-pro-721", "Garage", None);
    run(&s, "job.set_plotter", json!({ "id": "jinka-xl-pro-721" }));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    assert!(h.query_by_label("Blade").is_none());
    // With two blades it is the list to pick one from, by their names.
    let new = flatcraft_engine::machine_tools::NewTool::Blade {
        angle_deg: 60.0,
        offset_mm: 0.38,
        numbered_cap: false,
        name: "Sixty".into(),
    };
    s.lock().unwrap().add_tool(&m, new, Some(45.0)).unwrap();
    h.run_plan();
    h.run_plan();
    let blade = h.get_by_role_and_label(Role::ComboBox, "Blade");
    let shown = blade.accesskit_node().value().unwrap_or_default();
    assert!(shown.starts_with("45° blade"), "{shown}");
    assert!(!shown.contains("set to"), "{shown}");
}

/// The shapes painted on the canvas last frame.
fn canvas_shapes(h: &AppHarness) -> Vec<egui::Shape> {
    let c = app(h).ui.cut.canvas_rect;
    common::painted(h)
        .into_iter()
        .filter(|s| c.contains_rect(s.visual_bounding_rect()))
        .collect()
}

fn texts_of(shapes: &[egui::Shape]) -> Vec<String> {
    shapes
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
            _ => None,
        })
        .collect()
}

/// Clicks the Show switch `name`.
fn switch(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::CheckBox, name).click();
    h.run_plan();
}

#[test]
fn show_toggles_hide_order_travel_weed_and_kept() {
    let (_d, s, mut h) = cut_with_square();
    run(&s, "job.set_weeding", json!({ "box": true }));
    h.run_plan();
    let all = canvas_shapes(&h).len();
    assert!(texts_of(&canvas_shapes(&h)).contains(&"1".to_string()));
    // Order: the numbers go.
    switch(&mut h, "Order numbers");
    assert!(!app(&h).ui.cut.show.order);
    let no_order = canvas_shapes(&h);
    assert!(!texts_of(&no_order).contains(&"1".to_string()));
    assert!(no_order.len() < all);
    // Travel, weed and kept each take shapes away.
    let mut before = no_order.len();
    for name in ["Travel", "Weed paths", "Kept and waste"] {
        switch(&mut h, name);
        let now = canvas_shapes(&h).len();
        assert!(now < before, "{name}: {now} of {before}");
        before = now;
    }
    let show = app(&h).ui.cut.show;
    assert!(!show.travel && !show.weed && !show.kept);
    // The grid is Prepare's switch.
    switch(&mut h, "Grid");
    assert!(!app(&h).ui.prepare.show_grid);
    // Nothing of it changes the cut.
    assert!(s.lock().unwrap().doc().document.job.primary().weed.weed_box);
}

/// With nothing planned, the switches of the plan are dimmed with the
/// reason; the grid still works.
#[test]
fn show_switches_are_dimmed_without_a_plan() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    let dimmed = |h: &AppHarness, name: &str| {
        h.get_by_role_and_label(Role::CheckBox, name)
            .accesskit_node()
            .is_disabled()
    };
    assert!(!dimmed(&h, "Grid"));
    assert!(!dimmed(&h, "Material colours"), "it needs no plan");
    for name in ["Order numbers", "Travel", "Weed paths", "Kept and waste"] {
        assert!(dimmed(&h, name), "{name}");
    }
    import_square(&s);
    h.run_plan();
    for name in ["Order numbers", "Travel", "Kept and waste"] {
        assert!(!dimmed(&h, name), "{name}");
    }
}

#[test]
fn cut_bar_folds_like_the_ribbon() {
    let mut last = Level::Full;
    for width in [1400.0f32, 1024.0, 800.0, 640.0] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        let mut h = harness_sized(&dir, s, [width, 700.0], 8, |a| a);
        to_cut(&mut h);
        let level = collapse::level(&h.ctx, cut_bar::bar_id()).expect("drawn");
        // It stays as it is.
        h.step();
        assert_eq!(collapse::level(&h.ctx, cut_bar::bar_id()), Some(level));
        let n = |l: Level| match l {
            Level::Full => 0,
            Level::Measure => 0,
            Level::Folded(n) => n,
        };
        assert!(n(level) >= n(last), "{width}: {level:?} after {last:?}");
        if width >= 1400.0 {
            assert_eq!(level, Level::Full);
        } else {
            assert!(matches!(level, Level::Folded(_)), "{width}: {level:?}");
        }
        last = level;
        let window = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 700.0));
        let debug = h.get_by_label("Debug panel").rect();
        assert!(window.contains_rect(debug), "{width}");
        // Machine never folds into a tile: its fields stay.
        for name in ["Machine", "Mat"] {
            let r = h.get_by_label(name).rect();
            assert!(
                window.contains_rect(r) && r.right() <= debug.left(),
                "{width}: {name}"
            );
        }
        // Every group is on the bar: as a footer or as a tile.
        for g in cut_bar::GROUPS {
            let found = h.query_by_label(&cut_bar::footer_name(g)).is_some()
                || h.query_by_role_and_label(Role::Button, g.title()).is_some();
            assert!(found, "{width}: {g:?}");
        }
        // Folded, a tile opens its group: the fields are there.
        if h.query_by_label(&cut_bar::footer_name(BarGroup::Show))
            .is_none()
        {
            h.get_by_role_and_label(Role::Button, "Show").click();
            h.run_plan();
            assert!(
                h.query_by_role_and_label(Role::CheckBox, "Travel")
                    .is_some()
            );
        }
    }
    assert!(matches!(last, Level::Folded(n) if n >= 2), "{last:?}");
}

// ---------------------------------------------------------------- panel

use flatcraft::ui::cut;

#[test]
fn send_is_named_after_the_device() {
    let (_d, s, mut h) = cut_with_square();
    for (id, name) in [
        ("silhouette-cameo-2", "Send to Cameo 2"),
        ("file-output-gpgl-cameo2", "Send to File Output"),
        (
            "simulator:silhouette-cameo-2",
            "Send to Simulator (Silhouette Cameo 2)",
        ),
    ] {
        run(&s, "job.set_plotter", json!({ "id": id }));
        h.run_plan();
        let b = h.get_by_role_and_label(Role::Button, name);
        assert!(b.rect().width() > 0.0, "{id}");
    }
}

/// The line under the Send button, and whether the button can be pressed.
fn send_state(h: &AppHarness, button: &str, line: &str) -> bool {
    let b = h.get_by_role_and_label(Role::Button, button);
    let l = h.get_by_label(line).rect();
    assert!(l.top() >= b.rect().bottom(), "{line:?} under {button:?}");
    // At the bottom of the panel, under the canvas's top half.
    assert!(b.rect().top() > app(h).ui.cut.canvas_rect.center().y);
    !b.accesskit_node().is_disabled()
}

#[test]
fn send_reason_shows_under_the_button() {
    let (_d, s, mut h) = cut_with_square();
    assert!(send_state(&h, "Send to File Output", cut::READY_FILE));
    // No material: dimmed, and the line says what to do.
    s.lock()
        .unwrap()
        .doc_mut()
        .document
        .job
        .primary_mut()
        .material_id = "gone".into();
    // Its type and the default material are gone too: nothing can
    // stand in.
    s.lock().unwrap().prefs.default_material = "gone".into();
    s.lock()
        .unwrap()
        .doc_mut()
        .document
        .job
        .primary_mut()
        .material_type
        .clear();
    h.run_plan();
    assert!(!send_state(&h, "Send to File Output", cut::NO_MATERIAL));
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    h.run_plan();
    // A plotter on USB without a machine of it: Send says to add one.
    run(&s, "job.set_plotter", json!({ "id": "silhouette-cameo-2" }));
    h.run_plan();
    assert!(!send_state(&h, "Send to Cameo 2", cut::NO_MACHINE));
    // The simulator can be sent to.
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "simulator:silhouette-cameo-2" }),
    );
    h.run_plan();
    assert!(send_state(
        &h,
        "Send to Simulator (Silhouette Cameo 2)",
        cut::READY_SIMULATOR
    ));
}

/// The top of the Details header and the bottom of the panel's heading.
fn details_gap(h: &AppHarness) -> f32 {
    let details = h.get_by_role_and_label(Role::Button, "Details").rect();
    let heading = h.get_by_label("Collapse the Plan panel").rect();
    details.top() - heading.bottom()
}

#[test]
fn no_hint_cards_when_nothing_to_say() {
    let (dir, s, mut h) = cut_with_square();
    // A new material asks for a test cut first: a card.
    assert!(
        h.query_by_label(flatcraft::ui::materials::TEST_CUT_TITLE)
            .is_some()
    );
    let with_card = details_gap(&h);
    // Once cut, nothing is left to say: Details comes right under the
    // heading.
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    assert!(
        std::fs::read_dir(dir.path().join("output"))
            .unwrap()
            .count()
            > 0
    );
    assert!({
        let g = s.lock().unwrap();
        g.cut_log().has_cut(&g.materials.data, "copy-paper")
    });
    h.run_plan();
    assert!(
        h.query_by_label(flatcraft::ui::materials::TEST_CUT_TITLE)
            .is_none()
    );
    assert!(
        h.query_by_label_contains(flatcraft_engine::mirror::QUESTION)
            .is_none()
    );
    let gap = details_gap(&h);
    assert!(gap < with_card, "{gap} {with_card}");
    assert!(gap <= 2.0 * flatcraft::ui::metrics::SPACE_8, "{gap}");
}

#[test]
fn details_is_open_by_default() {
    let (_d, s, mut h) = cut_with_square();
    run(
        &s,
        "document.set_notes",
        json!({ "notes": "Tape the corners down." }),
    );
    h.run_plan();
    let details = h.get_by_role_and_label(Role::Button, "Details");
    assert_eq!(details.accesskit_node().data().is_expanded(), Some(true));
    for name in ["Paths", "Cut length", "Travel length", "Weed paths"] {
        // "Weed paths" is a Show switch too.
        let row = h
            .query_all_by_label(name)
            .any(|n| n.accesskit_node().role() != Role::CheckBox);
        assert!(row, "{name}");
    }
    assert!(h.query_by_label("Tape the corners down.").is_some());
    assert!(
        h.query_by_role_and_label(Role::Button, flatcraft::ui::troubleshoot::LABEL)
            .is_some()
    );
    for (name, _) in [cut::LEGEND_CUT, cut::LEGEND_TRAVEL, cut::LEGEND_KEPT] {
        assert!(h.query_all_by_label(name).next().is_some(), "{name}");
    }
    // It still folds, and folded its summary says the plan's numbers and
    // that the notes are in it.
    details.click();
    h.run_plan();
    let details = h.get_by_role_and_label(Role::Button, "Details");
    assert_eq!(details.accesskit_node().data().is_expanded(), Some(false));
    assert!(h.query_by_label("Cut length").is_none());
    let job = app(&h).ui.cut.job().unwrap();
    let summary = format!("1 path · {} · notes", cut::mm_text(job.plan.cut_mm));
    let painted = texts_of(&common::painted(&h));
    assert!(painted.contains(&summary), "{summary} in {painted:?}");
    // The fold lasts: leaving Cut and coming back keeps it folded.
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    to_cut(&mut h);
    let details = h.get_by_role_and_label(Role::Button, "Details");
    assert_eq!(details.accesskit_node().data().is_expanded(), Some(false));
}

#[test]
fn playback_always_present_in_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    // Nothing to send yet: the bar is there all the same.
    assert!(h.query_by_label("Toolpath").is_some());
    let canvas = app(&h).ui.cut.canvas_rect;
    import_square(&s);
    h.run_plan();
    assert!(app(&h).ui.cut.job().is_some());
    assert!(h.query_by_label("Toolpath").is_some());
    assert!(h.query_by_label("Play").is_some());
    // Nothing jumped when the plan landed.
    assert_eq!(app(&h).ui.cut.canvas_rect, canvas);
    let bar = h.get_by_label("Toolpath").rect();
    assert!(bar.top() >= canvas.bottom());
}

/// The slider under the plan says what it does, and on an empty design why
/// it is dimmed.
#[test]
fn the_slider_under_the_plan_has_a_card() {
    use flatcraft::ui::timeline::{PLAN_NOTHING, PLAN_SLIDER_CARD};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness(&dir, s.clone(), false);
    no_tooltip_delay(&mut h);
    to_cut(&mut h);
    let says = |h: &mut AppHarness, text: &str| {
        let slider = h.get_by_role_and_label(Role::Slider, "Toolpath");
        let at = slider.rect().center();
        h.hover_at(at);
        h.run_plan();
        h.run_plan();
        h.query_by_label_contains(text).is_some()
    };
    assert!(says(&mut h, PLAN_SLIDER_CARD) && says(&mut h, PLAN_NOTHING));
    h.hover_at(egui::pos2(1.0, 1.0));
    import_square(&s);
    h.run_plan();
    assert!(says(&mut h, PLAN_SLIDER_CARD) && !says(&mut h, PLAN_NOTHING));
}

/// Opens the list of the group `g` from its footer.
fn open_list(h: &mut AppHarness, g: BarGroup) {
    h.get_by_label(&cut_bar::footer_name(g)).click();
    h.run_plan();
}

/// Closes an open list with a click on the canvas, low on its left
/// side: a long list (the Material list) reaches below the canvas centre.
fn close_list(h: &mut AppHarness) {
    let c = app(h).ui.cut.canvas_rect;
    let at = egui::pos2(c.left() + 40.0, c.bottom() - 40.0);
    common::click_at(h, at);
    h.run_plan();
}

/// Whether a node named `name` shows, other than a Show switch (whose
/// names may match a row's: "Weed paths", "Travel").
fn shows(h: &AppHarness, name: &str) -> bool {
    let switch = cut_bar::SHOW_NAMES.contains(&name);
    h.query_all_by_label(name)
        .any(|n| !(switch && n.accesskit_node().role() == Role::CheckBox))
}

/// Where `name` is reachable: on the bar or in the panel as they show,
/// in one group's list, or in the opened Details.
fn reach(h: &mut AppHarness, name: &str) -> Option<String> {
    if shows(h, name) {
        return Some("shown".into());
    }
    for g in cut_bar::GROUPS {
        open_list(h, g);
        let found = shows(h, name);
        close_list(h);
        if found {
            return Some(format!("{} list", g.title()));
        }
    }
    let details = h.get_by_role_and_label(Role::Button, "Details");
    let open = details.accesskit_node().data().is_expanded() == Some(true);
    if !open {
        details.click();
        h.run_plan();
    }
    let found = shows(h, name);
    if !open {
        h.get_by_role_and_label(Role::Button, "Details").click();
        h.run_plan();
    }
    found.then(|| "Details".into())
}

/// Every value today's Device & Material, Path and Send steps showed is
/// reachable in the one Cut screen, at most one fold away: the Job
/// panel's settings, the transport, the Send step's job rows and the Path
/// step's plan rows and legend.
#[test]
fn every_cut_setting_is_reachable() {
    // A user file for the material that is skipped (a built-in preset
    // has its id), for the skipped-preset note.
    let dir = tempfile::tempdir().unwrap();
    let materials = dir.path().join("profiles/materials");
    std::fs::create_dir_all(&materials).unwrap();
    std::fs::write(
        materials.join("copy-paper.toml"),
        "id = \"copy-paper\"\nname = \"My paper\"\ninherits = \"vellum\"\n",
    )
    .unwrap();
    let s = session(&dir);
    import_square(&s);
    // One of the buttons shows the sent file in the file manager.
    let mut h = common::harness_with(&dir, s.clone(), |a| {
        a.with_revealer(common::FakeRevealer::default())
    });
    to_cut(&mut h);
    run(
        &s,
        "document.set_notes",
        json!({ "notes": "Tape the corners down." }),
    );
    // A cut with this material, for the "Last time" line.
    h.get_by_role_and_label(Role::Button, "Send to File Output")
        .click();
    h.run_plan();
    // The Job panel's other lines: the material's tips, the last cut
    // with it and its rate button.
    let (tips, last, rate) = {
        let g = s.lock().unwrap();
        let tips = g
            .materials
            .data
            .material_ref("copy-paper")
            .unwrap()
            .facts
            .tips
            .trim()
            .to_string();
        let log = g.cut_log();
        let entry = log.entries.last().unwrap().clone();
        (
            tips,
            flatcraft::ui::outcome::last_time_text(&entry),
            flatcraft::ui::outcome::rate_label(log.to_rate("copy-paper").unwrap()),
        )
    };
    // The Job panel's rows, by the same names.
    let mut names: Vec<&str> = flatcraft::ui::inspector::job::SETTINGS
        .iter()
        .map(|(_, n)| *n)
        .collect();
    names.extend([tips.as_str(), last.as_str(), rate.as_str()]);
    // Device & Material's Transport, the Send step's rows and the Path
    // step's plan rows and legend.
    names.extend([
        "Sends to",
        "Paths",
        "Weed paths",
        "Cut length",
        "Travel length",
        cut::LEGEND_CUT.0,
        cut::LEGEND_WEED.0,
        cut::LEGEND_TRAVEL.0,
        cut::LEGEND_KEPT.0,
        cut::LEGEND_WASTE.0,
        "Tape the corners down.",
        flatcraft::ui::troubleshoot::LABEL,
        flatcraft::ui::inspector::job::COMPARE,
        cut_bar::EDIT_MATERIAL,
    ]);
    let mut places = Vec::new();
    for name in names {
        let at = reach(&mut h, name);
        assert!(at.is_some(), "{name} is not reachable");
        places.push((name, at.unwrap()));
    }
    // The values used most are on the bar itself.
    for name in [
        "Machine",
        "Mat",
        "Material",
        "Speed",
        "Force",
        "Passes",
        "Strategy",
        "Weed box",
        "Weed lines",
    ] {
        let at = &places.iter().find(|(n, _)| *n == name).unwrap().1;
        assert_eq!(at, "shown", "{name}");
    }
}

#[test]
fn the_order_group_is_called_cut_order() {
    let (_d, _s, mut h) = cut_with_square();
    assert_eq!(BarGroup::CutOrder.title(), "Cut order");
    assert!(
        h.query_by_label(&cut_bar::footer_name(BarGroup::CutOrder))
            .is_some()
    );
    assert!(h.query_by_label("Order list").is_none());
    // Its card is about the order only.
    assert!(!BarGroup::CutOrder.card().to_lowercase().contains("weed"));
    // Its list holds the strategy comparison and nothing of weeding.
    open_list(&mut h, BarGroup::CutOrder);
    assert!(
        h.query_by_label(flatcraft::ui::inspector::job::COMPARE)
            .is_some()
    );
    for name in ["Box margin", "One box per object", "Line spacing"] {
        assert!(h.query_by_label(name).is_none(), "{name}");
    }
}

/// Whether the change dot is painted right of `field`, on its line.
fn dot_beside(h: &AppHarness, field: egui::Rect) -> bool {
    let changed = app(h).tokens.changed;
    common::painted(h).into_iter().any(|sh| match sh {
        egui::Shape::Circle(c) => {
            c.fill == changed
                && c.center.x > field.right()
                && c.center.x < field.right() + 24.0
                && (c.center.y - field.center().y).abs() < 4.0
        }
        _ => false,
    })
}

#[test]
fn weeding_sits_in_its_own_group() {
    use flatcraft_core::document::WeedLines;
    let (_d, s, mut h) = cut_with_square();
    let at = |g: BarGroup| cut_bar::GROUPS.iter().position(|x| *x == g).unwrap();
    assert_eq!(at(BarGroup::Weeding), at(BarGroup::CutOrder) + 1);
    // The switch and the combo are on the bar, inside the group.
    let group = h
        .get_by_label(&cut_bar::footer_name(BarGroup::Weeding))
        .rect();
    let switch = h.get_by_role_and_label(Role::CheckBox, "Weed box").rect();
    let lines = h.get_by_label("Weed lines").rect();
    for r in [switch, lines] {
        assert!(r.left() >= group.left() - 1.0 && r.right() <= group.right() + 1.0);
        assert!(r.bottom() <= group.top());
    }
    // A change is one undo step and shows the dot.
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::CheckBox, "Weed box").click();
    h.run_plan();
    assert!(s.lock().unwrap().doc().document.job.primary().weed.weed_box);
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    let switch = h
        .get_by_role_and_label(Role::CheckBox, "Weed box (modified)")
        .rect();
    assert!(dot_beside(&h, switch), "no change dot beside Weed box");
    h.get_by_label("Weed lines").click();
    h.run_plan();
    h.get_by_label("Both").click();
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().weed.lines,
        WeedLines::Both
    );
    assert_eq!(undo_len(&s), undo + 2, "one undo step");
    let lines = h.get_by_label("Weed lines (modified)").rect();
    assert!(dot_beside(&h, lines), "no change dot beside Weed lines");
    // The footer lists the three other values; each change is one step,
    // with the dot and the way back.
    open_list(&mut h, BarGroup::Weeding);
    for name in ["Box margin", "One box per object", "Line spacing"] {
        assert!(h.query_by_label(name).is_some(), "{name}");
    }
    type_into(&mut h, "Box margin", "4");
    assert_eq!(
        s.lock()
            .unwrap()
            .doc()
            .document
            .job
            .primary()
            .weed
            .margin_mm,
        4.0
    );
    assert_eq!(undo_len(&s), undo + 3, "one undo step");
    assert!(h.query_by_label("Box margin (modified)").is_some());
    h.get_by_label("One box per object").click();
    h.run_plan();
    assert!(
        s.lock()
            .unwrap()
            .doc()
            .document
            .job
            .primary()
            .weed
            .per_object
    );
    assert_eq!(undo_len(&s), undo + 4, "one undo step");
    // The list stays open while its values change.
    assert!(h.query_by_label("Line spacing").is_some());
    h.get_by_label("Reset box margin").click();
    h.run_plan();
    assert_eq!(
        s.lock()
            .unwrap()
            .doc()
            .document
            .job
            .primary()
            .weed
            .margin_mm,
        flatcraft_core::document::WeedSettings::default().margin_mm
    );
    assert_eq!(undo_len(&s), undo + 5, "one undo step");
}

#[test]
fn weeding_values_are_dimmed_when_off() {
    use flatcraft::ui::settings::{WEED_BOX_OFF, WEED_LINES_OFF, WEEDING_OFF};
    let (_d, s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    let dimmed = |h: &AppHarness, name: &str| h.get_by_label(name).accesskit_node().is_disabled();
    open_list(&mut h, BarGroup::Weeding);
    // Both off: all three dimmed, and the card says what to do.
    for name in ["Box margin", "One box per object", "Line spacing"] {
        assert!(dimmed(&h, name), "{name}");
    }
    let at = h.get_by_label("Box margin").rect().center();
    h.hover_at(at);
    wait(&mut h, "the reason", |h| {
        h.query_by_label_contains(WEEDING_OFF).is_some()
    });
    close_list(&mut h);
    // The box on: its values come alive; the lines' spacing stays dimmed.
    run(&s, "job.set_weeding", json!({ "box": true }));
    h.run_plan();
    open_list(&mut h, BarGroup::Weeding);
    assert!(!dimmed(&h, "Box margin"));
    assert!(!dimmed(&h, "One box per object"));
    assert!(dimmed(&h, "Line spacing"));
    let at = h.get_by_label("Line spacing").rect().center();
    h.hover_at(at);
    wait(&mut h, "the reason", |h| {
        h.query_by_label_contains(WEED_LINES_OFF).is_some()
    });
    close_list(&mut h);
    // Lines only: the spacing and the margin work, one box per object
    // waits for the box.
    run(
        &s,
        "job.set_weeding",
        json!({ "box": false, "lines": "horizontal" }),
    );
    h.run_plan();
    open_list(&mut h, BarGroup::Weeding);
    assert!(!dimmed(&h, "Line spacing"));
    assert!(!dimmed(&h, "Box margin"));
    assert!(dimmed(&h, "One box per object"));
    let at = h.get_by_label("One box per object").rect().center();
    h.hover_at(at);
    wait(&mut h, "the reason", |h| {
        h.query_by_label_contains(WEED_BOX_OFF).is_some()
    });
    // The same card as in the Job panel: a group gets one box.
    assert!(
        h.query_by_label_contains("A group counts as one object and gets one box.")
            .is_some()
    );
}

#[test]
fn the_weeding_group_folds_like_the_others() {
    // The fold order: Show first, then Weeding, then Cut order, then
    // Material; Machine only goes icon-only.
    let n = |g: BarGroup| cut_bar::fold_of(g);
    let (show, weed, order, material, machine) = (
        n(BarGroup::Show),
        n(BarGroup::Weeding),
        n(BarGroup::CutOrder),
        n(BarGroup::Material),
        n(BarGroup::Machine),
    );
    assert!(show.icons < weed.icons && weed.icons < order.icons);
    assert!(weed.tile.unwrap() < order.tile.unwrap());
    assert!(order.tile.unwrap() < material.tile.unwrap());
    assert!(machine.tile.is_none());
    for g in cut_bar::GROUPS {
        if g != BarGroup::Machine {
            assert!(n(g).icons < machine.icons, "{g:?} folds before Machine");
        }
    }
    let tile = |h: &AppHarness, g: BarGroup| {
        h.query_by_label(&cut_bar::footer_name(g)).is_none()
            && h.query_by_role_and_label(Role::Button, g.title()).is_some()
    };
    let mut folded = false;
    for width in [1400.0f32, 1024.0, 800.0, 640.0] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        let mut h = harness_sized(&dir, s, [width, 700.0], 8, |a| a);
        to_cut(&mut h);
        // Weeding is on the bar at every width: as a footer or a tile.
        let footer = h
            .query_by_label(&cut_bar::footer_name(BarGroup::Weeding))
            .is_some();
        assert!(footer || tile(&h, BarGroup::Weeding), "{width}");
        if width >= 1400.0 {
            assert!(footer, "{width}: full");
        }
        // It is a tile before Cut order and Material are.
        for later in [BarGroup::CutOrder, BarGroup::Material] {
            if tile(&h, later) {
                assert!(tile(&h, BarGroup::Weeding), "{width}: {later:?}");
            }
        }
        // As a tile, it opens its group: the switch, the combo and the
        // three values.
        if tile(&h, BarGroup::Weeding) {
            folded = true;
            h.get_by_role_and_label(Role::Button, "Weeding").click();
            h.run_plan();
            for name in [
                "Weed lines",
                "Box margin",
                "One box per object",
                "Line spacing",
            ] {
                assert!(h.query_by_label(name).is_some(), "{width}: {name}");
            }
            assert!(
                h.query_by_role_and_label(Role::CheckBox, "Weed box")
                    .is_some()
            );
        }
    }
    assert!(folded, "Weeding folds into its tile on a small window");
}

#[test]
fn open_in_materials_opens_the_material() {
    let (_d, _s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    open_list(&mut h, BarGroup::Material);
    for name in ["Blade depth", "Overcut", "Steady feed", "Corner mode"] {
        assert!(h.query_by_label(name).is_some(), "{name}");
    }
    // The material's lines sit in the list too.
    assert!(h.query_by_label_contains("Suggested:").is_some());
    let b = h.get_by_role_and_label(Role::Button, cut_bar::EDIT_MATERIAL);
    assert!(!b.accesskit_node().is_disabled());
    let card = cut_bar::edit_material_card("Copy paper");
    assert!(!card.contains('\u{2014}'));
    let at = b.rect().center();
    h.hover_at(at);
    wait(&mut h, "the card", |h| {
        h.query_by_label_contains("Opens Copy paper in Materials")
            .is_some()
    });
    h.get_by_role_and_label(Role::Button, cut_bar::EDIT_MATERIAL)
        .click();
    h.run_plan();
    assert_eq!(app(&h).ui.workspace, Workspace::Materials);
    let w = &app(&h).ui.materials;
    assert_eq!(w.selected.as_deref(), Some("copy-paper"));
    // No card promises a window that is already there, sends the person
    // to the Settings page that is gone, or promises a release.
    let job = flatcraft::ui::inspector::job::tips_card("Copy paper");
    for card in [card.as_str(), cut_bar::BLADE_CARD, &job] {
        assert!(!card.contains("comes with"), "{card}");
        assert!(!card.contains("in the presets."), "{card}");
        assert!(!card.contains("next FlatCraft"), "{card}");
    }
    assert!(job.contains("in Materials, under Your notes"), "{job}");
}

/// Steady feed in the Material list is read-only and says how to change
/// it: Copy paper is built in, so the person makes a copy.
#[test]
fn the_material_lists_steady_feed_is_read_only() {
    let (_d, _s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    open_list(&mut h, BarGroup::Material);
    let label = flatcraft::ui::profiles_window::STEADY_FEED;
    let node = h.get_by_role_and_label(Role::TextInput, label);
    assert!(node.accesskit_node().is_read_only());
    assert_eq!(node.accesskit_node().value().as_deref(), Some("Off"));
    let at = node.rect().center();
    h.hover_at(at);
    wait(&mut h, "the card", |h| {
        h.query_by_label_contains(flatcraft::ui::inspector::job::STEADY_COPY_TO_CHANGE)
            .is_some()
    });
}

/// An own material with Steady feed on, on File Output (a Cameo 2 at
/// heart): the Material list says "On", as the job sends it.
#[test]
fn the_material_lists_steady_feed_says_on_where_the_job_sends_it() {
    let (_d, s, mut h) = cut_with_square();
    let id = s
        .lock()
        .unwrap()
        .new_material(flatcraft_engine::materials::NewMaterial {
            name: "Steady vinyl".into(),
            type_id: "adhesive-vinyl-permanent".into(),
            facts: flatcraft_materials::model::FactsOverride {
                track_enhancing: Some(true),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    s.lock()
        .unwrap()
        .execute("job.set_material", json!({ "id": id }), Origin::User)
        .unwrap();
    h.run_plan();
    no_tooltip_delay(&mut h);
    open_list(&mut h, BarGroup::Material);
    let label = flatcraft::ui::profiles_window::STEADY_FEED;
    let node = h.get_by_role_and_label(Role::TextInput, label);
    assert_eq!(node.accesskit_node().value().as_deref(), Some("On"));
    let at = node.rect().center();
    h.hover_at(at);
    wait(&mut h, "the card", |h| {
        h.query_by_label_contains(flatcraft::ui::inspector::job::STEADY_EDIT_TO_CHANGE)
            .is_some()
    });
    let plan = s
        .lock()
        .unwrap()
        .execute("job.preview", json!({}), Origin::User)
        .unwrap();
    assert_eq!(plan["settings"]["track_enhancing"], json!(true));
}

#[test]
fn compare_strategies_opens_the_simulation_and_back() {
    let (_d, _s, mut h) = cut_with_square();
    open_list(&mut h, BarGroup::CutOrder);
    h.get_by_label(flatcraft::ui::inspector::job::COMPARE)
        .click();
    h.run_plan();
    assert!(app(&h).ui.cut.sim_view);
    assert!(h.query_by_label(cut::SIMULATION_TITLE).is_some());
    assert!(
        h.query_by_label("Time").is_some(),
        "the simulation's playback"
    );
    assert!(cut::SIMULATION_CARD.contains("drag knife"));
    // The Cut bar and the Send button stay.
    assert!(h.query_by_label("Strategy").is_some());
    assert!(
        h.query_by_role_and_label(Role::Button, "Send to File Output")
            .is_some()
    );
    h.get_by_role_and_label(Role::Button, cut::BACK_TO_JOB)
        .click();
    h.run_plan();
    assert!(!app(&h).ui.cut.sim_view);
    assert!(h.query_by_label("Toolpath").is_some());
}

/// The simulation view closes when Cut is left or another document
/// becomes active; in it, the Show switches of the plan are dimmed.
#[test]
fn the_simulation_view_closes_on_leaving_cut_or_the_document() {
    let (_d, s, mut h) = cut_with_square();
    let ctx = h.ctx.clone();
    let open = |h: &mut AppHarness| {
        app_mut(h).apply(&ctx, vec![flatcraft::ui::Action::ShowSimulation]);
        h.run_plan();
        assert!(app(h).ui.cut.sim_view);
    };
    open(&mut h);
    for name in cut_bar::SHOW_NAMES {
        let n = h.get_by_role_and_label(Role::CheckBox, name);
        assert_eq!(n.accesskit_node().is_disabled(), name != "Grid", "{name}");
    }
    // Prepare and back: closed.
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    h.run_plan();
    assert!(!app(&h).ui.cut.sim_view, "leaving Cut closes it");
    // Another document: closed.
    open(&mut h);
    run(&s, "document.new", json!({}));
    h.run_plan();
    assert!(!app(&h).ui.cut.sim_view, "another document closes it");
}

/// While the first plan is built, the Show switches say so.
#[test]
fn show_switches_wait_for_the_first_plan() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    let open = Arc::new(AtomicBool::new(false));
    let gate = open.clone();
    app_mut(&mut h).ui.cut.set_builder(move |input| {
        while !gate.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(2));
        }
        flatcraft_engine::job::build_classified(input)
    });
    no_tooltip_delay(&mut h);
    app_mut(&mut h).ui.workspace = Workspace::Prepare;
    for _ in 0..3 {
        h.step();
    }
    assert!(app(&h).ui.cut.planning());
    let at = h
        .get_by_role_and_label(Role::CheckBox, "Travel")
        .rect()
        .center();
    h.hover_at(at);
    wait(&mut h, "the planning reason", |h| {
        h.query_by_label(cut::PLANNING_SEND).into_iter().count() > 0
    });
    assert!(h.query_by_label(cut_bar::NO_PLAN).is_none());
    open.store(true, Ordering::SeqCst);
    common::wait_for_workers(&mut h);
}

/// A speed typed above the plotter's top is clamped, and the field's
/// card says so, as the Job panel does.
#[test]
fn a_speed_above_the_top_is_clamped_and_the_card_says_so() {
    let (_d, s, mut h) = cut_with_square();
    // A material that is not at the top speed already.
    run(
        &s,
        "job.set_material",
        json!({ "id": "adhesive-vinyl-permanent" }),
    );
    h.run_plan();
    type_into(&mut h, "Speed", "99");
    let top = s
        .lock()
        .unwrap()
        .profiles
        .plotter("file-output-gpgl-cameo2")
        .unwrap()
        .speed_range[1];
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().speed,
        Some(top)
    );
    assert!(app(&h).ui.prepare.speed_eleven.is_some());
    no_tooltip_delay(&mut h);
    let at = h.get_by_label("Speed (modified)").rect().center();
    h.hover_at(at);
    wait(&mut h, "the eleven note", |h| {
        h.query_by_label(flatcraft::ui::settings::ELEVEN).is_some()
    });
}

/// A pen without a speed of its own draws at that of a new pen step, not at
/// the one its material is cut with: the note about the clamped speed goes.
#[test]
fn the_note_of_a_clamped_speed_goes_with_the_speed_of_a_pen() {
    let (_d, s, mut h) = cut_with_square();
    // It is cut at the top speed.
    run(&s, "job.set_material", json!({ "id": "copy-paper" }));
    run(&s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    h.run_plan();
    type_into(&mut h, "Speed", "99");
    assert!(app(&h).ui.prepare.speed_eleven.is_some());
    run(&s, "job.set_overrides", json!({ "speed": null }));
    h.run_plan();
    assert_eq!(s.lock().unwrap().doc().document.job.primary().speed, None);
    assert!(app(&h).ui.prepare.speed_eleven.is_none());
}

#[test]
fn cut_texts_have_no_em_dash() {
    let (_d, s, mut h) = cut_with_square();
    let mut texts: Vec<String> = [
        cut_bar::MACHINE_CARD,
        cut_bar::ADD_HEADING,
        cut_bar::EXPORT_CARD,
        cut_bar::HPGL_CARD,
        flatcraft::ui::inspector::pattern::LADDER_HPGL_LINE,
        cut::ASKS_WHERE,
        flatcraft::ui::toasts::PICK_FOLDER,
        flatcraft::ui::toasts::PICK_FOLDER_CARD,
        flatcraft::ui::sends::PICK_CANCELLED,
        &flatcraft::ui::sends::agent_waits("File Output"),
        &flatcraft::ui::sends::folder_gone(std::path::Path::new("/tmp/x")),
        &flatcraft::ui::sends::picker_title("job", "File Output"),
        cut::NO_MACHINE,
        cut::EXPORT_NO_PLAN,
        cut::EXPORT_TITLE,
        cut_bar::BLADE_CARD,
        cut_bar::BLADE_STEP_CARD,
        flatcraft::ui::inspector::job::PEN_NO_BLADE,
        cut_bar::PICK_FIRST,
        cut_bar::SENDS_TO_CARD,
        cut_bar::NO_PLAN,
        cut_bar::IN_SIMULATION,
        cut_bar::EDIT_MATERIAL,
        cut_bar::MIRROR_CARD,
        cut_bar::MIRROR_OFF_CARD,
        cut_bar::MIRROR_LAYOUT_CARD,
        cut_bar::MIRROR_EACH_GROUP_CARD,
        cut_bar::MIRROR_USUAL,
        cut_bar::CHOOSE_ONE,
        cut::MIRROR_TITLE_CARD,
        flatcraft_engine::mirror::QUESTION,
        flatcraft_engine::mirror::CHOOSE_FIRST,
        flatcraft_engine::mirror::EXPORT_LINE,
        cut::DETAILS_CARD,
        cut::SIMULATION_CARD,
        cut::SEND_CARD,
        cut::NO_PLOTTER,
        cut::NO_MAT,
        cut::NO_MATERIAL,
        cut::FIX_FIRST,
        cut::NOTHING_TO_SEND,
        cut::READY_FILE,
        cut::READY_SIMULATOR,
        cut::READY_PLOTTER,
        cut::PLANNING_SEND,
        cut::WEEDING_OFF,
        cut::LEGEND_WEED.1,
    ]
    .map(String::from)
    .to_vec();
    for g in cut_bar::GROUPS {
        texts.extend([g.title().to_string(), g.card().to_string()]);
    }
    texts.extend(flatcraft::ui::inspector::job::STRATEGY_HINTS.map(String::from));
    // What the bar and the panel paint, on file, USB and the simulator.
    for id in [
        "file-output-gpgl-cameo2",
        "silhouette-cameo-2",
        "simulator:silhouette-cameo-2",
        "file-output-hpgl",
    ] {
        run(&s, "job.set_plotter", json!({ "id": id }));
        h.run_plan();
        texts.extend(texts_of(&common::painted(&h)));
        for g in cut_bar::GROUPS {
            open_list(&mut h, g);
            texts.extend(texts_of(&common::painted(&h)));
            close_list(&mut h);
        }
    }
    for t in texts {
        assert!(!t.contains('\u{2014}'), "{t}");
        assert!(!t.contains("milestone"), "{t}");
    }
}

#[test]
fn weed_box_and_weed_paths_have_their_own_icons() {
    // One changes the cut, the other only the view: from the first fold
    // step both are icon-only, side by side, so they must not look alike.
    assert_ne!(cut_bar::WEED_BOX_ICON, cut_bar::WEED_PATHS_ICON);
    assert_eq!(BarGroup::Weeding.icon(), cut_bar::WEED_BOX_ICON);
    assert_ne!(BarGroup::Weeding.icon(), cut_bar::WEED_PATHS_ICON);
    // What is painted: the two switches show different textures.
    let (_d, _s, h) = cut_with_square();
    let textures_in = |r: egui::Rect| -> Vec<egui::TextureId> {
        common::painted(&h)
            .into_iter()
            .filter(|s| r.contains_rect(s.visual_bounding_rect()))
            .filter_map(|s| match s {
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                    Some(m.texture_id)
                }
                egui::Shape::Rect(r) => r.brush.as_ref().map(|b| b.fill_texture_id),
                _ => None,
            })
            .collect()
    };
    let weed_box = textures_in(h.get_by_role_and_label(Role::CheckBox, "Weed box").rect());
    let weed_paths = textures_in(h.get_by_role_and_label(Role::CheckBox, "Weed paths").rect());
    assert!(!weed_box.is_empty() && !weed_paths.is_empty());
    assert!(weed_box.iter().all(|t| !weed_paths.contains(t)));
}

/// Hovers `field`, waits for its card's reset `button` and clicks it.
fn reset_from_card(h: &mut AppHarness, field: &str, button: &str) {
    let at = h.get_by_label(field).rect().center();
    h.hover_at(at);
    wait(h, "the card's reset", |h| {
        h.query_by_label(button).is_some()
    });
    let b = h.get_by_label(button).rect().center();
    h.hover_at(at + (b - at) / 2.0);
    h.step();
    h.hover_at(b);
    h.step();
    h.get_by_label(button).click();
    h.run_plan();
}

#[test]
fn the_weed_bar_values_reset_from_their_card() {
    let (_d, s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    run(
        &s,
        "job.set_weeding",
        json!({ "box": true, "lines": "both" }),
    );
    h.run_plan();
    let undo = undo_len(&s);
    reset_from_card(&mut h, "Weed box (modified)", "Reset weed box");
    assert!(!s.lock().unwrap().doc().document.job.primary().weed.weed_box);
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    assert!(h.query_by_label("Weed box (modified)").is_none());
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    reset_from_card(&mut h, "Weed lines (modified)", "Reset weed lines");
    assert_eq!(
        s.lock().unwrap().doc().document.job.primary().weed.lines,
        flatcraft_core::document::WeedLines::Off
    );
    assert_eq!(undo_len(&s), undo + 2, "one undo step");
}

#[test]
fn the_weed_lines_entries_have_cards() {
    let (_d, _s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    h.get_by_label("Weed lines").click();
    h.run_plan();
    for (l, hint) in flatcraft::ui::settings::WEED_LINES_HINTS {
        let name = flatcraft::ui::settings::weed_lines_name(l);
        let at = h.get_by_label(name).rect().center();
        h.hover_at(at);
        wait(&mut h, name, |h| h.query_by_label_contains(hint).is_some());
    }
}

#[test]
fn the_weed_lines_text_is_never_cut_and_never_moves() {
    use flatcraft_core::document::WeedLines;
    for width in [1400.0f32, 640.0] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        let mut h = harness_sized(&dir, s.clone(), [width, 700.0], 8, |a| a);
        to_cut(&mut h);
        let mut rects = Vec::new();
        for (l, key) in [
            (WeedLines::Horizontal, "horizontal"),
            (WeedLines::Vertical, "vertical"),
            (WeedLines::Both, "both"),
            (WeedLines::Off, "off"),
        ] {
            run(&s, "job.set_weeding", json!({ "lines": key }));
            h.run_plan();
            // Folded into its tile at 640 pt: open it to see the combo.
            if h.query_by_label_contains("Weed lines").is_none() {
                h.get_by_role_and_label(Role::Button, "Weeding").click();
                h.run_plan();
            }
            let text = cut_bar::weed_lines_text(l);
            let painted = texts_of(&common::painted(&h));
            assert!(painted.contains(&text), "{width}: {text} in {painted:?}");
            let r = h
                .query_all_by_role(Role::ComboBox)
                .find(|n| {
                    n.accesskit_node()
                        .label()
                        .is_some_and(|x| x.starts_with("Weed lines"))
                })
                .unwrap()
                .rect();
            rects.push(r);
            h.key_press(egui::Key::Escape);
            h.run_plan();
        }
        assert!(rects.windows(2).all(|w| w[0] == w[1]), "{width}: {rects:?}");
    }
}

/// The texts painted in the Cut bar (above the canvas), with their colour
/// and size.
fn bar_texts(h: &AppHarness) -> Vec<(String, egui::Color32, f32, egui::Rect)> {
    let top = app(h).ui.cut.canvas_rect.top();
    common::painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if t.pos.y < top => {
                let f = t.galley.job.sections.first()?.format.clone();
                Some((
                    t.galley.text().to_string(),
                    f.color,
                    f.font_id.size,
                    t.visual_bounding_rect(),
                ))
            }
            _ => None,
        })
        .collect()
}

/// The Show group is lighter than the decisions beside it: icon toggles
/// whose names are in their cards and in the footer's list, never
/// written out in the bar.
#[test]
fn the_show_group_is_icon_toggles() {
    let (_d, _s, h) = cut_with_square();
    assert_eq!(
        cut_bar::fold_of(BarGroup::Show).icons,
        1,
        "Show folds first"
    );
    let texts = bar_texts(&h);
    for name in [
        "Grid",
        "Order numbers",
        "Travel",
        "Weed paths",
        "Kept and waste",
        "Material colours",
    ] {
        // The switch is there (its name is its accessible name) ...
        h.get_by_role_and_label(Role::CheckBox, name);
        // ... but its name is not painted in the bar.
        assert!(
            texts.iter().all(|(t, ..)| t != name),
            "{name} is written in the bar"
        );
    }
    // Two rows of three.
    let rects: Vec<egui::Rect> = cut_bar::SHOW_NAMES
        .iter()
        .map(|n| h.get_by_role_and_label(Role::CheckBox, n).rect())
        .collect();
    assert_eq!(rects.len(), 6);
    for i in 0..3 {
        assert_eq!(rects[i].top(), rects[0].top(), "first row");
        assert_eq!(rects[i + 3].top(), rects[3].top(), "second row");
        assert_eq!(rects[i].left(), rects[i + 3].left(), "one under the other");
    }
    assert!(rects[3].top() >= rects[0].bottom());
}

/// Inside Cut the active states are the cut magenta, never the Prepare
/// teal: an on toggle in the bar is outlined in the magenta ink.
#[test]
fn active_states_in_cut_use_the_cut_accent() {
    let (_d, _s, h) = cut_with_square();
    let t = app(&h).tokens;
    let grid = h.get_by_role_and_label(Role::CheckBox, "Grid");
    assert_eq!(
        grid.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    let r = grid.rect();
    let strokes: Vec<egui::Color32> = common::painted(&h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Rect(x) if x.rect == r => Some(x.stroke.color),
            _ => None,
        })
        .collect();
    assert!(strokes.contains(&t.cut_ink), "{strokes:?}");
    assert!(!strokes.contains(&t.layout_ink));
    assert!(!strokes.contains(&t.accent_layout));
}

/// Material leads its group: its label is larger than the other labels
/// of the bar.
#[test]
fn material_leads_its_group_with_the_larger_label() {
    let (_d, _s, h) = cut_with_square();
    let texts = bar_texts(&h);
    let size = |name: &str| {
        texts
            .iter()
            .find(|(t, ..)| t == name)
            .map(|(_, _, s, _)| *s)
            .unwrap_or_else(|| panic!("no {name} in {texts:?}"))
    };
    assert_eq!(size("Material"), flatcraft::ui::metrics::TEXT_HEADING);
    for other in ["Machine", "Mat", "Speed", "Force"] {
        assert!(
            size(other) < size("Material"),
            "{other} {} {}",
            size(other),
            size("Material")
        );
    }
}

/// A long plotter name is never cut off in the middle: the Cut bar's
/// combo shows it without its part in brackets, the whole name is in the
/// card. The plain words replace the jargon of the panels.
#[test]
fn the_plotter_name_is_never_cut_off() {
    let (_d, _s, mut h) = cut_with_square();
    let ctx = h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut h), &ctx);
    assert_eq!(
        snap.plotter.as_ref().unwrap().name,
        "File Output (GPGL Cameo 2)"
    );
    let combo = h.get_by_label("Machine").rect();
    let shown: Vec<String> = bar_texts(&h)
        .into_iter()
        .filter(|(_, _, _, r)| combo.contains(r.center()))
        .map(|(t, ..)| t)
        .collect();
    assert!(shown.contains(&"File Output".to_string()), "{shown:?}");
    assert!(shown.iter().all(|t| !t.contains('\u{2026}')), "{shown:?}");
    // Plain words for the technical settings; the cards keep the terms.
    use flatcraft::ui::profiles_window::{CUT_PAST_CORNERS, STEADY_FEED, TURN_IN_PLACE};
    for (plain, jargon) in [
        (STEADY_FEED, "Track enhancing"),
        (TURN_IN_PLACE, "Swivel"),
        (CUT_PAST_CORNERS, "overshoot"),
    ] {
        assert!(!plain.contains(jargon), "{plain}");
    }
    assert_eq!(
        flatcraft::ui::simulate::LEGEND_COMMANDED.0,
        "Path sent to the plotter"
    );
}

// ---------------------------------------------------------------- machines

use flatcraft_device::PresetInfo;
use flatcraft_engine::machines::{MachineId, Machines};

/// Adds a machine of the preset `profile` called `name` to the session
/// and to `machines.toml`, as the combo's Add does.
fn add_machine(s: &SharedSession, profile: &str, name: &str) -> MachineId {
    let mut g = s.lock().unwrap();
    let info = PresetInfo {
        id: profile.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let dir = g.config_dir.clone();
    let mut id = None;
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| {
        id = Some(m.add(&info, info.id != "test-machine"))
    });
    written.unwrap();
    g.machines = fresh;
    id.unwrap()
}

fn open_machines(h: &mut AppHarness) {
    h.get_by_label("Machine").click();
    h.run_plan();
}

fn top(h: &AppHarness, name: &str) -> f32 {
    h.get_by_label(name).rect().top()
}

#[test]
fn the_machine_combo_lists_machines_simulators_and_add() {
    let (_d, _s, mut h) = cut_with_square();
    assert!(h.query_by_label("Plotter").is_none());
    open_machines(&mut h);
    // Your machines, then the simulators, then the kinds to add.
    let mine = top(&h, "File Output");
    let sim = top(&h, "Simulator (Silhouette Cameo 2)");
    let add = top(&h, cut_bar::ADD_HEADING);
    let cameo = top(&h, "Add Silhouette Cameo 2");
    assert!(
        mine < sim && sim < add && add < cameo,
        "{mine} {sim} {add} {cameo}"
    );
    for kind in [
        "Add Cricut Design Space (SVG)",
        "Add Silhouette Studio Basic (DXF)",
        "Add Silhouette Studio Designer (SVG)",
        "Add Brother ScanNCut (SVG)",
    ] {
        assert!(top(&h, kind) > add, "{kind}");
    }
    // A kind you have a machine of is not offered again.
    assert!(h.query_by_label("Add File Output (GPGL Cameo 2)").is_none());
}

/// One simulator for every plotter model, as its card says: a machine on a
/// preset of the person's own adds none, and the one of the design's machine
/// shows. The one the design is on stays in the list.
#[test]
fn the_machine_list_has_one_simulator_per_model() {
    let (_d, s, mut h) = cut_with_square();
    {
        let mut g = s.lock().unwrap();
        let mut p = g.profiles.plotter("silhouette-cameo-2").unwrap();
        p.id = "user-shop".into();
        p.name = "Shop".into();
        g.profiles
            .save_user_plotter(&p, "silhouette-cameo-2")
            .unwrap();
    }
    add_machine(&s, "user-shop", "Kitchen");
    h.run_plan();
    let simulators = |h: &mut AppHarness| {
        open_machines(h);
        let names = ["Simulator (Silhouette Cameo 2)", "Simulator (Shop)"];
        let shown = names.map(|n| h.query_by_label(n).is_some());
        close_list(h);
        shown
    };
    assert_eq!(simulators(&mut h), [true, false], "on File Output");
    run(&s, "job.set_plotter", json!({ "id": "user-shop" }));
    h.run_plan();
    assert_eq!(simulators(&mut h), [false, true], "on Kitchen");
    for sim in ["simulator:user-shop", "simulator:silhouette-cameo-2"] {
        run(&s, "job.set_plotter", json!({ "id": sim }));
        h.run_plan();
        let own = sim == "simulator:user-shop";
        assert_eq!(simulators(&mut h), [!own, own], "on {sim}");
    }
}

#[test]
fn picking_an_add_entry_adds_a_machine() {
    let (dir, s, mut h) = cut_with_square();
    open_machines(&mut h);
    h.get_by_label("Add Cricut Design Space (SVG)").click();
    h.run_plan();
    h.run_plan();
    // Added in the session and in machines.toml, and selected.
    let on_disk = Machines::read(dir.path()).unwrap();
    let added = on_disk
        .list
        .iter()
        .find(|m| m.profile_id == "cricut-design-space-svg")
        .expect("added to machines.toml");
    assert_eq!(added.name, "Cricut Design Space (SVG)");
    {
        let g = s.lock().unwrap();
        assert!(g.machines.get(&added.id).is_some());
        assert_eq!(g.doc().document.job.plotter_id, "cricut-design-space-svg");
    }
    assert!(
        h.query_by_role_and_label(Role::Button, "Send to Cricut Design Space (SVG)")
            .is_some()
    );
    // The kind is no longer offered.
    open_machines(&mut h);
    assert!(h.query_by_label("Add Cricut Design Space (SVG)").is_none());
}

#[test]
fn test_machine_appears_only_with_developer() {
    let (_d, s, mut h) = cut_with_square();
    open_machines(&mut h);
    assert!(h.query_by_label("Add Test machine").is_none());
    close_list(&mut h);
    // With the switch on and no test machine yet, it can be added.
    s.lock().unwrap().prefs.developer = true;
    h.run_plan();
    open_machines(&mut h);
    assert!(h.query_by_label("Add Test machine").is_some());
    close_list(&mut h);
    s.lock().unwrap().prefs.developer = false;
    h.run_plan();
    add_machine(&s, "test-machine", "Workbench test");
    h.run_plan();
    open_machines(&mut h);
    assert!(h.query_by_label("Workbench test").is_none());
    close_list(&mut h);
    // The test session's own preferences, never the person's.
    s.lock().unwrap().prefs.developer = true;
    h.run_plan();
    open_machines(&mut h);
    assert!(h.query_by_label("Workbench test").is_some());
    assert!(h.query_by_label("Add Test machine").is_none());
}

#[test]
fn export_machines_dim_the_material_values_with_a_reason() {
    let (_d, s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    let dimmed = |h: &AppHarness, name: &str| h.get_by_label(name).accesskit_node().is_disabled();
    for name in ["Material", "Speed", "Force", "Passes"] {
        assert!(!dimmed(&h, name), "{name}");
    }
    add_machine(&s, "cricut-design-space-svg", "Cricut");
    run(
        &s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    h.run_plan();
    let why = "Your Cricut Design Space sets the material and the cut settings.";
    for name in ["Material", "Speed", "Force", "Passes"] {
        assert!(dimmed(&h, name), "{name}");
        let at = h.get_by_label(name).rect().center();
        h.hover_at(at);
        wait(&mut h, "the reason", |h| {
            h.query_by_label_contains(why).is_some()
        });
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }
    assert_eq!(
        cut_bar::export_software("Silhouette"),
        Some("Silhouette Studio")
    );
    assert_eq!(cut_bar::export_software("Brother"), Some("CanvasWorkspace"));
}

/// An HPGL file holds no force and a speed only from its preset: Speed
/// and Force show what the file holds, dimmed, and say the cutter's panel
/// sets them. Passes change the file and stay.
#[test]
fn hpgl_dims_speed_and_force_but_not_passes() {
    let (_d, s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    // The File Output machine's Format decides what is written.
    common::file_output_format(&s, "file-output-hpgl");
    run(&s, "job.set_plotter", json!({ "id": "file-output-hpgl" }));
    h.run_plan();
    let node = |h: &AppHarness, name: &str| {
        let n = h.get_by_label(name);
        let a = n.accesskit_node();
        (a.is_disabled(), a.value())
    };
    assert_eq!(node(&h, "Speed"), (true, Some("-".into())));
    assert_eq!(node(&h, "Force"), (true, Some("-".into())));
    assert!(!node(&h, "Passes").0);
    assert!(!node(&h, "Material").0);
    let why = "An HPGL file has no force in it. Set the force on your cutter.";
    let at = h.get_by_label("Force").rect().center();
    h.hover_at(at);
    wait(&mut h, "the force reason", |h| {
        h.query_by_label_contains(why).is_some()
    });
    wait(&mut h, "the HPGL card", |h| {
        h.query_by_label_contains(cut_bar::HPGL_CARD).is_some()
    });
}

/// The File Output machine's Format decides what is written, so Speed
/// and Force follow it: a document on the GPGL preset sent through an
/// HPGL File Output shows them dimmed as for HPGL, and a document on an
/// HPGL preset sent through a GPGL File Output does not.
#[test]
fn speed_and_force_follow_the_file_output_format() {
    let (_d, s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    let node = |h: &AppHarness, name: &str| {
        let n = h.get_by_label(name);
        let a = n.accesskit_node();
        (a.is_disabled(), a.value())
    };
    common::file_output_format(&s, "file-output-hpgl");
    h.run_plan();
    assert_eq!(
        s.lock().unwrap().doc().document.job.plotter_id,
        "file-output-gpgl-cameo2"
    );
    assert_eq!(node(&h, "Speed"), (true, Some("-".into())));
    assert_eq!(node(&h, "Force"), (true, Some("-".into())));
    let why = "An HPGL file has no force in it. Set the force on your cutter.";
    let at = h.get_by_label("Force").rect().center();
    h.hover_at(at);
    wait(&mut h, "the force reason", |h| {
        h.query_by_label_contains(why).is_some()
    });
    h.hover_at(egui::pos2(1.0, 1.0));
    common::file_output_format(&s, "file-output-gpgl-cameo2");
    run(&s, "job.set_plotter", json!({ "id": "file-output-hpgl" }));
    h.run_plan();
    assert!(!node(&h, "Speed").0);
    assert!(!node(&h, "Force").0);
}

#[test]
fn a_closed_document_forgets_its_machine_pick() {
    let (_d, s, mut h) = cut_with_square();
    add_machine(&s, "file-output-gpgl-cameo2", "Spare");
    h.run_plan();
    open_machines(&mut h);
    h.get_by_label("Spare").click();
    h.run_plan();
    let doc = s.lock().unwrap().doc().id();
    assert!(s.lock().unwrap().machine_pick(doc).is_some());
    run(&s, "document.new", json!({}));
    run(
        &s,
        "document.close",
        json!({ "doc_id": doc, "discard_changes": true }),
    );
    h.run_plan();
    assert!(s.lock().unwrap().machine_pick(doc).is_none());
}

#[test]
fn the_cut_bar_add_dims_usb_kinds() {
    let (dir, s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    open_machines(&mut h);
    assert!(
        h.get_by_label("Add Silhouette Cameo 2")
            .accesskit_node()
            .is_disabled()
    );
    // The list scrolls: bring the entry into view before pointing at it.
    h.get_by_label("Add Silhouette Cameo 2").scroll_to_me();
    h.run_plan();
    h.get_by_label("Add Silhouette Cameo 2").hover();
    wait(&mut h, "its card says why", |h| {
        h.query_all_by_label_contains(flatcraft::ui::manage_machines::USB_WHY)
            .next()
            .is_some()
    });
    h.get_by_role_and_label(Role::Button, "Add Silhouette Cameo 2")
        .click();
    h.run_plan();
    h.run_plan();
    // Nothing added, the document keeps its plotter.
    assert!(
        !Machines::read(dir.path())
            .unwrap()
            .list
            .iter()
            .any(|m| m.profile_id == "silhouette-cameo-2")
    );
    assert_ne!(
        s.lock().unwrap().doc().document.job.plotter_id,
        "silhouette-cameo-2"
    );
    // The other kinds can still be added.
    if h.query_by_label("Add Cricut Design Space (SVG)").is_none() {
        open_machines(&mut h);
    }
    assert!(
        !h.get_by_label("Add Cricut Design Space (SVG)")
            .accesskit_node()
            .is_disabled()
    );
}

/// Plan-1 carry: unset, the Passes field shows what the step cuts with,
/// read in the pool of its own blade setting (`Snapshot::material`), as
/// the Job panel does, not the material's own value.
#[test]
fn the_passes_field_reads_the_pool_of_the_steps_blade_setting() {
    let (_d, s, mut h) = cut_with_square();
    let machine = s.lock().unwrap().machines.list[0].id.clone();
    s.lock()
        .unwrap()
        .save_as_my_setting(
            "copy-paper",
            &machine,
            flatcraft_engine::materials::CutValues {
                speed: 5,
                force: 12,
                passes: 2,
                blade_depth: Some(1),
            },
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
        )
        .unwrap();
    let id = {
        let g = s.lock().unwrap();
        g.doc().document.active_step().0
    };
    run(&s, "steps.set", json!({ "id": id, "blade_setting": 3 }));
    h.run_plan();
    let passes = |h: &AppHarness| {
        h.root()
            .children_recursive()
            .find(|n| {
                n.accesskit_node().role() == Role::TextInput
                    && n.accesskit_node()
                        .label()
                        .is_some_and(|l| l.starts_with("Passes"))
            })
            .and_then(|n| n.accesskit_node().value())
    };
    // The setting (blade 1, 2 passes) is not the step's pool (blade 3):
    // the step cuts with FlatCraft's one pass there, and the field says so.
    assert_eq!(passes(&h).as_deref(), Some("1"));
    // Unset, it has no change dot.
    assert!(h.query_by_label("Passes (modified)").is_none());
}

/// The Cut bar's Machine list groups the HPGL forms under Add in one
/// submenu, as Manage machines does.
#[test]
fn the_machine_combo_groups_hpgl_forms_in_one_submenu() {
    use flatcraft::ui::manage_machines as manage;
    let (dir, s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    open_machines(&mut h);
    assert!(
        h.query_by_label("Add File Output (HPGL)").is_none(),
        "no flat HPGL entries"
    );
    h.get_by_label(manage::HPGL_MENU).hover();
    h.run_plan();
    h.run_plan();
    h.get_by_label(manage::HPGL_FORM_CAPTION).hover();
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(manage::HPGL_MENU_CARD)
            .next()
            .is_some(),
        "the submenu has its card"
    );
    h.get_by_label("Add File Output (HPGL)");
    h.get_by_label("Add File Output (HPGL with pen select)");
    h.get_by_label("Add File Output (HPGL, one command per line)")
        .click();
    h.run_plan();
    h.run_plan();
    let on_disk = Machines::read(dir.path()).unwrap();
    assert!(
        on_disk
            .list
            .iter()
            .any(|m| m.profile_id == "file-output-hpgl-lines"),
        "added to machines.toml"
    );
    assert_eq!(
        s.lock().unwrap().doc().document.job.plotter_id,
        "file-output-hpgl-lines"
    );
}

/// An HPGL cutter on USB gets no file: Speed and Force say the cutter's
/// panel sets them, and no card of theirs speaks of a file.
#[test]
fn hpgl_usb_cards_speak_of_the_panel_not_a_file() {
    use cut_bar::CutValue;
    let (_d, s, mut h) = cut_with_square();
    no_tooltip_delay(&mut h);
    run(&s, "job.set_plotter", json!({ "id": "jinka-xl-pro-721" }));
    h.run_plan();
    let p = s
        .lock()
        .unwrap()
        .profiles
        .plotter("jinka-xl-pro-721")
        .unwrap();
    let force = cut_bar::hpgl_reason(&p, CutValue::Force).unwrap();
    let speed = cut_bar::hpgl_reason(&p, CutValue::Speed).unwrap();
    let card = cut_bar::hpgl_card(&p);
    assert!(force.contains("panel"), "{force}");
    let ladder = flatcraft::ui::inspector::pattern::ladder_hpgl_line(&p);
    for t in [force.as_str(), speed.as_str(), card, ladder] {
        assert!(!t.to_lowercase().contains("file"), "{t}");
        assert!(t.contains("panel"), "{t}");
    }
    // A File preset keeps its file texts.
    let file = s
        .lock()
        .unwrap()
        .profiles
        .plotter("file-output-hpgl")
        .unwrap();
    assert_eq!(cut_bar::hpgl_card(&file), cut_bar::HPGL_CARD);
    // Speed and Force stay dimmed; the hovered Force says the panel.
    let node = |h: &AppHarness, name: &str| h.get_by_label(name).accesskit_node().is_disabled();
    assert!(node(&h, "Speed"));
    assert!(node(&h, "Force"));
    let at = h.get_by_label("Force").rect().center();
    h.hover_at(at);
    wait(&mut h, "the force reason", |h| {
        h.query_by_label_contains(&force).is_some()
    });
    wait(&mut h, "the USB card", |h| {
        h.query_by_label_contains(card).is_some()
    });
}

/// The material colour of step `id` as steps.list lists it.
fn listed_material_colour(s: &SharedSession, id: u32) -> Value {
    run(s, "steps.list", json!({}))["steps"]
        .as_array()
        .expect("a list of steps")
        .iter()
        .find(|st| st["id"] == json!(id))
        .expect("the step")["material_colour"]
        .clone()
}

#[test]
fn prepare_sets_the_active_steps_material_colour() {
    use flatcraft::ui::objects::material_colour_name;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let b = import_square(&s);
    run(&s, "steps.add", json!({}));
    run(&s, "object.set_step", json!({ "ids": [b], "step": 2 }));
    run(&s, "steps.show", json!({ "id": 2, "active": true }));
    let mut h = harness(&dir, s.clone(), false);
    to_cut(&mut h);
    open_list(&mut h, BarGroup::Material);
    let undo = undo_len(&s);
    h.get_by_role_and_label(Role::Button, &material_colour_name("Red"))
        .click();
    h.run_plan();
    assert_eq!(listed_material_colour(&s, 2), json!("#D62828"));
    assert_eq!(listed_material_colour(&s, 1), Value::Null, "only step 2");
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    run(&s, "edit.undo", json!({}));
    assert_eq!(listed_material_colour(&s, 2), Value::Null, "Undo clears it");
}

#[test]
fn a_one_step_project_shows_none_by_default() {
    use flatcraft::ui::objects::material_colour_name;
    let (_d, s, mut h) = cut_with_square();
    open_list(&mut h, BarGroup::Material);
    let selected = |h: &AppHarness, name: &str| {
        h.get_by_role_and_label(Role::Button, &material_colour_name(name))
            .accesskit_node()
            .toggled()
            == Some(egui::accesskit::Toggled::True)
    };
    assert!(selected(&h, "None"), "None is marked");
    for name in flatcraft::ui::theme::MATERIAL_COLOUR_NAMES {
        assert!(!selected(&h, name), "{name} is not marked");
    }
    assert_eq!(listed_material_colour(&s, 1), Value::Null);
}
