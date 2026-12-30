//! "Distance between objects" in Settings: where it is, and that a change of
//! it reaches everything that arranges objects.

use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::earlier as cuts;
use flatcraft::ui::inspector::tool_card;
use flatcraft::ui::jobs::together;
use flatcraft::ui::settings_window::{OBJECT_DISTANCE, OBJECT_DISTANCE_CARD, search};
use flatcraft::ui::toasts::ToastKind;
use flatcraft::ui::{arrange, prepare, tools};
use flatcraft_engine::earlier;
use flatcraft_engine::machines::{self, Machines};
use flatcraft_engine::prefs::{DISTANCE_CARDS, Preferences};
use serde_json::json;

use crate::common::held::run;
use crate::common::last_good::card_says;
use crate::common::prepare::{
    click_ok, document_bytes, open_panel, select, square_at, type_into, values,
};
use crate::common::{AppHarness, RunPlan as _, app, app_mut, field_text, undo_len};
use crate::earlier_window::{Window, window};

/// Types `text` into the row of Settings and presses OK.
fn set(w: &mut Window, text: &str) {
    settings(&mut w.h);
    type_into(&mut w.h, OBJECT_DISTANCE, text);
    // A tool card has an OK too: the one of Settings is drawn over it.
    let ok = (w.h.query_all_by_label("OK")).max_by(|a, b| {
        let y = |n: &egui_kittest::Node<'_>| n.rect().center().y;
        y(a).total_cmp(&y(b))
    });
    ok.unwrap().click();
    w.h.run_plan();
}

fn settings(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Jobs").click();
    h.run_plan();
}

fn stored(w: &Window) -> Preferences {
    Preferences::read(w.dir.path()).unwrap()
}

fn snap(w: &mut Window) -> prepare::Snapshot {
    let ctx = w.h.ctx.clone();
    prepare::snapshot(app_mut(&mut w.h), &ctx)
}

/// What the cards ran with last, and what was typed at the cut list and for
/// a machine.
fn typed(w: &Window) {
    let mut s = w.s.lock().unwrap();
    s.update_prefs(|p| {
        for (k, v) in [
            ("arrange.auto spacing_mm", "7.5"),
            ("arrange.auto allow_turning", "true"),
            ("object.copies gap_x_mm", "3"),
            ("object.copies gap_y_mm", "4"),
        ] {
            p.tool_cards.insert(k.into(), v.into());
        }
    })
    .unwrap();
    let key = earlier::key(&s).unwrap();
    earlier::set_distance(&mut s, &key, 9.0).unwrap();
}

/// What the window has read of it when it starts.
fn remember(w: &mut Window) {
    let last = arrange::memory_from_prefs(&w.s.lock().unwrap().prefs.tool_cards);
    app_mut(&mut w.h).ui.prepare.panel_last = last;
}

/// The gaps the cards open with: Arrange once, then the copies X and Y.
fn opened(w: &mut Window) -> [f64; 3] {
    open_panel(&mut w.h, "Arrange once...");
    let once = values(&mut w.h).f64("arrange.auto", "spacing_mm").unwrap();
    open_panel(&mut w.h, "Rectangular pattern...");
    let card = values(&mut w.h);
    let [x, y] = ["gap_x_mm", "gap_y_mm"].map(|f| card.f64("object.copies", f).unwrap());
    app_mut(&mut w.h).ui.prepare.panel = None;
    w.h.run_plan();
    [once, x, y]
}

fn to_earlier(w: &Window) -> f64 {
    let s = w.s.lock().unwrap();
    earlier::sheet(&s, &earlier::key(&s).unwrap()).distance_mm
}

