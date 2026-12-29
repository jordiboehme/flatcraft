//! The Handwriting tool: a click on the mat, words, Apply. Nothing gets
//! into the project before that, and no words are lost without a word.

use crate::common;
use crate::handwriting_worker::{Desk, desk};

use std::sync::Arc;

use common::*;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::handwriting::tool::{self, HINT, MARKER_CARD, STILL_WRITING, WORDS_WAIT};
use flatcraft::ui::handwriting::{Draft, Of};
use flatcraft::ui::inspector::handwriting::*;
use flatcraft::ui::long::BUSY_CARD;
use flatcraft::ui::menu_model::{Cmd, MenuInput, MenuModel};
use flatcraft::ui::prepare::{Snapshot, snapshot};
use flatcraft::ui::rails::SidePanel;
use flatcraft::ui::ribbon::{self, Hit};
use flatcraft::ui::tools::{self, Act};
use flatcraft::ui::{
    Action, CLOSE_ANYWAY, KEEP_OPEN, QUIT_WORDS, Unsaved, WORDS_CLOSED, WORDS_NOT_SAVED, Workspace,
};
use flatcraft_core::document::ObjectId;
use flatcraft_core::text::Align;
use flatcraft_engine::handwriting::{
    CLOSED, Handwriter, MISSING, STOPPED, STOPPED_FIRST, UNSUPPORTED,
};
use flatcraft_engine::session::Origin;
use kurbo::Point;
use serde_json::json;

// ---------------------------------------------------------------- helpers

impl Desk {
    /// Clicks the button in the ribbon.
    fn take_tool(&mut self) {
        let b = self.h.get_by_role_and_label(Role::Button, tool::TITLE);
        let at = b.rect().center();
        click_at(&mut self.h, at);
        assert!(app(&self.h).ui.prepare.handwriting_tool);
    }

    /// Clicks on the mat at `mm`.
    fn click_mat(&mut self, x: f64, y: f64) {
        let view = app(&self.h).ui.prepare.view;
        click_at(&mut self.h, view.mm_to_screen(Point::new(x, y)));
    }

    /// The tool, a click and the words.
    fn begin(&mut self, words: &str) {
        self.take_tool();
        self.click_mat(50.0, 60.0);
        for (i, line) in words.split('\n').enumerate() {
            if i > 0 {
                self.h.key_press(Key::Enter);
                self.h.step();
            }
            self.h.get_by_label(WORDS).type_text(line);
            self.h.step();
        }
    }

    fn marker(&mut self) -> Option<[f64; 2]> {
        self.h.step();
        self.h.step();
        app(&self.h).ui.prepare.handwriting.marker
    }

    fn at_marker(&mut self, x: f64, y: f64) -> bool {
        self.marker()
            .is_some_and(|[a, b]| (a - x).abs() < 0.3 && (b - y).abs() < 0.3)
    }

    fn new_draft(&self) -> Option<&Draft> {
        let drafts = &app(&self.h).ui.prepare.handwriting.drafts;
        drafts.new_one(self.doc_id())
    }

    fn objects(&self) -> usize {
        self.s.lock().unwrap().doc().document.objects.len()
    }

    fn act(&mut self, action: Action) {
        let ctx = self.h.ctx.clone();
        app_mut(&mut self.h).apply(&ctx, vec![action]);
        self.show();
    }

    fn escape(&mut self) {
        self.h.key_press(Key::Escape);
        self.h.step();
        self.h.step();
    }

    fn undo_steps(&self) -> usize {
        undo_len(&self.s)
    }

    fn save(&mut self, name: &str) {
        let path = self.dir.path().join(name);
        self.run("project.save", json!({ "path": path }));
        self.show();
    }

    fn press_button(&mut self, name: &str) {
        self.h.get_by_role_and_label(Role::Button, name).click();
        self.h.step();
        self.h.step();
    }

    fn closing(&self) -> bool {
        app(&self.h).ui.closing
    }

    fn snap(&mut self) -> Snapshot {
        let ctx = self.h.ctx.clone();
        snapshot(app_mut(&mut self.h), &ctx)
    }

    fn asks(&self) -> Option<&Unsaved> {
        app(&self.h).ui.unsaved.as_ref()
    }
}

/// A test frame takes a quarter of a second: two clicks are a double-click
/// all the same.
fn slow_double_clicks(d: &mut Desk) {
    // A click before it (on the tool) would make it a triple-click.
    for _ in 0..20 {
        d.h.step();
    }
    d.h.ctx
        .options_mut(|o| o.input_options.max_double_click_delay = 2.0);
}

// ---------------------------------------------------------------- the way

#[test]
fn the_card_says_that_a_hand_is_picked_like_a_font() {
    let mut d = desk();
    assert!(d.card_says(tool::TITLE, "You pick the hand like a font"));
}

