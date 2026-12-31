//! "Place next to earlier cuts" in the window: the box under Material, the
//! picker and the grey cuts on the mat.

use egui::accesskit::{Role, Toggled};
use egui_kittest::Node;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::earlier::{self as ui, pick};
use flatcraft::ui::jobs::together;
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
use crate::earlier_cut_list as list;

pub(crate) const FOX: [f64; 4] = [30.0, 40.0, 60.0, 50.0];

pub(crate) struct Window {
    pub(crate) h: AppHarness,
    pub(crate) s: SharedSession,
    pub(crate) dir: tempfile::TempDir,
}

/// The window on a session prepared by `with`.
pub(crate) fn window<T>(with: impl FnOnce(&SharedSession, &std::path::Path) -> T) -> (Window, T) {
    sized([1400.0, 900.0], with)
}

pub(crate) fn sized<T>(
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
    pub(crate) fn press(&mut self, label: &str) {
        self.h.get_by_label(label).click();
        self.h.run_plan();
    }

    pub(crate) fn answer(&mut self, name: &str) {
        dialog_button(&self.h, pick::TITLE, name).click();
        self.h.run_plan();
    }

    pub(crate) fn row(&self, name: &str) -> Node<'_> {
        let name: &'static str = Box::leak(pick::row_name(name).into_boxed_str());
        dialog(&self.h, pick::TITLE).get_by_role_and_label(Role::CheckBox, name)
    }

    pub(crate) fn click_row(&mut self, name: &str) {
        self.row(name).click();
        self.h.run_plan();
    }

    pub(crate) fn picking(&self) -> bool {
        app(&self.h).ui.earlier.picking()
    }

    pub(crate) fn picker(&self) -> &pick::Picker {
        app(&self.h).ui.earlier.picker.as_ref().unwrap()
    }

    pub(crate) fn says(&self, text: &str) -> bool {
        let text = &flatcraft::ui::groups::full(text);
        self.h.query_all_by_label_contains(text).next().is_some()
    }

    pub(crate) fn names(&self) -> Vec<String> {
        self.picker().listed().into_iter().map(|r| r.0).collect()
    }

    fn known(&self) -> bool {
        let s = self.s.lock().unwrap();
        let key = flatcraft_engine::earlier::key(&s).unwrap();
        flatcraft_engine::earlier::known(&s, &key).is_some()
    }
}

impl Window {
    /// The canvas has a note with `text`.
    fn paints(&self, text: &str) -> bool {
        let text = &flatcraft::ui::groups::full(text);
        let all = crate::common::painted_texts(&self.h);
        all.iter().any(|t| t.contains(text))
    }

    /// Gives every reading to `f` from now on.
    pub(crate) fn work(&mut self, f: impl Fn(ui::Job) + Send + Sync + 'static) {
        app_mut(&mut self.h).ui.earlier.worker = ui::Worker(std::sync::Arc::new(move |job| {
            f(job);
            Ok(())
        }));
    }

