//! Line styles in the window: the inspector's Line style row and its
//! lengths, the context menu's Line style and Move lines to step, the
//! inside of a basic shape, and the Line tool's fold line.

use crate::common;
use common::RunPlan;
use common::prepare::{
    drag, focus_window, import_file, known_view, object_centre, on_mat, press, screen_bounds,
};
use common::*;

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::line_style::{self, Choice};
use flatcraft::ui::{inside, prepare};
use flatcraft_core::document::ObjectId;
use flatcraft_core::line_style::{LineStyle, RingId};
use flatcraft_core::shapes::ShapeRef;
use flatcraft_engine::prefs::PanelUser;
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::{Value, json};

fn run(s: &SharedSession, cmd: &str, params: Value) -> Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap_or_else(|e| panic!("{cmd}: {e:?}"))
}

/// Two 30 mm squares side by side in one file: one object, two shapes.
const TWO_SQUARES: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="M20 20 H50 V50 H20 Z M70 20 H100 V50 H70 Z"/></svg>"#;

fn two_squares(s: &SharedSession) -> u64 {
    run(
        s,
        "object.import_svg",
        json!({ "svg": TWO_SQUARES, "name": "pair" }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// Prepare 1400 x 900 pt with the right panel open; `setup` runs on the
/// session first and returns the object the test works on, which ends up
/// selected alone.
fn window(
    dir: &tempfile::TempDir,
    setup: impl FnOnce(&SharedSession) -> u64,
) -> (SharedSession, AppHarness, u64) {
    let s = session(dir);
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    let id = setup(&s);
    run(&s, "object.select", json!({ "ids": [id] }));
    let mut h = harness_sized(dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    (s, h, id)
}

fn snap(h: &mut AppHarness) -> prepare::Snapshot {
    let ctx = h.ctx.clone();
    prepare::snapshot(app_mut(h), &ctx)
}

/// The object `id` as the document has it now.
fn object(s: &SharedSession, id: u64) -> flatcraft_core::document::Object {
    s.lock()
        .unwrap()
        .doc()
        .document
        .get(ObjectId(id))
        .unwrap()
        .clone()
}

fn shape(n: usize) -> ShapeRef {
    ShapeRef {
        shape: n,
        hole: None,
    }
}

/// Goes inside object `id` with shape `n` picked.
fn inside_with(h: &mut AppHarness, id: u64, n: usize) {
    let doc = snap(h).doc_id;
    inside::enter(&mut app_mut(h).ui.prepare, doc, id, Vec::new());
    h.run_plan();
    let sn = snap(h);
    inside::click_shape(&mut app_mut(h).ui.prepare, &sn, shape(n), false);
    h.run_plan();
    h.run_plan();
    assert_eq!(snap(h).inside.map(|v| v.picked), Some(vec![shape(n)]));
}

/// The nodes named `label` in the inspector (right of the canvas, below
/// the ribbon).
fn in_panel<'a>(h: &'a AppHarness, label: &'a str) -> Vec<egui_kittest::Node<'a>> {
    let left = app(h).ui.prepare.canvas_rect.right();
    let top = app(h).ui.prepare.canvas_rect.top();
    h.query_all_by_label(label)
        .filter(|n| n.rect().left() >= left && n.rect().top() >= top)
        .collect()
}

/// The one node named `label` in the inspector, scrolled into view.
fn panel_node<'a>(h: &'a mut AppHarness, label: &'a str) -> egui_kittest::Node<'a> {
    {
        let found = in_panel(h, label);
        assert_eq!(found.len(), 1, "{label} in the panel");
        found[0].scroll_to_me();
    }
    h.run_plan();
    let mut found = in_panel(h, label);
    assert_eq!(found.len(), 1, "{label} in the panel");
    found.remove(0)
}

fn disabled(h: &mut AppHarness, label: &str) -> bool {
    panel_node(h, label).accesskit_node().is_disabled()
}

/// The shown value of the combo named `label`.
fn value(h: &mut AppHarness, label: &str) -> String {
    panel_node(h, label)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

/// Whether hovering the row `label` of the inspector shows `text`.
fn hover_says(h: &mut AppHarness, label: &str, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let before = h.query_all_by_label_contains(text).count();
    panel_node(h, label).hover();
    h.run_plan();
    h.run_plan();
    let shown = h.query_all_by_label_contains(text).count() > before;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shown
}

/// Opens the Line style list and picks `choice`.
fn pick(h: &mut AppHarness, choice: Choice) {
    panel_node(h, line_style::ROW).click();
    h.run_plan();
    h.get_by_label(choice.name()).click();
    h.run_plan();
}

/// Types `value` into the inspector field `label` and presses Enter.
fn type_in_panel(h: &mut AppHarness, label: &str, value: &str) {
    panel_node(h, label).click();
    h.run_plan();
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.run_plan();
    h.event(Event::Text(value.into()));
    h.run_plan();
    h.key_press(Key::Enter);
    h.run_plan();
}

/// Opens the Lines section's Advanced part.
fn open_advanced(h: &mut AppHarness) {
    if in_panel(h, line_style::CUT_LENGTH).is_empty() {
        panel_node(h, "Advanced").click();
        h.run_plan();
    }
}

/// The exceptions of object `id`: each line's place and style.
fn exceptions(s: &SharedSession, id: u64) -> Vec<(RingId, LineStyle)> {
    object(s, id)
        .line_styles
        .list
        .iter()
        .map(|e| (e.at, e.style.clone()))
        .collect()
}

// ------------------------------------------------------------- the row

#[test]
fn the_row_sets_the_objects_style() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, import_square);
    assert_eq!(value(&mut h, line_style::ROW), "Solid");
    assert!(hover_says(&mut h, line_style::ROW, line_style::ROW_CARD));
    let undo = undo_len(&s);
    pick(&mut h, Choice::Fold);
    assert_eq!(object(&s, id).line_style, LineStyle::fold());
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    assert_eq!(value(&mut h, line_style::ROW), "Fold");
    // The same style again changes nothing.
    pick(&mut h, Choice::Fold);
    assert_eq!(undo_len(&s), undo + 1);
}

#[test]
fn inside_the_row_sets_the_picked_lines() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, two_squares);
    inside_with(&mut h, id, 1);
    assert_eq!(value(&mut h, line_style::ROW), "Solid");
    let undo = undo_len(&s);
    pick(&mut h, Choice::TearOff);
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    let o = object(&s, id);
    assert_eq!(o.line_style, LineStyle::Cut, "the object keeps its style");
    let ex = exceptions(&s, id);
    assert_eq!(ex.len(), 1, "{ex:?}");
    assert_eq!(ex[0].1, LineStyle::tear_off());
    assert_eq!(value(&mut h, line_style::ROW), "Tear-off");
}

#[test]
fn use_the_objects_style_removes_the_exception() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, |s| {
        let id = two_squares(s);
        run(
            s,
            "shape.set_line_style",
            json!({ "id": id, "shapes": [{ "shape": 2 }], "style": "none" }),
        );
        id
    });
    // The other line has no style of its own: no sixth choice.
    inside_with(&mut h, id, 1);
    let sn = snap(&mut h);
    let target = line_style::target(&sn, &[id]);
    assert!(!line_style::choices(&sn, &target).contains(&Choice::Object));
    inside_with(&mut h, id, 2);
    assert_eq!(value(&mut h, line_style::ROW), "None");
    let sn = snap(&mut h);
    let target = line_style::target(&sn, &[id]);
    assert_eq!(
        line_style::choices(&sn, &target).last(),
        Some(&Choice::Object)
    );
    let undo = undo_len(&s);
    pick(&mut h, Choice::Object);
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    assert!(exceptions(&s, id).is_empty());
    assert_eq!(value(&mut h, line_style::ROW), "Solid");
}

