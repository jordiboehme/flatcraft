//! "Place next to earlier cuts" in the window: the box under Material, the
//! picker and the grey cuts on the mat.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::earlier::{self as ui, pick};
use flatcraft_device::TransportError;
use flatcraft_mcp::SharedSession;
use serde_json::json;

use crate::common::earlier_jobs::{
    self as jobs, bench, cut, dated, empty, job, key, lose_outline, material, noon, rect, switch,
    tick, ticked,
};
use crate::common::held::run;
use crate::common::last_good::card_says;
use crate::common::prepare::{self, bounds, known_view, selection, type_into};
use crate::common::{
    AppHarness, RunPlan as _, app, app_mut, dialog, dialog_button, harness_sized, painted_in,
    session, to_layout, undo_len,
};

const FOX: [f64; 4] = [30.0, 40.0, 60.0, 50.0];

struct Window {
    h: AppHarness,
    s: SharedSession,
    dir: tempfile::TempDir,
}

/// The window on a session prepared by `with`.
fn window<T>(with: impl FnOnce(&SharedSession, &std::path::Path) -> T) -> (Window, T) {
    sized([1400.0, 900.0], with)
}

fn sized<T>(
    size: [f32; 2],
    with: impl FnOnce(&SharedSession, &std::path::Path) -> T,
) -> (Window, T) {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    bench(&s);
    let made = with(&s, dir.path());
    let mut h = harness_sized(&dir, s.clone(), size, 8, |a| a.with_wall_clock(noon));
    to_layout(&mut h);
    crate::common::select_none(&s);
    h.run_plan();
    (Window { h, s, dir }, made)
}

impl Window {
    fn press(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.h.run_plan();
    }

    fn answer(&mut self, name: &str) {
        dialog_button(&self.h, pick::TITLE, name).click();
        self.h.run_plan();
    }

    fn row(&self, name: &str) -> Node<'_> {
        let name: &'static str = Box::leak(pick::row_name(name).into_boxed_str());
        dialog(&self.h, pick::TITLE).get_by_role_and_label(Role::CheckBox, name)
    }

    fn click_row(&mut self, name: &str) {
        self.row(name).click();
        self.h.run_plan();
    }

    fn picking(&self) -> bool {
        app(&self.h).ui.earlier.picking()
    }

    fn picker(&self) -> &pick::Picker {
        app(&self.h).ui.earlier.picker.as_ref().unwrap()
    }

    fn says(&self, text: &str) -> bool {
        self.h.query_all_by_label_contains(text).next().is_some()
    }

    fn names(&self) -> Vec<String> {
        self.picker().listed().into_iter().map(|r| r.0).collect()
    }

    fn known(&self) -> bool {
        let s = self.s.lock().unwrap();
        let key = flatcraft_engine::earlier::key(&s).unwrap();
        flatcraft_engine::earlier::known(&s, &key).is_some()
    }
}

fn is_on(n: &Node<'_>) -> bool {
    n.accesskit_node().toggled() == Some(Toggled::True)
}

/// What is remembered of the sheet of the active design.
fn sheet(s: &SharedSession) -> flatcraft_engine::earlier::Sheet {
    let key = key(s);
    flatcraft_engine::earlier::sheet(&s.lock().unwrap(), &key)
}

/// Where the picker lies.
fn place(h: &AppHarness) -> egui::Rect {
    let id = egui::Id::unique(("flatcraft-dialog", "earlier-cuts"));
    h.ctx.memory(|m| m.area_rect(id)).unwrap()
}

/// The left edge and the top of an object, in whole mm.
fn corner(s: &SharedSession, id: u64) -> [i64; 2] {
    let b = bounds(s, id);
    ["x0", "y0"].map(|k| b[k].as_f64().unwrap().round() as i64)
}