    /// Every reading waits until what this gives is dropped.
    fn hold(&mut self) -> std::sync::mpsc::Sender<()> {
        let (go, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Arc::new(std::sync::Mutex::new(wait));
        self.work(move |job| {
            let wait = std::sync::Arc::clone(&wait);
            std::thread::spawn(move || {
                let _ = wait.lock().unwrap().recv();
                job();
            });
        });
        go
    }

    /// Lets the held readings go.
    fn release(&mut self, go: std::sync::mpsc::Sender<()>) {
        drop(go);
        crate::common::wait_until(&mut self.h, |a| a.ui.earlier.busy());
    }

    pub(crate) fn frames(&mut self) {
        for _ in 0..3 {
            self.h.step();
        }
    }

    /// What is marked as too near, in whole mm as the canvas shows it.
    fn marks(&self) -> Vec<[i64; 4]> {
        let (rect, view) = match app(&self.h).ui.workspace {
            Workspace::Layout => {
                let st = &app(&self.h).ui.prepare;
                (st.canvas_rect, st.view)
            }
            _ => (app(&self.h).ui.cut.canvas_rect, app(&self.h).ui.cut.view),
        };
        let warn = app(&self.h).tokens.warn;
        let mark = |s: &egui::Shape| match s {
            egui::Shape::Rect(r) if r.stroke.width == 2.0 && r.stroke.color == warn => {
                let (a, b) = (
                    view.screen_to_mm(r.rect.left_top()),
                    view.screen_to_mm(r.rect.right_bottom()),
                );
                Some([a.x, a.y, b.x, b.y].map(|v| v.round() as i64))
            }
            _ => None,
        };
        let all = painted_in(&self.h, rect);
        all.iter().filter_map(mark).collect()
    }

    fn prepare(&mut self) {
        app_mut(&mut self.h).ui.workspace = Workspace::Prepare;
        self.h.run_plan();
    }
}

pub(crate) fn is_on(n: &Node<'_>) -> bool {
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
pub(crate) fn ghost_lines(h: &AppHarness) -> usize {
    let rect = match app(h).ui.workspace {
        Workspace::Layout => app(h).ui.prepare.canvas_rect,
        Workspace::Jobs => app(h).ui.jobs.preview.rect.unwrap(),
        _ => app(h).ui.cut.canvas_rect,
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

/// The foot of the cut list has the box of Layout. The preview shows the
/// earlier cuts, the pieces go around them, and the open design stays.
#[test]
fn the_cut_list_foot_has_the_same() {
    let (mut w, (id, open)) = list::window(|s, _| {
        let id = job(s, "Rocket", FOX);
        list::put(s, "Star", [60.0, 50.0], 3);
        (id, rect(s, "open", FOX))
    });
    let undo = undo_len(&w.s);
    assert!(!is_on(&w.h.get_by_role_and_label(Role::CheckBox, ui::TICK)));
    assert!(card_says(
        &mut w.h,
        ui::TICK,
        "For cutting the rest of a used sheet"
    ));
    assert_eq!(ghost_lines(&w.h), 0);
    assert!(
        list::hits(&mut w, FOX, 0.0),
        "off: the pieces start at the corner"
    );
    w.press(ui::TICK);
    assert!(w.picking());
    assert!(w.says("Jobs cut with Cameo 2 on"));
    let button = dialog_button(&w.h, pick::TITLE, &pick::use_label(0)).rect();
    assert!(list::card_at(
        &mut w.h,
        button.center(),
        "packs the ticked designs"
    ));
    w.click_row("Rocket");
    w.answer(&pick::use_label(1));
    assert_eq!(ticked(&w.s), [id]);
    assert!(w.says(&ui::on_this_sheet(1)));
    assert_eq!(ghost_lines(&w.h), 1);
    assert!(!list::hits(&mut w, FOX, 4.9), "a piece is too near");

    type_into(&mut w.h, ui::DISTANCE, "40");
    w.h.run_plan();
    assert_eq!(sheet(&w.s).distance_mm, 40.0);
    assert!(!list::hits(&mut w, FOX, 39.9), "a piece is too near");
    w.press(ui::NEW_SHEET);
    assert!(ticked(&w.s).is_empty());
    assert_eq!(ghost_lines(&w.h), 0);
    // Nothing of it was about the open design.
    assert_eq!(corner(&w.s, open), [30, 40]);
    assert_eq!(undo_len(&w.s), undo);
}

/// "Edit in Layout" brings the picked jobs along: they belong to the sheet.
#[test]
fn edit_in_layout_shows_the_ghosts() {
    let (mut w, _) = list::window(|s, _| {
        let id = job(s, "Rocket", FOX);
        list::put(s, "Star", [60.0, 50.0], 3);
        tick(s, &[&id]);
        switch(s, true);
    });
    w.press(together::LAYOUT);
    assert_eq!(app(&w.h).ui.workspace, Workspace::Layout);
    assert_eq!(ghost_lines(&w.h), 1);
    assert!(w.says(&ui::on_this_sheet(1)));
    assert!(!w.says("lies on an earlier cut") && !w.says("On an earlier cut"));
    assert!(w.marks().is_empty());
}

#[test]
fn the_tick_is_off_and_explains_itself() {
    let (mut w, _) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
    });
    assert_eq!(ticked(&w.s).len(), 1);
    assert!(!is_on(&w.h.get_by_role_and_label(Role::CheckBox, ui::TICK)));
    for gone in [ui::PICK, ui::DISTANCE, ui::NEW_SHEET] {
        assert!(w.h.query_by_label(gone).is_none(), "{gone}");
    }
    assert!(card_says(
        &mut w.h,
        ui::TICK,
        "For cutting the rest of a used sheet"
    ));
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

/// The row and the card of a job that FlatCraft did not see the end of.
#[test]
fn pick_says_that_the_end_of_a_job_is_not_known() {
    use flatcraft_engine::cutlog::CLOSED_WHILE_CUT;
    let (mut w, _) = window(|s, _| {
        let ends = bench_ends(s);
        ends.next(Err(TransportError::Io(CLOSED_WHILE_CUT.into())));
        job(s, "Moon", FOX)
    });
    w.press(ui::TICK);
    assert!(w.says(CLOSED_WHILE_CUT));
    assert!(!w.says(pick::FAILED));
    // All of it can be read, and it stays inside the row.
    let row = w.row("Moon").rect();
    let painted = crate::common::painted(&w.h);
    let said = painted.iter().find_map(|s| match s {
        egui::Shape::Text(t) if t.galley.text() == CLOSED_WHILE_CUT => Some(t),
        _ => None,
    });
    let said = said.unwrap();
    assert!(!said.galley.elided);
    let at = said.galley.rect.translate(said.pos.to_vec2());
    assert!(row.contains_rect(at), "{at:?} in {row:?}");
    assert!(!w.row("Moon").accesskit_node().is_disabled());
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
}

/// The design, its picture, its file and its export are the same with and
/// without the grey cuts.
#[test]
fn ghosts_go_nowhere() {
    let (mut w, _) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
        switch(s, true);
        rect(s, "a", [150.0, 150.0, 30.0, 30.0]);
    });
    let mut all = Vec::new();
    for (on, name) in [(true, "with"), (false, "without")] {
        switch(&w.s, on);
        w.h.run_plan();
        assert_eq!(ghost_lines(&w.h), usize::from(on));
        let file = |end: &str| w.dir.path().join(format!("{name}.{end}"));
        run(
            &w.s,
            "document.export",
            json!({ "path": file("svg"), "format": "svg" }),
        );
        run(&w.s, "project.save", json!({ "path": file("flatcraft") }));
        let saved = flatcraft_core::project::load(&file("flatcraft")).unwrap();
        let picture = flatcraft_core::project::read_thumbnail(&file("flatcraft")).unwrap();
        all.push((
            std::fs::read(file("svg")).unwrap(),
            picture.unwrap(),
            format!("{:?}", saved.objects),
        ));
    }
    assert!(all[0].0 == all[1].0, "the export");
    assert!(all[0].1 == all[1].1, "the picture");
    assert_eq!(all[0].2, all[1].2);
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
        rect(s, "den", [220.0, 50.0, 60.0, 30.0]);
    });
    let says = |w: &Window| w.paints(ui::MIRRORED);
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