#[test]
fn mixed_shows_mixed() {
    let dir = tempfile::tempdir().unwrap();
    let pair = std::cell::Cell::new(0);
    let (s, mut h, a) = window(&dir, |s| {
        let a = import_square(s);
        let b = import_square(s);
        run(
            s,
            "object.set_line_style",
            json!({ "ids": [b], "style": "dashed" }),
        );
        pair.set(b);
        a
    });
    let b = pair.get();
    run(&s, "object.select", json!({ "ids": [a, b] }));
    h.run_plan();
    assert_eq!(value(&mut h, line_style::ROW), line_style::MIXED);
    // The lengths wait until one style is picked.
    open_advanced(&mut h);
    assert!(disabled(&mut h, line_style::CUT_LENGTH));
    assert!(hover_says(
        &mut h,
        line_style::CUT_LENGTH,
        line_style::MIXED_LENGTHS
    ));
    // A pick sets both, in one step.
    let undo = undo_len(&s);
    pick(&mut h, Choice::Fold);
    assert_eq!(undo_len(&s), undo + 1);
    assert_eq!(object(&s, a).line_style, LineStyle::fold());
    assert_eq!(object(&s, b).line_style, LineStyle::fold());
    // Inside, picked lines of different styles show Mixed too.
    let pair = two_squares(&s);
    run(
        &s,
        "shape.set_line_style",
        json!({ "id": pair, "shapes": [{ "shape": 2 }], "style": "fold" }),
    );
    run(&s, "object.select", json!({ "ids": [pair] }));
    wait_for_workers(&mut h);
    inside_with(&mut h, pair, 1);
    let sn = snap(&mut h);
    inside::click_shape(&mut app_mut(&mut h).ui.prepare, &sn, shape(2), true);
    h.run_plan();
    h.run_plan();
    assert_eq!(value(&mut h, line_style::ROW), line_style::MIXED);
}

#[test]
fn the_lengths_send_one_command() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, |s| {
        let id = import_square(s);
        run(
            s,
            "object.set_line_style",
            json!({ "ids": [id], "style": "fold", "gap_mm": 3.0 }),
        );
        id
    });
    open_advanced(&mut h);
    // Fold: a cut and a gap, no pattern.
    assert!(!disabled(&mut h, line_style::CUT_LENGTH));
    assert!(!disabled(&mut h, line_style::GAP_LENGTH));
    assert!(disabled(&mut h, line_style::DASH_PATTERN));
    assert!(hover_says(
        &mut h,
        line_style::DASH_PATTERN,
        line_style::OTHER_LENGTHS
    ));
    for label in object_rows() {
        assert!(hover_says(&mut h, label, card_of(label)), "{label}");
    }
    let undo = undo_len(&s);
    type_in_panel(&mut h, line_style::CUT_LENGTH, "1.5");
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    // The gap stays as it was.
    assert_eq!(
        object(&s, id).line_style,
        LineStyle::Fold {
            cut_mm: 1.5,
            gap_mm: 3.0
        }
    );
    // Dashed: a pattern in mm on the mat, the object scaled to 200 %.
    run(
        &s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "dashed", "offset_mm": 0.5 }),
    );
    run(&s, "object.scale", json!({ "ids": [id], "factor": 2.0 }));
    h.run_plan();
    assert!(disabled(&mut h, line_style::CUT_LENGTH));
    assert!(!disabled(&mut h, line_style::DASH_PATTERN));
    assert_eq!(
        panel_node(&mut h, line_style::DASH_PATTERN)
            .accesskit_node()
            .value()
            .as_deref(),
        Some("6, 4")
    );
    let undo = undo_len(&s);
    type_in_panel(&mut h, line_style::DASH_PATTERN, "8, 2, 2, 2");
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    assert_eq!(
        object(&s, id).line_style,
        LineStyle::Dashed {
            pattern_mm: vec![4.0, 1.0, 1.0, 1.0],
            offset_mm: 0.5
        }
    );
    // Cut: no lengths at all.
    run(
        &s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "cut" }),
    );
    h.run_plan();
    for label in object_rows() {
        assert!(disabled(&mut h, label), "{label}");
    }
    assert!(hover_says(
        &mut h,
        line_style::GAP_LENGTH,
        line_style::NO_LENGTHS
    ));
}

fn object_rows() -> [&'static str; 3] {
    flatcraft::ui::inspector::object::LINE_STYLE_ROWS
}

fn card_of(label: &str) -> &'static str {
    match label {
        line_style::CUT_LENGTH => line_style::CUT_LENGTH_CARD,
        line_style::GAP_LENGTH => line_style::GAP_LENGTH_CARD,
        _ => line_style::DASH_PATTERN_CARD,
    }
}