#[test]
fn click_type_apply() {
    let mut d = desk();
    let step = d.run("steps.add", json!({}))["id"].as_u64().unwrap();
    d.run("steps.show", json!({ "id": step, "active": true }));
    d.show();
    d.take_tool();
    assert!(painted_texts(&d.h).iter().any(|t| t == HINT));
    d.click_mat(50.0, 60.0);
    assert!(!app(&d.h).ui.prepare.handwriting_tool, "one click");
    assert!(d.at_marker(50.0, 60.0));
    assert!(d.h.get_by_label(WORDS).is_focused(), "just type");
    d.h.get_by_label(WORDS).type_text("Dear");
    d.h.step();
    d.h.key_press(Key::Enter);
    d.h.step();
    d.h.get_by_label(WORDS).type_text("Anna");
    d.h.step();
    assert_eq!((d.objects(), d.undo_steps()), (0, 1), "only the step");
    d.pen.hold();
    d.click(APPLY);
    d.pen.begins("Dear");
    d.pen.finish();
    d.lines_show(1);
    assert!(d.preview().is_some(), "the first line shows");
    assert!(d.marker().is_none(), "nothing strikes it through");
    d.pen.begins("Anna");
    d.pen.finish();
    d.done();
    assert_eq!((d.objects(), d.undo_steps()), (1, 2));
    let id = {
        let s = d.s.lock().unwrap();
        let o = &s.doc().document.objects[0];
        assert_eq!(u64::from(o.step.0), step);
        assert_eq!(
            s.doc().selection.iter().copied().collect::<Vec<_>>(),
            [o.id]
        );
        let start = o.transform.affine(o.local_bounds) * {
            let [x, y] = o.handwriting.as_ref().unwrap().baseline;
            Point::new(x, y)
        };
        assert!(start.distance(Point::new(50.0, 60.0)) < 0.3, "{start:?}");
        o.id.0
    };
    assert_eq!(d.words(id), "Dear\nAnna");
    // The section goes on with it.
    assert_eq!(d.text(WORDS), "Dear\nAnna");
    assert!(d.marker().is_none() && d.new_draft().is_none());
    assert!(!d.has(NOT_WRITTEN));
}

#[test]
fn nothing_is_made_before_apply() {
    let mut d = desk();
    d.take_tool();
    d.click_mat(50.0, 60.0);
    assert!(d.marker().is_some());
    d.escape();
    assert!(!d.h.get_by_label(WORDS).is_focused(), "the keys back");
    assert!(d.marker().is_some());
    d.escape();
    assert!(d.marker().is_none() && !d.has(WORDS));
    assert_eq!((d.objects(), d.undo_steps()), (0, 0));
    assert!(!d.s.lock().unwrap().doc().dirty);
    // With the tool on, Esc goes back to selecting.
    d.take_tool();
    d.escape();
    assert!(!app(&d.h).ui.prepare.handwriting_tool);
}

#[test]
fn escape_keeps_words_and_says_so() {
    let mut d = desk();
    d.begin("Dear");
    d.escape();
    assert!(d.toasts().is_empty());
    d.escape();
    assert_eq!(d.toasts(), [WORDS_WAIT]);
    assert_eq!(d.text(WORDS), "Dear");
    assert!(d.marker().is_some());
    assert!(d.card_says(DISCARD, DISCARD_NEW_CARD));
    d.click(DISCARD);
    assert!(d.marker().is_none() && !d.has(WORDS));
}

#[test]
fn a_second_click_moves_the_marker() {
    let mut d = desk();
    d.begin("Dear");
    d.take_tool();
    d.click_mat(120.0, 90.0);
    assert!(d.at_marker(120.0, 90.0));
    assert_eq!(d.text(WORDS), "Dear");
    // A double-click on it goes back to the words.
    d.escape();
    let at = app(&d.h)
        .ui
        .prepare
        .view
        .mm_to_screen(Point::new(120.0, 90.0));
    slow_double_clicks(&mut d);
    double_click_at(&mut d.h, at);
    d.show();
    assert!(d.h.get_by_label(WORDS).is_focused());
}

#[test]
fn a_double_click_places_it_and_keeps_the_keys() {
    let mut d = desk();
    d.take_tool();
    let at = app(&d.h)
        .ui
        .prepare
        .view
        .mm_to_screen(Point::new(50.0, 60.0));
    slow_double_clicks(&mut d);
    double_click_at(&mut d.h, at);
    d.show();
    assert!(d.h.get_by_label(WORDS).is_focused());
    assert!(d.at_marker(50.0, 60.0));
}