#[test]
fn settings_has_the_row() {
    for word in [
        "distance", "spacing", "gap", "arrange", "layout", "scissors", "sign",
    ] {
        let found = search(word);
        assert!(found.iter().any(|r| r.id == "object_distance_mm"), "{word}");
    }
    assert_eq!(
        search("distance between objects")[0].id,
        "object_distance_mm"
    );
    let (mut w, _) = window(|_, _| ());
    settings(&mut w.h);
    assert_eq!(field_text(&w.h, OBJECT_DISTANCE), "5");
    assert!(card_says(&mut w.h, OBJECT_DISTANCE, OBJECT_DISTANCE_CARD));
    w.press("OK");
    assert!(!w.dir.path().join("preferences.toml").exists(), "no change");
    for (text, mm) in [
        ("20", 20.0),
        ("101", 20.0),
        ("-1", 20.0),
        ("0", 0.0),
        ("1in", 25.4),
    ] {
        set(&mut w, text);
        assert_eq!(stored(&w).object_distance(), mm, "{text}");
    }
}

/// A changed setting reaches the cards, the one click, the cut list and the
/// earlier cuts. What is on the mat stays.
#[test]
fn a_change_reaches_everything_that_arranges() {
    let (mut w, ids) = window(|s, _| {
        let ids = [0.0, 30.0, 60.0].map(|x| square_at(s, x));
        let frame = json!({ "x": 5.0, "y": 5.0, "w": 200.0, "h": 200.0 });
        run(
            s,
            "group.auto_arrange",
            json!({ "ids": ids[..2], "frame": frame }),
        );
        ids
    });
    typed(&w);
    remember(&mut w);
    select(&w.s, &[ids[2]]);
    assert_eq!(opened(&mut w), [7.5, 3.0, 4.0], "what was typed");
    let (design, undo) = (document_bytes(&w.s), undo_len(&w.s));
    let cut_list = |w: &Window| w.s.lock().unwrap().prefs.cut_list_gap();
    let gap = |w: &mut Window| (snap(w).auto_spacing_mm, cut_list(w), to_earlier(w));
    w.s.lock()
        .unwrap()
        .update_prefs(|p| p.offer_save = false)
        .unwrap();
    assert_eq!(gap(&mut w), (7.5, 5.0, 9.0));

    set(&mut w, "20");
    assert_eq!(gap(&mut w), (20.0, 20.0, 20.0));
    assert_eq!(opened(&mut w), [20.0; 3]);
    assert_eq!(document_bytes(&w.s), design);
    assert_eq!(undo_len(&w.s), undo);
    assert!(app(&w.h).ui.toasts.is_empty(), "nothing went wrong");
    let cards = stored(&w).tool_cards;
    assert_eq!(cards["arrange.auto allow_turning"], "true", "{cards:?}");

    // One that is typed in a card counts there, and only there.
    open_panel(&mut w.h, "Arrange once...");
    type_into(&mut w.h, "Spacing", "2.5");
    click_ok(&mut w.h);
    assert_eq!(gap(&mut w), (2.5, 20.0, 20.0));
    assert_eq!(opened(&mut w), [2.5, 20.0, 20.0]);
    set(&mut w, "0");
    assert_eq!(gap(&mut w), (0.0, 0.0, 0.0));
    assert_eq!(opened(&mut w), [0.0; 3]);
}

/// A card that is open: what the person typed in it stays.
#[test]
fn an_open_card_follows_where_nothing_was_typed() {
    let (mut w, id) = window(|s, _| square_at(s, 30.0));
    select(&w.s, &[id]);
    w.h.run_plan();
    open_panel(&mut w.h, "Rectangular pattern...");
    type_into(&mut w.h, "Spacing X", "8");
    set(&mut w, "20");
    let card = values(&mut w.h);
    let gaps = ["gap_x_mm", "gap_y_mm"].map(|f| card.f64("object.copies", f).unwrap());
    assert_eq!(gaps, [8.0, 20.0]);
}

/// Another window changed it: this one follows, as with the other settings.
#[test]
fn a_change_in_another_window_counts_here() {
    let (mut w, id) = window(|s, _| square_at(s, 30.0));
    select(&w.s, &[id]);
    typed(&w);
    remember(&mut w);
    assert_eq!(opened(&mut w), [7.5, 3.0, 4.0]);
    let now = {
        let s = w.s.lock().unwrap();
        let change = |p: &mut Preferences| p.set_object_distance(20.0);
        let (now, written) = Preferences::update(w.dir.path(), &s.prefs, change);
        written.unwrap();
        now
    };
    w.s.lock().unwrap().prefs = now;
    w.h.run_plan();
    assert_eq!(opened(&mut w), [20.0; 3]);
}