#[test]
fn per_line_rows_are_dimmed_in_merged_outline() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, |s| {
        let id = two_squares(s);
        run(
            s,
            "object.set_cut_options",
            json!({ "ids": [id], "mode": "merged_outline" }),
        );
        id
    });
    // The whole object takes a style in Merged outline.
    assert!(!disabled(&mut h, line_style::ROW));
    inside_with(&mut h, id, 1);
    assert!(disabled(&mut h, line_style::ROW));
    assert!(hover_says(
        &mut h,
        line_style::ROW,
        line_style::PER_LINE_UNUSED
    ));
    open_advanced(&mut h);
    assert!(disabled(&mut h, line_style::CUT_LENGTH));
    let undo = undo_len(&s);
    panel_node(&mut h, line_style::ROW).click();
    h.run_plan();
    assert!(
        h.query_by_label(Choice::Fold.name()).is_none(),
        "no list opens"
    );
    assert_eq!(undo_len(&s), undo);
}

/// A bridge or a test pattern alone has no line style: the row says why.
#[test]
fn bridges_and_patterns_alone_dim_the_row() {
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, _) = window(&dir, |s| {
        run(s, "tools.test_patterns", json!({}))["id"]
            .as_u64()
            .unwrap()
    });
    assert!(disabled(&mut h, line_style::ROW));
    assert!(hover_says(
        &mut h,
        line_style::ROW,
        flatcraft_engine::commands::line_styles::PATTERN_STYLE
    ));
}

// ------------------------------------------------------------- the menu

/// Presses `button` at `p` on the canvas.
fn press_at(h: &mut AppHarness, p: Pos2, button: PointerButton) {
    wait_for_workers(h);
    h.event(Event::PointerMoved(p));
    h.run_plan();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: p,
            button,
            pressed,
            modifiers: Modifiers::NONE,
        });
    }
    h.run_plan();
    h.run_plan();
}

/// Opens the submenu `item` of the open menu and clicks its row `entry`.
fn click_sub(h: &mut AppHarness, item: &str, entry: &str) {
    h.get_by_role(Role::Menu).get_by_label(item).click();
    h.run_plan();
    let sub = h
        .query_all_by_role(Role::Menu)
        .find(|m| m.query_by_label(entry).is_some())
        .expect("the submenu is open");
    sub.get_by_label(entry).click();
    h.run_plan();
}

#[test]
fn right_click_line_style_sets_it() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, import_square);
    let view = known_view(&mut h, on_mat(&s, id, 45.0, 45.0));
    press_at(
        &mut h,
        view.mm_to_screen(on_mat(&s, id, 45.0, 45.0)),
        PointerButton::Secondary,
    );
    assert!(h.query_by_role(Role::Menu).is_some(), "the menu is open");
    let undo = undo_len(&s);
    click_sub(&mut h, line_style::ROW, Choice::Dashed.name());
    assert_eq!(object(&s, id).line_style, LineStyle::dashed());
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    // Its rows have their cards.
    use flatcraft::ui::context_menu::Item;
    assert_eq!(Item::LineStyle.description(), line_style::MENU_CARD);
    for c in line_style::STYLES {
        assert_eq!(Item::SetLineStyle(c).description(), c.card());
    }
}

#[test]
fn move_lines_to_new_step_makes_it_active() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, two_squares);
    let view = known_view(&mut h, on_mat(&s, id, 35.0, 35.0));
    let at = view.mm_to_screen(on_mat(&s, id, 35.0, 35.0));
    inside_with(&mut h, id, 1);
    let steps = object(&s, id).step;
    press_at(&mut h, at, PointerButton::Secondary);
    assert!(h.query_by_role(Role::Menu).is_some(), "the menu is open");
    use flatcraft::ui::context_menu::Item;
    assert_eq!(Item::MoveLines.description(), line_style::MOVE_LINES_CARD);
    assert_eq!(
        Item::MoveLinesToNewStep.description(),
        line_style::NEW_STEP_CARD
    );
    let undo = undo_len(&s);
    click_sub(&mut h, line_style::MOVE_LINES, line_style::NEW_STEP);
    h.run_plan();
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    let g = s.lock().unwrap();
    let doc = &g.doc().document;
    assert_eq!(doc.job.steps.len(), 2);
    let new = doc.job.steps[1].id;
    assert_ne!(new, steps);
    assert_eq!(doc.active_step(), new, "the new step is active");
    // The line is None here and cut there, by a projection.
    let o = doc.get(ObjectId(id)).unwrap();
    assert_eq!(o.line_styles.list.len(), 1);
    assert_eq!(o.line_styles.list[0].style, LineStyle::None);
    assert!(
        doc.objects
            .iter()
            .any(|p| p.step == new && p.projection.is_some_and(|pr| pr.source == ObjectId(id)))
    );
}

#[test]
fn move_lines_is_only_offered_for_picked_lines() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, two_squares);
    run(&s, "steps.add", json!({}));
    h.run_plan();
    let sn = snap(&mut h);
    let st = app(&h).ui.prepare.clone();
    use flatcraft::ui::context_menu::{self, Item};
    let all = context_menu::all_items(&sn, &st, &[id]);
    assert!(all.contains(&Item::LineStyle));
    assert!(!all.contains(&Item::MoveLines));
    inside_with(&mut h, id, 1);
    let sn = snap(&mut h);
    let st = app(&h).ui.prepare.clone();
    let all = context_menu::all_items(&sn, &st, &[id]);
    let step = sn.steps[1].id;
    assert!(all.contains(&Item::MoveLines));
    assert!(all.contains(&Item::MoveLinesTo(step)));
    assert!(
        !all.contains(&Item::MoveLinesTo(sn.steps[0].id)),
        "its own step"
    );
    assert!(all.contains(&Item::MoveLinesToNewStep));
    // A step row sends the picked lines there.
    let mut actions = Vec::new();
    let mut st = st;
    assert!(context_menu::run_item(
        Item::MoveLinesTo(step),
        &sn,
        &mut st,
        &[id],
        &mut actions
    ));
    assert_eq!(
        actions,
        vec![flatcraft::ui::Action::run(
            sn.doc_id,
            "shape.move_to_step",
            json!({ "id": id, "shapes": [{ "shape": 1 }], "step": step }),
        )]
    );
}

// ------------------------------------------------------- a basic shape