/// Lines in the grey of the earlier cuts in the canvas.
fn ghost_lines(h: &AppHarness) -> usize {
    let layout = app(h).ui.workspace == Workspace::Layout;
    let rect = match layout {
        true => app(h).ui.prepare.canvas_rect,
        false => app(h).ui.cut.canvas_rect,
    };
    let s = app(h).session.lock().unwrap();
    let dark = h.ctx.global_style().visuals.dark_mode;
    let mat = {
        let plotter = s.profiles.plotter(jobs::CAMEO).unwrap();
        let mat = plotter.media.iter().find(|m| m.id == jobs::MAT).unwrap();
        flatcraft_engine::prefs::resolved_mat_colour(mat, &s.prefs, dark)
    };
    drop(s);
    let ink = ui::ghost_ink(mat);
    let grey = |s: &egui::Shape| match s {
        egui::Shape::Path(p) => p.stroke.color == egui::epaint::ColorMode::Solid(ink),
        _ => false,
    };
    painted_in(h, rect).iter().filter(|s| grey(s)).count()
}

#[test]
fn the_tick_is_off_and_explains_itself() {
    let (mut w, _) = window(|s, _| job(s, "Rocket", FOX));
    assert!(!is_on(&w.h.get_by_role_and_label(Role::CheckBox, ui::TICK)));
    for gone in [ui::PICK, ui::DISTANCE, ui::NEW_SHEET] {
        assert!(w.h.query_by_label(gone).is_none(), "{gone}");
    }
    assert!(card_says(&mut w.h, ui::TICK, "Put a used sheet back"));
    assert_eq!(ghost_lines(&w.h), 0);
    assert!(!w.known(), "a file was read while it is off");
    // Off by default, and ticked jobs alone change nothing.
    assert!(!sheet(&w.s).on);
}

#[test]
fn turning_it_on_without_jobs_opens_pick() {
    let (mut w, id) = window(|s, _| job(s, "Rocket", FOX));
    w.press(ui::TICK);
    assert!(w.picking());
    assert!(w.says("Jobs cut with Cameo 2 on"));
    w.click_row("Rocket");
    w.answer(&pick::use_label(1));
    assert!(!w.picking());
    assert_eq!(ticked(&w.s), [id]);
    assert!(w.says(&ui::on_this_sheet(1)));
    assert_eq!(ghost_lines(&w.h), 1);
    // With a ticked job there is nothing to ask.
    w.press(ui::TICK);
    assert_eq!(ghost_lines(&w.h), 0);
    w.press(ui::TICK);
    assert!(!w.picking());
    assert_eq!(ghost_lines(&w.h), 1);
}

/// Without a job to offer the box says why, and no window opens.
#[test]
fn nothing_to_pick_says_why() {
    let (mut w, _) = window(|_, _| ());
    w.press(ui::TICK);
    assert!(!w.picking());
    assert!(w.says("Nothing to pick: no job was cut with Cameo 2"));
    assert!(w.says(flatcraft_engine::earlier::SINCE));
    assert!(prepare::disabled(&w.h, ui::PICK));
    assert!(prepare::disabled(&w.h, ui::NEW_SHEET));
}

#[test]
fn pick_lists_newest_first_with_pictures() {
    let (mut w, ids) = window(|s, dir| {
        let ends = bench_ends(s);
        let old = job(s, "Name tags", FOX);
        ends.next(Err(TransportError::Stopped));
        let stopped = job(s, "Moon", [120.0, 40.0, 40.0, 40.0]);
        ends.next(Err(TransportError::Io("The cable came off.".into())));
        let failed = job(s, "Star", [30.0, 120.0, 40.0, 40.0]);
        let new = job(s, "Rocket", [120.0, 120.0, 40.0, 40.0]);
        for (id, date) in [
            (&old, "2026-12-12T12:00:00Z"),
            (&stopped, "2026-12-26T12:00:00Z"),
        ] {
            dated(dir, id, date);
        }
        lose_outline(dir, &old);
        [old, stopped, failed, new]
    });
    w.press(ui::TICK);
    assert_eq!(w.names(), ["Rocket", "Star", "Moon", "Name tags"]);
    assert_eq!(w.picker().pictures(), 4);
    for text in [pick::CUT, pick::STOPPED, pick::FAILED, "26 Dec, "] {
        assert!(w.says(text), "{text}");
    }
    // Without an outline it cannot be ticked, and says why.
    assert!(w.says("FlatCraft has no outline of it."));
    assert!(w.row("Name tags").accesskit_node().is_disabled());
    w.click_row("Name tags");
    assert!(w.picker().ticks.ids().is_empty());
    w.answer("Cancel");
    // When it is ticked, it can be unticked, and the box names it.
    tick(&w.s, &[&ids[0], &ids[3]]);
    w.h.run_plan();
    assert!(w.says("I do not know where one of the ticked jobs was cut"));
    w.press(ui::PICK);
    assert!(!w.row("Name tags").accesskit_node().is_disabled());
    w.click_row("Name tags");
    w.answer(&pick::use_label(1));
    assert_eq!(ticked(&w.s), [ids[3].clone()]);
}