/// A job on two sheets leaves only its last one ticked. The picker says what
/// to look at, and claims nothing.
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
    assert!(
        w.says("This job was cut on several sheets. Tick only the one that is on the mat now.")
    );
    assert!(!w.says("unticked"));
    w.answer(pick::NONE);
    assert!(!w.says("several sheets"));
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
    let go = w.hold();
    switch(&w.s, true);
    for _ in 0..3 {
        w.h.step();
    }
    assert!(w.says(ui::READING));
    assert_eq!(ghost_lines(&w.h), 0);
    w.release(go);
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

// ------------------------------------------------- readings that are slow or fail

fn one_ticked(s: &SharedSession, _: &std::path::Path) -> String {
    let id = job(s, "Rocket", FOX);
    tick(s, &[&id]);
    id
}

fn new_sheet(s: &SharedSession) {
    let key = key(s);
    flatcraft_engine::earlier::new_sheet(&mut s.lock().unwrap(), &key).unwrap();
}

/// A new sheet while the files are read: there is nothing to read any more.
#[test]
fn a_new_sheet_ends_the_reading() {
    let (mut w, _) = window(one_ticked);
    let go = w.hold();
    switch(&w.s, true);
    w.frames();
    assert!(w.says(ui::READING));
    new_sheet(&w.s);
    w.frames();
    assert!(!w.says(ui::READING) && w.says(ui::NO_JOBS));
    w.release(go);
    assert!(!w.says(ui::READING) && w.says(ui::NO_JOBS));
    assert_eq!(ghost_lines(&w.h), 0);
}

#[test]
fn a_new_sheet_ends_a_failed_reading() {
    let (mut w, _) = window(one_ticked);
    w.work(drop);
    switch(&w.s, true);
    w.frames();
    assert!(w.says(ui::NOT_READ));
    new_sheet(&w.s);
    w.frames();
    assert!(!w.says(ui::NOT_READ) && w.says(ui::NO_JOBS));
}

/// A red and a blue sheet, with what lies on each and the blue step active.
/// The jobs "Red fox" and "Blue fox" cut at [`FOX`]; only the red one is
/// ticked. The ids of the red and the blue step, and of the jobs.
fn two_sheets(s: &SharedSession) -> ([u32; 2], [String; 2]) {
    let colours = [("red", "#D62828"), ("blue", "#1D4ED8")];
    let jobs = [("Red fox", colours[0].1), ("Blue fox", colours[1].1)].map(|(name, colour)| {
        material(s, jobs::VINYL, Some(colour));
        rect(s, name, FOX);
        let id = cut(s, name);
        empty(s);
        id
    });
    material(s, jobs::VINYL, Some(colours[0].1));
    tick(s, &[&jobs[0]]);
    rect(s, "front", [40.0, 50.0, 30.0, 30.0]);
    let id = run(s, "steps.add", json!({}))["id"].clone();
    run(s, "steps.show", json!({ "id": id, "active": true }));
    material(s, jobs::VINYL, Some(colours[1].1));
    rect(s, "back", [150.0, 140.0, 30.0, 30.0]);
    switch(s, true);
    let s = s.lock().unwrap();
    let steps = &s.doc().document.job.steps;
    ([steps[0].id.0, steps[1].id.0], jobs)
}

const FRONT: &str = "'front' lies on an earlier cut";

/// What is known of one sheet is said while the other one is read.
#[test]
fn a_slow_sheet_hides_no_warning_of_the_other() {
    let (mut w, (_, ids)) = window(|s, _| two_sheets(s));
    assert!(w.says(FRONT));
    let go = w.hold();
    tick(&w.s, &[&ids[1]]);
    w.frames();
    assert!(w.says(ui::READING));
    assert!(w.says(FRONT));
    w.release(go);
    assert!(!w.says(ui::READING) && w.says(FRONT));
}