#[test]
fn another_tool_ends_it() {
    let mut d = desk();
    let others = [
        (Act::Text, "Text"),
        (Act::Bridge, "Bridge"),
        (Act::Shapes, "Shapes: Rectangle"),
    ];
    for (act, name) in others {
        d.take_tool();
        d.click_mat(50.0, 60.0);
        d.take_tool();
        click_button(&mut d, name);
        let st = &app(&d.h).ui.prepare;
        assert!(!st.handwriting_tool, "{act:?}");
        let on = st.text_tool || st.bridge_tool.is_some() || st.shape_tool.is_some();
        assert!(on, "{act:?}");
        assert!(d.marker().is_none(), "{act:?}: nothing was typed");
        // And the other way round.
        d.take_tool();
        let st = &app(&d.h).ui.prepare;
        assert!(!st.text_tool && st.bridge_tool.is_none() && st.shape_tool.is_none());
        d.escape();
    }
    // Words wait for the end of the other tool.
    d.begin("Dear");
    click_button(&mut d, "Text");
    d.escape();
    assert!(d.marker().is_some());
    assert_eq!(d.text(WORDS), "Dear");
}

fn click_button(d: &mut Desk, name: &str) {
    let at =
        d.h.get_by_role_and_label(Role::Button, name)
            .rect()
            .center();
    click_at(&mut d.h, at);
}

#[test]
fn a_selection_removes_the_marker() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.take_tool();
    d.click_mat(50.0, 120.0);
    let none = |d: &Desk| d.s.lock().unwrap().doc().selection.is_empty();
    assert!(none(&d), "the click clears the selection");
    d.select(&[id]);
    assert!(d.marker().is_none());
    d.select(&[]);
    assert!(d.marker().is_none(), "nothing was typed");
    // With words it waits.
    d.take_tool();
    d.click_mat(50.0, 120.0);
    d.h.get_by_label(WORDS).type_text("Dear");
    d.h.step();
    d.select(&[id]);
    assert!(d.marker().is_none());
    assert_eq!(d.text(WORDS), "ab");
    d.select(&[]);
    assert!(d.marker().is_some());
    assert_eq!(d.text(WORDS), "Dear");
}

#[test]
fn a_tab_and_a_workspace_keep_only_words() {
    let mut d = desk();
    let first = d.doc_id();
    let go = |d: &mut Desk| {
        d.act(Action::SetWorkspace(Workspace::Prepare));
        d.act(Action::SetWorkspace(Workspace::Layout));
    };
    d.take_tool();
    d.click_mat(50.0, 60.0);
    go(&mut d);
    assert!(d.marker().is_none(), "nothing was typed");
    d.begin("Dear");
    d.take_tool();
    go(&mut d);
    assert!(!app(&d.h).ui.prepare.handwriting_tool);
    assert!(d.marker().is_some());
    d.run("document.new", json!({}));
    d.show();
    assert!(d.marker().is_none() && !d.has(WORDS));
    d.act(Action::Switch(first));
    assert_eq!(d.text(WORDS), "Dear");
}

#[test]
fn the_folded_panel_opens() {
    let mut d = desk();
    let st = &mut app_mut(&mut d.h).ui.prepare;
    st.panels.set_collapsed(SidePanel::Settings, true);
    d.show();
    d.begin("Dear");
    assert_eq!(d.text(WORDS), "Dear");
    assert!(d.card_says(NAME, MARKER_CARD));
}

#[test]
fn a_failed_first_apply_keeps_marker_and_words() {
    let mut d = desk();
    d.begin("Dear");
    let broke = Handwriter::made_up("broken", Arc::new(|_, _, _, _| panic!("the pen broke")));
    let good = std::mem::replace(&mut d.s.lock().unwrap().handwriter, Arc::new(broke));
    d.click(APPLY);
    d.done();
    let failed = d.new_draft().unwrap().failed.clone().expect("the reason");
    assert!(d.has(&failed));
    assert_eq!(d.text(WORDS), "Dear");
    assert!(d.at_marker(50.0, 60.0));
    assert_eq!((d.objects(), d.undo_steps()), (0, 0));
    d.s.lock().unwrap().handwriter = good;
    d.h.step();
    d.click(APPLY);
    d.done();
    assert_eq!(d.objects(), 1);
    // A sign it cannot write is told before Apply.
    d.select(&[]);
    d.take_tool();
    d.click_mat(50.0, 120.0);
    d.h.get_by_label(WORDS).type_text("\u{42f}");
    d.h.step();
    d.dimmed(APPLY, UNSUPPORTED.split('{').next().unwrap());
}

#[test]
fn a_stopped_first_writing_keeps_marker_and_words() {
    let mut d = desk();
    d.begin("Dear");
    d.pen.hold();
    d.click(APPLY);
    d.pen.begins("Dear");
    // A click with the tool does not take the place away from it.
    d.take_tool();
    d.click_mat(120.0, 90.0);
    assert_eq!(d.toasts(), [STILL_WRITING]);
    assert!(d.at_marker(50.0, 60.0));
    d.escape();
    d.escape();
    assert!(d.marker().is_some(), "Esc is no Stop");
    assert!(d.card_says(STOP, STOP_NEW_CARD));
    d.click(STOP);
    d.pen.finish();
    d.done();
    assert_eq!((d.text(WORDS), d.objects()), ("Dear".into(), 0));
    assert!(d.at_marker(50.0, 60.0));
    assert!(d.has(STOPPED_NEW), "there is no old writing");
    assert!(!d.has(STOPPED) && !d.has(STOPPED_FIRST));
}