/// A second bench on the same machine list only swaps the transport.
fn bench_ends(s: &SharedSession) -> jobs::Ends {
    let ends = jobs::Ends::default();
    s.lock().unwrap().use_transports(Box::new(ends.clone()));
    ends
}

#[test]
fn the_preview_follows_the_ticks() {
    let (mut w, _) = window(|s, _| {
        job(s, "Rocket", FOX);
        job(s, "Star", [120.0, 40.0, 40.0, 40.0]);
    });
    w.press(ui::TICK);
    assert_eq!(w.picker().drawn_lines(), 0);
    w.click_row("Rocket");
    assert_eq!(w.picker().drawn_lines(), 1);
    w.click_row("Star");
    assert_eq!(w.picker().drawn_lines(), 2);
    assert!(w.says(&pick::use_label(2)));
    w.answer(pick::NONE);
    assert!(w.picking(), "None closed the window");
    assert_eq!(w.picker().drawn_lines(), 0);
    assert!(w.says(&pick::use_label(0)));
}

/// `n` jobs, small ones side by side.
fn many(s: &SharedSession, n: usize) -> Vec<String> {
    let at = |i: usize| [(i % 10) as f64 * 25.0 + 10.0, (i / 10) as f64 * 25.0 + 10.0];
    (1..=n)
        .map(|i| job(s, &format!("Sign {i}"), [at(i)[0], at(i)[1], 15.0, 15.0]))
        .collect()
}

#[test]
fn sixty_jobs_scroll() {
    let (mut w, _) = window(|s, _| many(s, 60));
    w.press(ui::TICK);
    assert_eq!(w.names().len(), 60);
    let places = |w: &Window| {
        let title = dialog(&w.h, pick::TITLE).get_by_label(pick::TITLE).rect();
        let button = |name| dialog_button(&w.h, pick::TITLE, name).rect();
        [title, button(pick::NONE), button("Cancel")]
    };
    let before = places(&w);
    let row = w.row("Sign 60").rect();
    w.h.hover_at(row.center());
    w.h.run_plan();
    for _ in 0..30 {
        w.h.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -300.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
            modifiers: egui::Modifiers::NONE,
        });
        w.h.step();
    }
    w.h.run_plan();
    assert_eq!(places(&w), before);
    let whole = place(&w.h);
    let last = w.row("Sign 1").rect();
    assert!(whole.contains_rect(last), "{last:?} in {whole:?}");
    w.click_row("Sign 1");
    assert!(w.says(&pick::use_label(1)));
}

#[test]
fn cancel_changes_nothing() {
    let (mut w, id) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        job(s, "Star", [120.0, 40.0, 40.0, 40.0]);
        tick(s, &[&id]);
        switch(s, true);
        id
    });
    for leave in ["Cancel", "Esc"] {
        w.press(ui::PICK);
        w.click_row("Star");
        w.click_row("Rocket");
        match leave {
            "Esc" => {
                w.h.key_press(egui::Key::Escape);
                w.h.run_plan();
            }
            name => w.answer(name),
        }
        assert!(!w.picking());
        assert_eq!(ticked(&w.s), std::slice::from_ref(&id), "{leave}");
    }
}