/// A warning about another sheet than the one of the box names it, and what
/// it is about is drawn: only its lines.
#[test]
fn a_warning_about_another_sheet_names_it() {
    let (mut w, ([red, _], _)) = window(|s, _| two_sheets(s));
    let fills = |w: &Window| {
        let all = painted_in(&w.h, app(&w.h).ui.prepare.canvas_rect);
        let mesh = |s: &&egui::Shape| matches!(s, egui::Shape::Mesh(_));
        all.iter().filter(mesh).count()
    };
    let (name, no_fill) = ("Adhesive vinyl (permanent), red", fills(&w));
    assert!(w.says(ui::NO_JOBS));
    assert!(w.says(&ui::on_the_sheet(name, FRONT)));
    assert_eq!(w.marks().len(), 1);
    assert_eq!(ghost_lines(&w.h), 1);
    run(&w.s, "steps.show", json!({ "id": red, "active": true }));
    w.h.run_plan();
    assert!(w.says(FRONT) && !w.says("On the sheet"));
    assert_eq!(ghost_lines(&w.h), 1);
    assert_eq!(fills(&w), no_fill + 1);
}

/// "I could not look" is not "there is none".
#[test]
fn a_failed_look_says_so() {
    let (mut w, id) = window(|s, _| job(s, "Rocket", FOX));
    w.work(drop);
    w.press(ui::TICK);
    assert!(!w.picking());
    assert!(w.says(ui::NOT_LOOKED));
    assert!(!w.says("Nothing to pick"));
    assert!(!prepare::disabled(&w.h, ui::PICK));
    app_mut(&mut w.h).ui.earlier.worker = ui::Worker::default();
    w.press(ui::PICK);
    assert_eq!(w.names(), ["Rocket"]);
    w.answer("Cancel");
    assert!(!w.says(ui::NOT_LOOKED));
    // Nor were the ticked ones removed.
    tick(&w.s, &[&id]);
    w.h.run_plan();
    w.work(drop);
    w.press(ui::PICK);
    assert!(!w.picking());
    assert!(!w.says("removed from the journal"));
    assert!(w.says(ui::NOT_LOOKED));
}

/// The open list keeps its rows and says that it may lack one.
#[test]
fn a_failed_second_look_keeps_the_rows() {
    let (mut w, _) = window(one_ticked);
    switch(&w.s, true);
    w.h.run_plan();
    w.press(ui::PICK);
    w.work(drop);
    w.click_row("Rocket");
    w.click_row("Rocket");
    job(&w.s, "Moon", [30.0, 120.0, 40.0, 40.0]);
    w.h.run_plan();
    assert_eq!(w.names(), ["Rocket"]);
    assert!(w.says(pick::LOOK_FAILED));
    assert!(!w.says("removed from the journal"));
    assert!(w.says(pick::NOT_DRAWN));
}

/// Nothing waits for a thread that needs the session.
#[test]
fn no_reading_starts_under_the_session_lock() {
    let (mut w, _) = window(|s, _| {
        one_ticked(s, std::path::Path::new(""));
        job(s, "Star", [120.0, 40.0, 40.0, 40.0]);
    });
    let held = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let (count, s) = (std::sync::Arc::clone(&held), w.s.clone());
    w.work(move |job| {
        let locked = s.try_lock().is_err();
        count.fetch_add(usize::from(locked), std::sync::atomic::Ordering::SeqCst);
        job();
    });
    w.press(ui::TICK);
    w.press(ui::PICK);
    w.click_row("Star");
    w.answer(&pick::use_label(2));
    assert_eq!(ticked(&w.s).len(), 2);
    assert_eq!(held.load(std::sync::atomic::Ordering::SeqCst), 0);
}

/// An agent's command read the files, not the window: the window still
/// prepares the picture of the cuts on its thread.
#[test]
fn the_window_draws_no_outline_itself() {
    let (mut w, _) = window(one_ticked);
    let go = w.hold();
    switch(&w.s, true);
    flatcraft_engine::earlier::around::catch_up(&w.s, false);
    assert!(w.known());
    w.frames();
    assert_eq!(ghost_lines(&w.h), 0);
    assert!(w.says(ui::READING));
    w.release(go);
    assert_eq!(ghost_lines(&w.h), 1);
    assert!(!w.says(ui::READING));
}

/// The same when that thread crashes: it says so and does not try for ever.
#[test]
fn a_failed_drawing_says_so() {
    let (mut w, _) = window(one_ticked);
    let runs = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = std::sync::Arc::clone(&runs);
    w.work(move |job| {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        drop(job);
    });
    switch(&w.s, true);
    flatcraft_engine::earlier::around::catch_up(&w.s, false);
    for _ in 0..3 {
        w.frames();
    }
    assert!(w.says(ui::NOT_READ) && !w.says(ui::READING));
    assert_eq!(runs.load(std::sync::atomic::Ordering::SeqCst), 1);
    w.prepare();
    assert!(w.paints(ui::NOT_READ_NOTE));
    app_mut(&mut w.h).ui.earlier.worker = ui::Worker::default();
    prepare::focus_window(&mut w.h);
    assert!(!w.paints(ui::NOT_READ_NOTE));
    assert_eq!(ghost_lines(&w.h), 1);
}

// ------------------------------------------------------------- the two canvases