#[test]
fn the_bar_tells_where_the_words_of_a_new_one_are() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.begin("Dear");
    d.pen.hold();
    d.click(APPLY);
    d.pen.begins("Dear");
    d.select(&[id]);
    d.h.step();
    assert!(d.card_says(&writing_note(1, 1), OWN_NEW_CARD));
    assert!(d.card_says(STOP_OWN, STOP_OWN_NEW_CARD));
    d.click_mat(200.0, 200.0);
    d.h.step();
    assert_eq!(d.text(WORDS), "Dear", "as the card says");
    d.pen.finish();
    d.done();
}

#[test]
fn the_marker_shows_while_another_one_is_written() {
    let mut d = desk();
    let a = d.card(&["ab", "cd"]);
    d.select(&[a]);
    d.pen.hold();
    d.type_in(WORDS, "ef\ngh");
    d.click(APPLY);
    d.pen.begins("ef");
    d.pen.finish();
    d.pen.begins("gh");
    d.lines_show(1);
    assert!(d.preview().is_some());
    d.take_tool();
    d.click_mat(120.0, 150.0);
    assert!(d.at_marker(120.0, 150.0));
    d.pen.finish();
    d.done();
    assert!(d.at_marker(120.0, 150.0));
}

#[test]
fn a_fresh_marker_has_nothing_to_write_or_discard() {
    let mut d = desk();
    d.take_tool();
    d.click_mat(50.0, 60.0);
    assert!(d.marker().is_some() && d.has(WORDS));
    assert!(!d.has(NOT_WRITTEN) && !d.has(DISCARD));
    // Nothing was changed, so "Apply your changes first." would be wrong.
    d.dimmed(AGAIN, NOTHING_TO_REPEAT);
    d.h.get_by_label(WORDS).focus();
    d.h.step();
    d.h.get_by_label(WORDS).type_text("Dear");
    d.h.step();
    d.h.step();
    assert!(d.has(NOT_WRITTEN) && d.has(DISCARD));
}

/// The Tool row of the Job card follows the section of a new handwriting:
/// it belongs to the job, so it does not stand right under the buttons.
#[test]
fn the_tool_row_stands_apart_from_a_new_handwriting() {
    let mut d = desk();
    d.take_tool();
    d.click_mat(50.0, 60.0);
    let button = |label: &str| d.h.get_by_role_and_label(Role::Button, label).rect();
    let buttons = button(AGAIN).bottom();
    let tool = d.h.get_by_role_and_label(Role::ComboBox, "Tool").rect();
    let gap = tool.top() - buttons;
    assert!(gap >= flatcraft::ui::metrics::SPACE_12, "{gap}");
}

#[test]
fn another_tab_ends_the_tool() {
    let mut d = desk();
    let first = d.doc_id();
    d.run("document.new", json!({}));
    d.show();
    d.take_tool();
    d.act(Action::Switch(first));
    assert_eq!(d.doc_id(), first);
    assert!(!app(&d.h).ui.prepare.handwriting_tool);
}

#[test]
fn the_button_waits_while_the_app_is_busy() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let (go, gate) = std::sync::mpsc::channel::<()>();
    let gate = std::sync::Mutex::new(gate);
    app_mut(&mut d.h).long.set_runner(move |_, _| {
        gate.lock().unwrap().recv_timeout(WORKER_TIMEOUT).unwrap();
        Ok(json!({}))
    });
    let ctx = d.h.ctx.clone();
    let split = tools::split_by_colour_action(d.doc_id(), &[id]);
    app_mut(&mut d.h).apply(&ctx, vec![split]);
    d.h.step();
    d.h.step();
    let t = tools::by_act(Act::Handwriting);
    assert_eq!(t.blocked(&d.snap()), Some(BUSY_CARD));
    let on = |d: &Desk| {
        let b = d.h.get_by_role_and_label(Role::Button, tool::TITLE);
        !b.accesskit_node().is_disabled()
    };
    assert!(!on(&d));
    go.send(()).unwrap();
    d.frames(|d| !app(&d.h).long.busy());
    d.h.step();
    d.h.step();
    assert!(on(&d));
}