#[test]
fn use_moves_the_design_once() {
    let (mut w, (id, a, b)) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        let a = rect(s, "a", [40.0, 50.0, 30.0, 30.0]);
        let b = rect(s, "b", [80.0, 50.0, 20.0, 20.0]);
        (id, a, b)
    });
    let (at, steps) = ([a, b].map(|o| corner(&w.s, o)), undo_len(&w.s));
    w.press(ui::TICK);
    w.click_row("Rocket");
    w.answer(&pick::use_label(1));
    let now = [a, b].map(|o| corner(&w.s, o));
    assert_ne!(now, at);
    // As one block, and one step to undo.
    let apart = |[a, b]: [[i64; 2]; 2]| [b[0] - a[0], b[1] - a[1]];
    assert_eq!(apart(now), apart(at));
    assert_eq!(undo_len(&w.s), steps + 1);
    assert!(w.says(ui::MOVED));
    run(&w.s, "edit.undo", json!({}));
    w.h.run_plan();
    assert_eq!([a, b].map(|o| corner(&w.s, o)), at);
    // The ticks stay, so now it lies on the job, and the box says so.
    assert_eq!(ticked(&w.s), [id]);
    assert!(w.says("lie on an earlier cut or are nearer to one than 5 mm"));
    w.press(ui::MOVE_CLEAR);
    assert_eq!([a, b].map(|o| corner(&w.s, o)), now);
    assert!(!w.says("lie on an earlier cut"));
}

#[test]
fn no_room_says_so() {
    let (mut w, a) = window(|s, _| {
        job(s, "Plate", [10.0, 10.0, 280.0, 280.0]);
        rect(s, "a", [40.0, 50.0, 30.0, 30.0])
    });
    let (at, steps) = (corner(&w.s, a), undo_len(&w.s));
    w.press(ui::TICK);
    w.click_row("Plate");
    w.answer(&pick::use_label(1));
    assert!(w.says(ui::NO_ROOM));
    assert_eq!((corner(&w.s, a), undo_len(&w.s)), (at, steps));
    assert_eq!(ticked(&w.s).len(), 1);
}

#[test]
fn new_sheet_asks_nothing_and_can_be_undone_by_pick() {
    let (mut w, id) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
        switch(s, true);
        id
    });
    assert_eq!(ghost_lines(&w.h), 1);
    w.press(ui::NEW_SHEET);
    assert!(ticked(&w.s).is_empty() && !w.picking());
    assert!(w.says(ui::NO_JOBS));
    assert_eq!(ghost_lines(&w.h), 0);
    w.press(ui::PICK);
    w.click_row("Rocket");
    w.answer(&pick::use_label(1));
    assert_eq!(ticked(&w.s), [id]);
    assert_eq!(ghost_lines(&w.h), 1);
}

#[test]
fn ghosts_cannot_be_selected() {
    let (mut w, _) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
        switch(s, true);
        rect(s, "a", [150.0, 150.0, 30.0, 30.0]);
    });
    assert_eq!(ghost_lines(&w.h), 1);
    let on_it = kurbo::Point::new(60.0, 65.0);
    let at = known_view(&mut w.h, on_it).mm_to_screen(on_it);
    crate::common::click_at(&mut w.h, at);
    assert!(selection(&w.s).is_empty());
    w.h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    w.h.run_plan();
    assert_eq!(selection(&w.s).len(), 1);
    // Nothing of it goes into the design or its picture.
    let s = w.s.lock().unwrap();
    assert_eq!(s.doc().document.objects.len(), 1);
}