/// Each group flips in its own place: what of it is cut elsewhere than
/// Layout has it is said. A single object flips on the spot.
#[test]
fn a_group_mirrored_in_place_says_where_to_look() {
    let (mut w, ids) = window(|s, _| {
        one_ticked(s, std::path::Path::new(""));
        switch(s, true);
        [
            rect(s, "small", [40.0, 45.0, 20.0, 20.0]),
            rect(s, "wide", [200.0, 45.0, 60.0, 20.0]),
        ]
    });
    run(&w.s, "job.set_mirror", json!({ "mirror": "each_group" }));
    w.h.run_plan();
    assert!(!w.paints(ui::MIRRORED_GROUPS));
    run(&w.s, "object.group", json!({ "ids": ids }));
    crate::common::select_none(&w.s);
    w.h.run_plan();
    assert!(w.paints(ui::MIRRORED_GROUPS));
    assert!(!w.paints(ui::MIRRORED));
    // The wide one lies on it when it is cut: marked where each canvas has it.
    assert_eq!(w.marks(), [[200, 45, 260, 65]]);
    w.prepare();
    assert_eq!(w.marks(), [[40, 45, 100, 65]]);
    assert!(!w.paints(ui::MIRRORED_GROUPS));
}

/// Prepare says what the box in Layout says.
#[test]
fn prepare_says_what_is_not_known() {
    let (mut w, _) = window(|s, dir| {
        let id = one_ticked(s, dir);
        rect(s, "a", [150.0, 150.0, 30.0, 30.0]);
        lose_outline(dir, &id);
    });
    w.prepare();
    let go = w.hold();
    switch(&w.s, true);
    w.frames();
    assert!(w.paints(ui::READING));
    w.release(go);
    assert!(!w.paints(ui::READING));
    assert!(w.paints(&ui::missing_note(1)));
}

#[test]
fn prepare_names_weeding_on_an_earlier_cut() {
    let (mut w, _) = window(|s, dir| {
        one_ticked(s, dir);
        switch(s, true);
        rect(s, "a", [10.0, 10.0, 10.0, 10.0]);
        rect(s, "b", [150.0, 150.0, 30.0, 30.0]);
        run(
            s,
            "job.set_weeding",
            json!({ "box": true, "margin_mm": 5.0, "lines": "horizontal" }),
        );
    });
    assert!(w.says("The weeding lines of"));
    w.prepare();
    assert!(w.paints("The weeding lines of"));
    assert!(!w.paints(ui::ON_ONE));
}

// ------------------------------------------------------------------ what is said

/// An outline that comes back is found when the person comes back.
#[test]
fn coming_back_to_the_window_looks_again() {
    let (mut w, (path, kept)) = window(|s, dir| {
        let id = one_ticked(s, dir);
        let path = flatcraft_engine::outlines::path(dir, &id).unwrap();
        let kept = std::fs::read(&path).unwrap();
        lose_outline(dir, &id);
        switch(s, true);
        (path, kept)
    });
    let missing = "I do not know where one of the ticked jobs was cut";
    assert!(w.says(missing));
    std::fs::write(&path, kept).unwrap();
    w.h.run_plan();
    assert!(w.says(missing));
    prepare::focus_window(&mut w.h);
    assert!(!w.says(missing));
    assert_eq!(ghost_lines(&w.h), 1);
}

/// Another FlatCraft crashed in the middle of a cut while this window was
/// open: its cut is there when the person comes back.
#[test]
fn coming_back_to_the_window_finds_the_crash_of_another() {
    let (mut w, id) = window(|s, dir| {
        let id = one_ticked(s, dir);
        switch(s, true);
        id
    });
    let text = std::fs::read_to_string(flatcraft_engine::cutlog::path(w.dir.path())).unwrap();
    let logged: Vec<serde_json::Value> = text
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    let mut entry = logged.into_iter().find(|e| e["id"] == id.as_str()).unwrap();
    entry["id"] = "crashed-1".into();
    let note = serde_json::json!({
        "kind": "flatcraft-cutting",
        "format_version": 1,
        "run": "gone-1",
        "entry": entry,
        "stays": [false],
    });
    let folder = w.dir.path().join(flatcraft_engine::begun::DIR);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("crashed-1.json"), note.to_string()).unwrap();
    w.h.run_plan();
    assert_eq!(sheet(&w.s).jobs, std::slice::from_ref(&id));
    prepare::focus_window(&mut w.h);
    let start = std::time::Instant::now();
    while sheet(&w.s).jobs.len() < 2 {
        assert!(start.elapsed().as_secs() < 10, "it never came");
        w.h.step();
        // `App::logic` does this in every frame, and the harness runs only
        // the frame itself.
        w.s.lock().unwrap().follow_tools();
    }
    assert_eq!(sheet(&w.s).jobs, [id, "crashed-1".into()]);
}

/// It says once that a job that ended is not ticked.
#[test]
fn a_job_that_is_not_ticked_is_told() {
    let (mut w, _) = window(|s, _| switch(s, true));
    let file = w.dir.path().join("machines.toml");
    let breaking = jobs::Ends::breaking(file);
    w.s.lock().unwrap().use_transports(Box::new(breaking));
    rect(&w.s, "a", FOX);
    cut(&w.s, "Rocket");
    let told = |w: &Window| {
        let all = &app(&w.h).ui.toasts;
        let ours = |t: &&flatcraft::ui::toasts::Toast| {
            let detail = t.detail.as_deref().unwrap_or_default();
            detail.contains("could not be ticked as an earlier cut")
        };
        all.iter().filter(ours).count()
    };
    for _ in 0..3 {
        w.h.run_plan();
        assert_eq!(told(&w), 1);
    }
}

