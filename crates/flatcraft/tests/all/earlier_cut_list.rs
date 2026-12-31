//! "Place next to earlier cuts" at the foot of the cut list, and in the
//! previews of what goes around them.

use std::collections::BTreeSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::Workspace;
use flatcraft::ui::earlier as ui;
use flatcraft::ui::jobs::together::{
    CUT, CUT_MENU, EARLIER_CHANGED, EARLIER_CHANGED_FILE, LAYOUT, NO_ROOM_NEXT, PACKING, Packer,
};
use flatcraft::ui::save_file::ITEM;
use flatcraft::ui::toasts::ToastKind;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::cut_list::{Entry, EntryId, take};
use flatcraft_engine::earlier::{self, SheetKey};
use flatcraft_engine::session::{Session, UnlockedHook};
use flatcraft_mcp::SharedSession;
use serde_json::json;

use crate::common::earlier_jobs::{
    self as jobs, cut, empty, job, key, lose_outline, material, rect, switch, tick, ticked,
};
use crate::common::held::{run, runner};
use crate::common::prepare::{self, focus_window};
use crate::common::{AppHarness, FakePicker, RunPlan as _, app, app_mut};
use crate::earlier_window::{self as layout, FOX, Window, ghost_lines, is_on};

/// Puts a rectangle of `size` mm on the cut list, `count` times, and starts an
/// empty design.
pub(crate) fn put(s: &SharedSession, name: &str, [w, h]: [f64; 2], count: u32) {
    rect(s, name, [10.0, 10.0, w, h]);
    put_design(s, name, count);
}

/// [`put`] with all of the open design.
fn put_design(s: &SharedSession, name: &str, count: u32) {
    {
        let mut s = s.lock().unwrap();
        let ids: BTreeSet<ObjectId> = s.doc().document.objects.iter().map(|o| o.id).collect();
        let machine = s.destination(s.doc().id()).unwrap().machine.unwrap().id;
        let taken = take::snapshot(&s, s.doc().id(), Some(ids), Some(&machine.0)).unwrap();
        let (entry, design, picture) = taken.finish().unwrap();
        let entry = Entry {
            id: EntryId(name.to_lowercase()),
            name: name.into(),
            count,
            ..entry
        };
        s.cut_list.add(entry, &design, &picture).unwrap();
    }
    empty(s);
}

/// Jobs with what `with` put on the list, all of it ticked.
pub(crate) fn window<T>(with: impl FnOnce(&SharedSession, &std::path::Path) -> T) -> (Window, T) {
    sized([1400.0, 900.0], with)
}

fn sized<T>(
    size: [f32; 2],
    with: impl FnOnce(&SharedSession, &std::path::Path) -> T,
) -> (Window, T) {
    let (mut w, made) = layout::sized(size, with);
    let panels = &mut app_mut(&mut w.h).ui.prepare.panels;
    panels.set_collapsed(flatcraft::ui::rails::SidePanel::Jobs, false);
    app_mut(&mut w.h).ui.workspace = Workspace::Jobs;
    w.h.run_plan();
    let names: Vec<String> = {
        let s = w.s.lock().unwrap();
        s.cut_list
            .entries()
            .iter()
            .map(|e| e.name.clone())
            .collect()
    };
    for name in names {
        crate::cut_list::tick(&mut w.h, &name);
    }
    w.h.run_plan();
    (w, made)
}

/// The card at `at` says `text`.
pub(crate) fn card_at(h: &mut AppHarness, at: egui::Pos2, text: &str) -> bool {
    h.hover_at(at);
    h.run_plan();
    h.query_all_by_label_contains(text).next().is_some()
}

/// Where the pieces of the packed sheet are, as Layout gets them.
fn pieces(w: &mut Window) -> Vec<[f64; 4]> {
    let before = w.s.lock().unwrap().active;
    w.press(LAYOUT);
    let ids: Vec<u64> = {
        let s = w.s.lock().unwrap();
        s.doc().document.objects.iter().map(|o| o.id.0).collect()
    };
    let at = |id: &u64| {
        let b = prepare::bounds(&w.s, *id);
        ["x0", "y0", "x1", "y1"].map(|k| b[k].as_f64().unwrap())
    };
    let all = ids.iter().map(at).collect();
    {
        let mut s = w.s.lock().unwrap();
        s.docs.pop();
        s.active = before;
    }
    app_mut(&mut w.h).ui.workspace = Workspace::Jobs;
    w.h.run_plan();
    all
}