/// Mirrored as a whole, the design is cut elsewhere than Layout has it: the
/// canvas says so, and only then.
#[test]
fn a_mirrored_layout_says_where_to_look() {
    let (mut w, _) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
        switch(s, true);
        rect(s, "fox", [150.0, 50.0, 30.0, 30.0]);
    });
    let says = |w: &Window| {
        let start = &ui::MIRRORED[..30];
        crate::common::painted_texts(&w.h)
            .iter()
            .any(|t| t.starts_with(start))
    };
    assert!(!says(&w));
    run(&w.s, "job.set_mirror", json!({ "mirror": "layout" }));
    w.h.run_plan();
    assert!(says(&w));
    switch(&w.s, false);
    w.h.run_plan();
    assert!(!says(&w));
}

#[test]
fn prepare_shows_the_ghosts() {
    let (mut w, _) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
        switch(s, true);
        rect(s, "fox", [40.0, 50.0, 30.0, 30.0]);
    });
    app_mut(&mut w.h).ui.workspace = Workspace::Prepare;
    w.h.run_plan();
    assert_eq!(ghost_lines(&w.h), 1);
    let texts = crate::common::painted_texts(&w.h);
    assert!(texts.iter().any(|t| t == ui::ON_ONE), "{texts:?}");
}

#[test]
fn on_a_roll_dimmed_with_reason() {
    let (mut w, _) = window(|s, _| {
        job(s, "Rocket", FOX);
        run(s, "job.set_media", json!({ "id": "no-mat" }));
    });
    assert!(prepare::disabled(&w.h, ui::TICK));
    assert!(card_says(
        &mut w.h,
        ui::TICK,
        flatcraft_engine::earlier::ON_A_ROLL
    ));
    run(
        &w.s,
        "job.set_plotter",
        json!({ "id": "cricut-design-space-svg" }),
    );
    w.h.run_plan();
    assert!(prepare::disabled(&w.h, ui::TICK));
    assert!(card_says(
        &mut w.h,
        ui::TICK,
        flatcraft_engine::earlier::ONLY_A_PLOTTER
    ));
}

#[test]
fn keys_work_in_the_list() {
    let (mut w, ids) = window(|s, _| many(s, 12));
    w.press(ui::TICK);
    let key = |w: &mut Window, key| {
        w.h.key_press(key);
        w.h.run_plan();
    };
    key(&mut w, egui::Key::ArrowDown);
    assert!(w.row("Sign 12").accesskit_node().is_focused());
    key(&mut w, egui::Key::ArrowDown);
    key(&mut w, egui::Key::Space);
    assert_eq!(w.picker().ticks.ids(), [ids[10].clone()]);
    for _ in 0..20 {
        key(&mut w, egui::Key::ArrowDown);
    }
    let last = w.row("Sign 1");
    assert!(last.accesskit_node().is_focused());
    assert!(place(&w.h).contains_rect(last.rect()));
    key(&mut w, egui::Key::ArrowUp);
    assert!(w.row("Sign 2").accesskit_node().is_focused());
    // Enter is the button, not the row.
    key(&mut w, egui::Key::Enter);
    assert!(!w.picking());
    assert_eq!(ticked(&w.s), [ids[10].clone()]);
}

#[test]
fn the_smallest_window_fits() {
    let [x, y] = flatcraft::ui::MIN_WINDOW;
    let (mut w, _) = sized([x, y], |s, _| many(s, 12));
    let panels = &mut app_mut(&mut w.h).ui.prepare.panels;
    panels.set_collapsed(flatcraft::ui::rails::SidePanel::Settings, false);
    w.h.run_plan();
    w.press(ui::TICK);
    let all = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(x, y));
    let whole = place(&w.h);
    assert!(all.contains_rect(whole), "{whole:?}");
    for name in [pick::NONE, "Cancel", "Use no job"] {
        let r = dialog_button(&w.h, pick::TITLE, name).rect();
        assert!(whole.contains_rect(r), "{name}: {r:?}");
    }
    let sheet = dialog(&w.h, pick::TITLE).get_by_label(pick::PREVIEW).rect();
    assert!(whole.contains_rect(sheet) && sheet.height() > 150.0);
}