/// A job that ended while "Use" read is ticked too.
#[test]
fn use_keeps_a_job_that_ended_meanwhile() {
    let (mut w, ids) = window(|s, _| {
        [
            job(s, "Moon", [30.0, 120.0, 40.0, 40.0]),
            job(s, "Rocket", FOX),
        ]
    });
    w.press(ui::TICK);
    w.click_row("Rocket");
    let first = std::sync::atomic::AtomicBool::new(true);
    let (s, moon) = (w.s.clone(), ids[0].clone());
    w.work(move |work| {
        let ended = first.swap(false, std::sync::atomic::Ordering::SeqCst);
        let (s, moon) = (s.clone(), moon.clone());
        std::thread::spawn(move || {
            if ended {
                tick(&s, &[&moon]);
            }
            work();
        });
    });
    w.answer(&pick::use_label(1));
    assert_eq!(ticked(&w.s), ids);
}

/// The notice after "Use" does not hide that a ticked job has no outline.
#[test]
fn the_notice_names_a_missing_job() {
    let (mut w, _) = window(|s, dir| {
        let lost = one_ticked(s, dir);
        lose_outline(dir, &lost);
        job(s, "Star", [30.0, 40.0, 60.0, 50.0]);
        switch(s, true);
        rect(s, "a", [40.0, 50.0, 30.0, 30.0]);
    });
    w.press(ui::PICK);
    w.click_row("Star");
    w.answer(&pick::use_label(2));
    assert!(w.says(ui::MOVED));
    assert!(w.says("I do not know where a ticked job was cut, so look at the mat."));
}

/// No room for the warm-up cut: its card blames the earlier cuts only when
/// they are in the way.
#[test]
fn the_warm_up_card_names_the_earlier_cuts() {
    use flatcraft::ui::cut::{NO_WARM_UP, NO_WARM_UP_EARLIER_CARD, WARM_UP};
    let (mut w, _) = window(|s, dir| {
        let plotters = dir.join("plotters");
        std::fs::create_dir_all(&plotters).unwrap();
        std::fs::write(
            plotters.join("usb-host.toml"),
            "id = \"usb-host\"\nname = \"usb-host\"\ninherits = \"silhouette-cameo-2\"\nknife_compensation = { Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }\nblade_offset_mm = 0.3\n",
        )
        .unwrap();
        s.lock().unwrap().profiles = flatcraft_device::ProfileStore::load(dir).unwrap();
        jobs::bench_with(s, "usb-host");
        for at in [
            [60.0, 60.0, 120.0, 34.0],
            [60.0, 146.0, 120.0, 34.0],
            [60.0, 60.0, 34.0, 120.0],
            [146.0, 60.0, 34.0, 120.0],
        ] {
            rect(s, "frame", at);
        }
        switch(s, true);
        cut(s, "Frame");
        jobs::empty_for(s, "usb-host");
        rect(s, "a", [100.0, 100.0, 40.0, 40.0]);
    });
    w.prepare();
    assert!(w.says(NO_WARM_UP));
    assert!(card_says(&mut w.h, WARM_UP, NO_WARM_UP_EARLIER_CARD));
}

// -------------------------------------------------------------- lined up again

/// Rocket is ticked on a mat and a plotter with a zero.
fn lined_up(s: &SharedSession, dir: &std::path::Path) -> String {
    jobs::line_up(s, [12.0, 14.5], [11.4, 14.8]);
    let id = one_ticked(s, dir);
    switch(s, true);
    id
}

/// The mat is lined up again: only the zero of the plotter is another one.
fn again(w: &mut Window) {
    jobs::plotter_at(&w.s, [11.4, 14.5]);
    w.h.run_plan();
}

const LINED_UP: &str = flatcraft_engine::earlier::MOVED;

#[test]
fn a_mat_that_is_lined_up_again_unticks_with_a_note() {
    let (mut w, id) = window(lined_up);
    assert_eq!(ghost_lines(&w.h), 1);
    assert!(!w.says(LINED_UP));
    again(&mut w);
    assert!(w.says(LINED_UP) && w.says(ui::NO_JOBS));
    assert_eq!(ghost_lines(&w.h), 0);
    assert!(ticked(&w.s).is_empty());
    // They are gone from the file, and the note stays for the person.
    let file = std::fs::read_to_string(w.dir.path().join("machines.toml")).unwrap();
    assert!(!file.contains(&id), "{file}");
    w.h.run_plan();
    assert!(w.says(LINED_UP));
    w.prepare();
    assert!(w.paints(LINED_UP));

    // The next start has nothing to say.
    let machine = key(&w.s).machine;
    let s = {
        use flatcraft_engine::session::Session;
        let profiles = flatcraft_device::ProfileStore::load(&w.dir.path().join("profiles"));
        let s = Session::with_finder(
            profiles.unwrap(),
            Default::default(),
            true,
            w.dir.path().into(),
            std::sync::Arc::new(flatcraft_device::link::fake::FakeFinder::new(Vec::new())),
        );
        std::sync::Arc::new(std::sync::Mutex::new(s))
    };
    let mut h = harness_sized(&w.dir, s.clone(), [1400.0, 900.0], 8, |a| {
        a.with_wall_clock(noon)
    });
    to_layout(&mut h);
    run(&s, "job.set_plotter", json!({ "id": jobs::CAMEO }));
    run(&s, "job.set_media", json!({ "id": jobs::MAT }));
    material(&s, jobs::VINYL, None);
    {
        let mut s = s.lock().unwrap();
        let doc = s.doc().id();
        s.pick_machine(doc, Some(machine));
    }
    h.run_plan();
    let at = key(&s);
    assert!(flatcraft_engine::earlier::sheet(&s.lock().unwrap(), &at).on);
    assert!(h.query_all_by_label_contains(ui::NO_JOBS).next().is_some());
    assert!(h.query_all_by_label_contains(LINED_UP).next().is_none());
}