#[test]
fn a_basic_shape_opens_for_line_styles_only() {
    use flatcraft_engine::basic_shape::CONVERT_FIRST;
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, |s| {
        run(
            s,
            "object.add_basic_shape",
            json!({ "kind": "rectangle", "center_mm": [60.0, 40.0] }),
        )["id"]
            .as_u64()
            .unwrap()
    });
    let sn = snap(&mut h);
    assert_eq!(inside::can_enter(&sn, &[id]), Ok(id));
    inside_with(&mut h, id, 1);
    let sn = snap(&mut h);
    assert_eq!(inside::fixed_why(&sn), Some(CONVERT_FIRST));
    // Its handles wait, and say why.
    assert_eq!(
        flatcraft::ui::canvas::grips(&sn),
        flatcraft::ui::canvas::Grips::Refused
    );
    // Hidden and Reset shape wait too; the line style does not.
    assert!(disabled(&mut h, flatcraft::ui::inspector::shape::HIDDEN));
    assert!(hover_says(
        &mut h,
        flatcraft::ui::inspector::shape::HIDDEN,
        CONVERT_FIRST
    ));
    assert!(!disabled(&mut h, line_style::ROW));
    pick(&mut h, Choice::Fold);
    assert_eq!(
        exceptions(&s, id),
        vec![(RingId::Index(0), LineStyle::fold())]
    );
    // The arrow keys move nothing, and say why.
    let before = object(&s, id).transform;
    let undo = undo_len(&s);
    focus_window(&mut h);
    press(&mut h, Modifiers::NONE, Key::ArrowRight);
    assert_eq!(object(&s, id).transform, before);
    assert_eq!(undo_len(&s), undo);
}

// ----------------------------------------------------------- the Line tool

#[test]
fn the_line_tool_draws_a_fold_line() {
    use flatcraft::ui::shape_tool::LINE_CARD;
    assert!(LINE_CARD.contains("fold"), "{LINE_CARD}");
    assert!(LINE_CARD.contains("Line style"), "{LINE_CARD}");
    assert!(!LINE_CARD.contains("cut once"), "{LINE_CARD}");
    assert!(!LINE_CARD.contains('\u{2014}'));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().prefs.panel_settings = PanelUser::Open;
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    to_layout(&mut h);
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    let v = known_view(&mut h, kurbo::Point::new(60.0, 40.0));
    h.hover_at(v.mm_to_screen(kurbo::Point::new(60.0, 40.0)));
    h.run_plan();
    press(&mut h, Modifiers::NONE, Key::N);
    drag(
        &mut h,
        v.mm_to_screen(kurbo::Point::new(40.0, 30.0)),
        v.mm_to_screen(kurbo::Point::new(80.0, 30.0)),
    );
    wait_until(&mut h, landing);
    let g = s.lock().unwrap();
    let lines: Vec<_> = g
        .doc()
        .document
        .objects
        .iter()
        .filter(|o| o.basic_shape.is_some())
        .map(|o| o.line_style.clone())
        .collect();
    drop(g);
    assert_eq!(lines, vec![LineStyle::fold()]);
    wait_for_workers(&mut h);
    assert_eq!(value(&mut h, line_style::ROW), "Fold");
}

/// Inside a basic shape the Ribbon's Rotate buttons, the rotate card and
/// Delete wait with the engine's reason, which names Convert to paths;
/// Edit shapes says what can be done in there.
#[test]
fn ribbon_rotate_is_dimmed_inside_a_basic_shape() {
    use flatcraft::ui::tools::{self, Act};
    use flatcraft_engine::basic_shape::CONVERT_FIRST;
    assert!(CONVERT_FIRST.contains("Convert"), "{CONVERT_FIRST}");
    let dir = tempfile::tempdir().unwrap();
    let (_s, mut h, id) = window(&dir, |s| {
        run(
            s,
            "object.add_basic_shape",
            json!({ "kind": "star", "center_mm": [60.0, 40.0] }),
        )["id"]
            .as_u64()
            .unwrap()
    });
    let sn = snap(&mut h);
    let card = tools::by_act(Act::EditShapes).live_description(&sn, &[id]);
    assert_eq!(card, inside::EDIT_SHAPES_BASIC_CARD);
    assert!(card.contains("line style") && card.contains("Convert to paths"));
    h.get_by_role_and_label(Role::Tab, "Layout").click();
    h.run_plan();
    inside_with(&mut h, id, 1);
    let sn = snap(&mut h);
    for act in [Act::RotateLeft, Act::RotateRight, Act::Rotate, Act::Delete] {
        assert_eq!(
            tools::by_act(act).blocked_for(&sn, &[id]),
            Some(CONVERT_FIRST),
            "{act:?}"
        );
    }
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    for label in ["Rotate -90", "Rotate +90"] {
        let b = h.get_by_role_and_label(Role::Button, label);
        assert!(b.accesskit_node().is_disabled(), "{label}");
        let at = b.rect().center();
        let before = h.query_all_by_label_contains(CONVERT_FIRST).count();
        h.hover_at(at);
        h.run_plan();
        h.run_plan();
        assert!(
            h.query_all_by_label_contains(CONVERT_FIRST).count() > before,
            "{label} says why"
        );
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }
    // A shape that is not basic turns as usual inside.
    let pair = two_squares(&_s);
    run(&_s, "object.select", json!({ "ids": [pair] }));
    wait_for_workers(&mut h);
    inside_with(&mut h, pair, 1);
    let sn = snap(&mut h);
    assert_eq!(
        tools::by_act(Act::RotateLeft).blocked_for(&sn, &[pair]),
        None
    );
}