#[test]
fn a_new_one_does_not_take_the_selection_away() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.begin("Dear");
    d.pen.hold();
    d.click(APPLY);
    d.pen.begins("Dear");
    d.select(&[id]);
    d.type_in(WORDS, "a");
    d.pen.finish();
    d.done();
    assert_eq!(d.objects(), 2);
    let s = d.s.lock().unwrap();
    assert_eq!(
        s.doc().selection.iter().copied().collect::<Vec<_>>(),
        [ObjectId(id)]
    );
}

#[test]
fn settings_start_at_the_last_ones() {
    let mut d = desk();
    d.take_tool();
    d.click_mat(50.0, 60.0);
    let fields = |d: &Desk| ["Size", "Line spacing", NEATNESS_VALUE].map(|name| d.text(name));
    assert_eq!(fields(&d), ["8", "1.0", "50"]);
    d.run(
        "object.handwriting",
        json!({ "lines": ["ab"], "at": { "x": 60.0, "y": 90.0 }, "size_mm": 12.0, "align": "centre" }),
    );
    d.select(&[]);
    d.take_tool();
    d.click_mat(50.0, 60.0);
    assert_eq!(fields(&d)[0], "12");
    let snap = d.snap();
    assert_eq!(snap.handwriting_defaults.align, Align::Centre);
}

// ---------------------------------------------------------------- the button

#[test]
fn without_a_model_the_button_says_why() {
    let mut d = desk();
    let t = tools::by_act(Act::Handwriting);
    assert_eq!(t.blocked(&d.snap()), None);
    d.s.lock().unwrap().handwriter = Arc::new(Handwriter::none());
    d.show();
    assert_eq!(t.blocked(&d.snap()), Some(MISSING));
    let b = d.h.get_by_role_and_label(Role::Button, tool::TITLE);
    assert!(b.accesskit_node().is_disabled());
}

/// Whether the menu bar offers the tool `id` now.
fn menu_bar_has(d: &Desk, snap: &Snapshot, id: &str) -> bool {
    let m = MenuModel::build(&MenuInput {
        workspace: Workspace::Layout,
        snap: Some(snap),
        prepare: &app(&d.h).ui.prepare,
        can_undo: false,
        can_redo: false,
        text_focused: false,
        send_ready: false,
        selected_ready: false,
        file_ready: false,
        recent: &[],
        modal: false,
    });
    let leaves = m.leaves();
    let leaf = leaves
        .iter()
        .find(|l| matches!(l.cmd, Cmd::Tool(x) if x == id));
    leaf.expect("it is in the menu bar").enabled
}

#[test]
fn it_is_in_the_menu_and_in_search() {
    for word in ["handwriting", "pen", "write", "card"] {
        let found = ribbon::search(word, 1);
        let is = |h: &Hit| matches!(h, Hit::Tool(t) if t.act == Act::Handwriting);
        assert!(found.iter().take(3).any(is), "{word}");
    }
    let mut d = desk();
    let snap = d.snap();
    let m = MenuModel::build(&MenuInput {
        workspace: Workspace::Layout,
        snap: Some(&snap),
        prepare: &app(&d.h).ui.prepare,
        can_undo: false,
        can_redo: false,
        text_focused: false,
        send_ready: false,
        selected_ready: false,
        file_ready: false,
        recent: &[],
        modal: false,
    });
    let leaves = m.leaves();
    let at = |id| leaves.iter().position(|l| l.cmd == Cmd::Tool(id));
    assert_eq!(at("handwriting"), at("text").map(|i| i + 1));
    assert!(leaves[at("handwriting").unwrap()].enabled);
}

#[test]
fn convert_to_paths_is_offered_for_handwriting() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let t = tools::by_act(Act::ConvertToPaths);
    assert_eq!(t.blocked_for(&d.snap(), &[id]), None);
    // Words that are not written would go with it.
    d.select(&[id]);
    d.type_in(WORDS, "xy");
    d.h.step();
    assert_eq!(t.blocked_for(&d.snap(), &[id]), Some(APPLY_FIRST));
    d.click(DISCARD);
    let step = d.run("steps.add", json!({}))["id"].as_u64().unwrap();
    let made = d.run("object.project", json!({ "ids": [id], "step": step }));
    let copy = made["projections"][0].as_u64().unwrap();
    d.show();
    assert_eq!(
        t.blocked_for(&d.snap(), &[copy]),
        Some(flatcraft_engine::projection::TO_PATHS)
    );
}