/// Whether a piece of the packed sheet is nearer than `mm` to `at` ([x, y, w,
/// h] in mm).
pub(crate) fn hits(w: &mut Window, [x, y, wide, high]: [f64; 4], mm: f64) -> bool {
    pieces(w).iter().any(|[x0, y0, x1, y1]| {
        *x0 < x + wide + mm && *x1 > x - mm && *y0 < y + high + mm && *y1 > y - mm
    })
}

fn one_ticked(s: &SharedSession, _: &std::path::Path) -> String {
    let id = job(s, "Rocket", FOX);
    put(s, "Star", [60.0, 50.0], 3);
    tick(s, &[&id]);
    switch(s, true);
    id
}

/// The jobs that were made of the cut list.
fn joined(w: &Window) -> Vec<flatcraft_engine::jobs::JobId> {
    let jobs = runner(&w.s).jobs();
    let made = jobs.iter().filter(|j| !j.designs.is_empty());
    made.map(|j| j.id).collect()
}

fn dimmed(w: &Window, name: &'static str) -> bool {
    let all = w.h.query_all_by_label(name);
    let button = all
        .into_iter()
        .find(|n| n.accesskit_node().role() == Role::Button);
    button.unwrap().accesskit_node().is_disabled()
}

type Held = Arc<Mutex<Vec<Box<dyn FnOnce() + Send>>>>;

/// Keeps the packings until [`go_on`].
fn hold(w: &mut Window) -> Held {
    let held = Held::default();
    let jobs = Arc::clone(&held);
    app_mut(&mut w.h).ui.jobs.together.packer = Packer(Arc::new(move |job| {
        jobs.lock().unwrap().push(job);
        Ok(())
    }));
    held
}

fn go_on(w: &mut Window, held: &Held) {
    app_mut(&mut w.h).ui.jobs.together.packer = Packer::default();
    let jobs = std::mem::take(&mut *held.lock().unwrap());
    jobs.into_iter().for_each(|job| job());
    w.h.run_plan();
}

// ------------------------------------------------------------ what it does

/// Off is as if no job was ever ticked.
#[test]
fn off_packs_as_before() {
    let sheet = |ticks: bool, on: bool| {
        let (mut w, _) = window(|s, _| {
            let id = job(s, "Rocket", FOX);
            put(s, "Star", [60.0, 50.0], 3);
            if ticks {
                tick(s, &[&id]);
            }
            switch(s, on);
        });
        assert_eq!(ghost_lines(&w.h), usize::from(on));
        pieces(&mut w)
    };
    let never = sheet(false, false);
    // Else this test would see no difference.
    assert_ne!(sheet(true, true), never);
    assert_eq!(sheet(true, false), never);
}

/// The job is cut where the preview has it.
#[test]
fn the_job_goes_around_them() {
    let (mut w, id) = window(one_ticked);
    w.press(CUT);
    let job = joined(&w)[0];
    let frozen = {
        crate::common::jobs::step_until(&mut w.h, "the plan", |h| {
            let jobs = Arc::clone(&app(h).session.lock().unwrap().jobs);
            jobs.frozen(job).is_some_and(|f| !f.steps.is_empty())
        });
        runner(&w.s).frozen(job).unwrap()
    };
    assert!(frozen.earlier.said.is_empty(), "{:?}", frozen.earlier.said);
    let (lines, _) = frozen.steps[0].toolpaths().unwrap();
    assert!(lines.len() >= 3);
    let taken = kurbo::Rect::new(25.1, 35.1, 94.9, 94.9);
    let inside = |p: &kurbo::Point| taken.contains(*p);
    assert!(!lines.iter().any(|l| l.points.iter().any(inside)));
    assert_eq!(ticked(&w.s), [id]);
}

/// A click on `what` at the foot of the list, and another FlatCraft takes a
/// new sheet in the same frame, when the window asks the clock for the `at`th
/// time.
fn click_while_it_changes(what: &str, at: usize) -> Window {
    click_while(what, at, |s, key| earlier::new_sheet(s, key).unwrap())
}