/// Dash patterns are shown in mm on the mat: two objects at different
/// scales with the same pattern on the mat show it, ones whose patterns
/// differ on the mat say Mixed, and a typed pattern is the same on the mat
/// for each, every object keeping it in its own units.
#[test]
fn the_dash_pattern_says_mixed_when_it_differs_on_the_mat() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, a) = window(&dir, import_square);
    let b = import_square(&s);
    run(&s, "object.scale", json!({ "ids": [b], "factor": 2.0 }));
    run(
        &s,
        "object.set_line_style",
        json!({ "ids": [a, b], "style": "dashed", "pattern_mm": [3, 2] }),
    );
    run(&s, "object.select", json!({ "ids": [a, b] }));
    wait_for_workers(&mut h);
    open_advanced(&mut h);
    let field = |h: &mut AppHarness| {
        let n = panel_node(h, line_style::DASH_PATTERN);
        let n = n.accesskit_node();
        (
            n.value().unwrap_or_default(),
            n.placeholder().unwrap_or_default().to_string(),
        )
    };
    // The same on the mat, though b keeps 1.5, 1 in its own units.
    assert_eq!(field(&mut h).0, "3, 2");
    // b grows: its dashes too, so the two differ on the mat.
    run(&s, "object.scale", json!({ "ids": [b], "factor": 2.0 }));
    h.run_plan();
    let (text, hint) = field(&mut h);
    assert_eq!(text, "");
    assert_eq!(hint, line_style::MIXED);
    let undo = undo_len(&s);
    type_in_panel(&mut h, line_style::DASH_PATTERN, "4, 1");
    assert_eq!(undo_len(&s), undo + 1, "one undo step");
    let pattern = |id: u64| match object(&s, id).line_style {
        LineStyle::Dashed { pattern_mm, .. } => pattern_mm,
        other => panic!("{other:?}"),
    };
    assert_eq!(pattern(a), vec![4.0, 1.0]);
    assert_eq!(pattern(b), vec![1.0, 0.25], "4, 1 on the mat at 400 %");
    assert_eq!(field(&mut h).0, "4, 1");
}

/// A pattern that is the same on the mat after the rounding the field
/// shows is not Mixed, though the floats of two scales differ a little.
#[test]
fn the_dash_pattern_is_not_mixed_at_100_and_70_percent() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, a) = window(&dir, import_square);
    let b = import_square(&s);
    run(&s, "object.scale", json!({ "ids": [b], "factor": 0.7 }));
    run(
        &s,
        "object.set_line_style",
        json!({ "ids": [a, b], "style": "dashed", "pattern_mm": [3, 2] }),
    );
    run(&s, "object.select", json!({ "ids": [a, b] }));
    wait_for_workers(&mut h);
    open_advanced(&mut h);
    let n = panel_node(&mut h, line_style::DASH_PATTERN);
    let n = n.accesskit_node();
    assert_eq!(n.value().unwrap_or_default(), "3, 2");
    assert_ne!(n.placeholder().unwrap_or_default(), line_style::MIXED);
}

// ------------------------------------------------------------ the canvas

/// The screen rectangle of the object's own box `x0, y0` - `x1, y1`.
fn screen_rect(
    h: &AppHarness,
    s: &SharedSession,
    id: u64,
    a: (f64, f64),
    b: (f64, f64),
) -> egui::Rect {
    let view = app(h).ui.prepare.view;
    egui::Rect::from_two_pos(
        view.mm_to_screen(on_mat(s, id, a.0, a.1)),
        view.mm_to_screen(on_mat(s, id, b.0, b.1)),
    )
}

/// The painted lines whose points all lie in `r` (grown by 2 points).
fn paths_in(h: &AppHarness, r: egui::Rect) -> Vec<egui::epaint::PathShape> {
    let r = r.expand(2.0);
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Path(p) => Some(p),
            _ => None,
        })
        .filter(|p| !p.points.is_empty() && p.points.iter().all(|q| r.contains(*q)))
        .collect()
}

/// The painted dots whose centres lie in `r` (grown by 2 points).
fn dots_in(h: &AppHarness, r: egui::Rect) -> Vec<egui::epaint::CircleShape> {
    let r = r.expand(2.0);
    painted(h)
        .into_iter()
        .filter_map(|s| match s {
            egui::Shape::Circle(c) => Some(c),
            _ => None,
        })
        .filter(|c| r.contains(c.center))
        .collect()
}

/// Two squares in a window, the second one with style None; nothing
/// selected, the view on the pair.
fn second_square_none(dir: &tempfile::TempDir) -> (SharedSession, AppHarness, u64) {
    let (s, mut h, id) = window(dir, |s| {
        let id = two_squares(s);
        run(
            s,
            "shape.set_line_style",
            json!({ "id": id, "shapes": [{ "shape": 2 }], "style": "none" }),
        );
        id
    });
    select_none(&s);
    wait_for_workers(&mut h);
    known_view(&mut h, on_mat(&s, id, 60.0, 35.0));
    wait_for_workers(&mut h);
    (s, h, id)
}

#[test]
fn a_none_line_is_drawn_faint_and_dotted() {
    let dir = tempfile::tempdir().unwrap();
    let (s, h, id) = second_square_none(&dir);
    let first = screen_rect(&h, &s, id, (20.0, 20.0), (50.0, 50.0));
    let second = screen_rect(&h, &s, id, (70.0, 20.0), (100.0, 50.0));
    // The first square is cut: its solid line.
    assert_eq!(paths_in(&h, first).len(), 1, "the cut square");
    // The second is not: dots along its ring, none of its solid line.
    assert!(paths_in(&h, second).is_empty(), "no solid line");
    let dots = dots_in(&h, second);
    assert!(dots.len() > 20, "{} dots", dots.len());
    let inner = second.shrink(4.0);
    assert!(
        dots.iter().all(|d| !inner.contains(d.center)),
        "the dots lie on the ring"
    );
    // In the step's colour, at the strength of the other steps.
    let faint = app(&h)
        .ui
        .prepare
        .canvas_drawn
        .cut_colour
        .gamma_multiply(app(&h).tokens.other_step_alpha);
    assert!(dots.iter().all(|d| d.fill == faint), "{:?}", dots[0].fill);
    assert_eq!(app(&h).ui.prepare.canvas_drawn.uncut, 1);
}

#[test]
fn an_object_with_only_none_lines_is_drawn_dotted() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, two_squares);
    run(
        &s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "none" }),
    );
    select_none(&s);
    wait_for_workers(&mut h);
    known_view(&mut h, on_mat(&s, id, 60.0, 35.0));
    wait_for_workers(&mut h);
    let drawn = app(&h).ui.prepare.canvas_drawn;
    assert_eq!((drawn.uncut, drawn.faint), (2, 0), "{drawn:?}");
    for (a, b) in [((20.0, 20.0), (50.0, 50.0)), ((70.0, 20.0), (100.0, 50.0))] {
        let r = screen_rect(&h, &s, id, a, b);
        assert!(paths_in(&h, r).is_empty(), "no line of its own");
        assert!(dots_in(&h, r).len() > 20);
    }
    // Not the card of an object with nothing to cut around: its lines
    // say it themselves.
    assert!(!snap(&mut h).nothing_cut.contains_key(&id));
}