#[test]
fn a_new_sheet_ends_the_note() {
    let (mut w, _) = window(lined_up);
    again(&mut w);
    assert!(w.says(LINED_UP));
    let button = w.h.get_by_label(ui::NEW_SHEET);
    assert!(!button.accesskit_node().is_disabled());
    w.press(ui::NEW_SHEET);
    assert!(!w.says(LINED_UP));
    let button = w.h.get_by_label(ui::NEW_SHEET);
    assert!(button.accesskit_node().is_disabled());
}

#[test]
fn the_next_cut_ends_the_note() {
    let (mut w, _) = window(lined_up);
    again(&mut w);
    rect(&w.s, "a", FOX);
    let id = cut(&w.s, "Next");
    crate::common::select_none(&w.s);
    w.h.run_plan();
    assert_eq!(ticked(&w.s), [id]);
    assert!(w.says(&ui::on_this_sheet(1)) && !w.says(LINED_UP));
    new_sheet(&w.s);
    w.h.run_plan();
    assert!(w.says(ui::NO_JOBS) && !w.says(LINED_UP));
}

#[test]
fn a_job_of_before_is_dimmed_in_the_list() {
    let (mut w, _) = window(lined_up);
    again(&mut w);
    w.press(ui::PICK);
    assert!(w.picking());
    assert!(w.says(flatcraft_engine::earlier::BEFORE));
    assert!(w.row("Rocket").accesskit_node().is_disabled());
}

/// The mat is lined up while the list is open.
#[test]
fn the_open_list_follows_the_mat() {
    let (mut w, _) = window(|s, dir| {
        jobs::line_up(s, [12.0, 14.5], [11.4, 14.8]);
        one_ticked(s, dir);
        new_sheet(s);
        switch(s, true);
    });
    w.press(ui::PICK);
    assert!(!w.row("Rocket").accesskit_node().is_disabled());
    again(&mut w);
    assert!(w.row("Rocket").accesskit_node().is_disabled());
}

/// While the box does not show, the old ticks stay for the next time.
#[test]
fn a_note_that_nobody_saw_is_kept() {
    let (mut w, id) = window(lined_up);
    let old = |w: &Window| {
        let file = std::fs::read_to_string(w.dir.path().join("machines.toml"));
        file.unwrap().contains(&id)
    };
    // The panel shows the picked object in place of the job.
    rect(&w.s, "a", [150.0, 150.0, 30.0, 30.0]);
    again(&mut w);
    assert!(!w.says(ui::NO_JOBS) && !w.says(LINED_UP));
    assert!(old(&w));
    crate::common::select_none(&w.s);
    w.h.run_plan();
    assert!(w.says(LINED_UP) && !old(&w));
}

/// Both sheets of the design had ticks. The note about the other one names it.
#[test]
fn the_note_about_another_sheet_names_it() {
    let (mut w, _) = window(|s, _| {
        jobs::line_up(s, [12.0, 14.5], [11.4, 14.8]);
        two_sheets(s)
    });
    again(&mut w);
    let name = "Adhesive vinyl (permanent), red";
    assert!(w.says(&ui::on_the_sheet(name, LINED_UP)));
    assert!(!w.says(FRONT));
}

/// A mat of a design that is not open is untouched until it shows.
#[test]
fn a_change_that_nobody_looks_at_is_told_later() {
    let (mut w, id) = window(lined_up);
    run(&w.s, "job.set_media", json!({ "id": "mat-12x24" }));
    w.h.run_plan();
    again(&mut w);
    assert!(w.says(ui::NO_JOBS) && !w.says(LINED_UP));
    let file = std::fs::read_to_string(w.dir.path().join("machines.toml")).unwrap();
    assert!(file.contains(&id));
    run(&w.s, "job.set_media", json!({ "id": jobs::MAT }));
    w.h.run_plan();
    assert!(w.says(LINED_UP));
}