#[test]
fn convert_to_paths_waits_for_the_writing() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let other = d.card(&["cd"]);
    d.run(
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let twin = {
        let s = d.s.lock().unwrap();
        let ids = s.doc().document.objects.iter().map(|o| o.id.0);
        ids.max().unwrap()
    };
    d.select(&[id]);
    d.type_in(WORDS, "xy");
    d.pen.hold();
    d.click(APPLY);
    d.pen.begins("xy");
    d.h.step();
    let t = tools::by_act(Act::ConvertToPaths);
    for id in [id, twin] {
        assert_eq!(t.blocked_for(&d.snap(), &[id]), Some(CONVERT_WAITS));
    }
    assert_eq!(t.blocked_for(&d.snap(), &[other]), None);
    d.pen.finish();
    d.done();
    assert_eq!(t.blocked_for(&d.snap(), &[id]), None);
    // The same words once more: nothing is changed in the section.
    d.pen.hold();
    d.click(AGAIN);
    d.pen.begins("xy");
    assert_eq!(t.blocked_for(&d.snap(), &[id]), Some(CONVERT_WAITS));
    d.pen.finish();
    d.done();
}

/// Break apart is dimmed for the selected `id` in every place that has it,
/// and says `why`.
fn break_apart_waits(d: &mut Desk, id: u64, why: &str) {
    let t = tools::by_act(Act::BreakApart);
    let snap = d.snap();
    assert_eq!(snap.selection.iter().copied().collect::<Vec<_>>(), [id]);
    assert_eq!(t.blocked(&snap), Some(why));
    assert_eq!(t.why_text(&snap, &[id]).as_deref(), Some(why));
    assert!(!menu_bar_has(d, &snap, "break_apart"));
    // The ribbon, search and the menu bar run it like this.
    let mut actions = Vec::new();
    t.run(&snap, &mut app_mut(&mut d.h).ui.prepare, &mut actions);
    assert!(actions.is_empty(), "{actions:?}");
    // The right-click menu.
    let on_it = d.strokes(id)[0][0];
    let at = app(&d.h).ui.prepare.view.mm_to_screen(on_it);
    d.h.event(egui::Event::PointerMoved(at));
    d.h.step();
    for pressed in [true, false] {
        d.h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        d.h.step();
    }
    d.h.step();
    d.dimmed("Break apart", why);
    d.h.key_press(Key::Escape);
    d.h.step();
    d.h.step();
}

#[test]
fn break_apart_waits_for_words_that_are_not_written() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let t = tools::by_act(Act::BreakApart);
    assert_eq!(t.blocked_for(&d.snap(), &[id]), None);
    let snap = d.snap();
    assert!(menu_bar_has(&d, &snap, "break_apart"));
    d.type_in(WORDS, "xy");
    d.h.step();
    break_apart_waits(&mut d, id, APPLY_FIRST);
    d.click(DISCARD);
    assert_eq!(t.blocked_for(&d.snap(), &[id]), None);
    // One stroke cannot be split at all: that comes first.
    let one = d.card(&["i"]);
    d.type_in(WORDS, "xy");
    d.h.step();
    let nothing = flatcraft::ui::inside::BREAK_NOTHING;
    assert_eq!(t.blocked_for(&d.snap(), &[one]), Some(nothing));
}

#[test]
fn break_apart_waits_for_the_writing() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let other = d.card(&["cd"]);
    d.run(
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let twin = {
        let s = d.s.lock().unwrap();
        let ids = s.doc().document.objects.iter().map(|o| o.id.0);
        ids.max().unwrap()
    };
    d.select(&[id]);
    // The same words once more: nothing is changed in the section.
    d.pen.hold();
    d.click(AGAIN);
    d.pen.begins("ab");
    d.h.step();
    break_apart_waits(&mut d, id, CONVERT_WAITS);
    let t = tools::by_act(Act::BreakApart);
    assert_eq!(t.blocked_for(&d.snap(), &[twin]), Some(CONVERT_WAITS));
    assert_eq!(t.blocked_for(&d.snap(), &[other]), None);
    d.pen.finish();
    d.done();
    assert_eq!(t.blocked_for(&d.snap(), &[id]), None);
}

#[test]
fn convert_to_paths_waits_inside_an_auto_copy_group() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.run(
        "group.auto_copy",
        json!({ "id": id, "frame": { "x": 0.0, "y": 0.0, "w": 200.0, "h": 200.0 }, "count": 3 }),
    );
    d.show();
    assert_eq!(
        tools::by_act(Act::ConvertToPaths).blocked_for(&d.snap(), &[id]),
        Some(flatcraft_engine::auto_group::copies::LINKS_STAY)
    );
}

// ---------------------------------------------------------------- nothing is lost

#[test]
fn an_open_leaves_a_project_with_words_alone() {
    let mut d = desk();
    let first = d.doc_id();
    let open = |d: &mut Desk, name: &str| {
        let path = d.dir.path().join(name);
        d.run("project.open", json!({ "path": path }));
        d.show();
    };
    d.save("a.flatcraft");
    d.run("document.new", json!({}));
    d.show();
    let empty = d.doc_id();
    d.begin("Dear");
    d.show();
    open(&mut d, "a.flatcraft");
    assert_ne!(d.doc_id(), empty);
    d.act(Action::Switch(empty));
    assert_eq!(d.text(WORDS), "Dear");
    // Home's New takes another one too.
    d.act(Action::StartWith(flatcraft::ui::home::Start::Empty));
    assert_ne!(d.doc_id(), empty);
    // Without words it is as good as new.
    let fresh = d.doc_id();
    d.act(Action::SetWorkspace(Workspace::Layout));
    d.take_tool();
    d.click_mat(50.0, 60.0);
    open(&mut d, "a.flatcraft");
    let s = d.s.lock().unwrap();
    assert!(s.doc_index(fresh).is_err());
    assert!(s.doc_index(first).is_ok());
}