/// The person's changes stay, and a job that was cut meanwhile comes in.
#[test]
fn a_job_cut_while_it_is_open_comes_in() {
    let (mut w, ids) = window(|s, _| {
        let old = [
            job(s, "Rocket", FOX),
            job(s, "Star", [120.0, 40.0, 40.0, 40.0]),
        ];
        tick(s, &[&old[0]]);
        switch(s, true);
        old
    });
    w.press(ui::PICK);
    w.click_row("Rocket");
    w.click_row("Star");
    let new = job(&w.s, "Moon", [30.0, 120.0, 40.0, 40.0]);
    // It is ticked by the engine, after what is remembered.
    assert_eq!(ticked(&w.s), [ids[0].clone(), new.clone()]);
    w.h.run_plan();
    assert_eq!(w.names(), ["Moon", "Star", "Rocket"]);
    assert!(is_on(&w.row("Moon")) && is_on(&w.row("Star")));
    // Each row has its place alone.
    let [moon, star] = ["Moon", "Star"].map(|n| w.row(n).rect());
    assert!(moon.bottom() <= star.top() + 0.1, "{moon:?} {star:?}");
    assert!(!is_on(&w.row("Rocket")));
    w.answer(&pick::use_label(2));
    assert_eq!(ticked(&w.s), [new, ids[1].clone()]);
}

/// A ticked job that has no row is not dropped without a word.
#[test]
fn use_keeps_what_the_list_does_not_show() {
    let (mut w, ids) = window(|s, _| {
        let ids = [
            job(s, "Rocket", FOX),
            job(s, "Star", [120.0, 40.0, 40.0, 40.0]),
        ];
        tick(s, &[&ids[0], &ids[1]]);
        switch(s, true);
        let mut g = s.lock().unwrap();
        g.remove_cut_entries(&ids[..1]).unwrap();
        drop(g);
        ids
    });
    w.press(ui::PICK);
    let rows = w.names().len();
    let left = ticked(&w.s);
    assert_eq!(w.says("not in the list"), rows < left.len());
    assert!(w.says(&pick::use_label(left.len())));
    w.answer(&pick::use_label(left.len()));
    assert_eq!(ticked(&w.s), left);
    assert!(left.contains(&ids[1]));
}

/// A job on two sheets leaves only its last one ticked, and the picker says
/// that it changed the ticks.
#[test]
fn a_job_on_several_sheets_is_explained() {
    let (mut w, id) = window(|s, _| {
        let old = job(s, "Rocket", FOX);
        tick(s, &[&old]);
        switch(s, true);
        rect(s, "front", [150.0, 40.0, 30.0, 30.0]);
        run(
            s,
            "steps.set",
            json!({ "id": 1, "mat_stays_loaded": false }),
        );
        let step = run(s, "steps.add", json!({}))["id"].clone();
        run(s, "steps.show", json!({ "id": step, "active": true }));
        material(s, jobs::VINYL, None);
        rect(s, "back", [150.0, 140.0, 30.0, 30.0]);
        let id = cut(s, "Badge");
        empty(s);
        id
    });
    assert_eq!(ticked(&w.s), [format!("{id}#2")]);
    w.press(ui::PICK);
    assert_eq!(
        w.names(),
        ["Badge, sheet 1 of 2", "Badge, sheet 2 of 2", "Rocket"]
    );
    assert!(w.says(pick::SEVERAL_SHEETS));
    w.answer(pick::NONE);
    assert!(!w.says(pick::SEVERAL_SHEETS));
}