/// [`click_while_it_changes`] with another `change` by the other FlatCraft.
fn click_while(what: &str, at: usize, to: fn(&mut Session, &SheetKey)) -> Window {
    type Change = (usize, Box<dyn FnOnce() + Send>);
    let (mut w, _) = window(one_ticked);
    let change: Arc<Mutex<Option<Change>>> = Arc::default();
    let (hook, start) = (Arc::clone(&change), std::time::Instant::now());
    app_mut(&mut w.h).clock = Arc::new(move || {
        let mut hook = hook.lock().unwrap();
        match hook.take() {
            Some((1, run)) => run(),
            Some((n, run)) => *hook = Some((n - 1, run)),
            None => {}
        }
        start
    });
    w.h.run_plan();
    if what == ITEM {
        w.press(CUT_MENU);
    }
    let button = w.h.get_by_role_and_label(Role::Button, what).rect();
    let button = button.center();
    w.h.drag_at(button);
    w.h.step();
    let (key, dir) = (key(&w.s), w.dir.path().to_path_buf());
    let other = Box::new(move || {
        let other = crate::cut_together::another(&dir);
        to(&mut other.lock().unwrap(), &key);
    });
    *change.lock().unwrap() = Some((at, other));
    w.h.drop_at(button);
    w.h.run_plan();
    assert!(change.lock().unwrap().is_none(), "nothing changed");
    w
}

/// The ticks change after the frame looked at them and before the click is
/// done: nothing is sent, and the note says why.
#[test]
fn a_click_with_old_ticks_sends_nothing() {
    // The click asks the clock between the two, among the last of its frame.
    let noted = |w: &Window| crate::cut_list::notes(&w.h, EARLIER_CHANGED) == 1;
    let w = (1..40)
        .map(|at| click_while_it_changes(CUT, at))
        .find(noted);
    let w = w.expect("an old sheet was sent");
    assert!(joined(&w).is_empty());
    assert_eq!(ghost_lines(&w.h), 0);
    assert!(!dimmed(&w, CUT));
}

/// Only the distance changed, and the note is still true.
#[test]
fn the_note_is_true_for_another_distance() {
    let further = |s: &mut Session, key: &SheetKey| earlier::set_distance(s, key, 9.0).unwrap();
    let note = "What is set for earlier cuts changed, so nothing was sent.";
    let noted = |w: &Window| crate::cut_list::notes(&w.h, note) == 1;
    let w = (1..40).map(|at| click_while(CUT, at, further)).find(noted);
    let w = w.expect("no note that is true");
    assert!(joined(&w).is_empty());
    assert_eq!(ghost_lines(&w.h), 1);
}

/// The note asks for another click, so it is gone once that click worked.
#[test]
fn the_note_goes_when_the_next_click_works() {
    let kinds = |w: &Window, text: &str| -> Vec<ToastKind> {
        let toasts = app(&w.h).ui.toasts.iter();
        toasts.filter(|t| t.text == text).map(|t| t.kind).collect()
    };
    // The clock of this window stands still, so no note goes by itself.
    for (what, note) in [(CUT, EARLIER_CHANGED), (ITEM, EARLIER_CHANGED_FILE)] {
        let mut tries = (1..40).map(|at| click_while_it_changes(what, at));
        let mut w = (tries.find(|w| !kinds(w, note).is_empty())).expect("no note");
        assert_eq!(kinds(&w, note), [ToastKind::Warning], "{what}");
        if what == ITEM {
            let file = w.dir.path().join("sheet.gpgl");
            app_mut(&mut w.h).files = Box::new(FakePicker::answering([file]));
            w.press(CUT_MENU);
        }
        w.press(what);
        crate::common::wait_until(&mut w.h, |a| a.file_save.busy());
        assert_eq!(joined(&w).len(), usize::from(what == CUT));
        assert_eq!(app(&w.h).file_save.saved, u64::from(what == ITEM));
        assert_eq!(kinds(&w, note), [], "{what}");
    }
}