/// Another window changed it to 20 and back before this one looked: what was
/// typed is gone there, so it is gone here.
#[test]
fn a_change_there_and_back_counts_here() {
    let (mut w, id) = window(|s, _| square_at(s, 30.0));
    typed(&w);
    remember(&mut w);
    select(&w.s, &[id]);
    assert_eq!(opened(&mut w), [7.5, 3.0, 4.0]);
    let mut now = w.s.lock().unwrap().prefs.clone();
    now.set_object_distance(20.0);
    now.set_object_distance(5.0);
    w.s.lock().unwrap().prefs = now;
    w.h.run_plan();
    assert_eq!(opened(&mut w), [5.0; 3]);
    let last = &app(&w.h).ui.prepare.panel_last;
    assert_eq!(
        last["arrange.auto allow_turning"], true,
        "only the distances"
    );
}

#[test]
fn the_keys_of_the_distances_are_those_of_the_cards() {
    let fields = [
        ("arrange.auto", "spacing_mm"),
        ("object.copies", "gap_x_mm"),
        ("object.copies", "gap_y_mm"),
    ];
    let keys = fields.map(|(command, path)| tool_card::key(command, path));
    assert_eq!(keys, DISTANCE_CARDS);
}

/// The file of the machines cannot be written: the setting is saved, and a
/// message says what did not follow.
#[test]
fn what_did_not_follow_is_said() {
    let (mut w, _) = window(|_, _| ());
    typed(&w);
    let file = w.dir.path().join(machines::FILE_NAME);
    std::fs::write(&file, "machine = 3").unwrap();
    set(&mut w, "20");
    assert!(!app(&w.h).ui.show_settings, "the window closes");
    let p = stored(&w);
    assert_eq!((p.object_distance(), p.cut_list_gap()), (20.0, 20.0));
    assert_eq!(to_earlier(&w), 9.0);
    let toasts = &app(&w.h).ui.toasts;
    let said = toasts.iter().find(|t| t.text.contains("earlier cuts"));
    let said = said.unwrap_or_else(|| panic!("{:?}", toasts.iter().map(|t| &t.text)));
    assert_eq!(said.kind, ToastKind::Warning);
    let why = said.detail.as_deref().unwrap_or_default();
    assert!(why.contains("machines could not be saved"), "{why}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), "machine = 3");
}

/// A press on Apply without a change writes nothing about distances.
#[test]
fn another_setting_leaves_the_distances() {
    let (mut w, _) = window(|_, _| ());
    typed(&w);
    let machines = std::fs::read_to_string(w.dir.path().join(machines::FILE_NAME)).unwrap();
    settings(&mut w.h);
    w.h.get_by_role_and_label(Role::Tab, "General").click();
    w.h.run_plan();
    w.press("Reload changed files automatically");
    w.press("OK");
    let p = stored(&w);
    assert_eq!(p.tool_cards["object.copies gap_x_mm"], "3");
    assert_eq!(to_earlier(&w), 9.0);
    let now = std::fs::read_to_string(w.dir.path().join(machines::FILE_NAME)).unwrap();
    assert_eq!(now, machines);
    assert!(Machines::read(w.dir.path()).is_ok());
}

/// The cards of the fields say where the number comes from.
#[test]
fn the_fields_say_where_the_distance_comes_from() {
    let field = |c, f| tools::field_card(c, f).unwrap();
    for text in [
        field("arrange.auto", "spacing_mm"),
        field("object.copies", "gap_x_mm"),
        field("object.copies", "gap_y_mm"),
        field("group.auto_arrange", "spacing_mm"),
        together::GAP_CARD,
        cuts::DISTANCE_CARD,
    ] {
        assert!(text.contains("Settings"), "{text}");
        assert!(text.contains(OBJECT_DISTANCE), "{text}");
    }
    assert!(OBJECT_DISTANCE_CARD.contains("20 mm"));
    assert!(OBJECT_DISTANCE_CARD.ends_with("5 mm by default."));
}