/// Two colours are two sheets: the box and the picker name the one they mean.
#[test]
fn it_names_the_sheet() {
    let (mut w, _) = window(|s, _| {
        let red = Some("#D62828");
        material(s, jobs::VINYL, red);
        rect(s, "red", FOX);
        cut(s, "Red fox");
        empty(s);
        material(s, jobs::VINYL, red);
        rect(s, "red", [150.0, 40.0, 30.0, 30.0]);
        let id = run(s, "steps.add", json!({}))["id"].clone();
        run(s, "steps.show", json!({ "id": id, "active": true }));
        material(s, jobs::VINYL, Some("#1D4ED8"));
        rect(s, "blue", [150.0, 140.0, 30.0, 30.0]);
        switch(s, true);
    });
    assert!(w.says("Sheet: ") && w.says(", blue"));
    let red = w.s.lock().unwrap().doc().document.job.steps[0].id.0;
    run(&w.s, "steps.show", json!({ "id": red, "active": true }));
    w.h.run_plan();
    assert!(w.says(", red"));
    w.press(ui::PICK);
    assert!(w.says("Jobs cut with") && w.names() == ["Red fox"]);
    w.click_row("Red fox");
    w.answer(&pick::use_label(1));
    assert_eq!(ghost_lines(&w.h), 1);
    let blue = w.s.lock().unwrap().doc().document.job.steps[1].id.0;
    run(&w.s, "steps.show", json!({ "id": blue, "active": true }));
    w.h.run_plan();
    assert_eq!(ghost_lines(&w.h), 0);
}

/// The object on an earlier cut says so with the other findings, as soon as
/// the job is ticked, and no longer when it is not.
#[test]
fn the_object_on_an_earlier_cut_has_a_finding() {
    let (mut w, a) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
        rect(s, "a", [40.0, 50.0, 30.0, 30.0])
    });
    prepare::select(&w.s, &[a]);
    w.h.run_plan();
    assert!(!w.says("On an earlier cut"));
    switch(&w.s, true);
    w.h.run_plan();
    assert!(w.says("On an earlier cut"));
    switch(&w.s, false);
    w.h.run_plan();
    assert!(!w.says("On an earlier cut"));
}

/// Until the files are read the box says so, and never that nothing is there.
#[test]
fn it_says_that_it_reads() {
    let (mut w, _) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
        rect(s, "a", [150.0, 150.0, 30.0, 30.0]);
    });
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
    app_mut(&mut w.h).ui.earlier.worker = ui::Worker(std::sync::Arc::new(move |job| {
        let wait = std::sync::Arc::clone(&wait);
        std::thread::spawn(move || {
            let _ = wait.lock().unwrap().recv();
            job();
        });
        Ok(())
    }));
    switch(&w.s, true);
    for _ in 0..3 {
        w.h.step();
    }
    assert!(w.says(ui::READING));
    assert_eq!(ghost_lines(&w.h), 0);
    go.send(()).unwrap();
    crate::common::wait_until(&mut w.h, |a| a.ui.earlier.busy());
    assert!(!w.says(ui::READING));
    assert_eq!(ghost_lines(&w.h), 1);
}

/// A thread that crashes is not started over and over.
#[test]
fn a_failed_read_says_so() {
    let (mut w, _) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
    });
    let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = std::sync::Arc::clone(&runs);
    app_mut(&mut w.h).ui.earlier.worker = ui::Worker(std::sync::Arc::new(move |job| {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        drop(job);
        Ok(())
    }));
    switch(&w.s, true);
    for _ in 0..10 {
        w.h.step();
    }
    assert!(w.says(ui::NOT_READ));
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
    app_mut(&mut w.h).ui.earlier.worker = ui::Worker::default();
    w.press(ui::PICK);
    assert!(!w.says(ui::NOT_READ));
    w.answer("Cancel");
    assert_eq!(ghost_lines(&w.h), 1);
}

#[test]
fn the_distance_is_a_number_field() {
    let (mut w, _) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
        switch(s, true);
        rect(s, "a", [100.0, 40.0, 20.0, 20.0])
    });
    assert!(!w.says("on an earlier cut"));
    type_into(&mut w.h, ui::DISTANCE, "20");
    assert_eq!(sheet(&w.s).distance_mm, 20.0);
    assert!(w.says("lies on an earlier cut or is nearer to one than 20 mm"));
    assert!(w.dir.path().join("machines.toml").exists());
}