#[test]
fn closing_a_saved_project_asks_about_words() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.save("card.flatcraft");
    let doc = d.doc_id();
    d.select(&[id]);
    d.type_in(WORDS, "xy");
    d.act(Action::Close(doc));
    assert_eq!(d.asks(), Some(&Unsaved::CloseWords(doc)));
    assert!(d.has("Close card without your new words?"));
    let name = d.object(id).name;
    assert!(d.has(&format!(
        "The new words of \"{name}\" are not written yet. They are lost when the project closes."
    )));
    // Enter and Esc keep it open.
    for key in [Key::Enter, Key::Escape] {
        d.h.key_press(key);
        d.h.step();
        d.h.step();
        assert_eq!((d.asks(), d.doc_id()), (None, doc));
        d.act(Action::Close(doc));
    }
    d.press_button(KEEP_OPEN);
    assert_eq!((d.asks(), d.doc_id()), (None, doc));
    assert_eq!(d.text(WORDS), "xy");
    d.act(Action::Close(doc));
    d.press_button(CLOSE_ANYWAY);
    assert_ne!(d.doc_id(), doc);
    d.h.step();
    assert!(d.toasts().is_empty(), "the person knows: {:?}", d.toasts());
}

#[test]
fn a_writing_that_ends_under_the_close_question_asks_again() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.save("card.flatcraft");
    let doc = d.doc_id();
    d.select(&[id]);
    d.type_in(WORDS, "xy");
    d.pen.hold();
    d.click(APPLY);
    d.pen.begins("xy");
    d.act(Action::Close(doc));
    assert_eq!(d.asks(), Some(&Unsaved::CloseWords(doc)));
    d.pen.finish();
    d.frames(|d| !d.busy());
    d.h.step();
    d.h.step();
    assert_eq!(d.words(id), "xy");
    assert_eq!(d.asks(), Some(&Unsaved::Close(doc)), "it is not saved now");
}

#[test]
fn a_close_question_with_nothing_left_to_ask_closes() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.save("card.flatcraft");
    let doc = d.doc_id();
    d.select(&[id]);
    d.type_in(WORDS, "xy");
    d.act(Action::Close(doc));
    assert_eq!(d.asks(), Some(&Unsaved::CloseWords(doc)));
    let drafts = &mut app_mut(&mut d.h).ui.prepare.handwriting.drafts;
    drafts.discard(doc, Of::Object(id));
    d.h.step();
    d.h.step();
    assert_eq!(d.asks(), None);
    assert_ne!(d.doc_id(), doc);
}

#[test]
fn closing_counts_the_handwritings() {
    let mut d = desk();
    let a = d.card(&["ab"]);
    let b = d.card(&["cd"]);
    d.save("card.flatcraft");
    let doc = d.doc_id();
    for id in [a, b] {
        d.select(&[id]);
        d.type_in(WORDS, "xy");
    }
    d.begin("Dear");
    d.act(Action::Close(doc));
    assert!(d.has(
        "The new words of 3 handwritings are not written yet. They are lost when the project closes."
    ));
    d.press_button(KEEP_OPEN);
    // A size alone is no word, and neither are words of a deleted one.
    d.click(DISCARD);
    d.select(&[a]);
    d.click(DISCARD);
    d.set("Size", "12");
    d.run("object.delete", json!({ "ids": [b] }));
    d.save("card.flatcraft");
    d.act(Action::Close(doc));
    assert_eq!(d.asks(), None);
    assert_ne!(d.doc_id(), doc);
}

#[test]
fn the_save_question_says_that_words_are_not_kept() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    let doc = d.doc_id();
    d.act(Action::Close(doc));
    assert_eq!(d.asks(), Some(&Unsaved::Close(doc)));
    assert!(!d.has(WORDS_NOT_SAVED));
    d.press_button("Cancel");
    d.select(&[id]);
    d.type_in(WORDS, "xy");
    d.act(Action::Close(doc));
    assert_eq!(d.asks(), Some(&Unsaved::Close(doc)));
    assert!(d.has(WORDS_NOT_SAVED));
    // One question is enough.
    d.press_button("Don't Save");
    assert_eq!(d.asks(), None);
    assert_ne!(d.doc_id(), doc);
}