/// The ticks change while the file is planned, or after the dialog: no file,
/// and the note says why.
#[test]
fn ticks_that_change_while_it_saves_are_seen() {
    for at in [1, 2] {
        let (mut w, _) = window(one_ticked);
        let file = w.dir.path().join("sheet.gpgl");
        let picker = FakePicker::answering([file.clone()]);
        app_mut(&mut w.h).files = Box::new(picker.clone());
        let (key, dir) = (key(&w.s), w.dir.path().to_path_buf());
        let seen = AtomicUsize::new(0);
        w.s.lock().unwrap().unlocked_hook = Some(UnlockedHook(Arc::new(move |what: &str| {
            if what == "job.save_file" && seen.fetch_add(1, Ordering::SeqCst) + 1 == at {
                let other = crate::cut_together::another(&dir);
                earlier::new_sheet(&mut other.lock().unwrap(), &key).unwrap();
            }
        })));
        w.press(CUT_MENU);
        w.press(ITEM);
        crate::common::wait_until(&mut w.h, |a| a.file_save.busy());
        w.h.run_plan();
        assert!(!file.exists(), "{at}: an old sheet was saved");
        let asked = picker.requests.lock().unwrap().len();
        assert_eq!(asked, at - 1, "the dialog");
        assert_eq!(crate::cut_list::notes(&w.h, EARLIER_CHANGED_FILE), 1);
        let kind = app(&w.h).ui.toasts.last().unwrap().kind;
        assert_eq!(kind, ToastKind::Warning);
        // It is packed again, and still ticked.
        assert_eq!(ghost_lines(&w.h), 0);
        assert!(w.says("1 design, 3 pieces"));
    }
}

/// The same for the file of the sheet.
#[test]
fn a_file_with_old_ticks_is_not_saved() {
    let noted = |w: &Window| crate::cut_list::notes(&w.h, EARLIER_CHANGED_FILE) == 1;
    let w = (1..40)
        .map(|at| click_while_it_changes(ITEM, at))
        .find(noted);
    let w = w.expect("an old sheet was saved");
    assert!(!app(&w.h).file_save.busy());
    assert_eq!(ghost_lines(&w.h), 0);
}

/// Nothing waits for a thread that needs the session.
#[test]
fn no_packing_starts_under_the_session_lock() {
    let (mut w, _) = window(one_ticked);
    let locked = Arc::new(AtomicUsize::new(0));
    let (count, s) = (Arc::clone(&locked), w.s.clone());
    app_mut(&mut w.h).ui.jobs.together.packer = Packer(Arc::new(move |job| {
        count.fetch_add(usize::from(s.try_lock().is_err()), Ordering::SeqCst);
        job();
        Ok(())
    }));
    w.press(ui::TICK);
    w.press(ui::TICK);
    assert_eq!(ghost_lines(&w.h), 1);
    assert_eq!(locked.load(Ordering::SeqCst), 0);
}

// ------------------------------------------------------------- what it says

/// Until the files are read again the box says so, and nothing can be cut.
#[test]
fn it_says_that_it_reads() {
    let (mut w, _) = window(one_ticked);
    assert!(!w.says(ui::READING));
    w.press(ui::TICK);
    let held = hold(&mut w);
    w.h.get_by_label(ui::TICK).click();
    w.frames();
    assert!(w.says(ui::READING));
    assert!(dimmed(&w, CUT) && dimmed(&w, LAYOUT));
    go_on(&mut w, &held);
    assert!(!w.says(ui::READING) && w.says(&ui::on_this_sheet(1)));
    assert_eq!(ghost_lines(&w.h), 1);
}

/// Before the first sheet is there the tick is what is set, and waits.
#[test]
fn before_the_first_sheet_it_waits() {
    let (mut w, _) = window(one_ticked);
    crate::cut_list::tick(&mut w.h, "Star");
    w.h.run_plan();
    assert!(w.h.query_by_label(ui::TICK).is_none());
    let held = hold(&mut w);
    crate::cut_list::tick_box(&w.h, "Star").click();
    crate::cut_list::steps(&mut w.h, 4);
    let tick = w.h.get_by_role_and_label(Role::CheckBox, ui::TICK);
    assert!(is_on(&tick) && tick.accesskit_node().is_disabled());
    let at = tick.rect().center();
    (w.h.ctx).global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    w.h.hover_at(at);
    crate::cut_list::steps(&mut w.h, 4);
    assert!(w.says(PACKING));
    go_on(&mut w, &held);
    assert!(!prepare::disabled(&w.h, ui::TICK));
    assert!(w.says(&ui::on_this_sheet(1)));
}