#[test]
fn fold_lines_are_drawn_as_their_dashes() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, import_square);
    run(
        &s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "fold" }),
    );
    select_none(&s);
    wait_for_workers(&mut h);
    let centre = object_centre(&s, id);
    known_view(&mut h, centre);
    wait_for_workers(&mut h);
    let shown = app(&h).ui.prepare.cut_view.shown().cloned().unwrap();
    let pieces = shown.geometry.per_object[&ObjectId(id)].clone();
    let dashes = pieces.iter().filter(|p| p.dash).count();
    assert!(dashes > 8, "{dashes} dashes");
    assert_eq!(dashes, pieces.len(), "only dashes");
    let box_ = screen_bounds(&h, &s, id);
    let colour = app(&h).ui.prepare.canvas_drawn.cut_colour;
    let lines: Vec<_> = paths_in(&h, box_)
        .into_iter()
        .filter(|p| p.stroke.color == egui::epaint::ColorMode::Solid(colour))
        .collect();
    assert_eq!(lines.len(), dashes, "one line per dash");
    assert!(lines.iter().all(|p| !p.closed));
    assert_eq!(app(&h).ui.prepare.canvas_drawn.pieces, dashes);
}

/// Whether hovering the canvas at `p` shows a card that says `text`.
fn canvas_hover_says(h: &mut AppHarness, p: Pos2, text: &str) -> bool {
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let before = h.query_all_by_label_contains(text).count();
    h.hover_at(p);
    h.run_plan();
    h.run_plan();
    let shown = h.query_all_by_label_contains(text).count() > before;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    shown
}

#[test]
fn hovering_a_moved_line_says_where_it_is_cut() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, two_squares);
    let step = run(&s, "steps.add", json!({ "name": "Score" }))["id"]
        .as_u64()
        .unwrap();
    run(
        &s,
        "shape.move_to_step",
        json!({ "id": id, "shapes": [{ "shape": 2 }], "step": step }),
    );
    // The original's step is active, so the pointer finds the original.
    let first = s.lock().unwrap().doc().document.job.steps[0].id.0;
    run(&s, "steps.show", json!({ "id": first, "active": true }));
    select_none(&s);
    wait_for_workers(&mut h);
    let view = known_view(&mut h, on_mat(&s, id, 60.0, 35.0));
    wait_for_workers(&mut h);
    assert_eq!(snap(&mut h).object(id).unwrap().cut_elsewhere.len(), 1);
    let on_line = view.mm_to_screen(on_mat(&s, id, 70.0, 35.0));
    assert!(canvas_hover_says(&mut h, on_line, "Cut in step 2 (Score)"));
    // The cut square's line says nothing of the kind.
    let cut_line = view.mm_to_screen(on_mat(&s, id, 20.0, 35.0));
    assert!(!canvas_hover_says(&mut h, cut_line, "Cut in step"));

    // A None line no step cuts says so, and what to do.
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = second_square_none(&dir);
    let view = app(&h).ui.prepare.view;
    let on_line = view.mm_to_screen(on_mat(&s, id, 70.0, 35.0));
    assert!(canvas_hover_says(
        &mut h,
        on_line,
        "Not cut in any step. Pick a line style to cut it."
    ));
}

/// A view of `zoom` points per mm with the mat point `mm` in the middle
/// of the canvas.
fn zoomed_view(
    h: &mut AppHarness,
    mm: kurbo::Point,
    zoom: f32,
) -> flatcraft::ui::canvas::CanvasView {
    let rect = app(h).ui.prepare.canvas_rect;
    let view = flatcraft::ui::canvas::CanvasView {
        offset: rect.center().to_vec2() - egui::Vec2::new(mm.x as f32, mm.y as f32) * zoom,
        px_per_mm: zoom,
    };
    let p = &mut app_mut(h).ui.prepare;
    p.view = view;
    p.fit_pending = false;
    h.run_plan();
    view
}

/// Two open lines, each a path of its own: shape 1 is 30 mm long, shape 2
/// only 1.5 mm, too short for one fold dash.
const LONG_AND_SHORT: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><path d="M0 5H30" fill="none" stroke="#000" stroke-width="0.3"/><path d="M0 15H1.5" fill="none" stroke="#000" stroke-width="0.3"/></svg>"##;

/// Only the short line of [`LONG_AND_SHORT`].
const SHORT_LINE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><path d="M0 15H1.5" fill="none" stroke="#000" stroke-width="0.3"/></svg>"##;

fn import_fold(s: &SharedSession, svg: &str) -> u64 {
    let id = run(
        s,
        "object.import_svg",
        json!({ "svg": svg, "name": "lines" }),
    )["id"]
        .as_u64()
        .unwrap();
    run(
        s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "fold" }),
    );
    id
}

#[test]
fn a_line_too_short_for_one_dash_is_drawn_dotted_with_its_card() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, |s| import_fold(s, SHORT_LINE));
    select_none(&s);
    wait_for_workers(&mut h);
    let view = zoomed_view(&mut h, on_mat(&s, id, 0.75, 15.0), 20.0);
    wait_for_workers(&mut h);
    let drawn = app(&h).ui.prepare.canvas_drawn;
    assert_eq!((drawn.uncut, drawn.faint), (1, 0), "{drawn:?}");
    let r = screen_rect(&h, &s, id, (0.0, 15.0), (1.5, 15.0));
    assert!(paths_in(&h, r).is_empty(), "no line of its own");
    assert!(dots_in(&h, r).len() > 4, "{} dots", dots_in(&h, r).len());
    assert!(!snap(&mut h).nothing_cut.contains_key(&id));
    let on_line = view.mm_to_screen(on_mat(&s, id, 0.75, 15.0));
    assert!(canvas_hover_says(
        &mut h,
        on_line,
        line_style::TOO_SHORT_TITLE
    ));
    assert!(canvas_hover_says(
        &mut h,
        on_line,
        line_style::TOO_SHORT_CARD
    ));
    assert_eq!(line_style::TOO_SHORT_TITLE, "Too short for one dash");
    assert_eq!(
        line_style::TOO_SHORT_CARD,
        "This line is shorter than one dash, so it is not cut. Make it longer, pick shorter dashes, or set it to Solid."
    );
}