#[test]
fn quitting_asks_once_about_words() {
    let mut d = desk();
    let mut docs = Vec::new();
    for name in ["a", "b"] {
        let id = d.card(&["ab"]);
        d.save(&format!("{name}.flatcraft"));
        d.select(&[id]);
        d.type_in(WORDS, "xy");
        docs.push(d.doc_id());
        d.run("document.new", json!({}));
        d.show();
    }
    let ctx = d.h.ctx.clone();
    let quit = |d: &mut Desk| {
        app_mut(&mut d.h).apply(&ctx, vec![Action::Quit]);
        d.h.step();
        d.h.step();
    };
    quit(&mut d);
    assert!(!d.closing());
    assert!(d.has(QUIT_WORDS));
    assert!(d.has(
        "The new words of 2 handwritings are not written yet. They are lost when FlatCraft quits."
    ));
    d.press_button(KEEP_OPEN);
    assert!(!d.closing() && d.asks().is_none());
    // The window's close button asks as well.
    let root = |d: &mut Desk| {
        let input = d.h.input_mut();
        let v = input.viewports.entry(egui::ViewportId::ROOT).or_default();
        v.events.push(egui::ViewportEvent::Close);
        d.h.step();
        d.h.step();
    };
    root(&mut d);
    assert!(d.has(QUIT_WORDS) && !d.closing());
    d.press_button(KEEP_OPEN);
    // Only one project is left, and it is named.
    d.act(Action::Close(docs[0]));
    d.press_button(CLOSE_ANYWAY);
    quit(&mut d);
    assert!(d.has("Close b without your new words?"));
    d.press_button(CLOSE_ANYWAY);
    assert!(d.closing());
}

#[test]
fn quitting_with_unsaved_changes_asks_about_each_project_once() {
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.save("a.flatcraft");
    d.select(&[id]);
    d.type_in(WORDS, "xy");
    d.run("document.new", json!({}));
    d.show();
    let id = d.card(&["cd"]);
    d.select(&[id]);
    d.type_in(WORDS, "vw");
    let ctx = d.h.ctx.clone();
    app_mut(&mut d.h).apply(&ctx, vec![Action::Quit]);
    d.h.step();
    d.h.step();
    assert!(d.has(WORDS_NOT_SAVED));
    d.press_button("Don't Save");
    assert!(d.has("Close a without your new words?"));
    d.show();
    d.press_button(CLOSE_ANYWAY);
    assert!(d.closing());
}

#[test]
fn a_system_quit_waits_for_words() {
    use flatcraft::os_quit::{OsQuit, Reply};
    let mut d = desk();
    let q: &'static OsQuit = Box::leak(Box::new(OsQuit::new()));
    app_mut(&mut d.h).os_quit = Some(q);
    d.show();
    assert_eq!(q.decide(), Reply::Now);
    d.begin("Dear");
    d.show();
    assert_eq!(q.decide(), Reply::Cancel);
}

#[test]
fn close_other_tabs_asks_about_words() {
    let mut d = desk();
    let doc = d.doc_id();
    d.begin("Dear");
    d.run("document.new", json!({}));
    d.show();
    let keep = d.doc_id();
    d.act(Action::CloseOthers(keep));
    assert_eq!(d.asks(), Some(&Unsaved::CloseWords(doc)));
    d.h.step();
    assert!(d.has(
        "The words of the new handwriting are not written yet. They are lost when the project closes."
    ));
    d.press_button(CLOSE_ANYWAY);
    assert!(d.s.lock().unwrap().doc_index(doc).is_err());
}

#[test]
fn it_is_told_when_somebody_else_closes_the_project() {
    let close = |d: &mut Desk, doc: u64| {
        let mut s = d.s.lock().unwrap();
        let params = json!({ "doc_id": doc, "discard_changes": true });
        s.execute("document.close", params, Origin::Agent).unwrap();
    };
    // Words that wait.
    let mut d = desk();
    d.begin("Dear");
    d.h.step();
    let doc = d.doc_id();
    close(&mut d, doc);
    d.show();
    assert_eq!(d.toasts(), [WORDS_CLOSED]);
    // A writing at work.
    let mut d = desk();
    let id = d.card(&["ab"]);
    d.write(id, &["xy"]);
    d.pen.begins("xy");
    let doc = d.doc_id();
    close(&mut d, doc);
    d.h.step();
    assert_eq!(d.toasts(), [CLOSED]);
    d.pen.finish();
    d.frames(|d| !d.busy());
}

#[test]
fn an_escape_in_another_field_takes_nothing() {
    let mut d = desk();
    d.take_tool();
    d.click_mat(50.0, 60.0);
    d.h.key_press_modifiers(Modifiers::NONE, Key::Tab);
    d.h.step();
    assert!(d.marker().is_some());
    let of = d.new_draft().unwrap().of;
    assert!(matches!(of, Of::New { .. }));
}