/// A ticked job without an outline is named at the foot, and looked for again
/// when the person comes back.
#[test]
fn a_missing_outline_is_said_and_looked_for_again() {
    let (mut w, (path, kept)) = window(|s, dir| {
        let id = one_ticked(s, dir);
        let path = flatcraft_engine::outlines::path(dir, &id).unwrap();
        let kept = std::fs::read(&path).unwrap();
        lose_outline(dir, &id);
        (path, kept)
    });
    let missing = "I do not know where one of the ticked jobs was cut";
    assert!(w.says(missing), "{:?}", crate::common::painted_texts(&w.h));
    assert_eq!(ghost_lines(&w.h), 0);
    assert!(!dimmed(&w, CUT));
    std::fs::write(&path, kept).unwrap();
    focus_window(&mut w.h);
    w.h.run_plan();
    assert!(!w.says(missing));
    assert_eq!(ghost_lines(&w.h), 1);
}

#[test]
fn a_damaged_outline_is_said() {
    // In the way of the first row.
    let owl = [100.0, 10.0, 60.0, 50.0];
    let (mut w, _) = window(|s, dir| {
        let id = one_ticked(s, dir);
        std::fs::write(flatcraft_engine::outlines::path(dir, &id).unwrap(), "x").unwrap();
        let other = job(s, "Owl", owl);
        tick(s, &[&id, &other]);
    });
    assert!(w.says("I do not know where one of the ticked jobs was cut"));
    assert!(w.says("Rocket: The file with its outline is damaged."));
    // The other one is known.
    assert_eq!(ghost_lines(&w.h), 1);
    assert!(!hits(&mut w, owl, 4.9));
}

/// Nothing fits next to them: the foot says what to do, and New sheet helps.
#[test]
fn no_room_says_what_to_do() {
    let (mut w, _) = window(|s, _| {
        let id = job(s, "Rocket", [50.0, 50.0, 180.0, 180.0]);
        put(s, "Star", [150.0, 150.0], 1);
        tick(s, &[&id]);
        switch(s, true);
    });
    assert!(w.says(NO_ROOM_NEXT));
    assert!(dimmed(&w, CUT));
    // The person sees what is in the way.
    assert_eq!(ghost_lines(&w.h), 1);
    assert!(w.says("Cameo 2 · Mat 12x12"));
    w.press(ui::NEW_SHEET);
    assert!(!w.says(NO_ROOM_NEXT));
    assert!(!dimmed(&w, CUT));
}

/// With several sheets the sentence says which one is in the way, or that each
/// has its own New sheet.
#[test]
fn no_room_on_several_sheets_says_which() {
    let says = |both: bool| {
        let (w, _) = window(|s, _| {
            let red = Some("#D62828");
            let blue = Some("#1D4ED8");
            for (name, colour) in [("red", red), ("blue", blue)] {
                material(s, jobs::VINYL, colour);
                rect(s, name, [50.0, 50.0, 180.0, 180.0]);
                let id = cut(s, name);
                if both || name == "blue" {
                    tick(s, &[&id]);
                }
                empty(s);
            }
            material(s, jobs::VINYL, red);
            rect(s, "front", [10.0, 10.0, 150.0, 150.0]);
            let step = run(s, "steps.add", json!({}))["id"].clone();
            run(s, "steps.show", json!({ "id": step, "active": true }));
            material(s, jobs::VINYL, blue);
            rect(s, "back", [15.0, 15.0, 20.0, 20.0]);
            put_design(s, "Badge", 1);
            switch(s, true);
        });
        assert!(dimmed(&w, CUT));
        assert!(!w.says(NO_ROOM_NEXT));
        let blue = "no room next to the earlier cuts on Adhesive vinyl (permanent), blue.";
        (w.says(blue), w.says("Each sheet has its own New sheet"))
    };
    assert_eq!(says(false), (true, false));
    assert_eq!(says(true), (false, true));
}

/// "I could not look" is not "there is none".
#[test]
fn a_failed_look_says_so() {
    let (mut w, _) = window(|s, _| {
        job(s, "Rocket", FOX);
        put(s, "Star", [40.0, 30.0], 1);
    });
    w.work(drop);
    w.press(ui::TICK);
    assert!(!w.picking());
    assert!(w.says(ui::NOT_LOOKED) && !w.says("Nothing to pick"));
    app_mut(&mut w.h).ui.earlier.worker = ui::Worker::default();
    w.press(ui::PICK);
    assert_eq!(w.names(), ["Rocket"]);
}

#[test]
fn nothing_to_pick_says_why() {
    let (mut w, _) = window(|s, _| put(s, "Star", [40.0, 30.0], 1));
    w.press(ui::TICK);
    assert!(!w.picking());
    assert!(w.says("Nothing to pick: no job was cut with Cameo 2"));
    assert!(prepare::disabled(&w.h, ui::PICK));
}