#[test]
fn inside_an_object_a_line_too_short_for_one_dash_is_dotted() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, |s| import_fold(s, LONG_AND_SHORT));
    zoomed_view(&mut h, on_mat(&s, id, 0.75, 15.0), 20.0);
    wait_for_workers(&mut h);
    inside_with(&mut h, id, 1);
    wait_for_workers(&mut h);
    let r = screen_rect(&h, &s, id, (0.0, 15.0), (1.5, 15.0));
    assert!(dots_in(&h, r).len() > 4, "{} dots", dots_in(&h, r).len());
    let cut = app(&h).ui.prepare.canvas_drawn.cut_colour;
    assert_eq!(paths_in_colour(&h, r, cut), 0, "no solid line");
}

/// A sliver too thin to cut (shape 1) and a line across (shape 2).
const SLIVER_AND_LINE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="40mm" height="20mm" viewBox="0 0 40 20"><path d="M0 0H20V0.05H0Z" fill="#000"/><path d="M0 10H20" fill="none" stroke="#000" stroke-width="0.3"/></svg>"##;

/// An object with a None line whose other lines give nothing to cut is
/// drawn faint with the reason, not as its None lines alone.
#[test]
fn a_partly_none_object_with_nothing_else_cut_stays_faint() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, |s| {
        let id = run(
            s,
            "object.import_svg",
            json!({ "svg": SLIVER_AND_LINE, "name": "sliver" }),
        )["id"]
            .as_u64()
            .unwrap();
        run(
            s,
            "shape.set_line_style",
            json!({ "id": id, "shapes": [{ "shape": 2 }], "style": "none" }),
        );
        id
    });
    select_none(&s);
    wait_for_workers(&mut h);
    known_view(&mut h, on_mat(&s, id, 10.0, 5.0));
    wait_for_workers(&mut h);
    let why = snap(&mut h).nothing_cut.get(&id).cloned();
    assert!(
        why.as_deref().is_some_and(|w| w.contains("thinner than")),
        "{why:?}"
    );
    assert_eq!(app(&h).ui.prepare.canvas_drawn.faint, 1);
}

// ------------------------------------------------------- the reset note

#[test]
fn the_line_reset_notice_has_a_singular_form() {
    assert_eq!(
        inside::line_reset_notice(1),
        "1 line style was reset; Undo brings it back."
    );
    assert_eq!(
        inside::line_reset_notice(3),
        "3 line styles were reset; Undo brings them back."
    );
}

#[test]
fn a_reload_that_loses_styles_shows_the_note() {
    use flatcraft::ui::menu_model::Cmd;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pair.svg");
    std::fs::write(&file, TWO_SQUARES).unwrap();
    let (s, mut h, id) = window(&dir, |s| {
        let id = import_file(s, &file);
        run(
            s,
            "shape.set_line_style",
            json!({ "id": id, "shapes": [{ "shape": 2 }], "style": "fold" }),
        );
        id
    });
    assert_eq!(exceptions(&s, id).len(), 1);
    // The file loses its second square, and with it the folded line.
    std::fs::write(
        &file,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="M20 20 H50 V50 H20 Z"/></svg>"#,
    )
    .unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Menu(Cmd::Tool("reload"))]);
    h.run_plan();
    wait_for_long(&mut h);
    assert!(exceptions(&s, id).is_empty(), "the style was reset");
    let text = inside::line_reset_notice(1);
    let notes: Vec<_> = app(&h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.text == text)
        .collect();
    assert_eq!(notes.len(), 1, "{:?}", app(&h).ui.toasts);
    assert_eq!(notes[0].kind, flatcraft::ui::toasts::ToastKind::Warning);
    assert!(matches!(
        notes[0].action,
        Some(flatcraft::ui::toasts::ToastAction::Undo { .. })
    ));
    // Its Undo brings the style back.
    let steps = undo_len(&s);
    let at = h
        .query_all_by_role_and_label(Role::Button, flatcraft::ui::toasts::UNDO)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .expect("the notice's Undo")
        .center();
    h.hover_at(at);
    h.run_plan();
    press_at(&mut h, at, PointerButton::Primary);
    assert_eq!(undo_len(&s), steps - 1);
    assert_eq!(exceptions(&s, id).len(), 1);
}

#[test]
fn a_reload_that_loses_shapes_and_styles_says_both_in_one_notice() {
    use flatcraft::ui::menu_model::Cmd;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pair.svg");
    std::fs::write(&file, TWO_SQUARES).unwrap();
    let (s, mut h, id) = window(&dir, |s| {
        let id = import_file(s, &file);
        // The second square is moved and folded.
        run(
            s,
            "shape.move",
            json!({ "id": id, "shapes": [{ "shape": 2 }], "dy_mm": 5.0 }),
        );
        run(
            s,
            "shape.set_line_style",
            json!({ "id": id, "shapes": [{ "shape": 2 }], "style": "fold" }),
        );
        id
    });
    std::fs::write(
        &file,
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><path d="M20 20 H50 V50 H20 Z"/></svg>"#,
    )
    .unwrap();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![flatcraft::ui::Action::Menu(Cmd::Tool("reload"))]);
    h.run_plan();
    // It has a shape edit, so it asks first.
    assert!(app(&h).ui.prepare.reload_ask.is_some());
    press(&mut h, Modifiers::NONE, Key::Enter);
    wait_for_long(&mut h);
    assert!(exceptions(&s, id).is_empty());
    let text = format!(
        "{} {}",
        inside::reset_notice(1, true),
        inside::line_reset_notice(1)
    );
    let notes: Vec<_> = app(&h)
        .ui
        .toasts
        .iter()
        .filter(|t| t.text.contains("reset") || t.text.contains("could not find"))
        .map(|t| t.text.clone())
        .collect();
    assert_eq!(notes, vec![text]);
}

/// The painted lines in `r` in the colour `c`.
fn paths_in_colour(h: &AppHarness, r: egui::Rect, c: egui::Color32) -> usize {
    paths_in(h, r)
        .iter()
        .filter(|p| p.stroke.color == egui::epaint::ColorMode::Solid(c))
        .count()
}