/// The sheet without a colour begins with the old ticks of the red one and
/// the fresh one of the blue one: the note stays until the ticks change.
#[test]
fn the_note_beside_a_fresh_tick_stays() {
    let (mut w, blue) = window(|s, _| {
        jobs::line_up(s, [12.0, 14.5], [11.4, 14.8]);
        switch(s, true);
        material(s, jobs::VINYL, Some("#D62828"));
        rect(s, "Red fox", FOX);
        cut(s, "Red fox");
        empty(s);
        jobs::plotter_at(s, [11.4, 14.5]);
        material(s, jobs::VINYL, Some("#1D4ED8"));
        rect(s, "Blue fox", FOX);
        let blue = cut(s, "Blue fox");
        empty(s);
        blue
    });
    for _ in 0..4 {
        w.h.run_plan();
        assert_eq!(ticked(&w.s), std::slice::from_ref(&blue));
        assert!(w.says(LINED_UP));
    }
    assert!(!sheet(&w.s).moved, "it was not told");
    tick(&w.s, &[]);
    w.h.run_plan();
    assert!(!w.says(LINED_UP));
    tick(&w.s, &[&blue]);
    w.h.run_plan();
    assert!(!w.says(LINED_UP));
}

/// Whether the old ticks of `id` are still in the machines file.
fn kept(w: &Window, id: &str) -> bool {
    let file = std::fs::read_to_string(w.dir.path().join("machines.toml"));
    file.unwrap().contains(id)
}

#[test]
fn a_note_under_a_dialog_is_not_told_yet() {
    let (mut w, id) = window(lined_up);
    app_mut(&mut w.h).ui.about.open = true;
    w.h.run_plan();
    again(&mut w);
    assert!(kept(&w, &id));
    app_mut(&mut w.h).ui.about.open = false;
    w.h.run_plan();
    assert!(w.says(LINED_UP) && !kept(&w, &id));
}

#[test]
fn a_note_that_is_scrolled_out_is_not_told_yet() {
    let (x, y) = (flatcraft::ui::MIN_WINDOW[0], 400.0);
    let (mut w, id) = sized([x, y], lined_up);
    let panels = &mut app_mut(&mut w.h).ui.prepare.panels;
    panels.set_collapsed(flatcraft::ui::rails::SidePanel::Settings, false);
    w.h.run_plan();
    again(&mut w);
    let note = w.h.query_all_by_label_contains(LINED_UP).next();
    let at = note.map(|n| n.rect());
    assert!(at.is_none_or(|r| r.top() > y), "{at:?}");
    assert!(kept(&w, &id));
    w.h.get_by_label(ui::NEW_SHEET).scroll_to_me();
    w.h.run_plan();
    assert!(w.says(LINED_UP) && !kept(&w, &id));
}

/// The old ticks could not be taken out of the file: it is tried again when
/// the machines change, not in every frame and not only at the next start.
#[cfg(unix)]
#[test]
fn a_note_that_could_not_be_saved_is_tried_again() {
    use std::os::unix::fs::PermissionsExt as _;
    let (mut w, id) = window(lined_up);
    rect(&w.s, "a", [150.0, 150.0, 30.0, 30.0]);
    again(&mut w);
    let config = w.dir.path().to_path_buf();
    let may = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(&config, mode).unwrap();
    };
    may(0o555);
    crate::common::select_none(&w.s);
    w.h.run_plan();
    may(0o755);
    assert!(w.says(LINED_UP) && kept(&w, &id));
    w.h.run_plan();
    assert!(w.says(LINED_UP) && kept(&w, &id));
    let at = key(&w.s);
    flatcraft_engine::earlier::set_distance(&mut w.s.lock().unwrap(), &at, 8.0).unwrap();
    w.h.run_plan();
    assert!(w.says(LINED_UP) && !kept(&w, &id));
}

/// Another FlatCraft crashed in a cut from before the mat was lined up: the
/// window says that it is not ticked, once.
#[test]
fn coming_back_to_the_window_tells_a_crash_from_before() {
    let (mut w, id) = window(|s, dir| {
        let id = lined_up(s, dir);
        new_sheet(s);
        id
    });
    let text = std::fs::read_to_string(flatcraft_engine::cutlog::path(w.dir.path())).unwrap();
    let mut entry: serde_json::Value = (text.lines())
        .map(|l| serde_json::from_str(l).unwrap())
        .find(|e: &serde_json::Value| e["id"] == id.as_str())
        .unwrap();
    entry["id"] = "crashed-1".into();
    let note = json!({
        "kind": "flatcraft-cutting",
        "format_version": 1,
        "run": "gone-1",
        "entry": entry,
        "stays": [false],
        "start_mm": [12.0, 14.5],
    });
    let folder = w.dir.path().join(flatcraft_engine::begun::DIR);
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("crashed-1.json");
    std::fs::write(&file, note.to_string()).unwrap();
    let told = |w: &Window| {
        let all = app(&w.h).ui.toasts.iter();
        all.filter(|t| format!("{t:?}").contains("lined up since"))
            .count()
    };
    prepare::focus_window(&mut w.h);
    let start = std::time::Instant::now();
    while told(&w) == 0 {
        assert!(start.elapsed().as_secs() < 10, "it is never told");
        w.h.step();
    }
    assert!(!file.exists());
    prepare::focus_window(&mut w.h);
    w.h.run_plan();
    assert_eq!(told(&w), 1);
}