#[test]
fn on_a_roll_dimmed_with_reason() {
    let (mut w, _) = window(|s, _| {
        job(s, "Rocket", FOX);
        run(s, "job.set_media", json!({ "id": "no-mat" }));
        put(s, "Star", [40.0, 30.0], 1);
        switch(s, true);
    });
    assert!(prepare::disabled(&w.h, ui::TICK));
    let on = |w: &Window| is_on(&w.h.get_by_role_and_label(Role::CheckBox, ui::TICK));
    assert!(!on(&w), "it does nothing here");
    // The machine keeps it for its mats.
    let earlier_on = |w: &Window| {
        let s = w.s.lock().unwrap();
        s.machines.list.iter().any(|m| m.remembered.earlier.on)
    };
    assert!(earlier_on(&w));
    let at = w.h.get_by_label(ui::TICK).rect().center();
    assert!(card_at(&mut w.h, at, earlier::ON_A_ROLL));
    assert!(!dimmed(&w, CUT));
    // Also before the first sheet is there.
    crate::cut_list::tick(&mut w.h, "Star");
    w.h.run_plan();
    let held = hold(&mut w);
    crate::cut_list::tick_box(&w.h, "Star").click();
    crate::cut_list::steps(&mut w.h, 4);
    assert!(!on(&w));
    go_on(&mut w, &held);
    assert!(!on(&w) && earlier_on(&w));
}

/// A design cut from a red and a blue sheet: the box names the one it is
/// about, each has its ticks, and the pieces keep clear of both.
#[test]
fn it_names_the_sheet_of_several_colours() {
    let blue_at = [120.0, 40.0, 60.0, 50.0];
    let (mut w, _) = window(|s, _| {
        let colours = [("red", "#D62828", FOX), ("blue", "#1D4ED8", blue_at)];
        for (name, colour, at) in colours {
            material(s, jobs::VINYL, Some(colour));
            rect(s, name, at);
            let id = cut(s, name);
            tick(s, &[&id]);
            empty(s);
        }
        material(s, jobs::VINYL, Some(colours[0].1));
        rect(s, "front", [10.0, 10.0, 60.0, 50.0]);
        let step = run(s, "steps.add", json!({}))["id"].clone();
        run(s, "steps.show", json!({ "id": step, "active": true }));
        material(s, jobs::VINYL, Some(colours[1].1));
        rect(s, "back", [15.0, 15.0, 20.0, 20.0]);
        put_design(s, "Badge", 2);
        switch(s, true);
    });
    let shows = |w: &Window, sheet: &str| {
        let all = crate::common::painted_texts(&w.h);
        all.iter().any(|t| t == sheet)
    };
    let red = "Adhesive vinyl (permanent), red";
    assert!(shows(&w, red));
    assert_eq!(ghost_lines(&w.h), 2);
    assert!(!hits(&mut w, FOX, 4.9) && !hits(&mut w, blue_at, 4.9));
    w.h.get_by_role_and_label(Role::ComboBox, "Sheet").click();
    w.h.run_plan();
    w.press("Adhesive vinyl (permanent), blue");
    assert!(!shows(&w, red));
    w.press(ui::PICK);
    assert_eq!(w.names(), ["blue"]);
    w.answer("Cancel");
    // New sheet is about this one only.
    w.press(ui::NEW_SHEET);
    assert_eq!(ghost_lines(&w.h), 1);
    assert!(w.says(ui::NO_JOBS));
}

/// Two steps on one sheet are one sheet: there is nothing to choose.
#[test]
fn two_steps_on_one_sheet_are_one() {
    let (w, _) = window(|s, _| {
        let id = job(s, "Rocket", FOX);
        rect(s, "front", [10.0, 10.0, 30.0, 30.0]);
        let step = run(s, "steps.add", json!({}))["id"].clone();
        run(s, "steps.show", json!({ "id": step, "active": true }));
        material(s, jobs::VINYL, None);
        rect(s, "back", [15.0, 15.0, 20.0, 20.0]);
        put_design(s, "Badge", 1);
        tick(s, &[&id]);
        switch(s, true);
    });
    assert!(w.says(&ui::on_this_sheet(1)));
    let sheets = w.h.query_by_role_and_label(Role::ComboBox, "Sheet");
    assert!(sheets.is_none());
}