#[test]
fn inside_an_object_lines_are_drawn_in_their_style_at_once() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, id) = window(&dir, two_squares);
    let view = known_view(&mut h, on_mat(&s, id, 60.0, 35.0));
    wait_for_workers(&mut h);
    inside_with(&mut h, id, 2);
    let first = screen_rect(&h, &s, id, (20.0, 20.0), (50.0, 50.0));
    let second = screen_rect(&h, &s, id, (70.0, 20.0), (100.0, 50.0));
    let cut = app(&h).ui.prepare.canvas_drawn.cut_colour;
    assert_eq!(paths_in_colour(&h, first, cut), 1);
    assert_eq!(paths_in_colour(&h, second, cut), 1);
    assert!(dots_in(&h, second).is_empty());

    // The line menu sets the picked ring to None: dotted at once, still
    // inside, the other ring as it was.
    press_at(
        &mut h,
        view.mm_to_screen(on_mat(&s, id, 85.0, 35.0)),
        PointerButton::Secondary,
    );
    click_sub(&mut h, line_style::ROW, Choice::None.name());
    wait_for_workers(&mut h);
    assert_eq!(snap(&mut h).inside.map(|v| v.id), Some(id), "still inside");
    assert_eq!(paths_in_colour(&h, second, cut), 0, "no solid line");
    assert!(dots_in(&h, second).len() > 20);
    assert_eq!(paths_in_colour(&h, first, cut), 1, "the other ring");
    assert!(dots_in(&h, first).is_empty());

    // A fold shows its dashes, as outside.
    run(
        &s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": [{ "shape": 1 }], "style": "fold" }),
    );
    wait_for_workers(&mut h);
    let shown = app(&h).ui.prepare.cut_view.shown().cloned().unwrap();
    let dashes = shown.geometry.per_object[&ObjectId(id)]
        .iter()
        .filter(|p| p.dash)
        .count();
    assert!(dashes > 8);
    assert_eq!(paths_in_colour(&h, first, cut), dashes, "one line per dash");
    assert!(dots_in(&h, second).len() > 20, "the None ring stays dotted");
}

/// A filled sheet `w` mm wide with a line across it, each a path of its
/// own: shape 1 and the line, shape 2.
fn sheet(w: f64) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="20mm" viewBox="0 0 {w} 20"><path d="M0 0H{w}V20H0Z" fill="#000"/><path d="M0 10H{w}" fill="none" stroke="#000" stroke-width="0.5"/></svg>"##
    )
}

#[test]
fn a_second_snapshot_of_an_unchanged_document_reads_no_line_styles() {
    use flatcraft_engine::line_styles::family_passes_here;
    use flatcraft_engine::shapes::index::computed_here;
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h, _) = window(&dir, |s| {
        let step = run(s, "steps.add", json!({}))["id"].as_u64().unwrap();
        let mut ids = Vec::new();
        // More objects of their own geometry than the index cache holds.
        for k in 0..24 {
            let svg = sheet(20.0 + k as f64);
            let id = run(
                s,
                "object.import_svg",
                json!({ "svg": svg, "name": format!("s{k}") }),
            )["id"]
                .as_u64()
                .unwrap();
            ids.push(id);
        }
        run(
            s,
            "object.set_line_style",
            json!({ "ids": ids[..12], "style": "tear_off" }),
        );
        for &id in &ids[12..] {
            run(
                s,
                "shape.move_to_step",
                json!({ "id": id, "shapes": [{ "shape": 2 }], "step": step }),
            );
        }
        ids[0]
    });
    let first = snap(&mut h);
    assert_eq!(
        first
            .objects
            .iter()
            .filter(|o| !o.cut_elsewhere.is_empty())
            .count(),
        24,
        "12 lines cut in step 2, 12 sheets cut in step 1"
    );
    // With the job inputs too: the document's and every step's.
    let ctx = h.ctx.clone();
    let with_job = prepare::snapshot_with(app_mut(&mut h), &ctx, true);
    assert!(with_job.job_input.is_some());
    let (index, families) = (computed_here(), family_passes_here());
    let again = snap(&mut h);
    let again_with_job = prepare::snapshot_with(app_mut(&mut h), &ctx, true);
    assert_eq!(computed_here() - index, 0, "no index is read again");
    assert_eq!(
        family_passes_here() - families,
        0,
        "no family is read again"
    );
    assert_eq!(again.objects.len(), first.objects.len());
    assert!(again_with_job.job_input.is_some());
    drop(s);
}

/// The Undo of the reset notice is for the reload alone: an edit of an
/// agent that came after it takes it away.
#[test]
fn an_edit_after_the_reload_takes_the_undo_of_the_reset_notice_away() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("pair.svg");
    std::fs::write(&file, TWO_SQUARES).unwrap();
    let (s, mut h, id) = window(&dir, |s| {
        let id = import_file(s, &file);
        run(
            s,
            "shape.set_line_style",
            json!({ "id": id, "shapes": [{ "shape": 2 }], "style": "fold" }),
        );
        id
    });
    std::fs::write(&file, TWO_SQUARES.replace(" M70 20 H100 V50 H70 Z", "")).unwrap();
    app_mut(&mut h).long.set_runner(|session, work| {
        let reply = flatcraft::ui::long::run(session, work)?;
        let star = json!({ "kind": "star", "center_mm": [150.0, 150.0] });
        session
            .lock()
            .unwrap()
            .execute("object.add_basic_shape", star, Origin::Agent)
            .unwrap();
        Ok(reply)
    });
    let doc_id = s.lock().unwrap().doc().id();
    let ctx = h.ctx.clone();
    let reload = flatcraft::ui::Action::run(doc_id, "object.reload", json!({ "ids": [id] }));
    app_mut(&mut h).apply(&ctx, vec![reload]);
    h.run_plan();
    wait_for_long(&mut h);
    let notes = &app(&h).ui.toasts;
    let text = inside::line_reset_notice(1);
    let note = notes.iter().find(|t| t.text == text).expect("a notice");
    assert_eq!(note.action, None);
    assert_eq!(s.lock().unwrap().doc().document.objects.len(), 2);
}