/// The box, the numbers and the buttons are all there in the smallest window.
#[test]
fn the_smallest_window_fits() {
    let (mut w, _) = sized([900.0, 600.0], one_ticked);
    let window = w.h.ctx.content_rect();
    let mut last = 0.0;
    for name in [ui::TICK, ui::PICK, ui::DISTANCE, ui::NEW_SHEET, CUT] {
        let r = w.h.query_all_by_label(name).last().unwrap().rect();
        assert!(window.contains_rect(r), "{name} is outside: {r:?}");
        assert!(r.top() >= last - 1.0, "{name} is over the row before");
        last = r.top();
    }
    w.press(ui::TICK);
    assert!(w.h.query_by_label(ui::PICK).is_none());
}

// ------------------------------------------------------------- the previews

/// The preview of Arrange once is what the command does.
#[test]
fn arrange_once_previews_the_way_around() {
    let (mut w, ids) = layout::window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
        switch(s, true);
        [0.0, 60.0, 120.0].map(|x| rect(s, "a", [30.0 + x, 40.0, 50.0, 40.0]))
    });
    let ctx = w.h.ctx.clone();
    let snap = flatcraft::ui::prepare::snapshot(app_mut(&mut w.h), &ctx);
    let plan = flatcraft::ui::arrange::arrange_once_plan(&snap, 5.0, false).unwrap();
    let before = ids.map(|id| prepare::bounds(&w.s, id));
    run(
        &w.s,
        "arrange.auto",
        json!({ "spacing_mm": 5.0, "allow_turning": false }),
    );
    let x = |b: &serde_json::Value, k: &str| b[k].as_f64().unwrap();
    for (id, was) in ids.iter().zip(&before) {
        let now = prepare::bounds(&w.s, *id);
        let by = plan.moves.iter().find(|(key, _)| key == id).unwrap().1;
        assert!((x(&now, "x0") - x(was, "x0") - by.x).abs() < 0.01);
        assert!((x(&now, "y0") - x(was, "y0") - by.y).abs() < 0.01);
        let clear = x(&now, "x0") >= 94.9 || x(&now, "y0") >= 94.9 || x(&now, "y1") <= 35.1;
        assert!(clear || x(&now, "x1") <= 25.1, "{now}");
    }
}

/// An import on an earlier cut is offered a place beside it, and only while
/// the job is ticked.
#[test]
fn an_import_on_an_earlier_cut_is_offered_a_place() {
    use flatcraft::ui::report::BESIDE;
    let (mut w, _) = layout::window(|s, _| {
        let id = job(s, "Rocket", FOX);
        tick(s, &[&id]);
        switch(s, true);
    });
    let file = w.dir.path().join("sticker.svg");
    // With a hole nobody can cut, so the report stays open.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="M40 50h20v20h-20z"/><path d="M45 55h.01v.01h-.01z"/></svg>"#;
    std::fs::write(&file, svg).unwrap();
    let ctx = w.h.ctx.clone();
    app_mut(&mut w.h).apply(&ctx, vec![flatcraft::ui::Action::Dropped(vec![file])]);
    w.h.run_plan();
    let offered = |w: &Window| {
        let card = app(&w.h).ui.prepare.report.as_ref();
        card.is_some_and(|c| c.beside)
    };
    assert!(offered(&w));
    switch(&w.s, false);
    w.h.run_plan();
    assert!(!offered(&w));
    switch(&w.s, true);
    w.h.run_plan();
    assert!(offered(&w));
    w.press(BESIDE);
    assert!(!offered(&w));
    assert!(!w.says("lies on an earlier cut"));
}

/// The mat is lined up again: the pieces take the room of the old ticks, and
/// the box says why.
#[test]
fn a_mat_that_is_lined_up_again_is_told_at_the_foot() {
    let (mut w, _) = window(|s, dir| {
        jobs::line_up(s, [12.0, 14.5], [11.4, 14.8]);
        one_ticked(s, dir)
    });
    let note = flatcraft_engine::earlier::MOVED;
    assert!(!hits(&mut w, FOX, 4.9) && !w.says(note));
    jobs::line_up(&w.s, [12.0, 14.5], [11.4, 14.5]);
    w.h.run_plan();
    assert!(w.says(note));
    assert!(ticked(&w.s).is_empty());
    assert!(hits(&mut w, FOX, 0.0));
    w.press(ui::NEW_SHEET);
    assert!(!w.says(note));
}
